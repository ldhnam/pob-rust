//! What "Add modifier..." offers for every item type, and the item's text after adding some.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::ITEM_CRAFT_SETUP_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("added modifiers fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_ADDED_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  added modifiers fixture: {} items", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_added.json.gz".into(), v)])
}

const ITEM_ADDED_LUA: &str = r##"
-- Items to open "Add modifier..." for: per type a crafted rare, one with affixes, and a rare
-- that isn't crafted (which offers all prefixes and suffixes); also a unique that takes some.
local function shown(raw) tab:SetDisplayItem(new("Item"):Item(raw)) end
local cases, count = {}, 0
local function open(what)
    local item = tab.displayItem
    local case = { what = what, raw = item:BuildRaw(), sources = {} }
    local result
    local setDisplayItem = tab.SetDisplayItem
    tab.SetDisplayItem = function(_, new) result = new end
    tab:AddCustomModifierToDisplayItem()
    local c = main.popups[1].controls
    for i, source in ipairs(c.source.list) do
        count = count + 1
        c.source.selIndex = i
        c.source.selFunc(i, source)
        local rows = {}
        if source.sourceId == "CUSTOM" then
            c.custom.buf = "+10 to Strength"
        else
            -- PoB leaves mods with the same stats and level in a random order.
            if source.sourceId == "PREFIX" or source.sourceId == "SUFFIX" then
                table.sort(c.modSelect.list, function(a, b) return a.label < b.label end)
            end
            for r, m in ipairs(c.modSelect.list) do rows[r] = m.label end
            c.modSelect.selIndex = (count * 7) % #rows + 1
        end
        c.save.onClick()
        case.sources[i] = { name = source.label, pick = c.modSelect.selIndex, raw = result:BuildRaw(),
            rows = place("lists", table.concat(rows, "\n"), rows) }
    end
    tab.SetDisplayItem = setDisplayItem
    cases[#cases + 1] = case
end
for ty, typeName in ipairs(data.itemBaseTypeList) do
    local base = create(ty, 1, 3)
    local item = tab.displayItem
    if item.rarity == "RARE" or item.rarity == "MAGIC" then
        open(base .. ", crafted")
        if not item.clusterJewel then
            for _, i in ipairs({ 1, 4 }) do
                local drop = tab.controls["displayItemAffix" .. i]
                if drop.shown() and #drop.list > 1 then
                    drop.slider.val = 0.5
                    drop.selIndex = (ty * 5) % (#drop.list - 1) + 2
                    drop.selFunc(drop.selIndex, drop.list[drop.selIndex])
                end
            end
            open(base .. ", affixes")
        end
        shown("Rarity: RARE\nTest Item\n" .. base .. "\nWarlord Item\nImplicits: 0\n+5 to Strength\n")
        open(base .. ", plain")
    end
end
for _, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do
        local item = new("Item"):Item("Rarity: UNIQUE\n" .. raw)
        if item.rareLikeUnique and item.rareLikeUnique.supportsCustomModifiers then
            shown(item:BuildRaw())
            open(item.title)
        end
    end
end
return { cases = cases, lists = out.lists }
"##;
