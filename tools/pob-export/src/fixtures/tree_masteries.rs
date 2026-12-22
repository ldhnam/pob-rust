//! Mastery effects and the ways a tree gets loaded: for each exported tree version, the tree's
//! mastery effects, each mastery node's options, and PoB's resulting state after decoding an
//! official tree link, a PoE Planner link, and a saved node list (`ImportFromNodeList`).

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("tree mastery fixture", TREE_MASTERIES_LUA)?;
    let v = json::table_to_json(&raw)?;
    let cases: usize = v["versions"]
        .as_object()
        .map_or(0, |o| o.values().map(|x| x["cases"].as_array().map_or(0, Vec::len)).sum());
    eprintln!("  tree mastery fixture: {cases} cases");
    Ok(vec![("crates/pob-tree/tests/fixtures/masteries.json".into(), v)])
}

const TREE_MASTERIES_LUA: &str = r##"
newBuild()
local function u16be(n) return string.char(math.floor(n / 256) % 256, n % 256) end
local function u16le(n) return string.char(n % 256, math.floor(n / 256) % 256) end
local function link(bytes) return (common.base64.encode(bytes):gsub("+", "-"):gsub("/", "_")) end
local out = { versions = {} }
for _, ver in ipairs({ "3_28", "3_29", "3_30" }) do
    local spec = new("PassiveSpec"):PassiveSpec(build, ver)
    local tree = spec.tree
    local v = { effects = {}, masteries = {}, cases = {} }
    for id, e in pairs(tree.masteryEffects) do v.effects[tostring(id)] = e.sd end
    local function options(id)
        local m = v.masteries[tostring(id)]
        return m and m.options or {}
    end
    for id, node in pairs(spec.nodes) do
        local tnode = tree.nodes[id]
        if node.type == "Mastery" and tnode and tnode.masteryEffects then
            local opts = {}
            for i, fx in ipairs(tnode.masteryEffects) do opts[i] = fx.effect end
            v.masteries[tostring(id)] = { name = node.name, options = opts }
        end
    end
    local function state(case)
        local ids = {}
        for id in pairs(spec.allocNodes) do ids[#ids + 1] = id end
        table.sort(ids)
        local sel = {}
        for id, e in pairs(spec.masterySelections) do sel[tostring(id)] = e end
        local types = {}
        for name, n in pairs(spec.allocatedMasteryTypes) do types[name] = n end
        local sub = {}
        for i, id in ipairs(spec.allocSubgraphNodes or {}) do sub[i] = id end
        case.result = {
            classId = spec.curClassId, ascendClassId = spec.curAscendClassId,
            secondaryAscendClassId = spec.curSecondaryAscendClassId or 0,
            allocated = ids, selections = sel, subgraphNodes = sub,
            masteryCount = spec.allocatedMasteryCount, masteryTypeCount = spec.allocatedMasteryTypeCount,
            masteryTypes = types, notableCount = spec.allocatedNotableCount,
            keystoneCount = spec.allocatedKeystoneCount,
        }
        v.cases[#v.cases + 1] = case
    end
    for _, c in ipairs({ 1, 4 }) do
        spec:ResetNodes()
        spec.allocSubgraphNodes = {}
        spec:SelectClass(c)
        spec:SelectAscendClass(1)
        spec:BuildAllDependsAndPaths()
        -- The three nearest main-tree masteries that have options, by distance then id.
        local ms = {}
        for id, node in pairs(spec.nodes) do
            if node.type == "Mastery" and not node.ascendancyName and node.pathDist and node.pathDist < 1000
                and #options(id) > 0 then
                ms[#ms + 1] = node
            end
        end
        table.sort(ms, function(a, b)
            if a.pathDist ~= b.pathDist then return a.pathDist < b.pathDist end
            return a.id < b.id
        end)
        local m1, m2, m3 = ms[1].id, ms[2].id, ms[3].id
        for _, id in ipairs({ m1, m2, m3 }) do spec:AllocNode(spec.nodes[id]) end
        spec.masterySelections[m1] = options(m1)[1]
        spec.masterySelections[m2] = options(m2)[#options(m2)]
        spec:BuildAllDependsAndPaths()
        -- m3 stays allocated without a selection.
        local allocated, starts = {}, {}
        for id, node in pairs(spec.allocNodes) do
            if node.type == "ClassStart" or node.type == "AscendClassStart" then
                starts[#starts + 1] = id
            else
                allocated[#allocated + 1] = id
            end
        end
        table.sort(allocated)
        local sel = { [m1] = spec.masterySelections[m1], [m2] = spec.masterySelections[m2] }
        local url = spec:EncodeURL()
        state({ kind = "built", class = c, url = url })

        -- An official link, as PoB writes it.
        spec:DecodeURL(url)
        spec:BuildAllDependsAndPaths()
        state({ kind = "url", url = url })

        -- An official link where m2 has an effect id the tree doesn't know, and m3 has m1's effect.
        local nodes, masteries = "", ""
        for _, id in ipairs(allocated) do nodes = nodes .. u16be(id) end
        masteries = u16be(sel[m1]) .. u16be(m1) .. u16be(65000) .. u16be(m2) .. u16be(sel[m1]) .. u16be(m3)
        local bad = link(string.char(0, 0, 0, 6, c, 1, #allocated) .. nodes .. string.char(0, 3) .. masteries)
        spec:DecodeURL(bad)
        spec:BuildAllDependsAndPaths()
        state({ kind = "url", url = bad })

        -- A PoE Planner link: little endian, masteries listed (and allocated) separately.
        for _, pv in ipairs({ 55, 51, 47 }) do
            local plain = {}
            for _, id in ipairs(allocated) do
                if id ~= m1 and id ~= m2 and id ~= m3 then plain[#plain + 1] = id end
            end
            local pn = ""
            for _, id in ipairs(plain) do pn = pn .. u16le(id) end
            local bytes = u16le(1) .. string.char(0, 0) .. u16le(1) .. u16le(pv) .. string.char(c, 1, 0)
                .. u16le(#plain) .. pn .. u16le(0) .. u16le(0)
                .. u16le(2) .. u16le(m1) .. u16le(sel[m1]) .. u16le(m2) .. u16le(65000)
                .. u16le(0) .. u16le(0)
            local purl = "https://poeplanner.com/" .. link(bytes)
            local version = spec:DecodePoePlannerURL(purl, true)
            spec:DecodePoePlannerURL(purl)
            spec:BuildAllDependsAndPaths()
            state({ kind = "planner", url = purl, version = version })
        end
        state({ kind = "planner_version", url = "https://poeplanner.com/" .. link(u16le(1) .. string.char(0, 0) .. u16le(1) .. u16le(9) .. string.rep("\0", 20)),
            version = spec:DecodePoePlannerURL("https://poeplanner.com/" .. link(u16le(1) .. string.char(0, 0) .. u16le(1) .. u16le(9) .. string.rep("\0", 20)), true) })
        state({ kind = "planner_version", url = "https://poeplanner.com/AAAA",
            version = spec:DecodePoePlannerURL("https://poeplanner.com/AAAA", true) })

        -- A saved node list: by ids, and by class / ascendancy name. It includes a mastery with no
        -- selection, an effect id of 65536 or more (ignored), and an id not in the tree.
        local list = {}
        for _, id in ipairs(starts) do list[#list + 1] = id end
        for _, id in ipairs(allocated) do list[#list + 1] = id end
        list[#list + 1] = 123456
        local effects = { [m1] = sel[m1], [m2] = 70000, [m3] = nil }
        local cls = tree.classes[c]
        for _, name in ipairs({ false, cls.name, cls.classes[1].name, cls.classes[1].id }) do
            -- PoB only empties this list when it builds cluster jewel graphs; start each case clean.
            spec.allocSubgraphNodes = {}
            spec:ImportFromNodeList(name or nil, c, 1, 0, list, {}, effects)
            local effs = {}
            for k, e in pairs(effects) do effs[tostring(k)] = e end
            state({ kind = "node_list", className = name or nil, classId = c, ascendClassId = 1, nodes = list, masteryEffects = effs })
        end
    end
    out.versions[ver] = v
end
newBuild()
return out
"##;
