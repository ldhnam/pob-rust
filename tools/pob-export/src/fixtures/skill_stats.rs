//! Every skill's instance stats (`calcLib.buildSkillInstanceStats`) and merged skill mods
//! (`calcs.mergeSkillInstanceMods`) at level 1, level 20 and level 20 with 20% quality.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("skill stats fixture", SKILL_STATS_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  skill stats fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/skill_stats.json.gz".into(), v)])
}

const SKILL_STATS_LUA: &str = r##"
newBuild()
local calcs = build.calcsTab.calcs
local ids = {}
for id in pairs(data.skills) do ids[#ids + 1] = id end
table.sort(ids)
-- Mods come in `pairs` order over the stats (Q27): sort them by a key of their contents.
-- A stable text form of a value (tables with sorted keys), for sort keys.
local function ser(v)
    if type(v) ~= "table" then return tostring(v) end
    local ks = {}
    for k in pairs(v) do ks[#ks + 1] = k end
    table.sort(ks, function(a, b) return tostring(a) < tostring(b) end)
    local parts = {}
    for _, k in ipairs(ks) do parts[#parts + 1] = tostring(k) .. "=" .. ser(v[k]) end
    return "{" .. table.concat(parts, ",") .. "}"
end
local function key(m)
    local tags = {}
    for i = 1, #m do tags[i] = ser(m[i]) end
    local vs = ser(m.value)
    return m.name .. "|" .. tostring(m.type) .. "|" .. vs .. "|" .. tostring(m.flags) .. "|" .. tostring(m.keywordFlags) .. "|" .. table.concat(tags, ";")
end
local cases = {}
for _, id in ipairs(ids) do
    local ge = data.skills[id]
    for _, c in ipairs({ { 1, 0 }, { 20, 0 }, { 20, 20 } }) do
        local inst = { grantedEffect = ge, level = c[1], quality = c[2] }
        local list = new("ModList"):ModList()
        local ok, err = pcall(calcs.mergeSkillInstanceMods, nil, list, inst)
        -- Skills that share a stat map or base mods with another (transfigured gems reuse the
        -- base gem's tables) get whichever skill PoB processed last as the source, which
        -- changes per run (Q30): name this skill instead.
        local mods = {}
        for i, m in ipairs(list) do
            local c = {}
            for k, v in pairs(m) do c[k] = v end
            if type(c.source) == "string" and c.source:match("^Skill:") then c.source = "Skill:" .. id end
            if type(c.value) == "table" and c.value.mod and type(c.value.mod.source) == "string" then
                local v = {}
                for k, x in pairs(c.value) do v[k] = x end
                local inner = {}
                for k, x in pairs(c.value.mod) do inner[k] = x end
                inner.source = "Skill:" .. id
                v.mod = inner
                c.value = v
            end
            mods[i] = c
        end
        table.sort(mods, function(a, b) return key(a) < key(b) end)
        local stats = ok and calcLib.buildSkillInstanceStats(inst, ge) or {}
        cases[#cases + 1] = { id = id, level = c[1], quality = c[2], finalLevel = inst.level,
            stats = stats, mods = mods, error = not ok and tostring(err) or nil }
    end
end
return { cases = cases }
"##;
