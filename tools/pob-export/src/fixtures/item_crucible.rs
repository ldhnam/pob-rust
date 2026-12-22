//! What "Add Crucible mod..." offers and does for every weapon and shield type and for the uniques
//! with rules of their own.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{ITEM_CRAFT_SETUP_LUA, SORTED_PAIRS_LUA};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval(
        "crucible fixture",
        &[ITEM_CRAFT_SETUP_LUA, SORTED_PAIRS_LUA, ITEM_CRUCIBLE_LUA].concat(),
    )?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  crucible fixture: {} items", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_crucible.json.gz".into(), v)])
}

const ITEM_CRUCIBLE_LUA: &str = r##"
sortPairsOf(tab.AddCrucibleModifierToDisplayItem)
sortPairsOf(new("Item"):Item("Rarity: NORMAL\nIron Hat").BuildRaw)
local cases, count, result = {}, 0, nil
local function shown(raw) tab:SetDisplayItem(new("Item"):Item(raw)) end
local setDisplayItem = tab.SetDisplayItem
local function open()
    if not tab.controls.displayItemAddCrucible.shown() then return end
    local case = { raw = tab.displayItem:BuildRaw(), nodes = {} }
    tab:AddCrucibleModifierToDisplayItem()
    local c = main.popups[1].controls
    for i = 1, 5 do
        count = count + 1
        local control = c["modSelectNode" .. i]
        local rows = {}
        for r, m in ipairs(control.list) do rows[r] = m == "None" and m or m.label end
        local node = { rows = place("lists", table.concat(rows, "\n"), rows), selected = control.selIndex - 1 }
        control.selIndex = (count * 17) % #rows + 1
        node.pick = control.selIndex - 1
        case.nodes[i] = node
    end
    tab.SetDisplayItem = function(_, new) result = new end
    c.save.onClick()
    tab.SetDisplayItem = setDisplayItem
    case.result = result:BuildRaw()
    cases[#cases + 1] = case
    return true
end
for _, typeName in ipairs(data.itemBaseTypeList) do
    shown("Rarity: RARE\nTest Item\n" .. data.itemBaseLists[typeName][1].name .. "\nImplicits: 0\n+10 to Strength\n")
    if open() then
        shown(cases[#cases].result)
        open()
    end
end
for _, ty in ipairs({ "axe", "bow", "claw", "dagger", "mace", "staff", "sword", "wand", "shield", "helmet", "body" }) do
    for n, raw in ipairs(data.uniques[ty] or {}) do
        local item = new("Item"):Item("Rarity: UNIQUE\n" .. raw)
        if item.base and (item.canHaveShieldCrucibleTree or item.canHaveOnlySupportSkillsCrucibleTree
            or item.canHaveTwoHandedSwordCrucibleTree or data.casterTagCrucibleUniques[item.title]
            or data.minionTagCrucibleUniques[item.title] or item.rareLikeUnique) then
            shown(item:BuildRaw())
            open()
        end
    end
end
return { cases = cases, lists = out.lists, tree = build.spec.treeVersion }
"##;
