//! Transpiles ModParser's Lua function entries to Rust.
//!
//! ModParser is the Path of Building (PoB) module that turns mod text into mods. Many of its
//! lookup-table entries are Lua functions rather than plain data; this module translates them.
//! The pipeline:
//! 1. [`collect`] asks the running Lua VM, for each function entry, where its source is
//!    (`debug.getinfo`: first and last line) and what it captured (`debug.getupvalue`). A
//!    captured outer variable is called an *upvalue* in Lua.
//! 2. `parse_at` finds that source in `ModParser.lua` and parses it with [`parser`] into the
//!    syntax tree in [`ast`].
//! 3. [`emit`] turns the tree into Rust text that calls `pob_modparser::lua_rt`.
//! 4. [`render`] writes all functions plus an index table (`ENTRIES`) into `functions.rs`.
//!
//! Entries made in a loop share their source; their captured values (e.g. a skill name) become
//! per-entry constants, so one Rust function serves them all. Captured functions defined in
//! ModParser (e.g. the closures `getSimpleConv` returns) are transpiled too. An entry using
//! something the generator can't translate becomes a stub that records the reason, and the Rust
//! mod parser keeps reporting it as unported.

pub mod ast;
pub mod emit;
pub mod parser;

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};
use serde_json::Value as Json;

use emit::{BUILTINS, Constants, DataValues, MODULE_TABLES, Upvalue};

/// Where generated functions go, relative to the workspace root.
pub const FUNCTIONS_PATH: &str = "crates/pob-modparser/src/generated/functions.rs";

/// A function's source span and captures, as reported by the Lua VM.
#[derive(Debug, Clone)]
struct FnMeta {
    /// First and last line of the function in `ModParser.lua` (1-based).
    first: usize,
    last: usize,
    nparams: usize,
    upvalues: Vec<UpMeta>,
}

/// One captured variable (upvalue) of a function.
#[derive(Debug, Clone)]
struct UpMeta {
    name: String,
    /// The Lua type name: `"string"`, `"table"`, `"function"`, ...
    kind: String,
    /// The value as JSON, when it is plain data.
    value: Option<Json>,
    /// A captured function defined in ModParser.lua.
    func: Option<Box<FnMeta>>,
    /// A captured array of ModParser functions.
    list: Option<Vec<FnMeta>>,
}

impl FnMeta {
    /// Identifies functions that can share generated code.
    ///
    /// Two functions match when they have the same source span, parameter count and upvalue
    /// names and kinds (recursively for captured functions); only the upvalue values differ.
    fn shape_key(&self) -> String {
        let mut k = format!("{}:{}:{}|", self.first, self.last, self.nparams);
        for u in &self.upvalues {
            k.push_str(&format!("{}:{}", u.name, u.kind));
            if let Some(f) = &u.func {
                k.push_str(&format!("({})", f.shape_key()));
            }
            if let Some(l) = &u.list {
                for f in l {
                    k.push_str(&format!("[{}]", f.shape_key()));
                }
            }
            k.push(',');
        }
        k
    }
}

/// One function entry of a ModParser table.
struct Entry {
    /// The table it belongs to, e.g. `specialModList`.
    table: String,
    /// Its key in that table: the text pattern it handles.
    key: String,
    /// Jewel function type (`Other`, `Self`, ...), empty for other tables.
    kind: String,
    func: FnMeta,
}

/// Lua code that walks the exposed ModParser tables and returns metadata for every function entry.
///
/// It follows captured functions and arrays of functions up to 4 levels deep, and skips
/// functions the Rust runtime provides itself (`__pobexport_builtins`).
const COLLECT_LUA: &str = r#"
local builtin = {}
for _, n in ipairs(__pobexport_builtins) do builtin[n] = true end
local function hasFunction(v, depth)
    if type(v) == "function" then return true end
    if type(v) == "table" and depth < 20 then
        for _, x in pairs(v) do if hasFunction(x, depth + 1) then return true end end
    end
    return false
end
local function meta(f, depth)
    local info = debug.getinfo(f, "Su")
    if info.what ~= "Lua" or info.source ~= __pobexport_source then return nil end
    local m = { first = info.linedefined, last = info.lastlinedefined, nparams = info.nparams, upvalues = {} }
    local i = 1
    while true do
        local name, val = debug.getupvalue(f, i)
        if not name then break end
        local kind = type(val)
        local e = { name = name, kind = kind }
        if kind == "table" then
            if not hasFunction(val, 0) then
                e.value = val
            elseif depth < 4 then
                -- An array of functions (e.g. a threshold line's list of funcs).
                local list, ok = {}, true
                for idx, x in ipairs(val) do
                    local m = type(x) == "function" and meta(x, depth + 1)
                    if not m then ok = false; break end
                    list[idx] = m
                end
                if ok and #list > 0 then e.list = list end
            end
        elseif kind == "function" then
            if not builtin[name] and depth < 4 then e.fn = meta(val, depth + 1) end
        elseif kind ~= "nil" then
            e.value = val
        end
        m.upvalues[i] = e
        i = i + 1
    end
    return m
end
__pobexport_meta = meta
"#;

/// The ModParser table entries that are functions.
const MODPARSER_ENTRIES_LUA: &str = r#"
local meta = __pobexport_meta
local out = {}
for _, tname in ipairs({ "specialModList", "modTagList", "preFlagList" }) do
    for k, v in pairs(__pobexport_modparser[tname]) do
        if type(v) == "function" then
            out[#out + 1] = { table = tname, key = k, kind = "", fn = meta(v, 0) }
        end
    end
end
for k, v in pairs(__pobexport_modparser.jewelFuncList) do
    if type(v) == "table" and type(v.func) == "function" then
        out[#out + 1] = { table = "jewelFuncList", key = k, kind = v.type, fn = meta(v.func, 0) }
    end
end
return out
"#;

/// Converts one Lua metadata table from `COLLECT_LUA` into an [`FnMeta`], recursing into captured
/// functions.
fn read_fn(t: &Table) -> Result<FnMeta> {
    let mut upvalues = Vec::new();
    let ups: Table = t.get("upvalues")?;
    for u in ups.sequence_values::<Table>() {
        let u = u?;
        let value: Option<Json> = match u.get::<mlua::Value>("value")? {
            mlua::Value::Nil => None,
            mlua::Value::Table(t) => Some(json::table_to_json(&t)?),
            mlua::Value::String(s) => Some(Json::String(s.to_str()?.to_string())),
            mlua::Value::Boolean(b) => Some(Json::Bool(b)),
            mlua::Value::Integer(i) => Some(Json::from(i)),
            mlua::Value::Number(n) => {
                Some(serde_json::Number::from_f64(n).map_or(Json::Null, Json::Number))
            }
            _ => None,
        };
        let func = match u.get::<mlua::Value>("fn")? {
            mlua::Value::Table(f) => Some(Box::new(read_fn(&f)?)),
            _ => None,
        };
        let list = match u.get::<mlua::Value>("list")? {
            mlua::Value::Table(l) => Some(
                l.sequence_values::<Table>().map(|f| read_fn(&f?)).collect::<Result<Vec<_>>>()?,
            ),
            _ => None,
        };
        upvalues.push(UpMeta { name: u.get("name")?, kind: u.get("kind")?, value, func, list });
    }
    Ok(FnMeta {
        first: t.get("first")?,
        last: t.get("last")?,
        nparams: t.get("nparams")?,
        upvalues,
    })
}

/// The config options' `apply` functions, keyed by option name; `kind` holds the option's
/// position in PoB's list (1-based), since names can repeat.
const CONFIG_ENTRIES_LUA: &str = r#"
local meta = __pobexport_meta
local out = {}
for i, v in ipairs(require("Modules.ConfigOptions")) do
    if type(v.apply) == "function" then
        out[#out + 1] = { table = "config", key = v.var, kind = tostring(i), fn = meta(v.apply, 0) }
    end
end
return out
"#;

/// The map affixes' `apply` functions (`Data/ModMap.lua`), by affix name, sorted.
const MAP_AFFIX_ENTRIES_LUA: &str = r#"
local meta = __pobexport_meta
local names = {}
for name, v in pairs(data.mapMods.AffixData) do
    if type(v.apply) == "function" then names[#names + 1] = name end
end
table.sort(names)
local out = {}
for i, name in ipairs(names) do
    out[#out + 1] = { table = "mapAffix", key = name, kind = tostring(i), fn = meta(data.mapMods.AffixData[name].apply, 0) }
end
return out
"#;

/// Collects function entry metadata from the VM. `source` is the Lua chunk name of the file
/// the functions must come from (e.g. `@Modules/ModParser.lua`), and `entries_lua` the script
/// that lists them.
fn collect(vm: &UpstreamVm, source: &str, entries_lua: &str) -> Result<Vec<Entry>> {
    let builtins = vm.lua().create_sequence_from(BUILTINS.iter().copied())?;
    vm.lua().globals().set("__pobexport_builtins", builtins)?;
    vm.lua().globals().set("__pobexport_source", source)?;
    vm.eval::<mlua::Value>("function metadata helpers", COLLECT_LUA)?;
    let raw: Table = vm.eval("function entry metadata", entries_lua)?;
    let mut entries = Vec::new();
    for e in raw.sequence_values::<Table>() {
        let e = e?;
        let f: Option<Table> = e.get("fn")?;
        let Some(f) = f else { continue };
        entries.push(Entry {
            table: e.get("table")?,
            key: e.get("key")?,
            kind: e.get("kind")?,
            func: read_fn(&f)?,
        });
    }
    Ok(entries)
}

/// Finds and parses the function defined on lines `first..=last` with `nparams` parameters.
///
/// The first line may hold more than one `function` keyword, so each one is tried until a parse
/// succeeds with the right parameter count. `Err` is a reason string that ends up in the stub.
fn parse_at(
    lines: &[&str],
    first: usize,
    last: usize,
    nparams: usize,
) -> Result<ast::Function, String> {
    let text = lines.get(first - 1..last).ok_or("source lines out of range")?.join("\n");
    let first_line_len = lines[first - 1].len();
    let mut start = 0;
    let mut last_err = String::from("no `function` on the first line");
    while let Some(off) =
        text[start..first_line_len.min(text.len())].find("function").map(|o| o + start)
    {
        start = off + 1;
        let before = text[..off].chars().last();
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        // For `local function name(...)`, drop the name and parse `function(...)` instead.
        let rest = &text[off + "function".len()..];
        let trimmed = rest.trim_start();
        let src = if trimmed.starts_with('(') {
            text[off..].to_string()
        } else {
            match trimmed.find('(') {
                Some(p) => format!("function{}", &trimmed[p..]),
                None => continue,
            }
        };
        let mut p = match parser::Parser::new(&src) {
            Ok(p) => p,
            Err(e) => {
                last_err = e.to_string();
                continue;
            }
        };
        match p.function_expr() {
            Ok(f) if f.params.len() == nparams => return Ok(f),
            Ok(f) => last_err = format!("{} parameters, expected {nparams}", f.params.len()),
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(format!("couldn't parse the source: {last_err}"))
}

/// Global constant tables to fold: the generated code uses the number behind `ModFlag.Attack`
/// directly instead of looking it up at run time.
fn constants(vm: &UpstreamVm) -> Result<Constants> {
    let mut out = Constants::new();
    for name in ["ModFlag", "KeywordFlag", "SkillType"] {
        let t: Table = vm.lua().globals().get(name).with_context(|| format!("global `{name}`"))?;
        let mut m = BTreeMap::new();
        for pair in t.pairs::<String, f64>() {
            let (k, v) = pair?;
            m.insert(k, v);
        }
        out.insert(name.to_string(), m);
    }
    Ok(out)
}

/// `data.<name>` values ModParser reads that are plain data (no functions), as JSON text.
fn data_values(vm: &UpstreamVm, src: &str, max_len: usize) -> Result<DataValues> {
    // Find every `data.<name>` in the source (but not `x.data.<name>`) and collect the names.
    let mut names: Vec<&str> = src
        .match_indices("data.")
        .filter(|(i, _)| {
            !src[..*i].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        })
        .filter_map(|(i, _)| {
            let rest = &src[i + 5..];
            let end =
                rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
            (end > 0).then(|| &rest[..end])
        })
        .collect();
    names.sort();
    names.dedup();
    let mut out = DataValues::new();
    for name in names {
        let value: mlua::Value = vm.eval(
            "data value",
            &format!(
                r#"local function hasFunction(v, depth)
                    if type(v) == "function" then return true end
                    if type(v) == "table" and depth < 20 then
                        for _, x in pairs(v) do if hasFunction(x, depth + 1) then return true end end
                    end
                    return false
                end
                local v = data[{name:?}]
                if v == nil or hasFunction(v, 0) then return nil end
                return v"#
            ),
        )?;
        let json = match value {
            mlua::Value::Table(t) => json::table_to_json(&t)?,
            mlua::Value::String(s) => Json::String(s.to_str()?.to_string()),
            mlua::Value::Number(n) => {
                serde_json::Number::from_f64(n).map_or(Json::Null, Json::Number)
            }
            mlua::Value::Integer(i) => Json::from(i),
            mlua::Value::Boolean(b) => Json::Bool(b),
            _ => continue,
        };
        let text = serde_json::to_string(&json)?;
        // Keep small tables only (lists and lookups), not whole datasets.
        if text.len() <= max_len {
            out.insert(name.to_string(), text);
        }
    }
    Ok(out)
}

/// Generates Rust functions, sharing code between functions with the same shape.
///
/// The lifetime `'a` says `lines` borrows from the ModParser source string, which must outlive
/// the generator.
struct Generator<'a> {
    lines: Vec<&'a str>,
    consts: Constants,
    data_values: DataValues,
    /// All generated function definitions so far.
    code: String,
    /// Shape key -> generated function name, or the reason it couldn't be generated.
    memo: HashMap<String, Result<String, String>>,
}

/// `Generator<'_>` lets the compiler infer the lifetime, since these methods don't need its name.
impl Generator<'_> {
    /// The generated function for `f` (or why it can't be generated).
    fn ensure(&mut self, f: &FnMeta) -> Result<String, String> {
        let key = f.shape_key();
        if let Some(r) = self.memo.get(&key) {
            return r.clone();
        }
        let result = self.generate(f);
        self.memo.insert(key, result.clone());
        result
    }

    /// Generates the Rust function for `f` and appends it to `code`. Returns its name.
    ///
    /// First decides how each upvalue will be provided (see [`Upvalue`]), generating captured
    /// functions on the way.
    fn generate(&mut self, f: &FnMeta) -> Result<String, String> {
        let mut upvalues = HashMap::new();
        for (i, u) in f.upvalues.iter().enumerate() {
            let up = match u.kind.as_str() {
                "function" if BUILTINS.contains(&u.name.as_str()) => {
                    Upvalue::Builtin(u.name.clone())
                }
                "function" => match &u.func {
                    Some(inner) => match self.ensure(inner) {
                        Ok(_) => Upvalue::Constant(i),
                        Err(e) => {
                            Upvalue::Unsupported(format!("upvalue function `{}`: {e}", u.name))
                        }
                    },
                    None => Upvalue::Unsupported(format!("upvalue function `{}`", u.name)),
                },
                "table" if MODULE_TABLES.contains(&u.name.as_str()) => {
                    Upvalue::ModuleTable(u.name.clone())
                }
                "table" if u.list.is_some() => {
                    let list = u.list.as_ref().expect("checked");
                    match list.iter().map(|f| self.ensure(f)).find(|r| r.is_err()) {
                        Some(Err(e)) => {
                            Upvalue::Unsupported(format!("upvalue function list `{}`: {e}", u.name))
                        }
                        _ => Upvalue::Constant(i),
                    }
                }
                "table" if u.value.is_some() => Upvalue::Constant(i),
                "table" => {
                    Upvalue::Unsupported(format!("upvalue table `{}` holds functions", u.name))
                }
                _ => Upvalue::Constant(i),
            };
            upvalues.insert(u.name.clone(), up);
        }
        let fn_name = format!("f{}_{}", f.first, self.memo.len());
        // The entry is a helper itself (`["..."] = timelessJewel,`): LuaJIT reports the
        // helper's own `local function name(...)`. Generate a call to the Rust built-in instead.
        let direct = self.lines.get(f.first - 1).and_then(|l| {
            let l = l.trim_start();
            let name = l.strip_prefix("local function ").or_else(|| l.strip_prefix("function "))?;
            let name = name.split('(').next()?.trim();
            BUILTINS.contains(&name).then(|| name.to_string())
        });
        let body = match direct {
            Some(helper) => format!(
                "pub fn {fn_name}(up: &[LV], args: &[LV]) -> RtResult<Vec<LV>> {{\n    let _ = up;\n    rt::builtin({helper:?}, args)\n}}\n"
            ),
            None => {
                let parsed = parse_at(&self.lines, f.first, f.last, f.nparams)?;
                emit::generate(&fn_name, &parsed, &upvalues, &self.consts, &self.data_values)?
            }
        };
        self.code.push_str(&body);
        self.code.push('\n');
        Ok(fn_name)
    }

    /// The per-entry captured values of `f`, as the text of a Rust `&[Up]` expression.
    ///
    /// Captured functions become `Up::Closure(name, their own upvalues)`; plain values become
    /// `Up::Json(...)`; anything unavailable becomes JSON `null`.
    fn ups(&mut self, f: &FnMeta) -> String {
        let items: Vec<String> = f
            .upvalues
            .iter()
            .map(|u| match (&u.func, &u.value) {
                _ if u.list.is_some() => {
                    let items: Vec<String> = u
                        .list
                        .as_ref()
                        .expect("checked")
                        .iter()
                        .map(|f| match self.ensure(f) {
                            Ok(name) => format!("Up::Closure({name}, {})", self.ups(f)),
                            Err(_) => "Up::Json(\"null\")".to_string(),
                        })
                        .collect();
                    format!("Up::List(&[{}])", items.join(", "))
                }
                (Some(inner), _) if !BUILTINS.contains(&u.name.as_str()) => {
                    match self.ensure(inner) {
                        Ok(name) => format!("Up::Closure({name}, {})", self.ups(inner)),
                        Err(_) => "Up::Json(\"null\")".to_string(),
                    }
                }
                (_, Some(v)) => {
                    format!("Up::Json({:?})", serde_json::to_string(v).unwrap_or_default())
                }
                _ => "Up::Json(\"null\")".to_string(),
            })
            .collect();
        format!("&[{}]", items.join(", "))
    }
}

/// Builds the generated `functions.rs` text, and a summary for the console.
///
/// `modparser_src` is the text of `ModParser.lua`; `tag` and `commit` go into the file header.
pub fn render(
    vm: &UpstreamVm,
    modparser_src: &str,
    tag: &str,
    commit: &str,
) -> Result<(String, String)> {
    let mut entries = collect(vm, "@Modules/ModParser.lua", MODPARSER_ENTRIES_LUA)?;
    let mut g = Generator {
        lines: modparser_src.lines().collect(),
        consts: constants(vm)?,
        data_values: data_values(vm, modparser_src, 4096)?,
        code: String::new(),
        memo: HashMap::new(),
    };
    // Generate in source order so function names (`f<line>_<n>`) are stable between runs.
    let mut by_line: Vec<usize> = (0..entries.len()).collect();
    by_line.sort_by_key(|&i| {
        (entries[i].func.first, entries[i].func.last, entries[i].func.shape_key())
    });
    for i in by_line {
        let f = entries[i].func.clone();
        let _ = g.ensure(&f);
    }

    // Build one `FuncEntry { ... }` line per entry, sorted by (table, pattern), and count stub
    // reasons for the summary.
    entries.sort_by(|a, b| (&a.table, &a.key).cmp(&(&b.table, &b.key)));
    let mut index = String::new();
    let (mut generated, mut stubs) = (0usize, 0usize);
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for e in &entries {
        let ups = g.ups(&e.func);
        let (func, reason) = match g.ensure(&e.func) {
            Ok(f) => {
                generated += 1;
                (format!("Some({f})"), String::new())
            }
            Err(err) => {
                stubs += 1;
                let short: String = err.chars().take(120).collect();
                *reasons
                    .entry(short.split('`').take(2).collect::<Vec<_>>().join("`"))
                    .or_default() += 1;
                ("None".to_string(), short)
            }
        };
        index.push_str(&format!(
            "    FuncEntry {{ table: {:?}, pattern: {:?}, kind: {:?}, func: {func}, upvalues: {ups}, stub_reason: {reason:?} }},\n",
            e.table, e.key, e.kind
        ));
    }
    let mut out = format!(
        "// @generated by `cargo run -p pob-export -- codegen`. DO NOT EDIT.\n\
         // Source: Path of Building {tag} ({commit}), src/Modules/ModParser.lua\n\
         //\n\
         // ModParser's function entries ({}) transpiled to Rust: {generated} generated, {stubs} stubs.\n\n\
         #![allow(clippy::all, clippy::pedantic, unused_mut, unused_variables, unused_assignments)]\n\
         #![allow(unreachable_code, unused_braces, unused_parens, non_snake_case)]\n\n\
         use crate::lua_rt::{{self as rt, LV, RtResult, Up}};\n\n\
         /// A transpiled entry: `(upvalues, args) -> results`.\n\
         pub type Func = fn(&[LV], &[LV]) -> RtResult<Vec<LV>>;\n\n\
         /// One function entry of a ModParser table.\n\
         pub struct FuncEntry {{\n    pub table: &'static str,\n    pub pattern: &'static str,\n    /// Jewel function type (`Other`, `Self`, `SelfUnalloc`, `Threshold`), empty otherwise.\n    pub kind: &'static str,\n    /// `None` for a stub.\n    pub func: Option<Func>,\n    /// Captured values.\n    pub upvalues: &'static [Up],\n    /// Why the entry is a stub.\n    pub stub_reason: &'static str,\n}}\n\n\
         /// Every function entry, sorted by (table, pattern).\n\
         pub const ENTRIES: &[FuncEntry] = &[\n",
        entries.len()
    );
    out.push_str(&index);
    out.push_str("];\n\n");
    out.push_str(&g.code);
    let mut summary = format!(
        "  transpiled {generated} of {} function entries ({:.1}%), {stubs} stubs, {} distinct functions",
        entries.len(),
        100.0 * generated as f64 / entries.len().max(1) as f64,
        g.memo.len()
    );
    let mut top: Vec<_> = reasons.into_iter().collect();
    top.sort_by_key(|a| std::cmp::Reverse(a.1));
    for (r, n) in top.iter().take(12) {
        summary.push_str(&format!("\n    {n:5} {r}"));
    }
    Ok((out, summary))
}

/// Where the transpiled config option functions go, relative to the workspace root.
pub const CONFIG_APPLY_PATH: &str = "crates/pob-modparser/src/generated/config_apply.rs";

/// Builds `config_apply.rs`: every config option's `apply` function from `ConfigOptions.lua`,
/// transpiled like the ModParser entries, plus a summary for the console.
pub fn render_config(
    vm: &UpstreamVm,
    src: &str,
    tag: &str,
    commit: &str,
) -> Result<(String, String)> {
    // `require` loads it as `./Modules/ConfigOptions.lua`.
    let mut entries = collect(vm, "@./Modules/ConfigOptions.lua", CONFIG_ENTRIES_LUA)?;
    let mut g = Generator {
        lines: src.lines().collect(),
        consts: constants(vm)?,
        // Boss data and monster tables are larger than ModParser's lookups.
        data_values: data_values(vm, src, 1 << 20)?,
        code: String::new(),
        memo: HashMap::new(),
    };
    entries.sort_by_key(|e| e.kind.parse::<usize>().unwrap_or(0));
    for e in &entries {
        let _ = g.ensure(&e.func);
    }
    let mut index = String::new();
    let (mut generated, mut stubs) = (0usize, 0usize);
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for e in &entries {
        let ups = g.ups(&e.func);
        let (func, reason) = match g.ensure(&e.func) {
            Ok(f) => {
                generated += 1;
                (format!("Some({f})"), String::new())
            }
            Err(err) => {
                stubs += 1;
                let short: String = err.chars().take(120).collect();
                *reasons
                    .entry(short.split('`').take(2).collect::<Vec<_>>().join("`"))
                    .or_default() += 1;
                ("None".to_string(), short)
            }
        };
        index.push_str(&format!(
            "    ConfigApply {{ position: {}, var: {:?}, func: {func}, upvalues: {ups}, stub_reason: {reason:?} }},\n",
            e.kind, e.key
        ));
    }
    // The map affixes the map options call (`data.mapMods.AffixData[...].apply`), from
    // `Data/ModMap.lua`: their data without functions, and their functions transpiled.
    let map_src_path =
        pob_upstream::workspace_root().join("upstream/PathOfBuilding/src/Data/ModMap.lua");
    let map_src = std::fs::read_to_string(&map_src_path)
        .with_context(|| format!("reading {}", map_src_path.display()))?;
    let map_entries = collect(vm, "@Data/ModMap.lua", MAP_AFFIX_ENTRIES_LUA)?;
    let mut mg = Generator {
        lines: map_src.lines().collect(),
        consts: constants(vm)?,
        data_values: DataValues::new(),
        code: String::new(),
        memo: HashMap::new(),
    };
    let mut map_index = String::new();
    for e in &map_entries {
        let ups = mg.ups(&e.func);
        let func = match mg.ensure(&e.func) {
            Ok(f) => {
                generated += 1;
                format!("Some(map_{f})")
            }
            Err(err) => {
                stubs += 1;
                *reasons
                    .entry(format!("map affix: {}", err.chars().take(80).collect::<String>()))
                    .or_default() += 1;
                "None".to_string()
            }
        };
        map_index.push_str(&format!("    ({:?}, {func}, {ups}),\n", e.key));
    }
    // Map affix functions get a `map_` prefix so their names can't clash with the others.
    let map_code = mg.code.replace("pub fn f", "pub fn map_f");
    let map_code = map_code.replace("rt::closure(f", "rt::closure(map_f");
    let affix_data: Table = vm.eval(
        "map affix data",
        r#"local function strip(v)
            if type(v) ~= "table" then return v end
            local out = {}
            for k, x in pairs(v) do if type(x) ~= "function" then out[k] = strip(x) end end
            return out
        end
        return strip(data.mapMods.AffixData)"#,
    )?;
    let affix_json = serde_json::to_string(&json::table_to_json(&affix_data)?)?;
    let mut out = format!(
        "// @generated by `cargo run -p pob-export -- codegen`. DO NOT EDIT.\n\
         // Source: Path of Building {tag} ({commit}), src/Modules/ConfigOptions.lua\n\
         //\n\
         // The config options' `apply` functions ({}) transpiled to Rust: {generated} generated, {stubs} stubs.\n\n\
         #![allow(clippy::all, clippy::pedantic, unused_mut, unused_variables, unused_assignments)]\n\
         #![allow(unreachable_code, unused_braces, unused_parens, non_snake_case)]\n\n\
         use crate::lua_rt::{{self as rt, LV, RtResult, Up}};\n\n\
         /// A transpiled `apply(val, modList, enemyModList, build)`.\n\
         pub type Func = fn(&[LV], &[LV]) -> RtResult<Vec<LV>>;\n\n\
         /// One option's `apply` function.\n\
         pub struct ConfigApply {{\n    /// The option's position in PoB's option list (1-based).\n    pub position: usize,\n    pub var: &'static str,\n    /// `None` for a stub.\n    pub func: Option<Func>,\n    pub upvalues: &'static [Up],\n    /// Why the function is a stub.\n    pub stub_reason: &'static str,\n}}\n\n\
         /// Every `apply` function, in PoB's option order.\n\
         pub const CONFIG_APPLY: &[ConfigApply] = &[\n",
        entries.len()
    );
    out.push_str(&index);
    out.push_str("];\n\n");
    out.push_str(&format!(
        "/// The map affixes (`data.mapMods.AffixData`) without their functions, as JSON.\n\
         pub const MAP_AFFIX_DATA: &str = {affix_json:?};\n\n\
         /// Each map affix's transpiled `apply` function, by name, with its captured values.\n\
         pub const MAP_AFFIX_APPLY: &[(&str, Option<Func>, &[Up])] = &[\n{map_index}];\n\n\
         /// `data.mapMods` as the transpiled functions see it: `AffixData`, each affix with its\n\
         /// `apply` function. Built once per thread.\n\
         pub fn map_mods() -> RtResult<LV> {{\n\
             thread_local! {{\n\
                 static CACHE: std::cell::RefCell<Option<LV>> = const {{ std::cell::RefCell::new(None) }};\n\
             }}\n\
             if let Some(v) = CACHE.with(|c| c.borrow().clone()) {{\n\
                 return Ok(v);\n\
             }}\n\
             let affixes = rt::constant(MAP_AFFIX_DATA);\n\
             for (name, func, ups) in MAP_AFFIX_APPLY {{\n\
                 if let Some(f) = func {{\n\
                     let entry = rt::index(&affixes, &rt::s(name))?;\n\
                     rt::setindex(&entry, rt::s(\"apply\"), rt::closure(*f, ups.iter().map(rt::up_value).collect()))?;\n\
                 }}\n\
             }}\n\
             let map_mods = rt::new_table();\n\
             rt::setindex(&map_mods, rt::s(\"AffixData\"), affixes)?;\n\
             CACHE.with(|c| *c.borrow_mut() = Some(map_mods.clone()));\n\
             Ok(map_mods)\n\
         }}\n\n"
    ));
    out.push_str(&g.code);
    out.push_str(&map_code);
    let mut summary = format!(
        "  transpiled {generated} of {} config apply and map affix functions, {stubs} stubs",
        entries.len() + map_entries.len()
    );
    let mut top: Vec<_> = reasons.into_iter().collect();
    top.sort_by_key(|a| std::cmp::Reverse(a.1));
    for (r, n) in top.iter().take(15) {
        summary.push_str(&format!("\n    {n:5} {r}"));
    }
    Ok((out, summary))
}
