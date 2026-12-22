//! Every support gem's skill (level 20) on an active skill it supports, as the main skill of a
//! new build, calculated in full: the same outputs as `offence_skills`. The active skill is the
//! first of a list of common skills that the support applies to, or else the first skill in id
//! order that it applies to.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::OFFENCE_PRELUDE_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{OFFENCE_PRELUDE_LUA}{OFFENCE_SUPPORTS_LUA}");
    let raw: Table = vm.eval("offence supports fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  offence supports fixture: {} supports", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/offence_supports.json.gz".into(), v)])
}

const OFFENCE_SUPPORTS_LUA: &str = r##"
-- Common skills of each kind, tried first: spells, attacks (unarmed), channelling, damage over
-- time, traps, mines, totems, curses, warcries, auras and minions.
local REPRESENTATIVES = {
    "Fireball", "Arc", "FreezingPulse", "Firestorm", "Melee", "DoubleStrike", "Cyclone",
    "Blight", "Contagion", "BearTrap", "IceNova", "ColdSnap", "Vulnerability", "EnduringCry",
    "Clarity", "RaiseZombie",
}
local actives = {}
for id, ge in pairs(data.skills) do
    if not ge.support and next(ge.levels) then actives[#actives + 1] = id end
end
table.sort(actives)
local candidates = {}
for _, id in ipairs(REPRESENTATIVES) do
    if data.skills[id] then candidates[#candidates + 1] = id end
end
for _, id in ipairs(actives) do candidates[#candidates + 1] = id end
local supports = {}
for id, ge in pairs(data.skills) do
    if ge.support and next(ge.levels) then supports[#supports + 1] = id end
end
table.sort(supports)
local probeEnv = calcs.initEnv(build, "MAIN")
local cases = {}
for _, sid in ipairs(supports) do
    -- The first candidate whose active skill takes the support.
    local active
    for _, id in ipairs(candidates) do
        local ok, skill = pcall(calcs.createActiveSkill, effectFor(id), { effectFor(sid) }, probeEnv.player)
        if ok and skill.effectList[2] then
            active = id
            break
        end
    end
    if active then
        local funcs = funcsOf(data.skills[active])
        for _, f in ipairs(funcsOf(data.skills[sid])) do funcs[#funcs + 1] = "support " .. f end
        local ok, err = pcall(function()
            local env = calcs.initEnv(build, "MAIN")
            local skill = calcs.createActiveSkill(effectFor(active), { effectFor(sid) }, env.player)
            calcs.buildActiveSkillModList(env, skill)
            local out, triggers, minionOut = calcMain(env, skill)
            cases[#cases + 1] = { support = sid, active = active, funcs = funcs,
                disabled = skill.skillFlags.disable or nil, buffs = skill.buffList[1] ~= nil,
                triggers = triggers, minion = skill.minion ~= nil, output = out,
                minionOutput = minionOut }
        end)
        if not ok then cases[#cases + 1] = { support = sid, active = active, funcs = funcs, error = tostring(err) } end
    end
end
return { cases = cases }
"##;
