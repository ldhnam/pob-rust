//! Radius jewel function behaviour, as a test fixture.
//!
//! A radius jewel changes passive tree nodes near it, through a Lua function (`JewelFunc`).
//! PoB's ModCache leaves out `JewelFunc` lines (they hold closures), so this fixture records what
//! PoB's own functions do instead. PoB parses every unique item line and every exact
//! `jewelFuncList` key; each `JewelFunc` it yields runs on fixed synthetic nodes (the way
//! CalcSetup calls them), and the resulting mods are recorded.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    crate::load_exposed_modparser(vm)?;
    let raw: Table = vm.eval("jewel function cases", JEWELFUNCS_LUA)?;
    let fixture = json::table_to_json(&raw)?;
    let cases = fixture["cases"].as_array().map_or(0, Vec::len);
    eprintln!("  jewelfuncs: {cases} jewel lines run on synthetic nodes");
    Ok(vec![(JEWELFUNCS_FIXTURE.into(), fixture)])
}

/// Where the radius jewel function fixture goes (relative to the workspace root).
const JEWELFUNCS_FIXTURE: &str = "crates/pob-modparser/tests/fixtures/jewelfuncs.json";

/// Lua code that builds the jewel function cases. `r##"..."##` is a raw string that may itself
/// contain `"#`.
const JEWELFUNCS_LUA: &str = r##"
local function newModList() local o = new("ModList"); return o:ModList() end
local M = modLib.createMod
local nodeSpecs = {
    { id = 1, type = "Normal", isTattoo = false, mods = {
        M("Str", "BASE", 10, "Tree:1"), M("Dex", "BASE", 20, "Tree:1"), M("Int", "BASE", 10, "Tree:1"),
        M("Life", "INC", 5, "Tree:1"), M("EnergyShield", "INC", 8, "Tree:1"), M("Evasion", "INC", 6, "Tree:1"),
        M("Armour", "INC", 4, "Tree:1"), M("PhysicalDamage", "INC", 10, "Tree:1"), M("ColdDamage", "INC", 4, "Tree:1"),
        M("LightningResist", "BASE", 12, "Tree:1"), M("ElementalResist", "BASE", 6, "Tree:1"), M("Mana", "INC", 5, "Tree:1"),
    } },
    { id = 2, type = "Notable", isTattoo = false, mods = {
        M("Int", "BASE", 30, "Tree:2"), M("Dex", "BASE", 20, "Tree:2"), M("FireResist", "BASE", 15, "Tree:2"),
        M("CritChance", "INC", 20, "Tree:2"), M("ColdResist", "BASE", 10, "Tree:2"),
        M("PhysicalDamage", "INC", 12, "Tree:2", ModFlag.Melee), M("Speed", "INC", 4, "Tree:2", ModFlag.Axe),
    } },
    { id = 3, type = "Keystone", isTattoo = false, mods = { M("Str", "BASE", 40, "Tree:3") } },
    { id = 4, type = "Normal", isTattoo = true, mods = { M("Str", "BASE", 30, "Tree:4"), M("Life", "INC", 6, "Tree:4") } },
}
local function mkNode(spec)
    local ml = newModList()
    for _, m in ipairs(spec.mods) do ml:AddMod(copyTable(m)) end
    return { id = spec.id, type = spec.type, modList = ml, isTattoo = spec.isTattoo }
end
local function modsOf(list)
    local out = {}
    for i, m in ipairs(list) do out[i] = m end
    return out
end
local function numbersOf(data)
    local out = {}
    for k, v in pairs(data) do if type(v) == "number" then out[k] = v end end
    return out
end
local function step(func, node, out, data)
    local ok, err = pcall(func, node, out, data)
    if ok then return { mods = modsOf(out) } end
    return { error = tostring(err) }
end

-- One line per lowercased text: parseMod lowercases, so a unique's line and its jewelFuncList
-- key reach the same function, and some functions keep state between calls (quirk Q17).
local lines, seen = {}, {}
local function add(l)
    if l and l ~= "" and not seen[l:lower()] then seen[l:lower()] = true; lines[#lines + 1] = l end
end
for _, list in pairs(data.uniques) do
    for _, text in ipairs(list) do
        for l in text:gmatch("[^\n]+") do add(l) end
    end
end
-- Pattern keys become sample lines (captures filled in); exact keys are lines already.
for k in pairs(__pobexport_modparser.jewelFuncList) do
    local l = k:gsub("%(%%d%+%)", "12"):gsub("%(%%w%+%)", "fire"):gsub("%(%[%%d%%%.%]%+%)", "0.4")
    l = l:gsub("%%(%p)", "%1"):gsub("(.)%?", "%1")
    add(l)
end
table.sort(lines)

local cases = {}
for _, line in ipairs(lines) do
    local list = modLib.parseMod(line)
    local jf = list and list[1] and list[1].name == "JewelFunc" and list[1].value
    if jf and type(jf.func) == "function" then
        local case = { line = line, type = jf.type, steps = {} }
        if jf.type == "Other" then
            for _, spec in ipairs(nodeSpecs) do
                local node = mkNode(spec)
                local out = newModList()
                out:AddList(node.modList)
                case.steps[#case.steps + 1] = step(jf.func, node, out, { modSource = "Item:1:Jewel" })
            end
        else
            local data = { modSource = "Item:1:Jewel" }
            for _, spec in ipairs(nodeSpecs) do
                local node = mkNode(spec)
                local out = newModList()
                out:AddList(node.modList)
                case.steps[#case.steps + 1] = step(jf.func, node, out, data)
            end
            case.steps[#case.steps + 1] = step(jf.func, nil, newModList(), data)
            case.data = numbersOf(data)
        end
        cases[#cases + 1] = case
    end
end
local specs = {}
for i, spec in ipairs(nodeSpecs) do
    specs[i] = { id = spec.id, type = spec.type, isTattoo = spec.isTattoo, mods = spec.mods }
end
return { nodes = specs, cases = cases }
"##;
