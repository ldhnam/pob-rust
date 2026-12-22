//! Skill and gem rules: the support × active compatibility matrix (PoB's
//! `canGrantedEffectSupportActiveSkill` with each active skill's own types), and
//! `ProcessSocketGroup` results for every gem (by id, at several levels), every skill (by skill
//! id) and a set of gem names.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::ITEM_DUMP_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{ITEM_DUMP_LUA}{SKILLS_GEMS_LUA}");
    let raw: Table = vm.eval("skills fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  skills fixture: {} supports x {} actives, {} gem cases",
        v["supports"].as_array().map_or(0, Vec::len),
        v["actives"].as_array().map_or(0, Vec::len),
        v["gems"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-skills/tests/fixtures/skills_gems.json.gz".into(), v)])
}

const SKILLS_GEMS_LUA: &str = r##"
newBuild()
pairs = sortedPairs
local supports, actives = {}, {}
for id, ge in pairs(data.skills) do
    if ge.support then supports[#supports + 1] = id else actives[#actives + 1] = id end
end
table.sort(supports)
table.sort(actives)
local typeName = {}
for name, v in pairs(SkillType) do typeName[v] = name end
local gemFor = {}
for gemId, gem in pairs(data.gems) do
    if not gemFor[gem.grantedEffectId] then gemFor[gem.grantedEffectId] = gemId end
end
local actor = { weaponData1 = {}, weaponData2 = {} }
actor.enemy = { player = actor }
local matrix = {}
for i, sid in ipairs(supports) do
    local support = data.skills[sid]
    local bits = {}
    for j, aid in ipairs(actives) do
        local ge = data.skills[aid]
        local activeSkill = {
            activeEffect = { grantedEffect = ge, gemData = gemFor[aid] and data.gems[gemFor[aid]] },
            skillTypes = ge.skillTypes, minionSkillTypes = ge.minionSkillTypes, actor = actor,
        }
        local ok, res = pcall(calcLib.canGrantedEffectSupportActiveSkill, support, activeSkill)
        bits[j] = not ok and "e" or (res and "1" or "0")
    end
    matrix[i] = table.concat(bits)
end

local tab = build.skillsTab
local function process(gem)
    local group = { gemList = { gem } }
    local ok, err = pcall(function() tab:ProcessSocketGroup(group) end)
    local g = group.gemList[1]
    -- The two gems an "ambiguous" message names depend on hash order, which changes per run.
    local errMsg = g.errMsg and g.errMsg:gsub(": matches .*", "")
    return { nameSpec = g.nameSpec, gemId = g.gemId, skillId = g.skillId, level = g.level,
        reqLevel = g.reqLevel, reqStr = g.reqStr, reqDex = g.reqDex, reqInt = g.reqInt,
        errMsg = errMsg, color = g.color, naturalMaxLevel = g.naturalMaxLevel,
        hasGem = g.gemData ~= nil, hasEffect = g.grantedEffect ~= nil,
        error = not ok and tostring(err) or nil }
end
local cases = {}
local gemIds = {}
for id in pairs(data.gems) do gemIds[#gemIds + 1] = id end
table.sort(gemIds)
for _, id in ipairs(gemIds) do
    for _, level in ipairs({ 1, 20, 21, 40, 0 }) do
        local input = { gemId = id, level = level, quality = 0 }
        cases[#cases + 1] = { input = { gemId = id, level = level }, result = process(input) }
    end
end
for _, aid in ipairs(actives) do
    cases[#cases + 1] = { input = { skillId = aid, level = 20 }, result = process({ skillId = aid, level = 20, quality = 0 }) }
end
local names = { "Fireball", "fireball", "FIREBALL", "Vaal Fireball", "CtF", "CldFr", "CtoF", "ctof", "Added Fire",
    "Arc", "Herald", "Nothing Like This", "Molten Strike of the Zenith", "", " ", "Spark Support", "LMP" }
for i, gid in ipairs(gemIds) do
    if i % 37 == 0 then names[#names + 1] = data.gems[gid].name:lower() end
end
for _, n in ipairs(names) do
    cases[#cases + 1] = { input = { nameSpec = n, level = 20 }, result = process({ nameSpec = n, level = 20, quality = 0 }) }
end
pairs = realPairs
return { supports = supports, actives = actives, matrix = matrix, gems = cases }
"##;
