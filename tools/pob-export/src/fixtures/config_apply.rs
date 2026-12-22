//! What each config option's `apply` function does, for sample values: the player and enemy
//! mods it adds, and the placeholders and inputs it changes. Run in a new build, with the
//! config set restored after each call.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("config apply fixture", CONFIG_APPLY_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  config apply fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/config_apply.json.gz".into(), v)])
}

const CONFIG_APPLY_LUA: &str = r##"
newBuild()
local tab = build.configTab
local set = tab.configSets[tab.activeConfigSetId]
local function snapshot(t)
    local c = {}
    for k, v in pairs(t) do c[k] = v end
    return c
end
local function restore(t, from)
    for k in pairs(t) do t[k] = nil end
    for k, v in pairs(from) do t[k] = v end
end
local function changes(before, after)
    local out = {}
    for k, v in pairs(after) do if before[k] ~= v then out[k] = v end end
    for k in pairs(before) do if after[k] == nil then out[k] = "<nil>" end end
    return out
end
local initialInput, initialPlaceholder = snapshot(set.input), snapshot(set.placeholder)
local cases = {}
for i, opt in ipairs(require("Modules.ConfigOptions")) do
    if type(opt.apply) == "function" and opt.var then
        local values = {}
        if opt.type == "check" then values = { true }
        elseif opt.type == "countAllowZero" then values = { 0, 3 }
        elseif opt.type == "count" or opt.type == "integer" then values = { 1, 7 }
        elseif opt.type == "float" then values = { 1, 2.5 }
        elseif opt.type == "list" then
            for _, item in ipairs(type(opt.list) == "table" and opt.list or {}) do
                values[#values + 1] = item.val
            end
        elseif opt.type == "text" then values = { "+5 to Strength" }
        end
        for _, val in ipairs(values) do
            local input, placeholder = snapshot(set.input), snapshot(set.placeholder)
            local enemyLevel = tab.enemyLevel
            set.input[opt.var] = val
            local modList, enemyModList = new("ModList"):ModList(), new("ModList"):ModList()
            local ok, err = pcall(opt.apply, val, modList, enemyModList, build)
            local mods, enemyMods = {}, {}
            for j, m in ipairs(modList) do mods[j] = m end
            for j, m in ipairs(enemyModList) do enemyMods[j] = m end
            -- Boss extra stats are added in `pairs` order, which changes per run (Q26):
            -- sort them by name in the places they took.
            local slots, extra = {}, {}
            for j, m in ipairs(enemyMods) do
                if m.source == "BossSkillAdditionalData" then slots[#slots + 1] = j; extra[#extra + 1] = m end
            end
            table.sort(extra, function(a, b) return a.name < b.name end)
            for k, j in ipairs(slots) do enemyMods[j] = extra[k] end
            local inputAfter = snapshot(set.input)
            inputAfter[opt.var] = input[opt.var]
            cases[#cases + 1] = { position = i, var = opt.var, value = val, mods = mods,
                enemyMods = enemyMods, placeholders = changes(placeholder, set.placeholder),
                inputs = changes(input, inputAfter), enemyLevel = tab.enemyLevel,
                error = not ok and tostring(err) or nil }
            restore(set.input, input)
            restore(set.placeholder, placeholder)
            tab.enemyLevel = enemyLevel
        end
    end
end
return { characterLevel = build.characterLevel, enemyLevel = tab.enemyLevel, input = initialInput,
    placeholder = initialPlaceholder, cases = cases }
"##;
