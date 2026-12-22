//! Timeless jewel exports: the data PoB conquers passives with, and a test fixture of
//! conquered passives.
//!
//! A timeless jewel changes every passive in its radius depending on its seed. PoB looks the
//! result up in binary tables, one per jewel type (`Data/TimelessJewelData/*.zip`), and turns
//! it into stat lines with `LegionPassives.lua`. The five small tables are copied into
//! `data/poe1/timeless/`. The others (Glorious Vanity and the abyss jewels, 160 MB) aren't
//! kept in this repo: `timeless.json` lists their files with sizes and hashes, so the app can
//! download them from PoB's repository when a build needs one.

use anyhow::{Context, Result, bail};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

use crate::datasets::ExportedFiles;

/// PoB's folder with the timeless jewel data, relative to its `src/`.
const TIMELESS_DIR: &str = "Data/TimelessJewelData";

/// The jewel types whose tables are copied into the repo: Lethal Pride, Brutal Restraint,
/// Militant Faith, Elegant Hubris and Heroic Tragedy.
const BUNDLED: [&str; 5] = ["2", "3", "4", "5", "6"];

const TIMELESS_LUA: &str = r#"
-- The loaded tree's copy: PoB names the abyss jewels' extra stats while loading a tree.
local legion = main:LoadTree(latestTreeVersion).legion
local out = { additions = {}, nodes = {}, nodeIndex = {}, localToGlobal = {}, seeds = {}, names = {} }
local function passive(p)
    local stats = {}
    for key, s in pairs(p.stats) do
        stats[key] = { fmt = s.fmt, index = s.index, min = s.min, max = s.max }
    end
    -- For the fallback weights of the timeless jewel search: a line per stat, with a roll of 100
    -- (`buildStatModLists` in PoB's `TreeTab.lua`).
    local statLines
    if #p.sortedStats > 1 then
        statLines = {}
        for i, statKey in ipairs(p.sortedStats) do
            local values = {}
            for key in pairs(p.stats) do values[key] = key == statKey and 100 or 0 end
            statLines[i] = data.describeStats(values, "stat_descriptions")[1] or ""
        end
    end
    return { id = p.id, sd = p.sd, sortedStats = p.sortedStats, stats = stats, statLines = statLines }
end
for i, a in ipairs(legion.additions) do
    out.additions[i] = passive(a)
    out.additions[i].name = a.dn
end
for i, n in ipairs(legion.nodes) do
    local p = passive(n)
    p.name = n.dn
    p.icon = n.icon
    p.kind = n.m and "Mastery" or n.ks and "Keystone" or n["not"] and "Notable" or "Normal"
    out.nodes[i] = p
end
assert(#legion.additions == data.timelessJewelAdditions)
for id, e in pairs(data.nodeIDList) do
    if type(e) == "table" and type(id) == "number" then
        out.nodeIndex[#out.nodeIndex + 1] = { id, e.index, e.size }
    end
end
table.sort(out.nodeIndex, function(a, b) return a[2] < b[2] end)
assert(#out.nodeIndex == data.nodeIDList.size)
for i, e in ipairs(out.nodeIndex) do assert(e[2] == i - 1) end
out.sizeNotable = data.nodeIDList.sizeNotable
-- { local id, global id } pairs: some jewel types leave gaps between their local ids.
for jewelType, map in pairs(data.nodeIDList.localIdToGlobalId) do
    local list = {}
    for id, global in pairs(map) do
        if type(id) == "number" then list[#list + 1] = { id, global } end
    end
    table.sort(list, function(a, b) return a[1] < b[1] end)
    assert(#list == map.size)
    out.localToGlobal[tostring(jewelType)] = list
end
for i, name in ipairs(data.timelessJewelTypes) do
    out.names[tostring(i)] = name:gsub("%s+", "")
    out.seeds[tostring(i)] = { data.timelessJewelSeedMin[i], data.timelessJewelSeedMax[i] }
end
return out
"#;

/// `timeless.json` and the small tables.
pub fn export_timeless(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("timeless jewel data", TIMELESS_LUA)?;
    let mut v = json::table_to_json(&raw)?;
    // An empty Lua table could be a list or a map; `stats` is a map.
    for list in ["additions", "nodes"] {
        for passive in v[list].as_array_mut().context("a list of passives")? {
            if passive["stats"].as_array().is_some_and(Vec::is_empty) {
                passive["stats"] = json!({});
            }
        }
    }
    let dir = pob_upstream::checkout_dir().join("src").join(TIMELESS_DIR);
    let names = v["names"].as_object().context("jewel type names")?.clone();
    let mut files = Vec::new();
    let mut tables = serde_json::Map::new();
    for (ty, name) in &names {
        let name = name.as_str().context("a jewel type name")?;
        // One file, or numbered parts to join in order.
        let single = format!("{name}.zip");
        let parts: Vec<String> = if dir.join(&single).is_file() {
            vec![single]
        } else {
            (0..)
                .map(|i| format!("{name}.zip.part{i}"))
                .take_while(|p| dir.join(p).is_file())
                .collect()
        };
        if parts.is_empty() {
            bail!("no table for {name} in {}", dir.display());
        }
        let mut list = Vec::new();
        for part in parts {
            let path = dir.join(&part);
            let bytes = std::fs::read(&path).with_context(|| path.display().to_string())?;
            let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            list.push(json!({ "file": part, "bytes": bytes.len(), "sha256": hash }));
            if BUNDLED.contains(&ty.as_str()) {
                files.push((format!("timeless/{part}"), json!(path.display().to_string())));
            }
        }
        tables.insert(ty.clone(), Json::Array(list));
    }
    v.as_object_mut().context("an object")?.insert("files".into(), Json::Object(tables));
    eprintln!(
        "  timeless jewels: {} additions, {} passives, {} tables",
        v["additions"].as_array().map_or(0, Vec::len),
        v["nodes"].as_array().map_or(0, Vec::len),
        names.len()
    );
    files.push(("timeless.json".into(), v));
    Ok(files)
}

/// Passives conquered by each timeless jewel type, for sampled seeds and sockets: PoB sockets
/// the jewel in a new build and rebuilds its tree.
pub fn export_timeless_nodes(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("timeless node fixture", TIMELESS_NODES_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  timeless node fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-tree/tests/fixtures/timeless.json.gz".into(), v)])
}

const TIMELESS_NODES_LUA: &str = r##"
local out = { cases = {} }
-- One line per conqueror, with the seeds to try (the ends of the range and some inside).
local lines = {
    { "Bathed in the blood of %d sacrificed in the name of ", { "Doryani", "Xibaqua", "Zerphi", "Mazcotl" }, { 100, 8000, 2345, 777 }, "Large" },
    { "Commanded leadership over %d warriors under ", { "Kaom", "Kiloava", "Rakiata", "Akoya" }, { 10000, 18000, 12345, 15001 }, "Large" },
    { "Denoted service of %d dekhara in the akhara of ", { "Asenath", "Deshret", "Nasima", "Balbala" }, { 500, 8000, 4321, 999 }, "Large" },
    { "Carved to glorify %d new faithful converted by High Templar ", { "Avarius", "Dominus", "Maxarius", "Venarius" }, { 2000, 10000, 5555, 7001 }, "Large" },
    { "Commissioned %d coins to commemorate ", { "Cadiro", "Chitus", "Victario", "Caspiro" }, { 2000, 160000, 54320, 99980 }, "Large" },
    { "Remembrancing %d songworthy deeds by the line of ", { "Vorana", "Uhtred", "Medved", "Vorana" }, { 100, 8000, 3210, 6543 }, "Large" },
    { "Subjugating %d souls in the thrall of ", { "Tecrod" }, { 100, 8000, 2345 } },
    { "Subjugating %d souls in the thrall of ", { "Ulaman" }, { 100, 8000, 2345 } },
    { "Subjugating %d souls in the thrall of ", { "Kurgal" }, { 100, 8000, 2345 } },
    { "Subjugating %d souls in the thrall of ", { "Amanamu" }, { 100, 8000, 2345 } },
    { "Binding %d souls to phylacteries to sustain ", { "Zorath" }, { 100, 8000, 2345 } },
}
-- Seeds outside the range change keystones and small passives, but no notables.
table.insert(lines[2][3], 9999)
table.insert(lines[2][2], "Kaom")

local function idlist(set)
    local ids = {}
    for id in pairs(set) do ids[#ids + 1] = id end
    table.sort(ids)
    return ids
end
local function socketsOf(spec)
    local sockets = {}
    for id, node in pairs(spec.nodes) do
        if node.type == "Socket" and not node.expansionJewel and node.pathDist and node.pathDist < 1000 then
            sockets[#sockets + 1] = node
        end
    end
    table.sort(sockets, function(a, b)
        if a.pathDist ~= b.pathDist then return a.pathDist < b.pathDist end
        return a.id < b.id
    end)
    return sockets
end
-- Some tattoos to put on passives in the radius: PoB conquers them too.
local tattoos = {}
for name, t in pairs(build.spec.tree.tattoo.nodes) do
    if t.targetType == "Small Attribute" then tattoos[#tattoos + 1] = name end
end
table.sort(tattoos)

-- What the tree's tooltip says a passive does: its name, then a line per stat with its colour.
local function tooltipOf(node)
    local lines = {}
    local tooltip = {
        AddLine = function(_, _, text) lines[#lines + 1] = text end,
        AddSeparator = function() end,
        SetRecipe = function() end,
    }
    build.treeTab.viewer:AddNodeTooltip(tooltip, node, build, true)
    return lines
end

-- PoB wipes the reminder text of a passive it replaces from the tree itself, for good. Put it
-- back before each case, so that no case depends on the ones before it.
local reminders = {}
for id, node in pairs(build.spec.tree.nodes) do
    if node.reminderText then reminders[node.reminderText] = copyTable(node.reminderText) end
end

for jewelType, l in ipairs(lines) do
    for i, seed in ipairs(l[3]) do
        for text, original in pairs(reminders) do
            for j, line in ipairs(original) do text[j] = line end
        end
        newBuild()
        local spec = build.spec
        local class = (jewelType + i) % 7
        spec:SelectClass(class)
        spec:BuildAllDependsAndPaths()
        local sockets = socketsOf(spec)
        -- The nearest socket, then others further out.
        local socket = sockets[1 + (i - 1) * 3 % #sockets]
        spec:AllocNode(socket)
        local conqueror = l[2][(i - 1) % #l[2] + 1]
        local text = "Rarity: UNIQUE\nTest\nTimeless Jewel\n" .. (l[4] and "Radius: " .. l[4] .. "\n" or "")
            .. "Implicits: 0\n" .. l[1]:format(seed) .. conqueror
        local item = new("Item"):Item(text)
        item:BuildModList()
        build.itemsTab:AddItem(item, true)
        assert(item.jewelData and item.jewelData.conqueredBy, text)
        spec.jewels[socket.id] = item.id
        local overrides = {}
        if i == 2 and l[4] then
            -- The first few small attribute passives in the radius get a tattoo.
            local n = 0
            for _, id in ipairs(idlist(socket.nodesInRadius[item.jewelRadiusIndex])) do
                local node = spec.nodes[id]
                if n < 3 and node.type == "Normal" and isValueInArray({ "Strength", "Dexterity", "Intelligence" }, node.dn) then
                    n = n + 1
                    local name = tattoos[n * 7 % #tattoos + 1]
                    spec.hashOverrides[id] = spec.tree.tattoo.nodes[name]
                    overrides[tostring(id)] = name
                end
            end
        end
        spec:BuildAllDependsAndPaths()
        local nodes, count = {}, 0
        for id, node in pairs(spec.nodes) do
            if node.conqueredBy and node.type ~= "Socket" then
                count = count + 1
                local mods = {}
                for j, mod in ipairs(node.modList) do mods[j] = mod end
                nodes[tostring(id)] = { name = node.dn, sd = node.sd, mods = mods,
                    keystone = node.keystoneMod, tattoo = node.isTattoo or false,
                    icon = node.icon, effect = node.activeEffectImage, tooltip = tooltipOf(node),
                    -- It gets the abyss frame.
                    abyss = node.conqueredBy.conqueror.type:match("^abyss_") and true or false }
                -- Two abyss passives have two stats with the same range. PoB rolls both from
                -- the one it comes to first, which differs between runs, so leave the numbers out.
                if jewelType >= 7 and node.dn == "Minion Attack and Cast Speed" then
                    local sd = {}
                    for j, line in ipairs(node.sd) do sd[j] = line:gsub("%d+", "#") end
                    nodes[tostring(id)] = { name = node.dn, sd = sd, random = true, tattoo = false,
                        icon = node.icon, abyss = true }
                end
            end
        end
        assert(count > 0, "nothing conquered: " .. text)
        out.cases[#out.cases + 1] = {
            type = jewelType, seed = seed, conqueror = item.jewelData.conqueredBy.conqueror,
            class = class, socket = socket.id, radius = item.jewelRadiusIndex,
            alloc = idlist(spec.allocNodes), tattoos = overrides, nodes = nodes,
        }
    end
end
newBuild()
return out
"##;
