//! What "Corrupt..." offers and does for items of every type and many uniques, and what the
//! Foulborn check box does to every unique that has one.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{ITEM_CRAFT_SETUP_LUA, SORTED_PAIRS_LUA};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval(
        "corruption fixture",
        &[ITEM_CRAFT_SETUP_LUA, SORTED_PAIRS_LUA, ITEM_CORRUPT_LUA].concat(),
    )?;
    let v = json::table_to_json(&raw)?;
    let count = |key: &str| v[key].as_array().map_or(0, Vec::len);
    eprintln!("  corruption fixture: {} items, {} Foulborn", count("cases"), count("foulborn"));
    Ok(vec![("crates/pob-items/tests/fixtures/item_corrupt.json.gz".into(), v)])
}

const ITEM_CORRUPT_LUA: &str = r##"
sortPairsOf(tab.CorruptDisplayItem)
sortPairsOf(new("Item"):Item("Rarity: NORMAL\nIron Hat").BuildRaw)
local cases, foulborn, count, result = {}, {}, 0, nil
local function shown(raw) tab:SetDisplayItem(new("Item"):Item(raw)) end
local setDisplayItem = tab.SetDisplayItem
local function captured(f)
    tab.SetDisplayItem = function(_, new) result = new end
    f()
    tab.SetDisplayItem = setDisplayItem
    return result:BuildRaw()
end
local function rowsOf(list)
    local rows = {}
    for i, v in ipairs(list) do rows[i] = v.label .. (v.mod and "|" .. v.mod.level or "") end
    return place("lists", table.concat(rows, "\n"), rows)
end
local function open()
    local item = tab.displayItem
    local case = { raw = item:BuildRaw(), sources = {}, unique = item.isUnique and true or false }
    tab:CorruptDisplayItem()
    local sources = #main.popups[1].controls.source.list
    main:ClosePopup()
    for i = 1, sources do
        tab:CorruptDisplayItem()
        local c = main.popups[1].controls
        c.source:SetSel(i)
        local source = { name = c.source.list[i], slots = {} }
        for n = 1, 5 do
            local control = c["implicit" .. n]
            if control.shown then
                count = count + 1
                local pick = (count * 13) % #control.list + 1
                source.slots[n] = { rows = rowsOf(control.list), pick = pick - 1 }
                control:SetSel(pick)
            end
        end
        source.raw = captured(c.save.onClick)
        case.sources[i] = source
    end
    if item.isUnique then
        tab:CorruptDisplayItem()
        local c = main.popups[1].controls
        c.rolls.onClick()
        case.rolls = {}
        for i = 1, #item.explicitModLines do
            local slider = c["rollRangeSlider" .. i]
            if slider then
                count = count + 1
                local roll = { place = i - 1, start = slider.val }
                if count % 3 > 0 then
                    roll.knob = (count % 9) / 8
                    slider.val = roll.knob
                    slider.changeFunc(roll.knob)
                end
                roll.value = c["rollRangeValue" .. i].label
                roll.text = c["rollRangeLabel" .. i].label:gsub("\n", " ")
                table.insert(case.rolls, roll)
            end
        end
        case.rolledRaw = captured(c.save.onClick)
    end
    cases[#cases + 1] = case
end
for _, typeName in ipairs(data.itemBaseTypeList) do
    shown("Rarity: RARE\nTest Item\n" .. data.itemBaseLists[typeName][1].name .. "\nImplicits: 0\n+10 to Strength\n")
    if tab.displayItem.corruptible then open() end
end
local n = 0
for _, ty in ipairs({ "helmet", "body", "gloves", "boots", "shield", "amulet", "ring", "belt", "jewel", "sword", "bow", "flask", "quiver", "wand", "staff" }) do
    for _, raw in ipairs(data.uniques[ty]) do
        n = n + 1
        local item = new("Item"):Item("Rarity: UNIQUE\n" .. raw)
        local text = raw:lower()
        local special = item.implicitsCannotBeChanged or item.corruptImplicitCount or text:find("glimpse of chaos")
        if item.base and item.corruptible and (special or n % 9 == 0) then
            shown(item:BuildRaw())
            open()
            -- Again on the item with scaled lines.
            if n % 27 == 0 then
                shown(cases[#cases].rolledRaw)
                open()
            end
        end
        if item.base then
            local lines = {}
            for i, line in ipairs(item.rangeLineList) do
                if line.modId and line.newModId then table.insert(lines, i) end
            end
            if lines[1] then
                local case = { raw = item:BuildRaw(), switched = {} }
                for k, i in ipairs(lines) do
                    local copy = new("Item"):Item(case.raw)
                    local line = copy.rangeLineList[i]
                    copy:MutateMod(line.modId, line.newModId, not line.mutated)
                    case.switched[k] = { raw = copy:BuildRaw(), lines = #copy.rangeLineList }
                end
                foulborn[#foulborn + 1] = case
            end
        end
    end
end
return { cases = cases, lists = out.lists, foulborn = foulborn }
"##;
