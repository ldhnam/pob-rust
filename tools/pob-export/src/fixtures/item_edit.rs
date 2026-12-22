//! Edits made with the shown item's controls. Apart from `item_craft`, which takes much longer.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::ITEM_CRAFT_SETUP_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("item edit fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_EDIT_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item edit fixture: {} items", v["edits"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_edit.json.gz".into(), v)])
}

const ITEM_EDIT_LUA: &str = r##"
-- Each edit is done with PoB's control and the item's text after it is kept.
out.edits = {}
local function edits(case, steps)
    local c = tab.controls
    case.raw = tab.displayItem:BuildRaw()
    case.steps = {}
    for _, s in ipairs(steps) do
        local op, a, b = s[1], s[2], s[3]
        -- A control PoB doesn't show for this item is left out.
        local control = op == "colour" and c["displayItemSocket" .. a] or op == "link" and c["displayItemLink" .. a]
            or op == "addSocket" and c.displayItemAddSocket
        if control and not control.shown() then op = nil end
        if op == "influence" then
            c.displayItemInfluence:SetSel(a + 1, true)
            c.displayItemInfluence2:SetSel(b + 1, true)
            c.displayItemInfluence.selFunc(a + 1)
        elseif op == "quality" then c.displayItemQualityEdit:SetText(a, true)
        elseif op == "catalyst" then c.displayItemCatalyst:SetSel(a + 1)
        elseif op == "catalystQuality" then c.displayItemCatalystQualityEdit:SetText(a, true)
        elseif op == "colour" then c["displayItemSocket" .. a]:SetSel(b)
        elseif op == "link" then
            tab:UpdateSocketControls()
            c["displayItemLink" .. a].changeFunc(b)
        elseif op == "addSocket" then c.displayItemAddSocket.onClick()
        elseif op == "affix" then
            local drop = c["displayItemAffix" .. a]
            drop.slider.val = b
            drop.selIndex = math.min(#drop.list, s[4] + 1)
            drop.selFunc(drop.selIndex, drop.list[drop.selIndex])
        elseif op == "variant" then
            local list = { c.displayItemVersion, c.displayItemVariant }
            for i = 1, 5 do list[#list + 1] = c["displayItemAltVariant" .. (i > 1 and i or "")] end
            local shown = {}
            for _, v in ipairs(list) do if v.shown(v) then shown[#shown + 1] = v end end
            local v = shown[a]
            if v then
                s[3] = (b - 1) % #v.list + 1
                v.selIndex = s[3]
                v.selFunc(s[3], v.list[s[3]])
            else
                op = nil
            end
        elseif op == "range" then
            -- `a` counts the lines with a slider; the list also has lines with only a Foulborn box.
            local index, sliders = nil, 0
            for i, line in ipairs(tab.displayItem.rangeLineList) do
                if line.showSlider then
                    sliders = sliders + 1
                    if sliders == a then index = i end
                end
            end
            if index then
                c.displayItemRangeLine.selIndex = index
                c.displayItemRangeSlider.changeFunc(b)
            else
                op = nil
            end
        end
        if op then
            case.steps[#case.steps + 1] = { op = op, a = a, b = s[3], row = s[4], raw = tab.displayItem:BuildRaw() }
        end
    end
    out.edits[#out.edits + 1] = case
end
local function createNamed(name, rarity)
    for ty, typeName in ipairs(data.itemBaseTypeList) do
        for index, b in ipairs(data.itemBaseLists[typeName]) do
            if b.name == name then return create(ty, index, rarity) end
        end
    end
    error("no base " .. name)
end
local sockets = { { "colour", 1, 1 }, { "colour", 3, 4 }, { "link", 1, false }, { "link", 3, false },
    { "link", 1, true }, { "colour", 2, 2 } }
for _, name in ipairs({ "Vaal Regalia", "Titan Greaves", "Jewelled Foil", "Imperial Bow", "Titanium Spirit Shield" }) do
    local steps = { { "quality", 28 }, { "affix", 1, 0.35, 4 }, { "affix", 4, 0.8, 9 }, { "influence", 1, 2 },
        { "affix", 2, 0.1, 30 }, { "influence", 3, 0 }, { "quality", 0 }, { "influence", 0, 0 } }
    for _, s in ipairs(sockets) do steps[#steps + 1] = { s[1], s[2], s[3] } end
    edits({ base = createNamed(name, 3), rarity = 3 }, steps)
end
for _, name in ipairs({ "Amethyst Ring", "Onyx Amulet", "Leather Belt" }) do
    edits({ base = createNamed(name, 3), rarity = 3 }, { { "affix", 1, 0.5, 6 }, { "affix", 5, 0.95, 12 },
        { "catalyst", 4 }, { "catalystQuality", 13 }, { "catalyst", 9 }, { "affix", 2, 0, 3 }, { "influence", 6, 5 }, { "catalyst", 0 } })
end
-- Uniques with each kind of control, a few of each.
local raws, kinds = {}, { groups = 0, alternates = 0, variants = 0, ranges = 0, abyss = 0, sockets = 0 }
for _, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do raws[#raws + 1] = raw end
end
table.sort(raws)
for _, raw in ipairs(raws) do
    local item = new("Item"):Item("Rarity: UNIQUE\n" .. raw)
    if item.base and not data.rareLikeUniques[(item.title or ""):lower()] then
        local kind = item.usesVariantGroups and "groups" or item.hasAltVariant and "alternates"
            or item.abyssalSocketCount > 0 and "abyss"
            or #item.sockets > 0 and #item.sockets < item.selectableSocketCount and "sockets"
            or item.variantList and "variants" or #item.rangeLineList > 1 and "ranges"
        if kind and kinds[kind] < 8 then
            kinds[kind] = kinds[kind] + 1
            tab:SetDisplayItem(new("Item"):Item(item:BuildRaw()))
            local steps = { { "variant", 1, 2 }, { "range", 1, 0.25 }, { "variant", 2, 3 }, { "range", 2, 1 },
                { "variant", 3, 1 }, { "variant", 1, 1 }, { "range", 3, 0 } }
            if tab.displayItem.quality then steps[#steps + 1] = { "quality", 7 } end
            if #item.sockets - item.abyssalSocketCount > 1 then
                steps[#steps + 1] = { "link", 1, false }
                steps[#steps + 1] = { "colour", 2, 4 }
            end
            edits({ unique = item.title, kind = kind }, steps)
        end
    end
end
-- Items copied from the game can have fewer sockets than their base allows.
for _, colours in ipairs({ "R", "G-B", "R-R B", "W-W-W A" }) do
    tab:SetDisplayItem(new("Item"):Item("Rarity: RARE\nTest Shell\nAstral Plate\nSockets: " .. colours .. "\nImplicits: 0\n"))
    edits({ unique = "sockets " .. colours }, { { "addSocket" }, { "addSocket" }, { "link", 1, true } })
end
return { edits = out.edits }
"##;
