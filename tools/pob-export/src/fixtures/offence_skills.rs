//! Every active skill (level 20, no supports) as the main skill of a new build, calculated in
//! full: the outputs of the offence code ported so far, so its skill-type paths (projectiles,
//! area, totems, traps, mines, cooldowns) are checked across all skills.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::OFFENCE_PRELUDE_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{OFFENCE_PRELUDE_LUA}{OFFENCE_SKILLS_LUA}");
    let raw: Table = vm.eval("offence skills fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  offence skills fixture: {} skills", v["skills"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/offence_skills.json.gz".into(), v)])
}

const OFFENCE_SKILLS_LUA: &str = r##"
local ids = {}
for id, ge in pairs(data.skills) do
    if not ge.support and next(ge.levels) then ids[#ids + 1] = id end
end
table.sort(ids)
local skills = {}
for _, id in ipairs(ids) do
    local ge = data.skills[id]
    local funcs = funcsOf(ge)
    local ok, err = pcall(function()
        local env = calcs.initEnv(build, "MAIN")
        local skill = calcs.createActiveSkill(effectFor(id), {}, env.player)
        calcs.buildActiveSkillModList(env, skill)
        local out, triggers, minionOut = calcMain(env, skill)
        skills[#skills + 1] = { id = id, funcs = funcs, disabled = skill.skillFlags.disable or nil,
            buffs = skill.buffList[1] ~= nil, triggers = triggers, minion = skill.minion ~= nil,
            output = out, minionOutput = minionOut }
    end)
    if not ok then skills[#skills + 1] = { id = id, funcs = funcs, error = tostring(err) } end
end
return { skills = skills }
"##;
