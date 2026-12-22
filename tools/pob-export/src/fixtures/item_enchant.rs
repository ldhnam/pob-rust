//! What the enchantment and anoint popups offer, and the item's text after using them.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::ITEM_CRAFT_SETUP_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("enchantment fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_ENCHANT_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  enchantment fixture: {} items", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_enchant.json.gz".into(), v)])
}

const ITEM_ENCHANT_LUA: &str = r##"
-- Opens both popups for one item of every type (and items that can be anointed), with none, one
-- and more enchantments, and uses them.
local tree = build.spec.tree
local notables = {}
for _, node in pairs(tree.nodes) do
    if node.recipe and #node.recipe >= 1 then table.insert(notables, node) end
end
table.sort(notables, function(a, b) return a.dn < b.dn end)
local cases, count, result = {}, 0, nil
local function shown(raw) tab:SetDisplayItem(new("Item"):Item(raw)) end
local setDisplayItem = tab.SetDisplayItem
local function captured(f)
    tab.SetDisplayItem = function(_, new) result = new end
    f()
    tab.SetDisplayItem = setDisplayItem
    return result:BuildRaw()
end
local function isShown(name)
    return tab.controls[name].shown() and true or false
end
local function rowsOf(list, field)
    local rows = {}
    for i, v in ipairs(list) do rows[i] = field and v[field] or v end
    return place("lists", table.concat(rows, "\n"), rows)
end
local function enchants(slot, case)
    tab:EnchantDisplayItem(slot)
    local c = main.popups[1].controls
    local skills = 1
    if c.skill then
        case.skills = rowsOf(c.skill.list)
        skills = 3
    end
    main:ClosePopup()
    for s = 1, skills do
        tab:EnchantDisplayItem(slot)
        c = main.popups[1].controls
        local sources = #c.enchantmentSource.list
        main:ClosePopup()
        for i = 1, sources do
            count = count + 1
            tab:EnchantDisplayItem(slot)
            c = main.popups[1].controls
            local use = { slot = slot - 1 }
            if c.skill then
                c.skill:SetSel((count * 37) % #c.skill.list + 1)
                use.skill = c.skill.list[c.skill.selIndex]
            end
            use.sources = rowsOf(c.enchantmentSource.list, "label")
            c.enchantmentSource:SetSel(i)
            use.source = c.enchantmentSource.selIndex - 1
            use.rows = rowsOf(c.enchantment.list, "label")
            c.enchantment:SetSel((count * 7) % #c.enchantment.list + 1)
            use.pick = c.enchantment.list[c.enchantment.selIndex].line
            use.raw = captured(c.save.onClick)
            table.insert(case.enchants, use)
        end
    end
    tab:EnchantDisplayItem(slot)
    table.insert(case.enchants, { slot = slot - 1, raw = captured(main.popups[1].controls.remove.onClick) })
end
local function anoints(slot, case)
    for i = 0, 1 do
        count = count + 1
        tab:AnointDisplayItem(slot)
        local c = main.popups[1].controls
        local node = i == 1 and notables[(count * 31) % #notables + 1] or nil
        c.notableDB.selValue = node
        table.insert(case.anoints, { slot = slot - 1, node = node and node.dn, label = c.save.label(),
            raw = captured(c.save.onClick) })
    end
end
local function open(raw)
    shown(raw)
    local item = tab.displayItem
    local case = { raw = item:BuildRaw(), enchants = {}, anoints = {},
        missing = tab:getMissingAnointCount(item) }
    for slot, name in ipairs({ "displayItemEnchant", "displayItemEnchant2" }) do
        if isShown(name) then enchants(slot, case) end
    end
    for slot, name in ipairs({ "displayItemAnoint", "displayItemAnoint2", "displayItemAnoint3", "displayItemAnoint4" }) do
        if isShown(name) then anoints(slot, case) end
    end
    if #case.enchants > 0 or #case.anoints > 0 or not cases[1] then cases[#cases + 1] = case end
end
local used = {}
local function variants(base, explicits)
    local head = "Rarity: RARE\nTest Item\n" .. base .. "\n"
    for enchantCount = 0, 4 do
        local lines = {}
        for i = 1, enchantCount do
            lines[i] = "{crafted}" .. (explicits == "" and "+" .. i .. " to Strength" or "Allocates " .. notables[i * 40].dn)
        end
        for _, more in ipairs({ "", "Can have a second Enchantment Modifier\n", "Can have 3 additional Enchantment Modifiers\n" }) do
            open(head .. "Implicits: " .. enchantCount .. "\n" .. table.concat(lines, "\n")
                .. (enchantCount > 0 and "\n" or "") .. explicits .. more)
        end
    end
end
for _, typeName in ipairs(data.itemBaseTypeList) do
    local base = data.itemBaseLists[typeName][1].name
    variants(base, "")
end
variants("Diamond Flask", "")
variants("Leather Belt", "Can be Anointed\n")
variants("Onyx Amulet", "+10 to Intelligence\n")
for name, base in pairs(data.itemBases) do
    if base.subType == "Blightcore" or base.cannotBeAnointed then table.insert(used, name) end
end
table.sort(used)
for _, name in ipairs(used) do variants(name, "+10 to Intelligence\n") end
-- A build with gems: only its skills' enchantments are listed at first.
local gems = {}
for id in pairs(data.gems) do table.insert(gems, id) end
table.sort(gems)
local byGems = {}
for _, step in ipairs({ 9, 60, 400 }) do
    local ids, list = {}, {}
    for i = 1, #gems, step do
        table.insert(ids, gems[i])
        table.insert(list, { gemData = data.gems[gems[i]] })
    end
    build.skillsTab.socketGroupList = { { gemList = list } }
    shown("Rarity: RARE\nTest Item\nIron Hat\nImplicits: 0\n")
    tab:EnchantDisplayItem(1)
    local c = main.popups[1].controls
    table.insert(byGems, { gems = ids, skills = rowsOf(c.skill.list), canChoose = c.allSkills.enabled ~= false })
    main:ClosePopup()
end
-- The list of notables, and searching it.
local searches = {}
shown("Rarity: RARE\nTest Item\nOnyx Amulet\nImplicits: 0\n")
tab:AnointDisplayItem(1)
local db = main.popups[1].controls.notableDB
for _, text in ipairs({ "", "  ", "life", "Life (leech|regen)", "10% increased", "(open", "(fire|cold) damage", "charm", "+" }) do
    for mode = 1, 3 do
        db.controls.search.buf = text
        db.controls.searchMode.selIndex = mode
        db:ListBuilder()
        table.insert(searches, { text = text, mode = mode - 1, rows = rowsOf(db.list, "dn") })
    end
end
main:ClosePopup()
return { cases = cases, lists = out.lists, byGems = byGems, searches = searches, tree = build.spec.treeVersion }
"##;
