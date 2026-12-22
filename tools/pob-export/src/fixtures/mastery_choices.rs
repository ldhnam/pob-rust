//! PoB's mastery popup (`TreeTab:OpenMasteryPopup`): for masteries of some calc test builds, what
//! the closed tooltip lists, the effects the popup offers and each one's tooltip with its stat
//! changes. Then a few masteries are given an effect one after the other, which leaves fewer for
//! the next ones.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("mastery choices fixture", MASTERY_CHOICES_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  mastery choices fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/mastery_choices.json.gz".into(), v)])
}

const MASTERY_CHOICES_LUA: &str = r##"
local wanted = { ["06-passives-witch.xml"] = 6, ["07-passives-duelist.xml"] = 6, ["10-jewels-witch.xml"] = 3,
    ["66-full-dps-witch.xml"] = 6 }
-- A tooltip that keeps its lines, up to the tip on how to hide the stat changes.
local function recorder()
    local lines, on = {}, true
    return {
        AddLine = function(_, _, text)
            if text:match("Tip: Press Ctrl%+D") then on = false end
            if on then lines[#lines + 1] = text end
        end,
        AddSeparator = function() end, SetRecipe = function() end, Clear = function() end,
    }, lines
end
local function sorted(set)
    local ids = {}
    for id in pairs(set) do ids[#ids + 1] = id end
    table.sort(ids)
    return ids
end
local function closePopups() while main.popups[1] do main:ClosePopup() end end
-- What the popup offers, with its control; nothing when it doesn't open.
local function open(node)
    build.treeTab:OpenMasteryPopup(node)
    local popup = main.popups[1]
    local offered = {}
    for i, row in ipairs(popup and popup.controls.effect.list or {}) do offered[i] = { id = row.id, label = row.label } end
    return offered, popup and popup.controls
end
local function closedTooltip(node)
    local tooltip, lines = recorder()
    build.treeTab.viewer:AddNodeTooltip(tooltip, node, build, true)
    return lines
end
local function load(file)
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    closePopups()
end
-- The build's masteries: the allocated ones, then the nearest others.
local function masteries()
    local list = {}
    for _, node in pairs(build.spec.nodes) do
        if node.type == "Mastery" and node.masteryEffects and node.path and (node.alloc or node.pathDist < 1000) then
            list[#list + 1] = node
        end
    end
    table.sort(list, function(a, b)
        if a.alloc ~= b.alloc then return a.alloc and true or false end
        if a.pathDist ~= b.pathDist then return a.pathDist < b.pathDist end
        return a.id < b.id
    end)
    return list
end
local builds = {}
for _, file in ipairs(BUILD_FILES) do
    local count = wanted[file.name:match("([^/]+)$")]
    if count then
        load(file)
        build.treeTab.viewer.showStatDifferences = true
        local spec = build.spec
        local list = masteries()
        local out = { file = file.name, masteries = {}, steps = {} }
        for i = 1, count do
            local node = list[i]
            local case = { id = node.id, name = node.dn, alloc = node.alloc and true or false, closed = closedTooltip(node), path = {} }
            for j, n in ipairs(node.alloc and {} or node.path) do case.path[j] = n.id end
            local controls
            case.offered, controls = open(node)
            for _, row in ipairs(case.offered) do
                local tooltip, lines = recorder()
                controls.effect:AddValueTooltip(tooltip, 1, row)
                row.tooltip = lines
            end
            if controls then controls.close.onClick() end
            out.masteries[i] = case
        end
        for i = 1, 14 do
            local node = list[i]
            local step = { id = node.id, closed = closedTooltip(node) }
            local controls
            step.offered, controls = open(node)
            if controls then
                -- An allocated one gets its last effect, the others their first.
                step.effect = step.offered[node.alloc and #step.offered or 1].id
                build.treeTab:SaveMasteryPopup(node, { selValue = { id = step.effect } })
            end
            closePopups()
            step.alloc = sorted(spec.allocNodes)
            step.selected = {}
            for id, effect in pairs(spec.masterySelections) do step.selected[tostring(id)] = effect end
            out.steps[i] = step
        end
        if file.name:match("07%-passives") then
            -- Five Life masteries, then the effect that needs six for one of them: PoB counts a
            -- mastery that gets another effect twice, so the tooltip shows the life.
            load(file)
            spec = build.spec
            local life = {}
            for _, node in ipairs(masteries()) do
                if node.dn == "Life Mastery" and #life < 5 then life[#life + 1] = node end
            end
            local sixth
            for _, node in ipairs(life) do
                for _, row in ipairs((open(node))) do
                    if row.label:match("at least 6 Life Masteries") then
                        sixth = row
                    elseif not spec.masterySelections[node.id] then
                        build.treeTab:SaveMasteryPopup(node, { selValue = { id = row.id } })
                    end
                end
                closePopups()
            end
            runCallback("OnFrame")
            closePopups()
            local case = { id = life[1].id, effect = sixth.id, alloc = sorted(spec.allocNodes), selected = {} }
            for id, effect in pairs(spec.masterySelections) do case.selected[tostring(id)] = effect end
            local _, controls = open(life[1])
            local tooltip, lines = recorder()
            controls.effect:AddValueTooltip(tooltip, 1, sixth)
            case.tooltip = lines
            closePopups()
            out.six = case
        end
        builds[#builds + 1] = out
    end
end
newBuild()
return { builds = builds }
"##;
