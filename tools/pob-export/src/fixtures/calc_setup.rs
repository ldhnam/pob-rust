//! The player and enemy mod databases after PoB's base setup in `calcs.initEnv` (base stats,
//! `initModDB`, level, bandit, Pantheon, config mods), for every committed build file.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{BUILD_LOAD_DIRS, set_build_files_from};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    // The committed builds, plus the calc test builds (passive trees made in PoB, config tab
    // modifiers).
    let mut dirs = BUILD_LOAD_DIRS.to_vec();
    dirs.push("crates/pob-calc/tests/fixtures/builds");
    set_build_files_from(vm, &dirs)?;
    let raw: Table = vm.eval("calc setup fixture", CALC_SETUP_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  calc setup fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/calc_setup.json.gz".into(), v)])
}

const CALC_SETUP_LUA: &str = r##"
-- Keep what the base setup adds: drop the mods of later stages (tree, items, skills).
local function baseSource(src)
    if type(src) ~= "string" then return true end
    return not (src:match("^Tree") or src:match("^Item") or src:match("^Skill")
        or src:match("^Jewel") or src:match("^Socket") or src:match("^Gem")
        or src == "Quality" or src == "Unlinked Item Sockets")
end
-- The tree's counts, which PoB adds without a source.
local TREE_COUNTS = { ["Multiplier:AllocatedNotable"] = true, ["Multiplier:AllocatedKeystone"] = true,
    ["Multiplier:AllocatedMastery"] = true, ["Multiplier:AllocatedMasteryType"] = true,
    ["Multiplier:AllocatedLifeMastery"] = true }
local function treeSource(src)
    return type(src) == "string" and src:match("^Tree") ~= nil
end
local function itemSource(src)
    return type(src) == "string" and (src:match("^Item") ~= nil or src == "Widowhail"
        or src == "Quality" or src == "Unlinked Item Sockets")
end
local function dumpDB(db)
    local names = {}
    for name, list in pairs(db.mods) do names[#names + 1] = name end
    table.sort(names)
    -- `mods`: the base setup's; `tree`: the passive tree's (nodes and counts); `items`: the
    -- equipped items'.
    local out, tree, items = {}, {}, {}
    for _, name in ipairs(names) do
        local list, treeList, itemList = {}, {}, {}
        for _, m in ipairs(db.mods[name]) do
            if TREE_COUNTS[name] or treeSource(m.source) then
                treeList[#treeList + 1] = m
            elseif itemSource(m.source) then
                itemList[#itemList + 1] = m
            elseif baseSource(m.source) then
                list[#list + 1] = m
            end
        end
        if #list > 0 then out[name] = list end
        if #treeList > 0 then tree[name] = treeList end
        if #itemList > 0 then items[name] = itemList end
    end
    -- Conditions can hold strings (an item's class restriction); keep whether they are set.
    local mult, cond = {}, {}
    for k, v in pairs(db.multipliers) do mult[k] = v end
    for k, v in pairs(db.conditions) do cond[k] = v and true or false end
    return { mods = out, tree = tree, items = items, multipliers = mult, conditions = cond }
end
-- The active skills setup made from the socket groups: each skill's effects (the active one
-- first, then the supports that apply), slot, flags, mod config and own mods, and which one is
-- the main skill; and the gems' attribute requirements.
local function ser(v)
    if type(v) ~= "table" then return tostring(v) end
    local ks = {}
    for k in pairs(v) do ks[#ks + 1] = k end
    table.sort(ks, function(a, b) return tostring(a) < tostring(b) end)
    local parts = {}
    for _, k in ipairs(ks) do parts[#parts + 1] = tostring(k) .. "=" .. ser(v[k]) end
    return "{" .. table.concat(parts, ",") .. "}"
end
-- Skill mods come in `pairs` order over stats (Q27): sort them by contents. Skills sharing
-- stat tables get a run-dependent source (Q30), so every skill source becomes "Skill".
local function sortedMods(list)
    local out = {}
    for i, m in ipairs(list) do
        local c = {}
        for k, v in pairs(m) do c[k] = v end
        if type(c.source) == "string" and c.source:match("^Skill:") then c.source = "Skill" end
        out[i] = c
    end
    table.sort(out, function(a, b) return ser(a) < ser(b) end)
    return out
end
local typeName = {}
for name, v in pairs(SkillType) do typeName[v] = name end
local function dumpSkills(env)
    local skills = {}
    for _, skill in ipairs(env.player.activeSkillList) do
        local effects = {}
        for i, e in ipairs(skill.effectList) do
            effects[i] = { id = e.grantedEffect.id, level = e.level, quality = e.quality }
        end
        local types, flags, data = {}, {}, {}
        for k, v in pairs(skill.skillTypes) do if v then types[#types + 1] = typeName[k] or tostring(k) end end
        table.sort(types)
        for k, v in pairs(skill.skillFlags) do if v then flags[#flags + 1] = k end end
        table.sort(flags)
        for k, v in pairs(skill.skillData) do if type(v) ~= "table" then data[k] = v end end
        skills[#skills + 1] = { effects = effects, slot = skill.slotName,
            main = skill == env.player.mainSkill, skillTypes = types, skillFlags = flags,
            cfgFlags = skill.skillCfg and skill.skillCfg.flags,
            cfgKeywordFlags = skill.skillCfg and skill.skillCfg.keywordFlags,
            skillData = data, mods = sortedMods(skill.skillModList or {}) }
    end
    local reqs = {}
    for i, r in ipairs(env.requirementsTableGems) do
        reqs[i] = { Str = r.Str, Dex = r.Dex, Int = r.Int,
            skill = r.sourceSkill and r.sourceSkill.activeEffect.grantedEffect.id }
    end
    return skills, reqs
end
local builds = {}
for _, file in ipairs(BUILD_FILES) do
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    local env = build.calcsTab.calcs.initEnv(build, "MAIN")
    local skills, gemReqs = dumpSkills(env)
    builds[#builds + 1] = { file = file.name, enemyLevel = env.enemyLevel,
        player = dumpDB(env.modDB), enemy = dumpDB(env.enemyDB), skills = skills,
        gemRequirements = gemReqs }
end
return { builds = builds }
"##;
