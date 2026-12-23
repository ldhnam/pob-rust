//! Every active skill built by `calcs.createActiveSkill` and `calcs.buildActiveSkillModList`
//! at level 20 without supports, in a new build (unarmed Scion): skill types and flags, the
//! mod config, the skill's own mods, skill data, buffs and minion.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("active skills fixture", ACTIVE_SKILLS_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  active skills fixture: {} skills", v["skills"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/active_skills.json.gz".into(), v)])
}

const ACTIVE_SKILLS_LUA: &str = r##"
newBuild()
local calcs = build.calcsTab.calcs
local function ser(v)
    if type(v) ~= "table" then return tostring(v) end
    local ks = {}
    for k in pairs(v) do ks[#ks + 1] = k end
    table.sort(ks, function(a, b) return tostring(a) < tostring(b) end)
    local parts = {}
    for _, k in ipairs(ks) do parts[#parts + 1] = tostring(k) .. "=" .. ser(v[k]) end
    return "{" .. table.concat(parts, ",") .. "}"
end
-- Skill mods come in `pairs` order over stats (Q27); sort by contents, and give each mod the
-- skill's own source (Q30).
local function sortedMods(list, id)
    local out = {}
    for i, m in ipairs(list) do
        local c = {}
        for k, v in pairs(m) do c[k] = v end
        for k, tag in ipairs(m) do
            -- A calculation writes this into the skill's own data, where it stays: another fixture
            -- in the same PoB may have made one.
            if type(tag) == "table" and tag.warcryPowerBonus then
                c[k] = {}
                for name, v in pairs(tag) do c[k][name] = v end
                c[k].warcryPowerBonus = nil
            end
        end
        if type(c.source) == "string" and c.source:match("^Skill:") then c.source = "Skill:" .. id end
        out[i] = c
    end
    table.sort(out, function(a, b) return ser(a) < ser(b) end)
    return out
end
local typeName = {}
for name, v in pairs(SkillType) do typeName[v] = name end
local gemFor = {}
for gemId, gem in pairs(data.gems) do
    if not gemFor[gem.grantedEffectId] or gemId < gemFor[gem.grantedEffectId] then gemFor[gem.grantedEffectId] = gemId end
end
local ids = {}
for id, ge in pairs(data.skills) do
    if not ge.support and next(ge.levels) then ids[#ids + 1] = id end
end
table.sort(ids)
local skills = {}
for _, id in ipairs(ids) do
    local env = calcs.initEnv(build, "MAIN")
    local ge = data.skills[id]
    local gemData = gemFor[id] and data.gems[gemFor[id]]
    local src = { level = 20, quality = 0, enabled = true }
    local effect = { grantedEffect = ge, level = 20, quality = 0, srcInstance = src, gemData = gemData }
    local ok, err = pcall(function()
        local skill = calcs.createActiveSkill(effect, {}, env.player)
        calcs.buildActiveSkillModList(env, skill)
        local types, flags, data = {}, {}, {}
        for k, v in pairs(skill.skillTypes) do if v then types[#types + 1] = typeName[k] or tostring(k) end end
        table.sort(types)
        for k, v in pairs(skill.skillFlags) do if v then flags[#flags + 1] = k end end
        table.sort(flags)
        for k, v in pairs(skill.skillData) do if type(v) ~= "table" then data[k] = v end end
        local buffs = {}
        for i, b in ipairs(skill.buffList) do
            buffs[i] = { type = b.type, name = b.name, mods = sortedMods(b.modList, id) }
        end
        -- Buffs are made in mod order, which follows the run-dependent stat order (Q27).
        table.sort(buffs, function(a, b) return a.type .. "|" .. a.name < b.type .. "|" .. b.name end)
        skills[#skills + 1] = { id = id, skillTypes = types, skillFlags = flags,
            cfgFlags = skill.skillCfg and skill.skillCfg.flags, cfgKeywordFlags = skill.skillCfg and skill.skillCfg.keywordFlags,
            skillName = skill.skillCfg and skill.skillCfg.skillName, weapon1Flags = skill.weapon1Flags,
            weapon2Flags = skill.weapon2Flags, disableReason = skill.disableReason,
            level = effect.level, skillData = data, mods = sortedMods(skill.skillModList or {}, id), buffs = buffs,
            minion = skill.minion and { type = skill.minion.type, level = skill.minion.level } or nil }
    end)
    if not ok then skills[#skills + 1] = { id = id, error = tostring(err) } end
end
return { skills = skills }
"##;
