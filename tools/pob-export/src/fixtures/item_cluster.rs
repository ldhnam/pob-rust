//! Cluster jewels crafted with PoB's controls: the bonuses to choose from, the item's text after
//! each choice, and where the notables go on the ring.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::ITEM_CRAFT_SETUP_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("cluster item fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_CLUSTER_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  cluster item fixture: {} jewels", v["jewels"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/item_cluster.json.gz".into(), v)])
}

const ITEM_CLUSTER_LUA: &str = r##"
local c = tab.controls
local function positions()
    local list = {}
    for i, n in ipairs(itemLib.getClusterJewelNotablePositions(tab.displayItem, data.clusterJewels.notableSortOrder)) do
        list[i] = { n.name, n.position }
    end
    return list
end
local jewels = {}
local function jewel(case, steps)
    case.raw, case.positions, case.steps = tab.displayItem:BuildRaw(), positions(), {}
    for _, s in ipairs(steps) do
        local op, a, b, roll = s[1], s[2], s[3], s[4]
        if op == "skill" then
            a = (a - 1) % #c.displayItemClusterJewelSkill.list + 1
            c.displayItemClusterJewelSkill:SetSel(a)
        elseif op == "passives" then
            c.displayItemClusterJewelNodeCount.val = a
            c.displayItemClusterJewelNodeCount.changeFunc(a)
        elseif op == "affix" and a <= tab.displayItem.affixLimit then
            local drop = c["displayItemAffix" .. a]
            b = (b - 1) % (#drop.list - 1) + 1
            drop.slider.val = roll
            drop.selIndex = b + 1
            drop.selFunc(b + 1, drop.list[b + 1])
        else
            op = nil
        end
        if op then
            case.steps[#case.steps + 1] = { op = op, a = a, b = b, roll = roll, raw = tab.displayItem:BuildRaw(), positions = positions() }
        end
    end
    jewels[#jewels + 1] = case
end
local n = 0
for ty, typeName in ipairs(data.itemBaseTypeList) do
    for index, base in ipairs(data.itemBaseLists[typeName]) do
        if data.clusterJewels.jewels[base.name] then
            for rarity = 2, 3 do
                for round = 1, 4 do
                    n = n + 1
                    create(ty, index, rarity)
                    local labels = {}
                    for i, s in ipairs(c.displayItemClusterJewelSkill.list) do labels[i] = s.label end
                    jewel({ base = base.name, skills = labels }, {
                        { "affix", 1, n * 5, 0.3 }, { "affix", 2, n * 11, 0 }, { "affix", 3, n * 7, 1 }, { "affix", 4, n * 3, 0.55 },
                        { "passives", 0.5 }, { "skill", n * 4 }, { "affix", 1, n * 13, 0.8 }, { "affix", 2, n * 17, 0.5 },
                        { "affix", 3, n * 3, 0.5 }, { "affix", 4, n * 19, 0.2 },
                        { "passives", 1 }, { "skill", n * 9 + 1 }, { "passives", 0 }, { "skill", 1 },
                    })
                end
            end
        end
    end
end
-- Items not made here: a crafted one without its bonus, and uniques.
for _, base in ipairs({ "Large", "Medium", "Small" }) do
    tab:SetDisplayItem(new("Item"):Item("Rarity: RARE\nTest Ring\n" .. base .. " Cluster Jewel\nCrafted: true\nCluster Jewel Node Count: 99\n"))
    jewel({ base = base .. " Cluster Jewel" }, { { "affix", 1, 2, 0.5 }, { "affix", 3, 2, 0.5 } })
end
for _, raw in ipairs(data.uniques.jewel) do
    local item = new("Item"):Item("Rarity: UNIQUE\n" .. raw)
    if item.clusterJewel then
        for variant = 1, 3 do
            if item.variantList then
                item.variant = variant * 7
                item.variantAlt, item.variantAlt2 = item.hasAltVariant and variant * 11, item.hasAltVariant2 and variant * 19
                item:BuildAndParseRaw()
            end
            tab:SetDisplayItem(new("Item"):Item(item:BuildRaw()))
            jewel({ base = item.baseName, unique = item.title }, {})
        end
    end
end
-- Which jewels each notable can be on.
local on = {}
for name, info in pairs(data.clusterJewelInfoForNotable) do
    on[name] = {}
    for size in pairs(info.size) do
        local names = {}
        for _, skill in ipairs(info.jewelTypes) do
            local s = data.clusterJewels.jewels[size].skills[skill]
            if s then names[#names + 1] = s.name end
        end
        table.sort(names)
        on[name][size] = names
    end
end
return { jewels = jewels, on = on }
"##;
