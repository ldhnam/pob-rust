//! PoB's calculated output tables (player and enemy, `MAIN` mode) for every committed build
//! file and a new build, plus the player's conditions. The parity target of the calc engine.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{BUILD_LOAD_DIRS, set_build_files_from};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    // The committed builds, plus small builds made for the calc tests (their config tab's
    // custom modifiers reach calc paths the empty builds don't).
    let mut dirs = BUILD_LOAD_DIRS.to_vec();
    dirs.push("crates/pob-calc/tests/fixtures/builds");
    set_build_files_from(vm, &dirs)?;
    let raw: Table = vm.eval("calc output fixture", CALC_OUTPUT_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  calc output fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/calc_output.json.gz".into(), v)])
}

const CALC_OUTPUT_LUA: &str = r##"
local function plain(t)
    local out = {}
    for k, v in pairs(t or {}) do
        if type(v) ~= "table" and type(v) ~= "function" then out[k] = v end
    end
    return out
end
local builds = {}
local files = { { name = "<new build>" } }
for _, f in ipairs(BUILD_FILES) do files[#files + 1] = f end
for _, file in ipairs(files) do
    if file.xml then
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
    else
        newBuild()
    end
    local env = build.calcsTab.mainEnv
    -- The sidebar's stat lines (`statBox.list`: height, label and value text with colour
    -- codes, alignment) and the warnings under it.
    local sidebar = {}
    for i, line in ipairs(build.controls.statBox.list) do
        sidebar[i] = { height = line.height, align = line.align, label = line[1], value = line[2] }
    end
    -- PoB adds the "You do not have enough <pool> to use: ..." lines by `pairs` over small
    -- tables, whose order LuaJIT varies from run to run (it randomises string hashes). Each
    -- run of such lines is sorted, so the fixture stays the same; other lines keep their order.
    local warnings = {}
    local function isCost(w) return w:match("^You do not have enough .* to use: ") ~= nil end
    local lines = build.controls.warnings.lines
    local i = 1
    while lines[i] do
        if isCost(lines[i]) then
            local run = {}
            while lines[i] and isCost(lines[i]) do run[#run + 1] = lines[i]; i = i + 1 end
            table.sort(run)
            for _, w in ipairs(run) do warnings[#warnings + 1] = w end
        else
            warnings[#warnings + 1] = lines[i]
            i = i + 1
        end
    end
    -- The Configuration tab's relevant options, by position in PoB's option list.
    local visibility = require("Modules.ConfigVisibility")
    local configShown = {}
    for i, varData in ipairs(require("Modules.ConfigOptions")) do
        if varData.var and visibility.isRelevantForBuild(varData, build) then
            configShown[#configShown + 1] = i
        end
    end
    -- The Calcs tab, from its own calculation (`calcsEnv`): per section whether it shows, and
    -- per subsection its summary and the shown rows' cell texts (`nil` for a hidden cell).
    local calcsTab = build.calcsTab
    local actor = calcsTab.calcsEnv.player
    local calcs = {}
    for i, section in ipairs(LoadModule("Modules/CalcSections")) do
        local first = section[5][1].data
        local s = { id = section[2],
            shown = calcsTab:CheckFlag({ flag = first.flag, notFlag = first.notFlag }) and true or false,
            subs = {} }
        for j, sub in ipairs(section[5]) do
            local rows = {}
            for k, row in ipairs(sub.data) do
                if calcsTab:CheckFlag(row) then
                    local cells = {}
                    for c, col in ipairs(row) do
                        if col.format and calcsTab:CheckFlag(col) then
                            cells[c] = formatCalcStr(col.format, actor, col)
                        else
                            cells[c] = false
                        end
                    end
                    rows[#rows + 1] = { row = k, cells = cells }
                end
            end
            s.subs[j] = { extra = sub.data.extra and formatCalcStr(sub.data.extra, actor) or nil,
                rows = rows }
        end
        calcs[i] = s
    end
    builds[#builds + 1] = { file = file.name, player = plain(env.player.output),
        enemy = plain(env.enemy.output), conditions = plain(env.player.modDB.conditions),
        mainSkill = env.player.mainSkill.activeEffect.grantedEffect.id,
        sidebar = sidebar, warnings = warnings, configShown = configShown, calcs = calcs,
        -- The main skill's minion: its output table and conditions, and its main skill.
        minion = env.minion and { output = plain(env.minion.output),
            conditions = plain(env.minion.modDB.conditions),
            mainSkill = env.minion.mainSkill and env.minion.mainSkill.activeEffect.grantedEffect.id } or nil }
end
return { builds = builds }
"##;
