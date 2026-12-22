//! Crafting (the "Craft item..." popup and the affix boxes, `ItemsTab:UpdateAffixControl`):
//! the new item for every base, what every affix place offers for each kind of base (also with
//! influences, for cluster jewel types and for uniques crafted like rares), and the item after
//! choosing affixes with the sliders at different places.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::ITEM_CRAFT_SETUP_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("item crafting fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_CRAFT_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item crafting fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_craft.json.gz".into(), v)])
}

const ITEM_CRAFT_LUA: &str = r##"
out.new = {}
local seen = {}
for ty, typeName in ipairs(data.itemBaseTypeList) do
    for index, b in ipairs(data.itemBaseLists[typeName]) do
        out.new[#out.new + 1] = { base = create(ty, index, 1), raw = tab.displayItem:BuildRaw() }
        local tags = {}
        for tag, on in pairs(b.base.tags) do if on then tags[#tags + 1] = tag end end
        table.sort(tags)
        local key = typeName .. table.concat(tags, ",")
        if not seen[key] then
            seen[key] = true
            for rarity = 2, 3 do
                local base = create(ty, index, rarity)
                if tab.displayItem.crafted and not tab.displayItem.clusterJewel then
                    craft({ base = base, rarity = rarity }, 6)
                end
            end
        end
        if index == 1 and tab.displayItem.canBeInfluenced then
            for _, influence in ipairs(itemLib.influenceInfo.default) do
                local base = create(ty, index, 3)
                local item = tab.displayItem
                item[influence.key] = true
                item:Craft()
                tab:UpdateAffixControls()
                craft({ base = base, rarity = 3, influence = influence.key }, 3)
            end
        end
        if tab.displayItem.clusterJewel then
            local skills = {}
            for id in pairs(tab.displayItem.clusterJewel.skills) do skills[#skills + 1] = id end
            table.sort(skills)
            for _, id in ipairs(skills) do
                local base = create(ty, index, 3)
                tab.displayItem.clusterJewelSkill = id
                tab:CraftClusterJewel()
                craft({ base = base, rarity = 3, skill = id }, 4)
            end
        end
    end
end
-- The one mod with two tiers that PoB's slider doesn't turn around (quirk Q79).
local exposure = "Exposure you inflict applies an extra -#% to the affected Resistance"
for ty, typeName in ipairs(data.itemBaseTypeList) do
    if typeName == "Jewel: Charm" then
        for index in ipairs(data.itemBaseLists[typeName]) do
            for _, at in ipairs({ 0.2, 0.8 }) do
                craft({ base = create(ty, index, 2), rarity = 2 }, 6, exposure, at)
            end
        end
    end
end
-- Uniques crafted like rares.
for _, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do
        local title = raw:match("^%s*([^\n]+)")
        if title and data.rareLikeUniques[title:lower()] then seen[#seen + 1] = raw end
    end
end
table.sort(seen)
for _, raw in ipairs(seen) do
    local text = new("Item"):Item("Rarity: UNIQUE\n" .. raw):BuildRaw()
    tab:SetDisplayItem(new("Item"):Item(text))
    if tab.displayItem.crafted then
        tab:UpdateAffixControls()
        craft({ unique = tab.displayItem.title }, 6)
    end
end
return out
"##;
