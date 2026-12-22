//! Cluster jewel subgraphs on the latest tree: cluster jewels of every size with various node,
//! socket and notable counts (plus nested and keystone clusters), socketed and built by PoB's
//! `BuildClusterJewelGraphs`. Records every subgraph node and an allocation inside them.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::ITEM_DUMP_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{ITEM_DUMP_LUA}{TREE_CLUSTERS_LUA}");
    let raw: Table = vm.eval("cluster jewel fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  cluster jewel fixture: {} scenarios",
        v["scenarios"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-tree/tests/fixtures/clusters.json.gz".into(), v)])
}

const TREE_CLUSTERS_LUA: &str = r##"
newBuild()
local spec = build.spec
local tree = spec.tree
local cj = data.clusterJewels
pairs = sortedPairs

-- Item text for a cluster jewel, written with the enchant lines PoB parses.
local function clusterText(base, skillId, nodeCount, sockets, notables, extra)
    local skill = cj.jewels[base].skills[skillId]
    local lines = { "Rarity: RARE", "Test Cluster", base, "Item Level: 84" }
    local implicits = { }
    if nodeCount then implicits[#implicits + 1] = "{enchant}Adds " .. nodeCount .. " Passive Skills" end
    if sockets and sockets > 0 then
        implicits[#implicits + 1] = "{enchant}" .. sockets .. " Added Passive Skill" .. (sockets > 1 and "s are Jewel Sockets" or " is a Jewel Socket")
    end
    if skill then
        for _, l in ipairs(skill.enchant) do implicits[#implicits + 1] = "{enchant}" .. l end
    end
    lines[#lines + 1] = "Implicits: " .. #implicits
    for _, l in ipairs(implicits) do lines[#lines + 1] = l end
    for _, n in ipairs(notables or {}) do lines[#lines + 1] = "1 Added Passive Skill is " .. n end
    for _, l in ipairs(extra or {}) do lines[#lines + 1] = l end
    return table.concat(lines, "\n")
end
local function addItem(text)
    local item = new("Item"):Item(text)
    build.itemsTab:AddItem(item, true)
    return item
end
local function firstSkill(base) local ids = {} for id in pairs(cj.jewels[base].skills) do ids[#ids + 1] = id end table.sort(ids) return ids end
local sortedNotables = {}
for name in pairs(cj.notableSortOrder) do if tree.clusterNodeMap[name] then sortedNotables[#sortedNotables + 1] = name end end
table.sort(sortedNotables)
local function notables(from, n) local out = {} for i = 0, n - 1 do out[#out + 1] = sortedNotables[from + i] end return out end

-- The outer Large sockets, nearest the Witch start first.
local function largeSocket(class)
    spec.jewels = {}
    spec:ResetNodes()
    spec:SelectClass(class)
    spec:BuildClusterJewelGraphs()
    local best
    for id, node in pairs(spec.nodes) do
        if node.expansionJewel and node.expansionJewel.size == 2 and not node.expansionJewel.parent
            and node.pathDist < 1000 and (not best or node.pathDist < best.pathDist or (node.pathDist == best.pathDist and id < best.id)) then
            best = node
        end
    end
    return best
end

local function dumpSubgraphs()
    local out = {}
    for key, sg in pairs(spec.subGraphs) do
        local nodes = {}
        for i, n in ipairs(sg.nodes) do
            local linked = {}
            for _, o in ipairs(n.linked or {}) do linked[#linked + 1] = o.id end
            table.sort(linked)
            local mods = {}
            for j, m in ipairs(n.modList or {}) do mods[j] = m end
            nodes[i] = { id = n.id, type = n.type, dn = n.dn, sd = n.sd, icon = n.icon, o = n.o, oidx = n.oidx,
                x = n.x, y = n.y, linked = linked, mods = mods }
        end
        local orbits = {}
        for o in pairs(sg.group.oo) do orbits[#orbits + 1] = o end
        table.sort(orbits)
        -- A long arc has two connectors.
        local lines, seen = {}, {}
        for _, c in ipairs(sg.connectors) do
            local a, b = math.min(c.nodeId1, c.nodeId2), math.max(c.nodeId1, c.nodeId2)
            if not seen[a .. "," .. b] then
                seen[a .. "," .. b] = true
                lines[#lines + 1] = { a = a, b = b, arc = c.type ~= "LineConnector" }
            end
        end
        out[#out + 1] = { key = key, parentSocket = sg.parentSocket.id, entrance = sg.entranceNode.id,
            orbits = orbits, lines = lines,
            groupX = sg.group.x, groupY = sg.group.y, nodes = nodes }
    end
    return out
end
local function allocated()
    local ids = {}
    for id in pairs(spec.allocNodes) do ids[#ids + 1] = id end
    table.sort(ids)
    return ids
end

local scenarios = {}
local function scenario(label, class, items)
    local socket = largeSocket(class)
    spec:AllocNode(spec.nodes[socket.id])
    local jewelTexts = {}
    -- items[1] goes in the large socket; later items fill sub-sockets as they appear.
    local first = addItem(items[1])
    spec.jewels[socket.id] = first.id
    jewelTexts[tostring(socket.id)] = items[1]
    spec:BuildClusterJewelGraphs()
    local nextItem = 2
    for _ = 1, 4 do
        if not items[nextItem] then break end
        -- Allocate the first unfilled sub-socket of the subgraphs and socket the next jewel.
        local target
        for _, sg in pairs(spec.subGraphs) do
            for _, n in ipairs(sg.nodes) do
                if n.type == "Socket" and not spec.jewels[n.id] and (not target or n.id < target.id) then target = n end
            end
        end
        if not target then break end
        spec:AllocNode(spec.nodes[target.id])
        local item = addItem(items[nextItem])
        spec.jewels[target.id] = item.id
        jewelTexts[tostring(target.id)] = items[nextItem]
        nextItem = nextItem + 1
        spec:BuildClusterJewelGraphs()
    end
    local sc = { label = label, class = class, socket = socket.id, jewels = jewelTexts,
        subgraphs = dumpSubgraphs(), allocatedBefore = allocated() }
    -- Allocate the subgraph notable with the highest id (paths through the cluster).
    local target
    for _, sg in pairs(spec.subGraphs) do
        for _, n in ipairs(sg.nodes) do
            if n.type == "Notable" and (not target or n.id > target.id) then target = n end
        end
    end
    if target then
        spec:AllocNode(spec.nodes[target.id])
        sc.allocTarget = target.id
    end
    sc.allocatedAfter = allocated()
    sc.url = spec:EncodeURL()
    scenarios[#scenarios + 1] = sc
end

local L, M, S = "Large Cluster Jewel", "Medium Cluster Jewel", "Small Cluster Jewel"
local ls, ms, ss = firstSkill(L), firstSkill(M), firstSkill(S)
for i, nodeCount in ipairs({ 8, 10, 12 }) do
    for sockets = 0, 2 do
        scenario("large " .. nodeCount .. " nodes " .. sockets .. " sockets", 3,
            { clusterText(L, ls[i * 3], nodeCount, sockets, notables(i * 7, math.min(3, nodeCount - sockets - 3))) })
    end
end
scenario("large 1 socket", 3, { clusterText(L, ls[1], 8, 1, notables(40, 2)) })
for i, nodeCount in ipairs({ 4, 5, 6 }) do
    for sockets = 0, 1 do
        for nn = 0, 2 do
            scenario("medium " .. nodeCount .. "/" .. sockets .. "/" .. nn, 1,
                { clusterText(L, ls[2], 8, 2, {}), clusterText(M, ms[i * 2], nodeCount, sockets, notables(60 + i * 5 + nn, nn)) })
        end
    end
end
for _, nodeCount in ipairs({ 2, 3 }) do
    for nn = 0, 1 do
        scenario("small " .. nodeCount .. "/" .. nn, 5,
            { clusterText(L, ls[4], 8, 2, {}), clusterText(M, ms[1], 4, 1, {}), clusterText(S, ss[nodeCount + nn], nodeCount, 0, notables(120 + nn, nn)) })
    end
end
scenario("keystone", 6, { clusterText(L, ls[5], 8, 2, {}), clusterText(M, ms[3], 4, 1, {}),
    "Rarity: RARE\nTest Cluster\nSmall Cluster Jewel\nItem Level: 84\nImplicits: 0\nAdds " .. cj.keystones[1] })
scenario("added mods and effect", 4, { clusterText(L, ls[6], 10, 0, notables(150, 2),
    { "Added Small Passive Skills also grant: +5 to Strength", "Added Small Passive Skills have 25% increased Effect" }) })

pairs = realPairs
spec.jewels = {}
newBuild()
return { treeVersion = tree.treeVersion, scenarios = scenarios }
"##;
