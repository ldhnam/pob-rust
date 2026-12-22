//! The popups that change an item, on calc test builds: their lists sorted by a stat, with each
//! row's value, and the stat changes in some rows' tooltips.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{SORTED_PAIRS_LUA, set_build_files_from};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table =
        vm.eval("item choices fixture", &[SORTED_PAIRS_LUA, ITEM_CHOICES_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item choices fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/item_choices.json.gz".into(), v)])
}

const ITEM_CHOICES_LUA: &str = r##"
-- PoB fills these lists in a random order, which shows where mods tie.
for _, name in ipairs({ "CorruptDisplayItem", "AddCrucibleModifierToDisplayItem" }) do
    sortPairsOf(common.classes.ItemsTab[name])
end
local amulet = "Rarity: RARE\nTest Charm\nLapis Amulet\nCrafted: true\n"
local jewel = "Rarity: RARE\nTest Gem\nCobalt Jewel\nImplicits: 0\n7% increased maximum Life"
local eldritch = "Rarity: RARE\nTest Grip\nSteel Gauntlets\nSearing Exarch Item\nEater of Worlds Item\nImplicits: 0\n+20 to Strength"
local function cluster(size, skill)
    return "Rarity: RARE\nTest Ring\n" .. size .. " Cluster Jewel\nCrafted: true\nCluster Jewel Skill: " .. skill .. "\n"
end
local vestigial = "Rarity: UNIQUE\nGoldrim\nLeather Cap\nImplicits: 0\n+35% to all Elemental Resistances"
-- (build, item: its id or text, popup, stat, source or search, place for an affix chosen first)
local wanted = {
    { "08-items-marauder.xml", 1, "added", "AverageDamage", "Crafting Bench" },
    { "08-items-marauder.xml", 1, "corrupt", "CombinedDPS", "Corrupted" },
    { "08-items-marauder.xml", 1, "crucible" },
    { "08-items-marauder.xml", 1, "enchant", "AverageDamage" },
    { "08-items-marauder.xml", 3, "enchant", "TotalEHP" },
    { "08-items-marauder.xml", 4, "corrupt", "TotalEHP", "Scourge" },
    { "08-items-marauder.xml", 6, "enchant", "LifeRegen" },
    { "09-items-shadow.xml", amulet, "added", "Life", "Essence" },
    { "09-items-shadow.xml", amulet, "affix", "CombinedDPS", nil, 1 },
    { "09-items-shadow.xml", amulet .. "Catalyst: Fertile\nCatalystQuality: 20\n", "affix", "Life", nil, 4 },
    { "09-items-shadow.xml", amulet, "anoint", "CombinedDPS", "crit" },
    { "09-items-shadow.xml", eldritch, "implicit", "CombinedDPS", "Searing Exarch" },
    { "09-items-shadow.xml", vestigial, "implicit", "TotalEHP", "Vestigial" },
    { "10-jewels-witch.xml", jewel, "corrupt", "Life", "Corrupted" },
    { "10-jewels-witch.xml", cluster("Large", "affliction_spell_damage"), "notable" },
    { "10-jewels-witch.xml", cluster("Medium", "affliction_critical_chance"), "notable" },
    { "10-jewels-witch.xml", cluster("Small", "affliction_maximum_life"), "notable" },
    { "31-zombies-flasks-witch.xml", 1, "added", "MinionLife", "Crafting Bench" },
    { "31-zombies-flasks-witch.xml", 1, "anoint", "FireTakenHit", "resist" },
    { "66-full-dps-witch.xml", 1, "added", "FullDPS", "Crafting Bench" },
    { "88-weapon-swap-shadow.xml", 3, "added", "CombinedDPS", "Crafting Bench" },
}
-- "Add Implicit..." has the same (Q82), and takes the uniques from the item browser.
local implicits = require("Modules.AddImplicitPopup")
sortPairsOf(implicits.AddImplicitToDisplayItem)
while main.uniqueDB.loading do runCallback("OnFrame") end
local cases, stats = {}, nil
local tab
-- The lines of a tooltip from the stat changes on.
local function changes(tooltip)
    local out = {}
    for _, line in ipairs(tooltip.lines) do
        local text = line.text or ""
        if #out > 0 or text:match(" will give ?y?o?u?: ?$") or text:match(" changes nothing") then
            out[#out + 1] = text
        end
    end
    return out
end
-- Some rows' tooltips: the first, the last and some between.
local function tips(list, add)
    local out, seen = {}, {}
    for _, i in ipairs({ 1, 2, math.ceil(#list / 5), math.ceil(#list / 3), math.ceil(#list / 2), math.ceil(#list * 2 / 3), #list }) do
        local row = list[i]
        if row and row ~= "None" and row.label ~= "None" and not seen[i] then
            seen[i] = true
            local tooltip = new("Tooltip"):Tooltip()
            add(tooltip, i, row)
            out[#out + 1] = { row = i, lines = changes(tooltip) }
        end
    end
    return out
end
local function dropTips(control)
    return tips(control.list, function(tooltip, i, row) control.tooltipFunc(tooltip, "HOVER", i, row) end)
end
local function pick(control, test)
    for i, row in ipairs(control.list) do
        if test(row) then
            control.selIndex = i
            if control.selFunc then control.selFunc(i, row) end
            return
        end
    end
    error("no such row")
end
local function rowsOf(list)
    local out = {}
    for i, row in ipairs(list) do
        if row ~= "None" and row.label ~= "None" then
            out[#out + 1] = { label = row.label or row.dn, power = row.sortValue or row.measuredPower }
        end
    end
    return out
end
local function sortBy(control, stat) pick(control, function(row) return row.stat == stat end) end
local kinds = {}
function kinds.added(case, stat, source)
    tab:AddCustomModifierToDisplayItem()
    local c = main.popups[1].controls
    if not stats then
        stats = {}
        for i, s in ipairs(c.sort.list) do stats[i] = s.label end
    end
    if c.source.list[1].label ~= source then
        pick(c.source, function(row) return row.label == source end)
    end
    sortBy(c.sort, stat)
    case.lists = { { rows = rowsOf(c.modSelect.list), tips = dropTips(c.modSelect) } }
end
function kinds.enchant(case, stat)
    tab:EnchantDisplayItem(1)
    local c = main.popups[1].controls
    case.skill = c.skill and c.skill.list[c.skill.selIndex]
    case.source = c.enchantmentSource.list[c.enchantmentSource.selIndex].label
    sortBy(c.sort, stat)
    case.lists = { { rows = rowsOf(c.enchantment.list), tips = dropTips(c.enchantment) } }
end
function kinds.corrupt(case, stat, source)
    tab:CorruptDisplayItem()
    local c = main.popups[1].controls
    if c.source.list[c.source.selIndex] ~= source then
        pick(c.source, function(row) return row == source end)
    end
    sortBy(c.sort, stat)
    case.lists = {}
    for i, n in ipairs(source == "Scourge" and { 1, 3 } or { 1 }) do
        local control = c["implicit" .. n]
        case.lists[i] = { rows = rowsOf(control.list), tips = dropTips(control) }
    end
end
function kinds.implicit(case, stat, source)
    implicits.AddImplicitToDisplayItem(tab, tab.displayItem)
    local c = main.popups[1].controls
    assert(c.source.list[1].label == source, "source")
    sortBy(c.sort, stat)
    -- The mods of every group after each other, and the tooltips of the first group's mods.
    local rows = {}
    for i, group in ipairs(c.modGroupSelect.list) do
        c.modGroupSelect:SetSel(i)
        for _, row in ipairs(rowsOf(c.modSelect.list)) do rows[#rows + 1] = row end
    end
    c.modGroupSelect:SetSel(1)
    case.lists = { { rows = rows, tips = dropTips(source == "Vestigial" and c.modGroupSelect or c.modSelect) } }
end
function kinds.crucible(case)
    tab:AddCrucibleModifierToDisplayItem()
    local c = main.popups[1].controls
    case.lists = {}
    -- Their order is random, so by text.
    local control = c.modSelectNode1
    table.sort(control.list, function(a, b)
        return (a.label or "") .. ((a.mod or {}).type or "") < (b.label or "") .. ((b.mod or {}).type or "")
    end)
    case.lists[1] = { rows = rowsOf(control.list), tips = dropTips(control) }
end
function kinds.anoint(case, stat, search)
    tab:AnointDisplayItem(1)
    local list = main.popups[1].controls.notableDB
    list.controls.search.buf = search
    list:SetSortMode(stat)
    assert(list.sortDetail.stat == stat, stat)
    -- `ListBuilder` yields now and then, so it runs in a coroutine to the end.
    local co = coroutine.create(function() list:ListBuilder() end)
    while coroutine.status(co) ~= "dead" do
        local ok, err = coroutine.resume(co)
        if not ok then error(err) end
    end
    case.lists = { { rows = rowsOf(list.list),
        tips = tips(list.list, function(tooltip, i, node) list:AddValueTooltip(tooltip, i, node) end) } }
end
function kinds.affix(case, stat)
    sortBy(tab.controls.craftingSorting, stat)
    case.lists = {}
    for i = 1, tab.displayItem.affixLimit do
        local drop = tab.controls["displayItemAffix" .. i]
        case.lists[i] = { rows = rowsOf(drop.list), tips = (i == 1 or i == 6) and dropTips(drop) or {} }
    end
    sortBy(tab.controls.craftingSorting, nil)
end
-- What each notable of a cluster jewel changes, from its row in the affix lists. The jewels it can be on
-- come after the changes, in a random order; `item_cluster` has them.
function kinds.notable(case)
    case.lists = {}
    for i = 1, tab.displayItem.affixLimit do
        local drop, tips = tab.controls["displayItemAffix" .. i], {}
        for row, value in ipairs(drop.list) do
            if value ~= "None" and value.label:match("^1 Added Passive Skill is ") then
                local tooltip, lines = new("Tooltip"):Tooltip(), {}
                drop.tooltipFunc(tooltip, "HOVER", row, value)
                for _, line in ipairs(changes(tooltip)) do
                    if line:match(" can appear on:$") then break end
                    if line ~= "" then lines[#lines + 1] = line end
                end
                tips[#tips + 1] = { row = row, lines = lines }
            end
        end
        case.lists[i] = { rows = rowsOf(drop.list), tips = tips }
    end
end
local loaded
for _, want in ipairs(wanted) do
    for _, file in ipairs(BUILD_FILES) do
        if file.name:match("([^/]+)$") == want[1] then
            if loaded ~= want[1] then
                loaded = want[1]
                __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
                runCallback("OnFrame")
                tab = build.itemsTab
                -- Only the screen needs the tooltip, and making it is slow.
                tab.UpdateDisplayItemTooltip = function() end
                tab:UpdateSockets()
            end
            local own = type(want[2]) == "number" and tab.items[want[2]]
            local item = new("Item"):Item(own and own:BuildRaw() or want[2])
            item.id = own and own.id or nil
            tab:SetDisplayItem(item)
            if want[6] then
                local drop = tab.controls["displayItemAffix" .. want[6]]
                drop.slider.val = 0.5
                drop.selIndex = 8
                drop.selFunc(8, drop.list[8])
            end
            local case = { file = file.name, id = item.id, raw = tab.displayItem:BuildRaw(),
                kind = want[3], stat = want[4], source = want[5] }
            kinds[want[3]](case, want[4], want[5])
            while main.popups[1] do main:ClosePopup() end
            cases[#cases + 1] = case
        end
    end
end
assert(#cases == #wanted, "a build is missing")
return { stats = stats, cases = cases }
"##;
