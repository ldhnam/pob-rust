//! Transpiles ModParser's Lua function entries to Rust (T3.5–T3.7).
//!
//! The upstream VM tells us, for each function entry, where its source is
//! (`debug.getinfo`: first/last line) and what it captured (`debug.getupvalue`). We parse that
//! source with a small Lua parser and generate Rust that calls `pob_modparser::lua_rt`. Entries
//! made in a loop share their source; their captured values (e.g. a skill name) become per-entry
//! constants. Captured functions defined in ModParser (e.g. the closures `getSimpleConv` returns)
//! are transpiled too. Entries using something the generator can't translate stay stubs (with the
//! reason), and the parser keeps reporting them as unported.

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

/// A function's source span and captures.
#[derive(Debug, Clone)]
struct FnMeta {
    first: usize,
    last: usize,
    nparams: usize,
    upvalues: Vec<UpMeta>,
}

#[derive(Debug, Clone)]
struct UpMeta {
    name: String,
    kind: String,
    value: Option<Json>,
    /// A captured function defined in ModParser.lua.
    func: Option<Box<FnMeta>>,
    /// A captured array of ModParser functions.
    list: Option<Vec<FnMeta>>,
}

impl FnMeta {
    /// Identifies functions that can share generated code.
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

struct Entry {
    table: String,
    key: String,
    /// Jewel function type (`Other`, `Self`, ...), empty for other tables.
    kind: String,
    func: FnMeta,
}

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
    if info.what ~= "Lua" or info.source ~= "@Modules/ModParser.lua" then return nil end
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

/// Collects function entry metadata from the VM (after ModParser was loaded with its tables
/// exposed in `__pobexport_modparser`).
fn collect(vm: &UpstreamVm) -> Result<Vec<Entry>> {
    let builtins = vm.lua().create_sequence_from(BUILTINS.iter().copied())?;
    vm.lua().globals().set("__pobexport_builtins", builtins)?;
    let raw: Table = vm.eval("function entry metadata", COLLECT_LUA)?;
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
        // `local function name(...)`: parse from the parameter list.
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

/// Global constant tables to fold (`ModFlag.Attack` etc.).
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

/// `data.<name>` values ModParser reads that are plain data (no functions), as JSON.
fn data_values(vm: &UpstreamVm, src: &str) -> Result<DataValues> {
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
        if text.len() <= 4096 {
            out.insert(name.to_string(), text);
        }
    }
    Ok(out)
}

/// Generates Rust functions, sharing code between functions with the same shape.
struct Generator<'a> {
    lines: Vec<&'a str>,
    consts: Constants,
    data_values: DataValues,
    code: String,
    memo: HashMap<String, Result<String, String>>,
}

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
        // A helper itself (`["..."] = timelessJewel,`): LuaJIT reports the helper's own
        // `local function name(...)`. Call the helper with the entry's arguments.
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

    /// The per-entry captured values of `f`, as a Rust `&[Up]` expression.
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

/// The generated `functions.rs`, and a summary line.
pub fn render(
    vm: &UpstreamVm,
    modparser_src: &str,
    tag: &str,
    commit: &str,
) -> Result<(String, String)> {
    let mut entries = collect(vm)?;
    let mut g = Generator {
        lines: modparser_src.lines().collect(),
        consts: constants(vm)?,
        data_values: data_values(vm, modparser_src)?,
        code: String::new(),
        memo: HashMap::new(),
    };
    // Generate in source order so function names are stable.
    let mut by_line: Vec<usize> = (0..entries.len()).collect();
    by_line.sort_by_key(|&i| {
        (entries[i].func.first, entries[i].func.last, entries[i].func.shape_key())
    });
    for i in by_line {
        let f = entries[i].func.clone();
        let _ = g.ensure(&f);
    }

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
         // Source: upstream PathOfBuilding {tag} ({commit}), src/Modules/ModParser.lua\n\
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
