//! `itemLib.applyRange` results: every distinct unique mod line and a sample of affix lines, each
//! at several roll ranges and value scalars (catalyst/magnitude, and the "corrupted" base scalar).

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("applyRange fixture", APPLY_RANGE_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  applyRange fixture: {} lines", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/apply_range.json".into(), v)])
}

const APPLY_RANGE_LUA: &str = r##"
-- Distinct lines with a number, sorted; then a deterministic sample (every 2nd unique line, every
-- 9th affix line) keeps the fixture small.
local function distinct(source)
    local lines, seen = {}, {}
    for _, l in ipairs(source) do
        l = l:gsub("{[^}]*}", "")
        if l:find("%d") and not seen[l] then
            seen[l] = true
            lines[#lines + 1] = l
        end
    end
    table.sort(lines)
    return lines
end
local uniqueLines, affixLines = {}, {}
for _, list in pairs(data.uniques) do
    for _, text in ipairs(list) do
        for l in text:gmatch("[^\n]+") do
            if not l:match("^[%a ]+: ") then uniqueLines[#uniqueLines + 1] = l end
        end
    end
end
for _, mod in pairs(data.itemMods.Item) do
    for _, l in ipairs(mod) do affixLines[#affixLines + 1] = l end
end
local lines, seen = {}, {}
for step, source in pairs({ [2] = distinct(uniqueLines), [9] = distinct(affixLines) }) do
    for i, l in ipairs(source) do
        if i % step == 0 and not seen[l] then
            seen[l] = true
            lines[#lines + 1] = l
        end
    end
end
table.sort(lines)
-- (range, valueScalar, baseValueScalar); a table range gives each "(min-max)" its own roll.
local combos = { { 0 }, { 1 }, { 0.37, 1.2 }, { 0.8, nil, 1.22 }, { { 0.2, 0.9 }, 1.5 } }
local cases = {}
for _, line in ipairs(lines) do
    local out = {}
    for i, c in ipairs(combos) do
        local ok, res = pcall(itemLib.applyRange, line, c[1], c[2], c[3])
        out[i] = ok and res or ("error: " .. tostring(res))
    end
    cases[#cases + 1] = { line = line, out = out }
end
local combosOut = {}
for i, c in ipairs(combos) do
    combosOut[i] = { range = c[1], valueScalar = c[2] or false, baseValueScalar = c[3] or false }
end
return { combos = combosOut, cases = cases }
"##;
