//! Mod store conformance cases, as a test fixture.
//!
//! Covers PoB's `MatchKeywordFlags` over many flag pairs, and sequences of `ModList`/`ModDB`
//! operations with the resulting contents, computed by PoB's own classes. `pob-mods` replays the
//! same operations and must get the same result.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("modstore cases", MODSTORE_LUA)?;
    let fixture = json::table_to_json(&raw)?;
    let kw = fixture["keyword_flags"].as_array().map_or(0, Vec::len);
    let ops = fixture["store_ops"].as_array().map_or(0, Vec::len);
    let queries: usize = fixture["queries"]
        .as_array()
        .map_or(0, |q| q.iter().map(|l| l["results"].as_array().map_or(0, Vec::len)).sum());
    let eval = fixture["eval"].as_array().map_or(0, Vec::len);
    let scale = fixture["scale"].as_array().map_or(0, Vec::len);
    eprintln!(
        "  modstore: {kw} keyword flag cases, {ops} store operation cases, {queries} queries, \
         {eval} EvalMod cases, {scale} ScaleAddMod cases"
    );
    Ok(vec![(MODSTORE_FIXTURE.into(), fixture)])
}

/// Where the mod store conformance fixture goes (relative to the workspace root).
const MODSTORE_FIXTURE: &str = "crates/pob-mods/tests/fixtures/modstore.json";

/// Lua code that builds the mod store cases inside PoB's VM. Ops are data (see `pob-mods`
/// `tests/modstore.rs`), so the Rust side can replay them exactly.
const MODSTORE_LUA: &str = r##"
local band, bor = bit.band, bit.bor

-- Keyword flag pairs: none, each flag, adjacent pairs, and the same with MatchAll.
local singles = {}
for name, v in pairs(KeywordFlag) do
    if v ~= KeywordFlag.MatchAll and v ~= 0 then singles[#singles + 1] = v end
end
table.sort(singles)
local values = { 0, KeywordFlag.MatchAll }
for i, v in ipairs(singles) do
    values[#values + 1] = v
    values[#values + 1] = bor(v, KeywordFlag.MatchAll)
    if singles[i + 1] then
        local pair = bor(v, singles[i + 1])
        values[#values + 1] = pair
        values[#values + 1] = bor(pair, KeywordFlag.MatchAll)
    end
end
local kw = {}
for _, q in ipairs(values) do
    for _, m in ipairs(values) do
        kw[#kw + 1] = { q, m, MatchKeywordFlags(q, m) and 1 or 0 }
    end
end

-- Store operation cases.
local function M(name, type, value, source, extra)
    local m = { name = name, type = type, value = value, flags = 0, keywordFlags = 0, source = source }
    for k, v in pairs(extra or {}) do m[k] = v end
    return m
end
local cond = { type = "Condition", var = "LowLife" }
local cases = {
    { name = "db replace once, then again", kind = "ModDB", ops = {
        { op = "add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 20, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 30, "Tree:1") },
    } },
    { name = "list replace twice", kind = "ModList", ops = {
        { op = "add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 20, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 30, "Tree:1") },
    } },
    { name = "replace needs the same source and flags", kind = "ModDB", ops = {
        { op = "add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 20, "Tree:2") },
        { op = "replace", mod = M("Life", "BASE", 30, "Tree:1", { flags = ModFlag.Attack }) },
        { op = "replace", mod = M("Life", "INC", 40, "Tree:1") },
    } },
    { name = "db convert moves buckets", kind = "ModDB", ops = {
        { op = "add", mod = M("Mana", "BASE", 5, "Item:1:Ring") },
        { op = "add", mod = M("Mana", "BASE", 6, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 7, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 8, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 9, "Item:1:Ring") },
    } },
    { name = "list convert", kind = "ModList", ops = {
        { op = "add", mod = M("Mana", "BASE", 5, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 7, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 8, "Item:1:Ring") },
    } },
    { name = "list merge", kind = "ModList", ops = {
        { op = "add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "merge", mod = M("Life", "BASE", 5, "Tree:9") },
        { op = "merge", mod = M("Life", "INC", 3, "Tree:1") },
        { op = "merge", mod = M("Life", "INC", 4, "Tree:2") },
        { op = "merge", mod = M("Life", "BASE", 1, "Tree:1", { flags = ModFlag.Spell }) },
        { op = "merge", mod = M("Life", "FLAG", true, "Tree:1") },
        { op = "merge", mod = M("Life", "OVERRIDE", 1, "Tree:1"), skip = true },
        { op = "merge", mod = M("Life", "MORE", 10, "Tree:1", { [1] = cond }) },
        { op = "merge", mod = M("Life", "MORE", 5, "Tree:1", { [1] = cond }) },
        { op = "merge", mod = M("Life", "MORE", 5, "Tree:1") },
    } },
    { name = "replace falls through to the parent", kind = "ModDB", parent = "ModDB", ops = {
        { op = "parent_add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "add", mod = M("Life", "BASE", 1, "Tree:2") },
        { op = "replace", mod = M("Life", "BASE", 20, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 30, "Tree:3") },
    } },
    { name = "convert falls through to the parent", kind = "ModList", parent = "ModDB", ops = {
        { op = "parent_add", mod = M("Mana", "BASE", 10, "Tree:1") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 20, "Tree:1") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 30, "Tree:1") },
    } },
}

local function dumpMod(m)
    return { name = m.name, type = m.type, value = m.value, flags = m.flags,
        keywordFlags = m.keywordFlags, source = m.source,
        replaced = m.replaced and true or false, converted = m.converted and true or false,
        tagCount = #m }
end
local function dumpStore(store)
    local out = {}
    if store._className == "ModDB" then
        local names = {}
        for name, list in pairs(store.mods) do
            if #list > 0 then names[#names + 1] = name end
        end
        table.sort(names)
        for _, name in ipairs(names) do
            for _, m in ipairs(store.mods[name]) do out[#out + 1] = dumpMod(m) end
        end
    else
        for _, m in ipairs(store) do out[#out + 1] = dumpMod(m) end
    end
    return out
end
local function copy(m)
    local c = {}
    for k, v in pairs(m) do c[k] = v end
    return c
end

for _, case in ipairs(cases) do
    local function make(kind, parentStore)
        local obj = new(kind)
        return obj[kind](obj, parentStore)
    end
    local parent = case.parent and make(case.parent) or nil
    local store = make(case.kind, parent)
    for _, op in ipairs(case.ops) do
        local m = op.mod and copy(op.mod)
        if op.op == "add" then store:AddMod(m)
        elseif op.op == "parent_add" then parent:AddMod(m)
        elseif op.op == "replace" then
            if not store:ReplaceModInternal(m) then store:AddMod(m) end
        elseif op.op == "convert" then
            if not store:ConvertModInternal(op.old, m) then store:AddMod(m) end
        elseif op.op == "merge" then store:MergeMod(m, op.skip)
        else error("unknown op " .. op.op) end
    end
    case.result = dumpStore(store)
    case.parentResult = parent and dumpStore(parent) or nil
end

-- Query cases (T2.4): untagged mods, every query type, a grid of cfgs.
local A, Me, H, Sp = ModFlag.Attack, ModFlag.Melee, ModFlag.Hit, ModFlag.Spell
local KH, KA, KS = KeywordFlag.Hit, KeywordFlag.Attack, KeywordFlag.Spell
local queryMods = {
    M("Life", "BASE", 10, "Tree:1"), M("Life", "BASE", 5.5, "Item:2:Ring"),
    M("Life", "INC", 12, "Tree:3"), M("Life", "MORE", 10, "Tree:4"),
    M("Life", "BASE", 7, "Tree:5", { flags = A }),
    M("Damage", "INC", 20, "Tree:6", { flags = A }),
    M("Damage", "INC", 15, "Item:1:Sword", { flags = bor(A, Me) }),
    M("Damage", "INC", 30, "Tree:7", { keywordFlags = KH }),
    M("Damage", "INC", 25, "Tree:8", { keywordFlags = bor(KA, KS) }),
    M("Damage", "INC", 40, "Tree:9", { keywordFlags = bor(KA, KS, KeywordFlag.MatchAll) }),
    M("Damage", "MORE", 33.333, "Tree:10"), M("Damage", "MORE", -7, "Item:3:Gloves"),
    M("Damage", "MORE", 10, "Tree:11", { flags = Sp }),
    M("SupportManaMultiplier", "MORE", 15.5, "Skill:Support1"),
    M("SupportManaMultiplier", "MORE", 23.33, "Skill:Support2"),
    M("CritChance", "BASE", 0.33, "Tree:12"),
    M("Condition:Onslaught", "FLAG", true, "Config"), M("Condition:Fortified", "FLAG", false, "Config"),
    M("Condition:Leeching", "FLAG", true, "Tree:13", { flags = A }),
    M("Multiplier:Rage", "BASE", 10, "Tree:14"), M("Multiplier:Rage", "BASE", 5, "Item:4:Belt"),
    M("Multiplier:Frenzy", "OVERRIDE", 0, "Config"),
    M("Speed", "OVERRIDE", 0, "Config", { flags = A }), M("Speed", "OVERRIDE", 50, "Tree:15"),
    M("Cap", "MAX", -5, "Tree:16"), M("Cap", "MAX", 0, "Tree:17"), M("Cap", "MAX", 3, "Tree:18"),
    M("Cap", "MAX", 7, "Tree:19", { flags = A }),
    M("NegCap", "MAX", -5, "Tree:20"), M("NegCap", "MAX", -1, "Tree:21"),
    M("Floor", "MIN", 4, "Tree:22"), M("Floor", "MIN", -2, "Tree:23", { flags = A }), M("Floor", "MIN", 9, "Tree:24"),
    M("Keystone", "LIST", "Resolute Technique", "Tree:25"), M("Keystone", "LIST", "Iron Reflexes", "Item:5:Armour"),
    M("Chance", "CHANCE", 0.25, "Tree:26"), M("Chance", "CHANCE", 0.5, "Tree:27", { flags = A }),
    M("Zero", "BASE", 0, "Tree:28"), M("Zero", "OVERRIDE", 0, "Tree:29"),
}
local cfgs = {
    false,
    { flags = A }, { flags = bor(A, Me, H) }, { flags = Sp },
    { keywordFlags = KH }, { keywordFlags = KA }, { keywordFlags = bor(KA, KS) },
    { flags = bor(A, Me), keywordFlags = bor(KH, KA) },
    { source = "Tree" }, { source = "Item" }, { source = "Skill" }, { flags = A, source = "Item" },
}
local calls = {
    { fn = "Sum", type = "BASE", names = { "Life" } }, { fn = "Sum", type = "INC", names = { "Life", "Damage" } },
    { fn = "Sum", type = "BASE", names = { "CritChance", "Zero", "Missing" } },
    { fn = "Sum", type = "CHANCE", names = { "Chance" } },
    { fn = "More", names = { "Damage" } }, { fn = "More", names = { "Life", "Damage" } },
    { fn = "More", names = { "SupportManaMultiplier" } },
    { fn = "More", names = { "SupportManaMultiplier", "Damage" } }, { fn = "More", names = { "Damage", "SupportManaMultiplier" } },
    { fn = "Flag", names = { "Condition:Onslaught" } }, { fn = "Flag", names = { "Condition:Fortified" } },
    { fn = "Flag", names = { "Condition:Leeching" } }, { fn = "Flag", names = { "Condition:Fortified", "Condition:Leeching" } },
    { fn = "Override", names = { "Speed" } }, { fn = "Override", names = { "Multiplier:Frenzy" } }, { fn = "Override", names = { "Missing" } },
    { fn = "List", names = { "Keystone" } },
    { fn = "Tabulate", type = "INC", names = { "Damage" } }, { fn = "Tabulate", names = { "Zero", "Life" } },
    { fn = "Max", names = { "Cap" } }, { fn = "Max", names = { "NegCap" } }, { fn = "Min", names = { "Floor" } },
    { fn = "HasMod", type = "BASE", names = { "Life" } }, { fn = "HasMod", type = "FLAG", names = { "Condition:Leeching" } },
    { fn = "GetCondition", var = "Onslaught" }, { fn = "GetCondition", var = "Fortified" }, { fn = "GetCondition", var = "Leeching" },
    { fn = "GetCondition", var = "SetOnStore" }, { fn = "GetCondition", var = "SetOnParent" },
    { fn = "GetMultiplier", var = "Rage" }, { fn = "GetMultiplier", var = "Frenzy" }, { fn = "GetMultiplier", var = "Stored" },
}
local layouts = {
    { name = "db", kind = "ModDB" },
    { name = "list", kind = "ModList" },
    { name = "db with db parent", kind = "ModDB", parent = "ModDB" },
    { name = "list with db parent", kind = "ModList", parent = "ModDB" },
}

local function tabRows(rows)
    local out = {}
    for _, r in ipairs(rows) do out[#out + 1] = { value = r.value, name = r.mod.name, source = r.mod.source } end
    return out
end
local queries = {}
for _, layout in ipairs(layouts) do
    local parent = layout.parent and (function() local o = new(layout.parent); return o[layout.parent](o) end)() or nil
    local store = new(layout.kind)
    store = store[layout.kind](store, parent)
    -- With a parent, odd mods go to the parent.
    for i, m in ipairs(queryMods) do
        if parent and i % 2 == 1 then parent:AddMod(copy(m)) else store:AddMod(copy(m)) end
    end
    store.conditions["SetOnStore"] = true
    store.multipliers["Stored"] = 3
    if parent then
        parent.conditions["SetOnParent"] = true
        parent.multipliers["Stored"] = 4
    end
    local results = {}
    for ci, cfg in ipairs(cfgs) do
        local c = cfg or nil
        for _, call in ipairs(calls) do
            local r
            local names = call.names and { unpack(call.names) }
            if call.fn == "Sum" then r = store:Sum(call.type, c, unpack(names))
            elseif call.fn == "More" then r = store:More(c, unpack(names))
            elseif call.fn == "Flag" then r = store:Flag(c, unpack(names)) or false
            elseif call.fn == "Override" then r = store:Override(c, unpack(names))
            elseif call.fn == "List" then r = store:List(c, unpack(names))
            elseif call.fn == "Tabulate" then r = tabRows(store:Tabulate(call.type, c, unpack(names)))
            elseif call.fn == "Max" then r = store:Max(c, unpack(names))
            elseif call.fn == "Min" then r = store:Min(c, unpack(names))
            elseif call.fn == "HasMod" then
                -- ModList has no HasModInternal upstream; only ask ModDB chains.
                if layout.kind == "ModDB" and (not parent or layout.parent == "ModDB") then
                    r = store:HasMod(call.type, c, unpack(names))
                else
                    r = "skip"
                end
            elseif call.fn == "GetCondition" then r = store:GetCondition(call.var, c) or false
            elseif call.fn == "GetMultiplier" then r = store:GetMultiplier(call.var, c)
            end
            results[#results + 1] = { cfg = ci, call = call, result = r == nil and "nil" or r }
        end
    end
    queries[#queries + 1] = { name = layout.name, kind = layout.kind, parent = layout.parent, results = results }
end

-- EvalMod cases (T2.5): one tagged mod (plus helpers) in a player ModDB, evaluated by
-- Tabulate(nil) or Sum under a cfg. `cfg` is a spec converted below so the Rust side can
-- rebuild it.
local function T(t) return t end
local evalCases = {
    -- Multiplier
    { name = "Multiplier var", mod = M("Damage", "INC", 5, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage" } }), multipliers = { Rage = 7 } },
    { name = "Multiplier var + mod", mod = M("Damage", "INC", 5, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage" } }), multipliers = { Rage = 3 }, extra = { M("Multiplier:Rage", "BASE", 4, "Tree:2") } },
    { name = "Multiplier div floor", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", div = 4 } }), multipliers = { Rage = 11 } },
    { name = "Multiplier noFloor", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", div = 4, noFloor = true } }), multipliers = { Rage = 11 } },
    { name = "Multiplier limit", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", limit = 5 } }), multipliers = { Rage = 11 } },
    { name = "Multiplier limitTotal", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", limit = 15, limitTotal = true } }), multipliers = { Rage = 11 } },
    { name = "Multiplier limitNegTotal", mod = M("Damage", "INC", -2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", limit = -15, limitNegTotal = true } }), multipliers = { Rage = 11 } },
    { name = "Multiplier base and varList", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", varList = { "Rage", "Frenzy" }, base = 10 } }), multipliers = { Rage = 2, Frenzy = 3 } },
    { name = "Multiplier divVar limitVar", mod = M("Damage", "INC", 1, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", divVar = "Div", limitVar = "Cap" } }), multipliers = { Rage = 20, Div = 3, Cap = 4 } },
    { name = "Multiplier limitStat", mod = M("Damage", "INC", 1, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", limitStat = "Cap" } }), multipliers = { Rage = 20 }, output = { Cap = 6 } },
    { name = "Multiplier invert", mod = M("Damage", "MORE", 12, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", invert = true } }), multipliers = { Rage = 4 } },
    { name = "Multiplier enemy actor", mod = M("Damage", "INC", 3, "Tree:1", { [1] = T{ type = "Multiplier", var = "Debuff", actor = "enemy" } }), enemy = { multipliers = { Debuff = 5 } } },
    { name = "Multiplier missing actor", mod = M("Damage", "INC", 3, "Tree:1", { [1] = T{ type = "Multiplier", var = "Debuff", actor = "enemy" } }) },
    { name = "Multiplier nested mod value", mod = M("MinionModifier", "LIST", { mod = M("Damage", "INC", 4, "Tree:9") }, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage" } }), multipliers = { Rage = 3 }, list = true },
    -- MultiplierThreshold
    { name = "MultiplierThreshold below", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", var = "Rage", threshold = 5 } }), multipliers = { Rage = 4 } },
    { name = "MultiplierThreshold reached", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", var = "Rage", threshold = 5 } }), multipliers = { Rage = 5 } },
    { name = "MultiplierThreshold upper", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", var = "Rage", threshold = 5, upper = true } }), multipliers = { Rage = 6 } },
    { name = "MultiplierThreshold equals", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", var = "Rage", threshold = 5, equals = true } }), multipliers = { Rage = 7 } },
    { name = "MultiplierThreshold thresholdVar", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", varList = { "A", "B" }, thresholdVar = "Need" } }), multipliers = { A = 2, B = 2, Need = 4 } },
    -- PerStat / PercentStat / StatThreshold
    { name = "PerStat", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PerStat", stat = "Str", div = 10 } }), output = { Str = 127 } },
    { name = "PerStat statList limit", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PerStat", statList = { "Str", "Dex" }, div = 10, limit = 15 } }), output = { Str = 127, Dex = 88 } },
    { name = "PerStat skillStats fallback", mod = M("Life", "BASE", 2, "Tree:1", { [1] = T{ type = "PerStat", stat = "Charges" } }), cfg = { skillStats = { Charges = 3 } } },
    { name = "PerStat enemy", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PerStat", stat = "Armour", div = 100, actor = "enemy" } }), enemy = { output = { Armour = 1234 } } },
    { name = "PercentStat", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PercentStat", stat = "Mana", percent = 15 } }), output = { Mana = 1001 } },
    { name = "PercentStat floor limitTotal", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PercentStat", stat = "Mana", percent = 15, floor = true, limit = 100, limitTotal = true } }), output = { Mana = 1001 } },
    { name = "StatThreshold met", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "StatThreshold", stat = "Str", threshold = 100 } }), output = { Str = 150 } },
    { name = "StatThreshold failed", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "StatThreshold", stat = "Str", threshold = 200 } }), output = { Str = 150 } },
    { name = "StatThreshold upper thresholdStat percent", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "StatThreshold", stat = "Str", thresholdStat = "Dex", thresholdPercent = 50, upper = true } }), output = { Str = 60, Dex = 100 } },
    -- Distance
    { name = "DistanceRamp near", mod = M("Damage", "MORE", 30, "Tree:1", { [1] = T{ type = "DistanceRamp", ramp = { { 10, 1 }, { 70, 0 } } } }), cfg = { skillDist = 5 } },
    { name = "DistanceRamp middle", mod = M("Damage", "MORE", 30, "Tree:1", { [1] = T{ type = "DistanceRamp", ramp = { { 10, 1 }, { 70, 0 } } } }), cfg = { skillDist = 25 } },
    { name = "DistanceRamp no distance", mod = M("Damage", "MORE", 30, "Tree:1", { [1] = T{ type = "DistanceRamp", ramp = { { 10, 1 }, { 70, 0 } } } }), cfg = {} },
    { name = "MeleeProximity close", mod = M("Damage", "MORE", 20, "Tree:1", { [1] = T{ type = "MeleeProximity", ramp = { 1, 0 } } }), cfg = { skillDist = 10 } },
    { name = "MeleeProximity mid", mod = M("Damage", "MORE", 20, "Tree:1", { [1] = T{ type = "MeleeProximity", ramp = { 1, 0 } } }), cfg = { skillDist = 25 } },
    { name = "MeleeProximity gap", mod = M("Damage", "MORE", 20, "Tree:1", { [1] = T{ type = "MeleeProximity", ramp = { 1, 0 } } }), cfg = { skillDist = 15.5 } },
    { name = "MeleeProximity far", mod = M("Damage", "MORE", 20, "Tree:1", { [1] = T{ type = "MeleeProximity", ramp = { 1, 0 } } }), cfg = { skillDist = 45 } },
    -- Limit
    { name = "Limit", mod = M("Damage", "INC", 50, "Tree:1", { [1] = T{ type = "Limit", limit = 30 } }) },
    { name = "Limit limitVar", mod = M("Damage", "INC", 50, "Tree:1", { [1] = T{ type = "Limit", limitVar = "Cap" } }), multipliers = { Cap = 12 } },
    -- Condition / ActorCondition
    { name = "Condition set", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "LowLife" } }), conditions = { LowLife = true } },
    { name = "Condition unset", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "LowLife" } }) },
    { name = "Condition neg", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "LowLife", neg = true } }) },
    { name = "Condition flag mod", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "Onslaught" } }), extra = { M("Condition:Onslaught", "FLAG", true, "Config") } },
    { name = "Condition skillCond", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "Channelling" } }), cfg = { skillCond = { Channelling = true } } },
    { name = "Condition varList", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", varList = { "A", "B" } } }), conditions = { B = true } },
    { name = "Condition Varunastra added", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "UsingSword", neg = true } }), weaponAdded = { UsingSword = true }, conditions = { UsingSword = true } },
    { name = "Condition Varunastra not added", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "UsingAxe", neg = true } }), weaponAdded = { UsingAxe = false } },
    { name = "ActorCondition enemy", mod = M("Damage", "INC", 20, "Tree:1", { [1] = T{ type = "ActorCondition", actor = "enemy", var = "Shocked" } }), enemy = { conditions = { Shocked = true } } },
    { name = "ActorCondition enemy unset", mod = M("Damage", "INC", 20, "Tree:1", { [1] = T{ type = "ActorCondition", actor = "enemy", var = "Shocked" } }), enemy = {} },
    { name = "ActorCondition no var, cfg actor", mod = M("Damage", "INC", 20, "Tree:1", { [1] = T{ type = "ActorCondition", actor = "enemy" } }), cfg = { actor = "enemy" } },
    { name = "ActorCondition missing actor neg", mod = M("Damage", "INC", 20, "Tree:1", { [1] = T{ type = "ActorCondition", actor = "minion", var = "X", neg = true } }) },
    -- ItemCondition
    { name = "ItemCondition rarity", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "body armour", rarityCond = "UNIQUE" } }), items = { ["Body Armour"] = { name = "Kaom's Heart", rarity = "UNIQUE", type = "Body Armour", lines = { "+500 to maximum life" } } } },
    { name = "ItemCondition search", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "helmet", searchCond = "fire" } }), items = { Helmet = { name = "X", rarity = "RARE", type = "Helmet", lines = { "+30% to fire resistance" } } } },
    { name = "ItemCondition corrupted neg", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "ring 1", corruptedCond = true, neg = true } }), items = { ["Ring 1"] = { name = "R", rarity = "RARE", type = "Ring", corrupted = false, lines = {} } } },
    { name = "ItemCondition empty slot", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "gloves", rarityCond = "RARE" } }), items = {} },
    { name = "ItemCondition bothSlots name", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "ring", bothSlots = true, nameCond = "Ventor's Gamble" } }), items = { ["Ring 1"] = { name = "Ventor's Gamble", rarity = "UNIQUE", type = "Ring", lines = {} }, ["Ring 2"] = { name = "Ventor's Gamble", rarity = "UNIQUE", type = "Ring", lines = {} } } },
    -- SocketedIn
    { name = "SocketedIn slot", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet" } }), cfg = { slotName = "Helmet" } },
    { name = "SocketedIn other slot", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet" } }), cfg = { slotName = "Gloves" } },
    { name = "SocketedIn keyword", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet", keyword = "aoe" } }), cfg = { slotName = "Helmet", skillGem = { name = "Fireball", tags = { "fire", "area", "spell" } } } },
    { name = "SocketedIn colour", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet", socketColor = "R" } }), cfg = { slotName = "Helmet", socketColor = "G" } },
    { name = "SocketedIn all red", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet", socketColor = "R", sockets = "all" } }), cfg = { slotName = "Helmet", strengthGems = 3, dexterityGems = 0, intelligenceGems = 0 } },
    { name = "SocketedIn socket list", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet", sockets = { 1, 2 } } }), cfg = { slotName = "Helmet", socketNum = 3 } },
    { name = "SocketedIn no cfg", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet" } }) },
    -- Skill tags
    { name = "SkillName", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillName", skillName = "Fireball" } }), cfg = { skillName = "fireball" } },
    { name = "SkillName list neg", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillName", skillNameList = { "Frostbolt", "Arc" }, neg = true } }), cfg = { skillName = "Fireball" } },
    { name = "SkillName summon", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillName", skillName = "Raise Zombie", summonSkill = true } }), cfg = { skillName = "Slam", summonSkillName = "Raise Zombie" } },
    { name = "SkillId", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillId", skillId = "Fireball" } }), cfg = { skillId = "Fireball" } },
    { name = "SkillId other", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillId", skillId = "Fireball" } }), cfg = { skillId = "Arc" } },
    { name = "SkillPart", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillPart", skillPart = 2 } }), cfg = { skillPart = 2 } },
    { name = "SkillPart nil equals nil", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillPart", neg = true } }), cfg = {} },
    { name = "SkillType", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillType", skillType = SkillType.Spell } }), cfg = { skillTypes = { SkillType.Spell, SkillType.Area } } },
    { name = "SkillType list neg", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillType", skillTypeList = { SkillType.Attack, SkillType.Totem }, neg = true } }), cfg = { skillTypes = { SkillType.Spell } } },
    { name = "BaseFlag", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "BaseFlag", baseFlag = "spell" } }), cfg = { baseFlags = { "spell", "area" } } },
    { name = "SlotName", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SlotName", slotName = "Weapon 1" } }), cfg = { slotName = "Weapon 1" } },
    { name = "SlotName list neg", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SlotName", slotNameList = { "Ring 1", "Ring 2" }, neg = true } }), cfg = { slotName = "Ring 1" } },
    { name = "ModFlagOr", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "ModFlagOr", modFlags = bor(ModFlag.Attack, ModFlag.Spell) } }), cfg = { flags = ModFlag.Spell } },
    { name = "ModFlagOr miss", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "ModFlagOr", modFlags = ModFlag.Attack } }), cfg = { flags = ModFlag.Spell } },
    { name = "KeywordFlagAnd", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "KeywordFlagAnd", keywordFlags = bor(KeywordFlag.Hit, KeywordFlag.Attack) } }), cfg = { keywordFlags = bor(KeywordFlag.Hit, KeywordFlag.Attack, KeywordFlag.Spell) } },
    { name = "KeywordFlagAnd partial", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "KeywordFlagAnd", keywordFlags = bor(KeywordFlag.Hit, KeywordFlag.Attack) } }), cfg = { keywordFlags = KeywordFlag.Hit } },
    { name = "MonsterTag", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "MonsterTag", monsterTag = "Undead" } }), monsterTags = { "undead", "skeleton" } },
    { name = "MonsterTag not minion", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "MonsterTag", monsterTag = "Undead" } }) },
    { name = "Global tag is ignored", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "Global" } }) },
    -- Global limits: ModDB Sum shares a running total per key.
    { name = "global limit shared", mod = M("Damage", "MORE", 60, "Tree:1", { [1] = T{ type = "Multiplier", var = "One", globalLimit = 100, globalLimitKey = "Cap" } }),
        extra = { M("Damage", "MORE", 70, "Tree:2", { [1] = T{ type = "Multiplier", var = "One", globalLimit = 100, globalLimitKey = "Cap" } }) }, multipliers = { One = 1 }, sum = "MORE" },
    { name = "global limit list store", mod = M("Damage", "INC", 60, "Tree:1", { [1] = T{ type = "Multiplier", var = "One", globalLimit = 100, globalLimitKey = "Cap" } }),
        extra = { M("Damage", "INC", 70, "Tree:2", { [1] = T{ type = "Multiplier", var = "One", globalLimit = 100, globalLimitKey = "Cap" } }) }, multipliers = { One = 1 }, sum = "INC", kind = "ModList" },
    -- Several tags: all must pass, scalings apply in order.
    { name = "two tags", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Condition", var = "LowLife" }, [2] = T{ type = "Multiplier", var = "Rage", limit = 10 } }), conditions = { LowLife = true }, multipliers = { Rage = 25 } },
}

local function makeCfg(spec)
    if spec == nil then return nil end
    local c = {}
    for k, v in pairs(spec) do c[k] = v end
    if spec.skillTypes then
        c.skillTypes = {}
        for _, t in ipairs(spec.skillTypes) do c.skillTypes[t] = true end
    end
    if spec.skillId or spec.baseFlagsInEffect then
        c.skillGrantedEffect = { id = spec.skillId }
    end
    if spec.baseFlags then
        c.baseFlags = {}
        for _, f in ipairs(spec.baseFlags) do c.baseFlags[f] = true end
    end
    if spec.skillGem then
        c.skillGem = { name = spec.skillGem.name, tags = {} }
        for _, t in ipairs(spec.skillGem.tags) do c.skillGem.tags[t] = true end
    end
    return c
end

local function makeItem(spec)
    local item = { name = spec.name, rarity = spec.rarity, type = spec.type, corrupted = spec.corrupted, shaper = spec.shaper, elder = spec.elder }
    function item:FindModifierSubstring(sub, slot)
        for _, line in ipairs(spec.lines or {}) do
            if line:lower():find(sub, 1, true) then return true end
        end
        return false
    end
    return item
end

local evalResults = {}
for _, case in ipairs(evalCases) do
    local kind = case.kind or "ModDB"
    local store = new(kind)
    store = store[kind](store)
    local player = { output = case.output or {}, modDB = store }
    store.actor = player
    for k, v in pairs(case.conditions or {}) do store.conditions[k] = v end
    for k, v in pairs(case.multipliers or {}) do store.multipliers[k] = v end
    if case.enemy then
        local edb = new("ModDB"); edb = edb:ModDB()
        local enemy = { output = case.enemy.output or {}, modDB = edb, player = player }
        edb.actor = enemy
        for k, v in pairs(case.enemy.conditions or {}) do edb.conditions[k] = v end
        for k, v in pairs(case.enemy.multipliers or {}) do edb.multipliers[k] = v end
        player.enemy = enemy
    end
    if case.weaponAdded then
        player.weaponData1 = { countsAsAll1H = true }
        for k, v in pairs(case.weaponAdded) do player.weaponData1["Added" .. k] = v end
    end
    if case.items then
        player.itemList = {}
        for slot, spec in pairs(case.items) do player.itemList[slot] = makeItem(spec) end
    end
    if case.monsterTags then player.minionData = { monsterTags = case.monsterTags } end
    store:AddMod(copy(case.mod))
    for _, m in ipairs(case.extra or {}) do store:AddMod(copy(m)) end
    local cfg = makeCfg(case.cfg)
    local result
    if case.sum then
        result = case.sum == "MORE" and store:More(cfg, case.mod.name) or store:Sum(case.sum, cfg, case.mod.name)
    else
        result = {}
        for _, row in ipairs(store:Tabulate(nil, cfg, case.mod.name)) do
            local v = row.value
            if type(v) == "table" then v = v.mod and v.mod.value or v.value end
            result[#result + 1] = { value = v, source = row.mod.source }
        end
    end
    case.result = result
    evalResults[#evalResults + 1] = case
end

-- ScaleAddMod cases.
local scaleCases = {
    { name = "integer value halves and truncates", mod = M("Life", "BASE", 7, "Tree:1"), scale = 0.5 },
    { name = "non-integer keeps 1 digit", mod = M("Life", "BASE", 5.5, "Tree:1"), scale = 1.3 },
    { name = "high precision mod", mod = M("CritChance", "BASE", 0.5, "Tree:1"), scale = 1.37 },
    { name = "negative truncates toward zero", mod = M("Life", "BASE", -7, "Tree:1"), scale = 0.5 },
    { name = "scale 1 unchanged", mod = M("Life", "BASE", 7.77, "Tree:1"), scale = 1 },
    { name = "unscalable", mod = M("Life", "BASE", 7, "Tree:1", { [1] = T{ type = "GlobalEffect", effectType = "Buff", unscalable = true } }), scale = 2.5 },
    { name = "nested mod", mod = M("MinionModifier", "LIST", { mod = M("Damage", "INC", 15, "Tree:9") }, "Tree:1"), scale = 1.5 },
    { name = "keyOfScaledMod value", mod = M("GemProperty", "LIST", { keyword = "aura", key = "level", value = 3, keyOfScaledMod = "value" }, "Tree:1"), scale = 1.5 },
    { name = "replace drops when nothing matches", mod = M("Life", "BASE", 7, "Tree:1"), scale = 2, replace = true },
    { name = "replace matching", mod = M("Life", "BASE", 7, "Tree:1"), scale = 2, replace = true, existing = M("Life", "BASE", 100, "Tree:1") },
}
local function dumpValue(v)
    if type(v) == "table" then return v.mod and { modValue = v.mod.value } or { value = v.value } end
    return v
end
for _, case in ipairs(scaleCases) do
    local db = new("ModDB"); db = db:ModDB()
    if case.existing then db:AddMod(copy(case.existing)) end
    db:ScaleAddMod(copy(case.mod), case.scale, case.replace)
    local out = {}
    for _, m in ipairs(db.mods[case.mod.name] or {}) do out[#out + 1] = { value = dumpValue(m.value), source = m.source } end
    case.result = out
end

return { keyword_flags = kw, store_ops = cases, query_mods = queryMods, query_cfgs = cfgs, queries = queries,
    eval = evalResults, scale = scaleCases }
"##;
