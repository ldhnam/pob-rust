//! The stat differences in the tooltips of PoB's controls that change the build: a gem's
//! enabled box and quality, gems in the picker, config options, custom modifier groups and
//! the tree list.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("change compare fixture", CHANGE_COMPARE_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  change compare fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/change_compare.json.gz".into(), v)])
}

const CHANGE_COMPARE_LUA: &str = r##"
-- What to compare on each build; `tree` adds the tree of another build to its tree list.
local wanted = {
    { "01-armour-es-mom.xml", config = true },
    { "04-ailments-leech.xml", config = true },
    { "07-passives-duelist.xml", tree = "06-passives-witch.xml" },
    { "10-jewels-witch.xml", tree = "07-passives-duelist.xml" },
    { "13-gems-ranger.xml", gems = true },
    { "16-auras-templar.xml", gems = true, config = true },
    { "18-curses-witch.xml", gems = true },
    { "19-states-marauder.xml", config = true },
    { "31-zombies-flasks-witch.xml", gems = true, config = true, tree = "06-passives-witch.xml" },
    { "44-cast-on-crit-duelist.xml", gems = true },
    { "66-full-dps-witch.xml", gems = true, config = true, tree = "06-passives-witch.xml" },
}
local files = {}
for _, file in ipairs(BUILD_FILES) do files[file.name:match("([^/]+)$")] = file end
-- The lines from the comparison's header on; a tooltip's own text comes first.
local function linesOf(tooltip)
    local out, on = {}, false
    for _, line in ipairs(tooltip.lines) do
        local text = line.text or ""
        if text:match("^%^7%a+ .*will give you:") then on = true end
        -- The tree list goes on with the cost of switching and the tree's version.
        if text:match("Gold %^7required") or text:match("^%^7Game Version") then on = false end
        if on and text ~= "" then out[#out + 1] = text end
    end
    return out
end
local function newTooltip() return new("Tooltip"):Tooltip() end
local gemIds = {}
for id in pairs(data.gems) do gemIds[#gemIds + 1] = id end
table.sort(gemIds)
local cases = {}
for _, want in ipairs(wanted) do
    local file = files[want[1]]
    local xml, from = file.xml, nil
    if want.tree then
        from = files[want.tree].name
        local spec = files[want.tree].xml:match("<Spec .-</Spec>")
        local at = xml:find("</Tree>", 1, true)
        xml = xml:sub(1, at - 1) .. spec .. xml:sub(at)
    end
    __mainObject__.main:SetMode("BUILD", false, file.name, xml, true)
    runCallback("OnFrame")
    while main.popups[1] do main:ClosePopup() end
    local function add(kind, case, lines)
        case.file, case.tree, case.kind, case.lines = file.name, from, kind, lines
        cases[#cases + 1] = case
    end
    if want.tree then
        local tooltip = newTooltip()
        build.treeTab.controls.specSelect.tooltipFunc(tooltip, "HOVER", 2)
        add("tree", { index = 1 }, linesOf(tooltip))
    end
    if want.gems then
        -- The builds are saved on the Tree tab, where PoB always counts the full DPS; on the
        -- Skills tab it does so for a picked gem only when the picker sorts by it.
        build.viewMode = "SKILLS"
        local tab = build.skillsTab
        local calcFunc, calcBase = build.calcsTab:GetMiscCalculator(build)
        local useFullDPS = tab.sortGemsByDPSField == "FullDPS"
        for g, group in ipairs(tab.socketGroupList) do
            if not group.source then
                tab:SetDisplayGroup(group)
                for i in ipairs(group.gemList) do
                    local tooltip = newTooltip()
                    tab.gemSlots[i].enabled.tooltipFunc(tooltip)
                    add("toggleGem", { group = g - 1, gem = i - 1 }, linesOf(tooltip))
                    tooltip = newTooltip()
                    tab.gemSlots[i].quality.tooltipFunc(tooltip)
                    add("gemQuality", { group = g - 1, gem = i - 1 }, linesOf(tooltip))
                end
                -- Some gems in the first slot and in the empty one after the last gem.
                for _, i in ipairs({ 1, #group.gemList + 1 }) do
                    local ctrl = tab.gemSlots[i].nameSpec
                    for n = g + i, #gemIds, 41 do
                        local output = ctrl:CalcOutputWithThisGem(calcFunc, data.gems[gemIds[n]], useFullDPS)
                        local tooltip = newTooltip()
                        build:AddStatComparesToTooltip(tooltip, calcBase, output, "^7Selecting this gem will give you:")
                        add("gem", { group = g - 1, gem = i - 1, gemId = gemIds[n], fullDps = useFullDPS }, linesOf(tooltip))
                    end
                end
            end
        end
    end
    if want.config then
        local tab = build.configTab
        local vars = {}
        for var, control in pairs(tab.varControls) do vars[#vars + 1] = var end
        table.sort(vars)
        for _, var in ipairs(vars) do
            local control = tab.varControls[var]
            local class = control._className
            local input = tab.configSets[tab.activeConfigSetId].input
            if class == "CheckBoxControl" then
                local value, tooltip = not input[var], newTooltip()
                control.tooltipFunc(tooltip)
                add("config", { var = var, value = value }, linesOf(tooltip))
            elseif class == "DropDownControl" then
                for i, choice in ipairs(control.list) do
                    local value = type(choice) == "table" and choice.val or choice
                    if value ~= input[var] then
                        local tooltip = newTooltip()
                        control.tooltipFunc(tooltip, "HOVER", i, choice)
                        add("config", { var = var, value = value }, linesOf(tooltip))
                    end
                end
            end
        end
        for i, block in ipairs(tab.customModsBlockControls) do
            local tooltip = newTooltip()
            block.controls.enableCheck.tooltipFunc(tooltip)
            add("toggleModGroup", { index = i - 1 }, linesOf(tooltip))
        end
    end
end
return { cases = cases }
"##;
