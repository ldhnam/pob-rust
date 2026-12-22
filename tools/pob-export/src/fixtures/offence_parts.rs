//! Every active skill with a Lua skill function, once per skill part, as the main skill of a
//! new build holding a weapon the skill can use (the first of a few bases where the skill isn't
//! disabled): the same outputs as `offence_skills`. The bases' build XML goes into the fixture
//! too, so the test loads the same builds.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::OFFENCE_PRELUDE_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{OFFENCE_PRELUDE_LUA}{OFFENCE_PARTS_LUA}");
    let raw: Table = vm.eval("offence parts fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  offence parts fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/offence_parts.json.gz".into(), v)])
}

const OFFENCE_PARTS_LUA: &str = r##"
local function weapon(base)
    return "Rarity: RARE\nTest Weapon\n" .. base .. "\nImplicits: 0\nAdds 10 to 25 Physical Damage"
end
local BASES = {
    { name = "Unarmed" },
    { name = "Bow", item = weapon("Crude Bow") },
    { name = "Wand", item = weapon("Driftwood Wand") },
    { name = "One Handed Sword", item = weapon("Rusted Sword") },
    { name = "Two Handed Axe", item = weapon("Stone Axe") },
}
local ids = {}
for id, ge in pairs(data.skills) do
    if not ge.support and next(ge.levels) and next(funcsOf(ge)) then ids[#ids + 1] = id end
end
table.sort(ids)
-- A level 20 skill effect with a skill part.
local function effectWithPart(id, part)
    local effect = effectFor(id)
    effect.srcInstance.skillPart = part
    return effect
end
local bases, cases, done = {}, {}, {}
for b, base in ipairs(BASES) do
    newBuild()
    if base.item then
        local item = new("Item"):Item(base.item)
        item:NormaliseQuality()
        build.itemsTab:AddItem(item, true)
        build.itemsTab.slots["Weapon 1"]:SetSelItemId(item.id)
        build.itemsTab:PopulateSlots()
    end
    build.buildFlag = true
    runCallback("OnFrame")
    bases[b] = { name = base.name, xml = build:SaveDB("x") }
    for _, id in ipairs(ids) do
        local ge = data.skills[id]
        local ok, disabled = pcall(function()
            local env = calcs.initEnv(build, "MAIN")
            local skill = calcs.createActiveSkill(effectWithPart(id, 1), {}, env.player)
            calcs.buildActiveSkillModList(env, skill)
            return skill.skillFlags.disable
        end)
        -- The first base where the skill works, or the last one.
        if not done[id] and ((ok and not disabled) or b == #BASES) then
            done[id] = true
            local parts = ge.parts and #ge.parts > 1 and #ge.parts or 1
            for part = 1, parts do
                local ok, err = pcall(function()
                    local env = calcs.initEnv(build, "MAIN")
                    local skill = calcs.createActiveSkill(effectWithPart(id, part), {}, env.player)
                    calcs.buildActiveSkillModList(env, skill)
                    local out, triggers = calcMain(env, skill)
                    cases[#cases + 1] = { id = id, part = part, base = b, funcs = funcsOf(ge),
                        disabled = skill.skillFlags.disable or nil, buffs = skill.buffList[1] ~= nil,
                        triggers = triggers, minion = skill.minion ~= nil, output = out }
                end)
                if not ok then
                    cases[#cases + 1] = { id = id, part = part, base = b, funcs = funcsOf(ge), error = tostring(err) }
                end
            end
        end
    end
end
return { bases = bases, cases = cases }
"##;
