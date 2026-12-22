//! Jewel radius and jewel allocation rules on the latest tree: the nodes in every radius of every
//! jewel socket and keystone, and scenarios with Intuitive Leap, Thread of Hope, Impossible Escape
//! and Split Personality socketed (allocation, paths, deallocation, class start distances). Three
//! older trees add checksums of their sockets' radius sets.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("tree jewel fixture", TREE_JEWELS_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  tree jewel fixture: {} sockets, {} keystones, {} scenarios",
        v["sockets"].as_object().map_or(0, |o| o.len()),
        v["keystones"].as_object().map_or(0, |o| o.len()),
        v["scenarios"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-tree/tests/fixtures/jewels.json".into(), v)])
}

const TREE_JEWELS_LUA: &str = r##"
newBuild()
local spec = build.spec
local tree = spec.tree
local out = { treeVersion = spec.treeVersion, sockets = {}, keystones = {}, scenarios = {} }
local function idlist(set)
    local ids = {}
    for id in pairs(set or {}) do ids[#ids + 1] = id end
    table.sort(ids)
    return ids
end
local function radiusLists(sets)
    local r = {}
    for i, set in ipairs(sets) do r[i] = idlist(set) end
    return r
end
for id, socket in pairs(tree.sockets) do
    if socket.nodesInRadius then out.sockets[tostring(id)] = radiusLists(socket.nodesInRadius) end
end
for name, ks in pairs(tree.keystoneMap) do
    -- Skip the lower-case aliases and keystones that aren't tree nodes (timeless jewel ones).
    if name == ks.dn and tree.nodes[ks.id] == ks and ks.nodesInRadius then
        out.keystones[name] = { id = ks.id, radius = radiusLists(ks.nodesInRadius) }
    end
end

local function unique(name, variant)
    for _, list in pairs(data.uniques) do
        for _, text in ipairs(list) do
            if text:sub(1, #name + 1) == name .. "\n" then
                local raw = "Rarity: UNIQUE\n" .. text
                if variant then raw = raw .. "\nSelected Variant: " .. variant end
                local item = new("Item"):Item(raw)
                build.itemsTab:AddItem(item, true)
                return item
            end
        end
    end
    error("no unique " .. name)
end
local function jewelInfo(item)
    local jd = item.jewelData or {}
    return {
        name = item.name, radiusIndex = item.jewelRadiusIndex,
        intuitiveLeapLike = jd.intuitiveLeapLike or false,
        keystoneOnly = jd.intuitiveLeapKeystoneOnly or false,
        impossibleEscapeKeystones = idlist(jd.impossibleEscapeKeystones),
        splitPersonality = jd.jewelIncEffectFromClassStart and true or false,
    }
end
local function inRadius(socketId, item)
    local set = {}
    local socket = tree.nodes[socketId]
    for id in pairs(socket.nodesInRadius[item.jewelRadiusIndex] or {}) do set[id] = true end
    for name in pairs((item.jewelData or {}).impossibleEscapeKeystones or {}) do
        local ks = tree.keystoneMap[name]
        for id in pairs(ks and ks.nodesInRadius[item.jewelRadiusIndex] or {}) do set[id] = true end
    end
    return set
end

local jewels = {
    { item = unique("Intuitive Leap"), class = 3 },
    { item = unique("Thread of Hope", 2), class = 1 },
    { item = unique("Impossible Escape", 10), class = 5 },
    { item = unique("Split Personality", 1), class = 6, far = true },
}
for _, j in ipairs(jewels) do
    local c = j.class
    spec.jewels = {}
    spec:ResetNodes()
    spec:SelectClass(c)
    spec:BuildAllDependsAndPaths()
    local sockets = {}
    for id, node in pairs(spec.nodes) do
        if node.type == "Socket" and not node.expansionJewel and node.pathDist < 1000 then
            sockets[#sockets + 1] = node
        end
    end
    table.sort(sockets, function(a, b)
        if a.pathDist ~= b.pathDist then return a.pathDist < b.pathDist end
        return a.id < b.id
    end)
    local socket = j.far and sockets[#sockets] or sockets[1]
    local sc = { class = c, socket = socket.id, jewel = jewelInfo(j.item), steps = {} }
    local function state(label, withDist)
        local step = { label = label, allocated = idlist(spec.allocNodes),
            socketDistance = spec.nodes[socket.id].distanceToClassStart or 0,
            splitPath = idlist(spec:GetShortestPathToClassStart(socket.id)) }
        if withDist then
            local d = {}
            for id, node in pairs(spec.nodes) do
                if node.pathDist and node.pathDist < 1000 then d[tostring(id)] = node.pathDist end
            end
            step.pathDist = d
        end
        sc.steps[#sc.steps + 1] = step
    end
    local socketPath = {}
    for i, n in ipairs(socket.path) do socketPath[i] = n.id end
    spec:AllocNode(spec.nodes[socket.id])
    spec.jewels[socket.id] = j.item.id
    spec:BuildAllDependsAndPaths()
    state("socketed", true)
    -- The two unallocated, non-ascendancy, non-mastery nodes in the jewel's reach that are
    -- furthest away (by distance, then id).
    local targets = {}
    for id in pairs(inRadius(socket.id, j.item)) do
        local n = spec.nodes[id]
        if n and not n.alloc and not n.ascendancyName and n.type ~= "Mastery" and n.type ~= "Socket"
            and n.pathDist and n.pathDist < 1000 then
            targets[#targets + 1] = n
        end
    end
    table.sort(targets, function(a, b)
        if a.pathDist ~= b.pathDist then return a.pathDist > b.pathDist end
        return a.id < b.id
    end)
    local picked = {}
    for i = 1, math.min(2, #targets) do
        picked[i] = targets[i].id
        spec:AllocNode(spec.nodes[targets[i].id])
        state("alloc " .. targets[i].id, i == 2)
    end
    if picked[1] then
        spec:DeallocNode(spec.nodes[picked[1]])
        state("dealloc " .. picked[1])
    end
    -- Cut the socket off: deallocate the first node of its path from the class start.
    local cut = socketPath[#socketPath - 1] or socketPath[#socketPath]
    if cut and spec.nodes[cut].alloc then
        spec:DeallocNode(spec.nodes[cut])
        state("dealloc " .. cut)
    end
    out.scenarios[#out.scenarios + 1] = sc
end
spec.jewels = {}
-- Trees before 3.16 have other radius sizes. For the versions around the change: the number of
-- sizes, and the count and id sum of the nodes in each radius of each socket.
out.otherTrees = {}
for _, version in ipairs({ "3_6", "3_15", "3_16" }) do
    local sums = {}
    for id, socket in pairs(main:LoadTree(version).sockets) do
        local list = {}
        for i, set in ipairs(socket.nodesInRadius or {}) do
            local count, sum = 0, 0
            for nodeId in pairs(set) do count, sum = count + 1, sum + nodeId end
            list[i] = { count, sum }
        end
        sums[tostring(id)] = list
    end
    out.otherTrees[version] = { radii = #data.jewelRadius, sockets = sums }
end
newBuild()
return out
"##;
