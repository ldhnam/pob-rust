//! The stat differences in PoB's item tooltips (`ItemsTab:AddItemStatDifferences`) for the
//! items of some calc test builds and a few new ones, and which display stats PoB compares
//! with a percentage or counts as better when lower.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{SORTED_PAIRS_LUA, set_build_files_from};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table =
        vm.eval("item compare fixture", &[SORTED_PAIRS_LUA, ITEM_COMPARE_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item compare fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/item_compare.json.gz".into(), v)])
}

const ITEM_COMPARE_LUA: &str = r##"
-- The slots are compared in this order: with two timeless jewels over their limit, the first one
-- changes what the second one shows.
sortPairsOf(common.classes.ItemsTab.AddItemStatDifferences)
local wanted = { ["08-items-marauder.xml"] = true, ["09-items-shadow.xml"] = true,
    ["10-jewels-witch.xml"] = true, ["11-flasks-ranger.xml"] = true,
    ["31-zombies-flasks-witch.xml"] = true, ["63-block-suppress-duelist.xml"] = true,
    ["66-full-dps-witch.xml"] = true, ["71-old-tree-ring-ranger.xml"] = true,
    ["76-lethal-pride-marauder.xml"] = true, ["80-two-timeless-ranger.xml"] = true,
    ["85-abyss-zorath-shadow.xml"] = true, ["86-flask-mods-ranger.xml"] = true,
    ["87-low-life-flasks-scion.xml"] = true, ["88-weapon-swap-shadow.xml"] = true }
-- Copies of the limited uniques that build 88 wears.
local limited = {
    "Rarity: UNIQUE\nThe Test Stone\nPrismatic Jewel\nLimited to: 1\nImplicits: 0\n9% increased maximum Life",
    "Rarity: UNIQUE\nKaom's Way\nCoral Ring\nLimited to: 1\nImplicits: 0\n+60 to maximum Life",
}
-- Jewels that change the tree, for builds that have one.
local treeJewels = {
    "Rarity: UNIQUE\nElegant Hubris\nTimeless Jewel\nLimited to: 1 Historic\nRadius: Large\nImplicits: 0\nCommissioned 81000 coins to commemorate Caspiro\nPassives in radius are Conquered by the Eternal Empire\nHistoric",
    "Rarity: UNIQUE\nIntuitive Leap\nViridian Jewel\nRadius: Small\nImplicits: 0\nPassives in Radius can be Allocated without being connected to your tree",
}
-- Items that aren't in the build.
local newItems = {
    "Rarity: RARE\nTest Bow\nImperial Bow\nImplicits: 0\nAdds 20 to 60 Physical Damage",
    "Rarity: RARE\nTest Staff\nJudgement Staff\nImplicits: 0\n80% increased Spell Damage",
    "Rarity: RARE\nTest Wand\nImbued Wand\nImplicits: 0\n60% increased Spell Damage",
    "Rarity: RARE\nTest Shield\nTitanium Spirit Shield\nImplicits: 0\n+80 to maximum Life",
    "Rarity: RARE\nTest Loop\nRuby Ring\nImplicits: 0\n+50 to maximum Life\n+20% to Fire Resistance",
    "Rarity: RARE\nTest Charm\nLapis Amulet\nImplicits: 0\n+30 to Intelligence\n20% increased Spell Damage",
    "Rarity: RARE\nTest Eye\nMurderous Eye Jewel\nImplicits: 0\n+30 to maximum Life",
    "Rarity: RARE\nTest Gem\nCobalt Jewel\nImplicits: 0\n7% increased maximum Life",
    "Rarity: UNIQUE\nGoldrim\nLeather Cap\nImplicits: 0\n+35% to all Elemental Resistances",
    "Rarity: MAGIC\nChemist's Granite Flask of the Owl\nImplicits: 0",
    "Rarity: NORMAL\nAshbark Tincture\nImplicits: 0",
}
-- Flasks and tinctures for the "Effective flask stats" lines: life, mana, hybrid, utility and
-- iron flasks, instant and partly instant ones, more recovery afterwards, an effect that stays
-- at full life, local effect and charge mods.
local flasks = {
    "Rarity: MAGIC\nDivine Life Flask\nQuality: +20\nImplicits: 0",
    "Rarity: MAGIC\nDivine Life Flask\nImplicits: 0\nInstant Recovery\n66% reduced Amount Recovered",
    "Rarity: MAGIC\nDivine Life Flask\nImplicits: 0\n50% of Recovery applied Instantly\n25% increased Charge Recovery",
    "Rarity: MAGIC\nEternal Life Flask\nImplicits: 0\nRecover an additional 40% of Flask's Life Recovery Amount over 10 seconds if used while not on Full Life",
    "Rarity: MAGIC\nEternal Life Flask\nImplicits: 0\nInstant Recovery\nRecover an additional 40% of Flask's Life Recovery Amount over 10 seconds if used while not on Full Life",
    "Rarity: MAGIC\nEternal Life Flask\nImplicits: 0\n50% of Recovery applied Instantly\nRecover an additional 40% of Flask's Life Recovery Amount over 10 seconds if used while not on Full Life",
    "Rarity: MAGIC\nDivine Life Flask\nImplicits: 0\nEffect is not removed when Unreserved Life is Filled",
    "Rarity: MAGIC\nDivine Mana Flask\nImplicits: 0\n30% reduced Charges per use",
    "Rarity: MAGIC\nDivine Mana Flask\nImplicits: 0\nInstant Recovery",
    "Rarity: MAGIC\nEternal Mana Flask\nImplicits: 0\nEffect is not removed when Unreserved Mana is Filled\n20% increased Charge Recovery",
    "Rarity: MAGIC\nHallowed Hybrid Flask\nImplicits: 0\n20% increased Amount Recovered",
    "Rarity: MAGIC\nIron Flask\nImplicits: 0\n25% increased effect",
    "Rarity: MAGIC\nQuartz Flask\nQuality: +20\nImplicits: 0\n+30 to Maximum Charges",
    "Rarity: UNIQUE\nRumi's Concoction\nGranite Flask\nImplicits: 0\n+14% Chance to Block Attack Damage during Effect",
    "Rarity: MAGIC\nPrismatic Tincture\nQuality: +20\nImplicits: 0",
    "Rarity: MAGIC\nAshbark Tincture\nImplicits: 0\n20% increased effect\n25% reduced Mana Burn rate\n30% increased Cooldown Recovery Rate",
}
-- The stat differences for an item.
local function lines(tab, item, slot)
    local tooltip = new("Tooltip"):Tooltip()
    tab:AddItemStatDifferences(tooltip, item, item.base, slot)
    local out = {}
    for _, line in ipairs(tooltip.lines) do out[#out + 1] = line.text end
    return out
end
local cases = {}
for _, file in ipairs(BUILD_FILES) do
    if wanted[file.name:match("([^/]+)$")] then
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        local tab = build.itemsTab
        -- With two timeless jewels over their limit, a comparison changes what the next one
        -- shows (which jewel is left out is kept on the items), so each starts afresh.
        local function fresh()
            if file.name:match("two%-timeless") then
                __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
                runCallback("OnFrame")
                tab = build.itemsTab
            end
        end
        for _, id in ipairs(tab.itemOrderList) do
            fresh()
            cases[#cases + 1] = { file = file.name, id = id, lines = lines(tab, tab.items[id]) }
        end
        for _, raw in ipairs(newItems) do
            fresh()
            local item = new("Item"):Item(raw)
            item:NormaliseQuality()
            item:BuildModList()
            cases[#cases + 1] = { file = file.name, item = raw, lines = lines(tab, item) }
        end
        local number = tonumber(file.name:match("([^/]+)$"):match("^%d+"))
        for _, raw in ipairs(number >= 71 and number <= 85 and treeJewels or {}) do
            fresh()
            local item = new("Item"):Item(raw)
            item:NormaliseQuality()
            item:BuildModList()
            cases[#cases + 1] = { file = file.name, item = raw, lines = lines(tab, item) }
        end
        for _, raw in ipairs(file.name:match("flask") and flasks or number == 88 and limited or {}) do
            local item = new("Item"):Item(raw)
            assert(item.base, raw)
            item:NormaliseQuality()
            item:BuildModList()
            cases[#cases + 1] = { file = file.name, item = raw, lines = lines(tab, item) }
        end
        -- With the pointer on a slot, only that slot is compared.
        for _, slot in ipairs(tab.orderedSlots) do
            local item = tab.items[slot.selItemId]
            if item and not slot.inactive and slot.slotName:match("^Ring") then
                cases[#cases + 1] = { file = file.name, id = item.id, slot = slot.slotName, lines = lines(tab, item, slot) }
            end
        end
    end
end
local function flags(list)
    local out = {}
    for _, s in ipairs(list) do
        if s.stat then
            out[#out + 1] = { stat = s.stat, percent = s.compPercent == true, lower = s.lowerIsBetter == true }
        end
    end
    return out
end
return { cases = cases, player = flags(build.displayStats), minion = flags(build.minionDisplayStats) }
"##;
