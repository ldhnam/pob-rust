//! Transpiles ModParser's Lua function entries to Rust (T3.5).
//!
//! The upstream VM tells us, for each function entry, where its source is
//! (`debug.getinfo`: first/last line) and what it captured (`debug.getupvalue`). We parse that
//! source with a small Lua parser and generate Rust that calls `pob_modparser::lua_rt`. Entries
//! made in a loop share their source; their captured values (e.g. a skill name) become per-entry
//! constants. Entries using something the generator can't translate stay stubs (with the reason),
//! and the parser keeps reporting them as unported.

pub mod ast;
pub mod emit;
pub mod parser;

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};
use serde_json::Value as Json;

use emit::{BUILTINS, Constants, MODULE_TABLES, Upvalue};

/// Where generated functions go, relative to the workspace root.
pub const FUNCTIONS_PATH: &str = "crates/pob-modparser/src/generated/functions.rs";

/// Tables whose function entries are transpiled (jewel functions are T3.7).
const TABLES: &[&str] = &["specialModList", "modTagList", "preFlagList"];

struct Meta {
    table: String,
    key: String,
    first: usize,
    last: usize,
    nparams: usize,
    upvalues: Vec<(String, String, Option<Json>)>,
}

/// Collects function entry metadata from the VM (after ModParser was loaded with its tables
/// exposed in `__pobexport_modparser`).
fn collect(vm: &UpstreamVm) -> Result<Vec<Meta>> {
    let raw: Table = vm.eval(
        "function entry metadata",
        r#"local function hasFunction(v, depth)
            if type(v) == "function" then return true end
            if type(v) == "table" and depth < 20 then
                for _, x in pairs(v) do if hasFunction(x, depth + 1) then return true end end
            end
            return false
        end
        local out = {}
        for _, tname in ipairs({ "specialModList", "modTagList", "preFlagList" }) do
            for k, v in pairs(__pobexport_modparser[tname]) do
                if type(v) == "function" then
                    local info = debug.getinfo(v, "Su")
                    local ups = {}
                    local i = 1
                    while true do
                        local name, val = debug.getupvalue(v, i)
                        if not name then break end
                        local kind = type(val)
                        local e = { name = name, kind = kind }
                        if kind == "table" then
                            if not hasFunction(val, 0) then e.value = val; e.data = true end
                        elseif kind ~= "function" and kind ~= "nil" then
                            e.value = val
                        end
                        ups[i] = e
                        i = i + 1
                    end
                    out[#out + 1] = { table = tname, key = k, first = info.linedefined, last = info.lastlinedefined,
                        nparams = info.nparams, upvalues = ups }
                end
            end
        end
        return out"#,
    )?;
    let mut metas = Vec::new();
    for entry in raw.sequence_values::<Table>() {
        let e = entry?;
        let mut upvalues = Vec::new();
        let ups: Table = e.get("upvalues")?;
        for u in ups.sequence_values::<Table>() {
            let u = u?;
            let name: String = u.get("name")?;
            let kind: String = u.get("kind")?;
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
            upvalues.push((name, kind, value));
        }
        metas.push(Meta {
            table: e.get("table")?,
            key: e.get("key")?,
            first: e.get("first")?,
            last: e.get("last")?,
            nparams: e.get("nparams")?,
            upvalues,
        });
    }
    Ok(metas)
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
        let mut p = match parser::Parser::new(&text[off..]) {
            Ok(p) => p,
            Err(e) => {
                last_err = e.to_string();
                continue;
            }
        };
        match p.function_expr() {
            Ok(f) if f.params.len() == nparams => {
                let consumed = &text[off..off + p.offset().min(text.len() - off)];
                let end_line =
                    first + text[..off].matches('\n').count() + consumed.matches('\n').count();
                if end_line == last || end_line == last + 1 {
                    return Ok(f);
                }
                last_err = format!("function ends on line {end_line}, expected {last}");
            }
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

/// The generated `functions.rs`, and a summary line.
pub fn render(
    vm: &UpstreamVm,
    modparser_src: &str,
    tag: &str,
    commit: &str,
) -> Result<(String, String)> {
    let metas = collect(vm)?;
    let consts = constants(vm)?;
    let lines: Vec<&str> = modparser_src.lines().collect();

    // One generated function per (source span, parameter count, upvalue shape).
    let mut code = String::new();
    let mut fn_for: HashMap<(usize, usize, usize, String), Result<String, String>> = HashMap::new();
    let mut spans: Vec<&Meta> = metas.iter().collect();
    spans.sort_by_key(|m| (m.first, m.last, m.nparams));
    for m in &spans {
        let shape: String = m.upvalues.iter().map(|(n, k, _)| format!("{n}:{k},")).collect();
        let key = (m.first, m.last, m.nparams, shape);
        if fn_for.contains_key(&key) {
            continue;
        }
        let mut upvalues = HashMap::new();
        for (i, (name, kind, value)) in m.upvalues.iter().enumerate() {
            let up = match kind.as_str() {
                "function" if BUILTINS.contains(&name.as_str()) => Upvalue::Builtin(name.clone()),
                "function" => Upvalue::Unsupported(format!("upvalue function `{name}`")),
                "table" if MODULE_TABLES.contains(&name.as_str()) => {
                    Upvalue::ModuleTable(name.clone())
                }
                "table" if value.is_some() => Upvalue::Constant(i),
                "table" => Upvalue::Unsupported(format!("upvalue table `{name}` holds functions")),
                _ => Upvalue::Constant(i),
            };
            upvalues.insert(name.clone(), up);
        }
        let fn_name = format!("f{}_{}", m.first, fn_for.len());
        let result = parse_at(&lines, m.first, m.last, m.nparams)
            .and_then(|f| emit::generate(&fn_name, &f, &upvalues, &consts));
        let result = match result {
            Ok(body) => {
                code.push_str(&body);
                code.push('\n');
                Ok(fn_name)
            }
            Err(e) => Err(e),
        };
        fn_for.insert(key, result);
    }

    // The entry index.
    let mut entries: Vec<&Meta> = metas.iter().collect();
    entries.sort_by(|a, b| (&a.table, &a.key).cmp(&(&b.table, &b.key)));
    let mut index = String::new();
    let (mut generated, mut stubs) = (0usize, 0usize);
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for m in &entries {
        let shape: String = m.upvalues.iter().map(|(n, k, _)| format!("{n}:{k},")).collect();
        let result = &fn_for[&(m.first, m.last, m.nparams, shape)];
        let ups: Vec<String> = m
            .upvalues
            .iter()
            .map(|(_, _, v)| {
                let j = v
                    .as_ref()
                    .map_or("null".to_string(), |v| serde_json::to_string(v).unwrap_or_default());
                format!("{j:?}")
            })
            .collect();
        let (func, reason) = match result {
            Ok(f) => {
                generated += 1;
                (format!("Some({f})"), String::new())
            }
            Err(e) => {
                stubs += 1;
                let short: String = e.chars().take(120).collect();
                *reasons
                    .entry(short.split('`').take(2).collect::<Vec<_>>().join("`"))
                    .or_default() += 1;
                ("None".to_string(), short)
            }
        };
        index.push_str(&format!(
            "    FuncEntry {{ table: {:?}, pattern: {:?}, func: {func}, upvalues: &[{}], stub_reason: {reason:?} }},\n",
            m.table,
            m.key,
            ups.join(", ")
        ));
    }
    let mut out = format!(
        "// @generated by `cargo run -p pob-export -- codegen`. DO NOT EDIT.\n\
         // Source: upstream PathOfBuilding {tag} ({commit}), src/Modules/ModParser.lua\n\
         //\n\
         // ModParser's function entries ({}) transpiled to Rust: {generated} generated, {stubs} stubs.\n\n\
         #![allow(clippy::all, clippy::pedantic, unused_mut, unused_variables, unused_assignments)]\n\
         #![allow(unreachable_code, unused_braces, unused_parens, non_snake_case)]\n\n\
         use crate::lua_rt::{{self as rt, LV, RtResult}};\n\n\
         /// A transpiled entry: `(upvalues, args) -> results`.\n\
         pub type Func = fn(&[LV], &[LV]) -> RtResult<Vec<LV>>;\n\n\
         /// One function entry of a ModParser table.\n\
         pub struct FuncEntry {{\n    pub table: &'static str,\n    pub pattern: &'static str,\n    /// `None` for a stub.\n    pub func: Option<Func>,\n    /// Captured values as JSON (`null` for functions and module tables).\n    pub upvalues: &'static [&'static str],\n    /// Why the entry is a stub.\n    pub stub_reason: &'static str,\n}}\n\n\
         /// Every function entry, sorted by (table, pattern).\n\
         pub const ENTRIES: &[FuncEntry] = &[\n",
        entries.len()
    );
    out.push_str(&index);
    out.push_str("];\n\n");
    out.push_str(&code);
    let mut summary = format!(
        "  transpiled {generated} of {} function entries ({:.1}%), {stubs} stubs, {} distinct functions",
        entries.len(),
        100.0 * generated as f64 / entries.len().max(1) as f64,
        fn_for.len()
    );
    let mut top: Vec<_> = reasons.into_iter().collect();
    top.sort_by_key(|a| std::cmp::Reverse(a.1));
    for (r, n) in top.iter().take(12) {
        summary.push_str(&format!("\n    {n:5} {r}"));
    }
    let _ = TABLES;
    Ok((out, summary))
}
