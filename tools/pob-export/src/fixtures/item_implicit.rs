//! What "Add Implicit..." offers and does for items of every type and rarity, armour with the
//! eldritch influences, and uniques.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{ITEM_CRAFT_SETUP_LUA, SORTED_PAIRS_LUA};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval(
        "implicit fixture",
        &[ITEM_CRAFT_SETUP_LUA, SORTED_PAIRS_LUA, ITEM_IMPLICIT_LUA].concat(),
    )?;
    let v = json::table_to_json(&raw)?;
    let count = |key: &str| v[key].as_array().map_or(0, Vec::len);
    eprintln!("  implicit fixture: {} items, {} buttons", count("cases"), count("buttons"));
    Ok(vec![("crates/pob-items/tests/fixtures/item_implicit.json.gz".into(), v)])
}

const ITEM_IMPLICIT_LUA: &str = r##"
while main.uniqueDB.loading do runCallback("OnFrame") end
local popup = require("Modules.AddImplicitPopup")
-- Like `sortPairsOf`, but the order of the big affix tables is kept: every popup goes through them.
local orders = {}
local function keptPairs(t)
    if not orders[t] then
        local keys = {}
        for k in sortedPairs(t) do keys[#keys + 1] = k end
        if #keys < 1000 then return sortedPairs(t) end
        orders[t] = keys
    end
    local keys, i = orders[t], 0
    return function()
        i = i + 1
        if keys[i] ~= nil then return keys[i], t[keys[i]] end
    end
end
setfenv(popup.AddImplicitToDisplayItem, setmetatable({ pairs = keptPairs }, { __index = _G }))
sortPairsOf(new("Item"):Item("Rarity: NORMAL\nIron Hat").BuildRaw)
local cases, buttons, count, result = {}, {}, 0, nil
local function shown(raw) tab:SetDisplayItem(new("Item"):Item(raw)) end
local setDisplayItem = tab.SetDisplayItem
local function captured(f)
    tab.SetDisplayItem = function(_, new) result = new end
    f()
    tab.SetDisplayItem = setDisplayItem
    return result:BuildRaw()
end
-- Whether the item has the button.
local function button()
    local on = tab.controls.displayItemAddImplicit.shown() and true or false
    buttons[#buttons + 1] = { raw = tab.displayItem:BuildRaw(), shown = on }
    return on
end
local function rowsOf(list)
    local rows = {}
    for i, v in ipairs(list) do rows[i] = v.label .. (v.uniqueTitle and "|" .. v.uniqueTitle or "") end
    return place("lists", table.concat(rows, "\n"), rows)
end
-- Tries `picks` mods of every source.
local function open(picks)
    local case = { raw = tab.displayItem:BuildRaw(), sources = {} }
    popup.AddImplicitToDisplayItem(tab, tab.displayItem)
    local c = main.popups[1].controls
    for i, source in ipairs(c.source.list) do
        if i > 1 then c.source:SetSel(i) end
        local out = { name = source.label, added = {} }
        if source.sourceId == "CUSTOM" then
            local texts = { "+50 to maximum Life", " ", "10% increased Foo" }
            -- One is enough where opening the popup again is slow.
            for k = 1, i == 1 and 3 or 1 do
                local text = texts[k]
                c.custom.buf = text
                out.added[k] = { text = text, raw = captured(c.save.onClick) }
                popup.AddImplicitToDisplayItem(tab, tab.displayItem)
                c = main.popups[1].controls
                if #c.source.list > 1 then c.source:SetSel(i) end
            end
        else
            out.groups = rowsOf(c.modGroupSelect.list)
            out.lists, out.shown = {}, {}
            local groups = #c.modGroupSelect.list
            for g = 1, groups do
                c.modGroupSelect:SetSel(g)
                out.shown[g] = table.concat(c.modGroupSelect.list[g].mod, "/")
                out.lists[g] = rowsOf(c.modSelect.list)
            end
            for k = 1, picks do
                count = count + 1
                local g = (count * 7) % groups + 1
                c.modGroupSelect:SetSel(g)
                local m = (count * 5) % #c.modSelect.list + 1
                c.modSelect:SetSel(m)
                out.added[k] = { group = g - 1, row = m - 1, raw = captured(c.save.onClick) }
                popup.AddImplicitToDisplayItem(tab, tab.displayItem)
                c = main.popups[1].controls
                if i > 1 then c.source:SetSel(i) end
            end
        end
        case.sources[i] = out
    end
    while main.popups[1] do main:ClosePopup() end
    cases[#cases + 1] = case
    return case
end
for _, typeName in ipairs(data.itemBaseTypeList) do
    for _, rarity in ipairs({ "NORMAL", "MAGIC", "RARE", "UNIQUE" }) do
        local base = data.itemBaseLists[typeName][1].name
        local title = (rarity == "RARE" or rarity == "UNIQUE") and "Test Item\n" or ""
        shown("Rarity: " .. rarity .. "\n" .. title .. base .. "\nImplicits: 0\n")
        if button() and rarity == "RARE" then open(0) end
        shown("Rarity: " .. rarity .. "\n" .. title .. base .. "\nImplicits: 0\nCorrupted\n")
        button()
    end
end
-- Armour with the eldritch influences: an Armour, Evasion and Energy Shield base of each type.
for _, typeName in ipairs(data.itemBaseTypeList) do
    local b = data.itemBaseLists[typeName][1]
    if ({ Helmet = 1, ["Body Armour"] = 1, Gloves = 1, Boots = 1, Shield = 1 })[b.base.type] then
        local head = "Rarity: RARE\nTest Item\n" .. b.name .. "\n"
        shown(head .. "Searing Exarch Item\nEater of Worlds Item\nImplicits: 0\n+10 to Strength\n")
        button()
        local case = open(1)
        -- Again with one of each on it.
        if case.sources[2] and case.sources[2].added[1] then
            shown(case.sources[1].added[1].raw)
            shown(captured(function()
                popup.AddImplicitToDisplayItem(tab, tab.displayItem)
                main.popups[1].controls.source:SetSel(2)
                main.popups[1].controls.save.onClick()
            end))
            open(2)
        end
    end
end
shown("Rarity: MAGIC\nIron Hat\nEater of Worlds Item\nImplicits: 0\n")
open(1)
-- Whether each unique can have a vestigial implicit, and the popup for some that can.
local n = 0
for _, ty in ipairs({ "helmet", "body", "gloves", "boots", "shield", "amulet", "ring", "belt", "jewel", "sword", "bow", "flask", "quiver" }) do
    for _, raw in ipairs(data.uniques[ty]) do
        local item = new("Item"):Item("Rarity: UNIQUE\n" .. raw)
        n = n + 1
        if item.base then
            shown(item:BuildRaw())
            if button() and (n % 12 == 0 or item.title == "Stasis Prison") then open(2) end
        end
    end
end
return { cases = cases, buttons = buttons, lists = out.lists }
"##;
