//! The parsing pipeline, a port of the Lua function `parseMod` from Path of Building (PoB).
//!
//! [`parse_line`] is the entry point. It tries special cases first (radius jewel functions,
//! cluster jewel skills, whole-line `specialModList` entries), then splits the line into parts
//! in a fixed order (pre-flag, skill name, form, tags, mod name, flags, suffix) by calling
//! `scan` on one table per part, and finally builds the mods. Table entries that are Lua
//! functions run through [`crate::lua_rt`]; if one fails the line returns [`Unported`].
//! [`JewelFunc`] wraps a radius jewel function (one that changes passives near a jewel).

use pob_mods::{ActorRef, ListValue, Mod, ModPayload, ModSource, ModValue, Tag};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType, SkillType};
use serde_json::Value;

use crate::lua::tonumber;
use crate::scan::{Caps, Found, scan};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use crate::generated::functions::{self, FuncEntry};
use crate::lua_rt::{self as rt, LV};
use crate::tables::{Entry, Names, Spec, mods_from_json, spec_from_json, tables};

/// The result of parsing a line (PoB returns `modList, extra`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Parsed {
    /// `None` when the line isn't a mod PoB recognises.
    pub mods: Option<Vec<Mod>>,
    /// Text left over (`None` when the whole line was used).
    pub extra: Option<String>,
}

/// The line needs a Lua function entry that has no Rust version (a stub), or whose transpiled
/// function failed at runtime.
///
/// Every function entry is transpiled today, so in practice this reports runtime errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unported {
    pub table: &'static str,
    pub pattern: &'static str,
    /// Set when a transpiled function failed (PoB would have raised an error).
    pub runtime_error: Option<String>,
}

/// Facts about a parse that a caller can inspect (e.g. the conformance harness).
#[derive(Debug, Clone, Default)]
pub struct ParseStats {
    /// A scan had an exact tie between patterns. PoB's pick then depends on Lua's `pairs`
    /// order, which is unspecified, so our result may differ.
    pub ambiguous: bool,
}

type Result<T> = std::result::Result<T, Unported>;

fn unported(table: &'static str, pattern: &'static str) -> Unported {
    Unported { table, pattern, runtime_error: None }
}

/// The transpiled function entries, by (table, pattern).
///
/// `OnceLock` builds the map on first use and then hands out the same `&'static` reference;
/// it is thread-safe, which works here because the entries hold no `Rc`.
fn func_index() -> &'static HashMap<(&'static str, &'static str), &'static FuncEntry> {
    static INDEX: OnceLock<HashMap<(&'static str, &'static str), &'static FuncEntry>> =
        OnceLock::new();
    INDEX.get_or_init(|| functions::ENTRIES.iter().map(|e| ((e.table, e.pattern), e)).collect())
}

/// An entry's captured values (upvalues), built once per thread.
///
/// In PoB a ModParser function's upvalues are created once when the module loads, and every
/// call shares them; this cache gives the same sharing. It is `thread_local!` because `LV`
/// holds `Rc` and `RefCell`, which can't be shared across threads; the `RefCell` around the
/// map allows inserting into it through the shared thread-local.
fn entry_upvalues(entry: &'static FuncEntry) -> Rc<[LV]> {
    thread_local! {
        static UPVALUES: RefCell<HashMap<usize, Rc<[LV]>>> = RefCell::new(HashMap::new());
    }
    // Entries are `'static`, so each one's address is a stable, unique key.
    let key = std::ptr::from_ref(entry) as usize;
    UPVALUES.with(|cache| {
        if let Some(up) = cache.borrow().get(&key) {
            return up.clone();
        }
        let up: Rc<[LV]> = entry.upvalues.iter().map(rt::up_value).collect();
        cache.borrow_mut().insert(key, up.clone());
        up
    })
}

/// Calls a function entry with Lua arguments. A missing entry, a stub or a runtime error
/// becomes [`Unported`].
fn call_entry(table: &'static str, pattern: &'static str, args: &[LV]) -> Result<Vec<LV>> {
    let entry = func_index().get(&(table, pattern)).ok_or_else(|| unported(table, pattern))?;
    let func = entry.func.ok_or_else(|| unported(table, pattern))?;
    func(&entry_upvalues(entry), args).map_err(|e| Unported {
        table,
        pattern,
        runtime_error: Some(e.0),
    })
}

/// `mod("JewelFunc", "LIST", { func = ..., type = ... })`.
///
/// A function can't be stored in a typed mod, so the mod holds a reference (the pattern key
/// and the captures) and [`jewel_func`] rebuilds the function later.
fn jewel_mod(key: &'static str, caps: Option<Vec<String>>) -> Mod {
    let kind = func_index().get(&("jewelFuncList", key)).map_or("", |e| e.kind).to_string();
    let value = ListValue::JewelFunc(pob_mods::JewelFuncRef { kind, key: key.to_string(), caps });
    Mod::new("JewelFunc", ModType::List, ModValue::List(Box::new(value)))
}

/// A radius jewel function, ready to run (in PoB, the `func` of a `JewelFunc` mod).
///
/// Radius jewels change the passive nodes within their radius, e.g. converting Strength on
/// nearby nodes into Dexterity. PoB's calc setup calls the function once per node.
pub struct JewelFunc {
    /// `Other`, `Self`, `SelfUnalloc` or `Threshold`.
    pub kind: String,
    func: LV,
}

/// A passive node as radius jewel functions see it.
///
/// `'a` is the lifetime of the borrowed node data: the struct only points at the caller's
/// strings and mods instead of copying them.
pub struct JewelNode<'a> {
    pub id: u32,
    /// `node.type`: `Normal`, `Notable`, `Keystone`, `Socket`, ...
    pub node_type: &'a str,
    pub mods: &'a [Mod],
    pub is_tattoo: bool,
    /// A timeless jewel changed it (PoB's `node.conqueredBy`), so jewels that change other
    /// passives leave it alone.
    pub conquered: bool,
}

/// Builds the function a `JewelFunc` mod refers to.
///
/// For an exact-line entry this is the entry's function itself. For a pattern entry, the entry
/// is a factory: it is called with the line's captures and returns the real function, as
/// PoB's `parseMod` does.
pub fn jewel_func(r: &pob_mods::JewelFuncRef) -> std::result::Result<JewelFunc, Unported> {
    let entry = func_index()
        .iter()
        .find(|((t, k), _)| *t == "jewelFuncList" && *k == r.key)
        .map(|(_, e)| *e)
        .ok_or_else(|| unported("jewelFuncList", "?"))?;
    let key = entry.pattern;
    let f = entry.func.ok_or_else(|| unported("jewelFuncList", key))?;
    let base = rt::closure(f, entry.upvalues.iter().map(rt::up_value).collect());
    let func = match &r.caps {
        None => base,
        Some(caps) => {
            let args: Vec<LV> = caps.iter().map(|c| rt::s(c)).collect();
            let results = rt::call(&base, &args).map_err(|e| Unported {
                table: "jewelFuncList",
                pattern: key,
                runtime_error: Some(e.0),
            })?;
            rt::first(results)
        }
    };
    Ok(JewelFunc { kind: r.kind.clone(), func })
}

/// A typed mod as a Lua mod table (through JSON).
fn mod_to_lv(m: &Mod) -> LV {
    rt::from_json(&serde_json::to_value(m).expect("mods serialize"))
}

impl JewelFunc {
    /// A fresh `data` table for one jewel (`rad.data`), with its mod source.
    pub fn new_data(mod_source: &str) -> LV {
        let data = rt::new_table();
        let _ = rt::setindex(&data, rt::s("modSource"), rt::s(mod_source));
        data
    }

    /// Calls `func(node, out, data)` the way PoB's calc setup does; `node = None` finishes the
    /// jewel.
    ///
    /// `out` holds the node's mod list on the way in and is replaced with the list the
    /// function leaves behind. `data` is the per-jewel table from [`JewelFunc::new_data`].
    pub fn run(
        &self,
        node: Option<&JewelNode<'_>>,
        out: &mut Vec<Mod>,
        data: &LV,
    ) -> std::result::Result<(), rt::RtError> {
        if matches!(self.func, LV::Nil) {
            return Ok(());
        }
        let node_lv = match node {
            None => LV::Nil,
            Some(n) => {
                let t = rt::new_table();
                rt::setindex(&t, rt::s("id"), rt::num(f64::from(n.id)))?;
                rt::setindex(&t, rt::s("type"), rt::s(n.node_type))?;
                rt::setindex(
                    &t,
                    rt::s("modList"),
                    rt::new_mod_list(n.mods.iter().map(mod_to_lv).collect()),
                )?;
                rt::setindex(&t, rt::s("isTattoo"), LV::Bool(n.is_tattoo))?;
                // The functions only check that it is there.
                if n.conquered {
                    rt::setindex(&t, rt::s("conqueredBy"), LV::Bool(true))?;
                }
                t
            }
        };
        let out_lv = rt::new_mod_list(out.iter().map(mod_to_lv).collect());
        rt::call(&self.func, &[node_lv, out_lv.clone(), data.clone()])?;
        *out = rt::mod_list_mods(&out_lv)?;
        Ok(())
    }
}

/// Arguments for a `specialModList` function: Lua calls `specialMod(tonumber(cap[1]),
/// unpack(cap))`, so the first capture as a number, then all captures as strings.
fn special_args(caps: &Caps) -> Vec<LV> {
    let lead = caps.first().and_then(|c| c.as_deref()).and_then(tonumber).map_or(LV::Nil, rt::num);
    let mut args = vec![lead];
    args.extend(cap_args(caps));
    args
}

/// Rebuilds the function an `ExtraJewelFunc` mod holds, by calling the parser entry that made
/// it again with the same captures and taking the `func` of the `ExtraJewelFunc` it returns.
pub fn extra_jewel_func(
    r: &pob_mods::ExtraJewelFuncRef,
) -> std::result::Result<JewelFunc, Unported> {
    let entry = r.entry.as_ref().ok_or_else(|| unported("specialModList", "?"))?;
    let (table, pattern) = func_index()
        .keys()
        .find(|(t, p)| *t == entry.table && *p == entry.pattern)
        .copied()
        .ok_or_else(|| unported("specialModList", "?"))?;
    let results = call_entry(table, pattern, &special_args(&entry.caps))?;
    let found = match rt::first(results) {
        LV::Table(list) => list.borrow().arr.iter().find_map(|m| {
            let name = rt::index(m, &rt::s("name")).ok()?;
            if rt::tostr(&name).as_deref() != Some("ExtraJewelFunc") {
                return None;
            }
            let value = rt::index(m, &rt::s("value")).ok()?;
            rt::index(&value, &rt::s("func")).ok()
        }),
        _ => None,
    };
    let func = found.ok_or_else(|| Unported {
        table,
        pattern,
        runtime_error: Some("the entry returned no ExtraJewelFunc".into()),
    })?;
    Ok(JewelFunc { kind: r.kind.clone(), func })
}

/// A capture list as Lua arguments (`unpack(cap)`: up to the first missing capture).
/// `map_while` stops at the first `None`, like Lua stops at the first nil.
fn cap_args(caps: &Caps) -> Vec<LV> {
    caps.iter().map_while(|c| c.as_deref().map(rt::s)).collect()
}

/// Converts a function entry's result into a [`Spec`] (for `modTagList` and `preFlagList`),
/// or `None` when the function returned nil or false.
fn spec_result(
    table: &'static str,
    pattern: &'static str,
    results: Vec<LV>,
) -> Result<Option<Spec>> {
    match rt::first(results) {
        LV::Nil | LV::Bool(false) => Ok(None),
        v => spec_from_json(&rt::to_json(&v)).map(Some).map_err(|e| Unported {
            table,
            pattern,
            runtime_error: Some(e),
        }),
    }
}

/// `modTag(tonumber(tagCap[1]), unpack(tagCap))` if the first capture has a digit, else
/// `modTag(tagCap[1], unpack(tagCap))`.
fn call_mod_tag(pattern: &'static str, caps: &Caps) -> Result<Option<Spec>> {
    let Some(first) = caps.first().and_then(|c| c.as_deref()) else {
        return Err(Unported {
            table: "modTagList",
            pattern,
            runtime_error: Some("attempt to index tagCap[1] (a nil value)".into()),
        });
    };
    let lead = if first.bytes().any(|b| b.is_ascii_digit()) {
        tonumber(first).map_or(LV::Nil, rt::num)
    } else {
        rt::s(first)
    };
    let mut args = vec![lead];
    args.extend(cap_args(caps));
    spec_result("modTagList", pattern, call_entry("modTagList", pattern, &args)?)
}

/// `mod(name, type, value, ...)` for a LIST mod wrapping another mod (`{ mod = effectMod }`),
/// as used for auras, minion mods and enemy mods.
fn wrap(name: &str, inner: Mod, only_allies: bool, tags: Vec<Tag>) -> Mod {
    let payload = ListValue::Mod(ModPayload {
        inner: Box::new(inner),
        only_allies,
        from_allies: false,
        minion_type: None,
    });
    let mut m = Mod::new(name, ModType::List, ModValue::List(Box::new(payload)));
    m.tags = tags;
    m
}

/// A JSON value as a string, if it is one (for `flagTypes` entries and similar).
fn str_of(v: &Value) -> Option<&str> {
    v.as_str()
}

/// A mod value while it is being built (`modValue` in the Lua code: a number, a string, a
/// table of numbers, or `true`).
#[derive(Debug, Clone)]
enum LuaValue {
    Num(f64),
    Str(String),
    Bool(bool),
    List(Vec<LuaValue>),
    Nil,
}

impl LuaValue {
    /// Lua's unary minus, used for "reduced", "less" and "lose" forms.
    fn neg(self) -> LuaValue {
        match self {
            LuaValue::Num(n) => LuaValue::Num(-n),
            // Lua converts numeric strings in arithmetic.
            LuaValue::Str(s) => tonumber(&s).map_or(LuaValue::Nil, |n| LuaValue::Num(-n)),
            other => other,
        }
    }

    /// The final mod value. A non-numeric string becomes a LIST string value; a table or nil
    /// has no single value, so it gives `None`.
    fn to_mod_value(&self) -> Option<ModValue> {
        match self {
            LuaValue::Num(n) => Some(ModValue::Number(*n)),
            LuaValue::Bool(b) => Some(ModValue::Bool(*b)),
            LuaValue::Str(s) => tonumber(s)
                .map(ModValue::Number)
                .or_else(|| Some(ModValue::List(Box::new(ListValue::Str(s.clone()))))),
            LuaValue::List(_) | LuaValue::Nil => None,
        }
    }
}

/// `tonumber(cap) or cap`.
fn lua_value_of(cap: Option<&String>) -> LuaValue {
    match cap {
        None => LuaValue::Nil,
        Some(c) => tonumber(c).map_or_else(|| LuaValue::Str(c.clone()), LuaValue::Num),
    }
}

/// Parses one line of mod text. This is the `parseMod` the Lua module exports (a wrapper
/// around the inner `parseMod`).
///
/// It parses with [`parse_mod_ordered`]. If that fails or leaves text over and the line says
/// "within N metres", it rewrites the line into the older "nearby" wording (the
/// `nearbyRewrites` table) and keeps the retry if it parses fully.
pub fn parse_line(line: &str, stats: &mut ParseStats) -> Result<Parsed> {
    let mut result = parse_mod_ordered(line, stats)?;
    if result.mods.is_none() || result.extra.is_some() {
        let lower = line.to_ascii_lowercase();
        let near = pob_lua_pattern::find(lower.as_bytes(), b"within [%d%.]+ metre", 1, false)
            .ok()
            .flatten()
            .is_some();
        if near {
            let mut rewritten = lower.into_bytes();
            for (pat, repl) in &tables().nearby_rewrites {
                rewritten = pob_lua_pattern::gsub(
                    &rewritten,
                    pat.as_bytes(),
                    pob_lua_pattern::Replacement::Str(repl.as_bytes()),
                    None,
                )
                .map(|(out, _)| out)
                .unwrap_or(rewritten);
            }
            let retry = parse_mod_ordered(&String::from_utf8_lossy(&rewritten), stats)?;
            if retry.mods.is_some() && retry.extra.is_none() {
                result = Parsed { mods: retry.mods, extra: None };
            }
        }
    }
    Ok(result)
}

/// `parseModOrdered(line)`: parse in order 1, and again in order 2 if order 1 left text over.
///
/// The order decides whether the skill name is looked for before or after the mod name.
pub fn parse_mod_ordered(line: &str, stats: &mut ParseStats) -> Result<Parsed> {
    let first = parse_mod(line, 1, stats)?;
    if first.mods.is_some() && first.extra.is_some() {
        return parse_mod(line, 2, stats);
    }
    Ok(first)
}

/// Records an ambiguous scan result in `stats`.
fn note<T>(found: &Option<Found<'_, T>>, stats: &mut ParseStats) {
    if found.as_ref().is_some_and(|f| f.ambiguous) {
        stats.ambiguous = true;
    }
}

/// Runs `scan` and returns the matched data value with its captures, cutting the match out of
/// `line`. A function entry gives [`Unported`] (these tables have none today).
///
/// `'t` ties the returned value to the table it was borrowed from.
fn scan_data<'t, T>(
    line: &mut Vec<u8>,
    table: &'t crate::tables::PatternTable<T>,
    stats: &mut ParseStats,
) -> Result<Option<(&'t T, Caps)>> {
    let found = scan(line, table);
    note(&found, stats);
    match found {
        None => Ok(None),
        Some(f) => {
            *line = f.rest;
            match f.value {
                Entry::Data(v) => Ok(Some((v, f.caps))),
                Entry::Func => Err(unported(table.name, f.pattern)),
            }
        }
    }
}

/// Runs `scan` on a spec table, cutting the match out of `line`. Function entries are run with
/// `call(pattern, caps)`.
fn scan_spec(
    line: &mut Vec<u8>,
    table: &crate::tables::PatternTable<Spec>,
    stats: &mut ParseStats,
    call: impl Fn(&'static str, &Caps) -> Result<Option<Spec>>,
) -> Result<Option<Spec>> {
    let found = scan(line, table);
    note(&found, stats);
    match found {
        None => Ok(None),
        Some(f) => {
            *line = f.rest;
            match f.value {
                Entry::Data(spec) => Ok(Some(spec.clone())),
                Entry::Func => call(f.pattern, &f.caps),
            }
        }
    }
}

/// The inner `parseMod(line, order)`: one full parse attempt.
///
/// Most callers want [`parse_line`], which adds the order-2 retry and the "nearby" rewrite.
pub fn parse_mod(line: &str, order: u8, stats: &mut ParseStats) -> Result<Parsed> {
    let t = tables();
    let line_lower = line.to_ascii_lowercase();

    // Radius jewel functions: first a pattern with captures (PoB takes the first one `pairs`
    // gives, so more than one match is flagged as ambiguous), then an exact line. The literal
    // index skips patterns whose required text isn't in the line.
    let mut jewel: Option<(&'static str, Vec<String>)> = None;
    let present = t.jewel_index.present(line_lower.as_bytes());
    for (idx, (pattern, pre)) in t.jewel_funcs.iter().enumerate() {
        // A let chain: every `&&` step must hold, and `let` steps also bind names.
        if t.jewel_index.candidate(&present, idx, pre, line_lower.as_bytes())
            && let Ok(Some(m)) =
                pob_lua_pattern::find(line_lower.as_bytes(), pattern.as_bytes(), 1, false)
            && !m.captures.is_empty()
        {
            if jewel.is_some() {
                stats.ambiguous = true;
                continue;
            }
            let caps = m.captures.iter().take(5).map(|c| match c {
                pob_lua_pattern::Capture::Str(b) => String::from_utf8_lossy(b).into_owned(),
                pob_lua_pattern::Capture::Position(p) => p.to_string(),
            });
            jewel = Some((pattern, caps.collect()));
        }
    }
    if let Some((pattern, caps)) = jewel {
        return Ok(Parsed { mods: Some(vec![jewel_mod(pattern, Some(caps))]), extra: None });
    }
    if let Some((pattern, _)) = t.jewel_funcs.iter().find(|(p, _)| *p == line_lower) {
        return Ok(Parsed { mods: Some(vec![jewel_mod(pattern, None)]), extra: None });
    }
    if let Some(mods) = t.cluster_jewel_skills.get(&line_lower) {
        return Ok(Parsed { mods: Some(mods.clone()), extra: None });
    }
    if t.unsupported.contains(&line_lower) {
        return Ok(Parsed { mods: Some(Vec::new()), extra: Some(line.to_string()) });
    }
    let special = scan(line.as_bytes(), &t.special_mod);
    note(&special, stats);
    if let Some(f) = special
        && f.rest.is_empty()
    {
        return match f.value {
            Entry::Data(mods) => Ok(Parsed { mods: Some(mods.clone()), extra: None }),
            Entry::Func => {
                // The function may also return leftover text as its second result.
                let args = special_args(&f.caps);
                let mut results = call_entry("specialModList", f.pattern, &args)?.into_iter();
                let mods = match results.next().unwrap_or(LV::Nil) {
                    LV::Nil | LV::Bool(false) => None,
                    v => {
                        let mut mods = mods_from_json(rt::to_json(&v)).map_err(|e| Unported {
                            table: "specialModList",
                            pattern: f.pattern,
                            runtime_error: Some(e),
                        })?;
                        // Remember which entry made each `ExtraJewelFunc`, so its function can
                        // be rebuilt later (the JSON round trip drops it).
                        for m in &mut mods {
                            if let ModValue::List(list) = &mut m.value
                                && let ListValue::ExtraJewelFunc(r) = list.as_mut()
                            {
                                r.entry = Some(pob_mods::ParserEntry {
                                    table: "specialModList".into(),
                                    pattern: f.pattern.into(),
                                    caps: f.caps.clone(),
                                });
                            }
                        }
                        Some(mods)
                    }
                };
                let extra = results.next().and_then(|v| rt::tostr(&v));
                Ok(Parsed { mods, extra })
            }
        };
    }

    // Added Small Passive Skills also grant: ...
    if let Ok(Some(caps)) = pob_lua_pattern::match_(
        line.as_bytes(),
        b"^Added Small Passive Skills also grant: (.+)$",
        1,
    ) && let Some(text) = caps.first().and_then(|c| c.as_bytes())
    {
        let text = String::from_utf8_lossy(text).into_owned();
        return Ok(Parsed {
            mods: Some(vec![Mod::new(
                "AddToClusterJewelNode",
                ModType::List,
                ModValue::List(Box::new(ListValue::Str(text))),
            )]),
            extra: None,
        });
    }

    // Like PoB, add a trailing space before scanning. From here on `line` holds the text not
    // yet consumed, and each scan cuts its match out.
    let mut line: Vec<u8> = format!("{line} ").into_bytes();

    // Flag/tag specification at the start of the line.
    let pre_flag: Option<Spec> = scan_spec(&mut line, &t.pre_flag, stats, |pattern, caps| {
        spec_result("preFlagList", pattern, call_entry("preFlagList", pattern, &cap_args(caps))?)
    })?;
    // Skill name at the start of the line.
    let mut skill_tag: Option<Spec> =
        scan_data(&mut line, &t.pre_skill_name, stats)?.map(|(s, _)| s.clone());

    // Modifier form ("10% increased", "+5 to", ...). Without one the line isn't a mod.
    let Some((form, form_caps)) = scan_data(&mut line, &t.form, stats)? else {
        return Ok(Parsed { mods: None, extra: Some(String::from_utf8_lossy(&line).into_owned()) });
    };
    let form = form.as_str();
    let mut form_caps = form_caps;

    // Tags (per-charge, conditionals), up to two.
    let mod_tag: Option<Spec> = scan_spec(&mut line, &t.mod_tag, stats, call_mod_tag)?;
    let mut mod_tag2: Option<Spec> = None;
    if mod_tag.is_some() {
        mod_tag2 = scan_spec(&mut line, &t.mod_tag, stats, call_mod_tag)?;
    }

    // Modifier name and skill name.
    let mut mod_name: Option<Names>;
    if order == 2 && skill_tag.is_none() {
        skill_tag = scan_data(&mut line, &t.skill_name, stats)?.map(|(s, _)| s.clone());
    }
    match form {
        "PEN" | "BASECOST" | "TOTALCOST" => {
            let table = match form {
                "PEN" => &t.pen,
                "BASECOST" => &t.base_cost,
                _ => &t.cost,
            };
            mod_name = scan_data(&mut line, table, stats)?.map(|(n, _)| n.clone());
            if mod_name.is_none() {
                return Ok(empty(&line));
            }
            let _ = scan_data(&mut line, &t.mod_name, stats)?;
        }
        "FLAG" => {
            let found = scan(&line, &t.flag_types);
            note(&found, stats);
            match found {
                Some(f) => {
                    line = f.rest;
                    match f.value {
                        Entry::Data(v) => {
                            form_caps[0] = Some(serde_json::to_string(v).unwrap_or_default())
                        }
                        Entry::Func => return Err(unported("flagTypes", f.pattern)),
                    }
                }
                None => {
                    return Ok(Parsed {
                        mods: None,
                        extra: Some(String::from_utf8_lossy(&line).into_owned()),
                    });
                }
            }
            mod_name = scan_data(&mut line, &t.mod_name, stats)?.map(|(n, _)| n.clone());
        }
        _ => {
            mod_name = scan_data(&mut line, &t.mod_name, stats)?.map(|(n, _)| n.clone());
        }
    }
    if order == 1 && skill_tag.is_none() {
        skill_tag = scan_data(&mut line, &t.skill_name, stats)?.map(|(s, _)| s.clone());
    }

    // Flags.
    let mut mod_flag: Option<Spec> =
        scan_data(&mut line, &t.mod_flag, stats)?.map(|(s, _)| s.clone());

    // Value and type according to form.
    let mut mod_value = if form == "FLAG" {
        // `formCap[1]` holds the `flagTypes` value as JSON (a name, or a table).
        form_caps[0].as_deref().map_or(LuaValue::Nil, |j| match serde_json::from_str::<Value>(j) {
            Ok(Value::String(s)) => LuaValue::Str(s),
            _ => LuaValue::Str(j.to_string()),
        })
    } else {
        lua_value_of(form_caps[0].as_ref())
    };
    let mut flag_table: Option<Value> = None;
    if form == "FLAG"
        && let Some(j) = form_caps[0].as_deref()
        && let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(j)
    {
        flag_table = Some(v);
    }
    let mut mod_type: Vec<ModType> = vec![ModType::Base];
    let mut mod_suffix: Option<String> = None;
    let mut extra_tags: Option<ExtraTags> = None;
    let scan_suffix = |line: &mut Vec<u8>, stats: &mut ParseStats| -> Result<Option<String>> {
        Ok(scan_data(line, &t.suffix, stats)?
            .map(|(n, _)| n.names.first().cloned().unwrap_or_default()))
    };
    let hand_attack = || {
        ExtraTags::Single(Tag::Condition {
            actor: None,
            var: Some("{Hand}Attack".into()),
            var_list: None,
            neg: false,
        })
    };
    let dmg_type = |cap: Option<&String>| -> Option<&'static str> {
        match cap.map(String::as_str) {
            Some("physical") => Some("Physical"),
            Some("lightning") => Some("Lightning"),
            Some("cold") => Some("Cold"),
            Some("fire") => Some("Fire"),
            Some("chaos") => Some("Chaos"),
            _ => None,
        }
    };
    match form {
        "INC" => mod_type = vec![ModType::Inc],
        "RED" => {
            mod_value = mod_value.neg();
            mod_type = vec![ModType::Inc];
        }
        "MORE" => mod_type = vec![ModType::More],
        "LESS" => {
            mod_value = mod_value.neg();
            mod_type = vec![ModType::More];
        }
        "BASE" | "GAIN" | "GRANTS_GLOBAL" => mod_suffix = scan_suffix(&mut line, stats)?,
        "LOSE" => {
            mod_value = mod_value.neg();
            mod_suffix = scan_suffix(&mut line, stats)?;
        }
        "GRANTS" => {
            extra_tags = Some(hand_attack());
            mod_suffix = scan_suffix(&mut line, stats)?;
        }
        "REMOVES" => {
            mod_value = mod_value.neg();
            extra_tags = Some(hand_attack());
            mod_suffix = scan_suffix(&mut line, stats)?;
        }
        "CHANCE" => {}
        "REGENPERCENT" | "REGENFLAT" | "DEGENPERCENT" | "DEGENFLAT" => {
            let table = if form.starts_with("REGEN") { &t.regen } else { &t.degen };
            mod_name = form_caps[1].as_ref().and_then(|c| table.get(c)).cloned();
            if form.ends_with("PERCENT") {
                mod_suffix = Some("Percent".into());
            }
        }
        "DEGEN" => {
            let Some(d) = dmg_type(form_caps[1].as_ref()) else { return Ok(empty(&line)) };
            mod_name = Some(Names::one(format!("{d}Degen")));
            mod_suffix = Some(String::new());
        }
        "DMG" | "DMGATTACKS" | "DMGSPELLS" | "DMGBOTH" => {
            let Some(d) = dmg_type(form_caps[2].as_ref()) else { return Ok(empty(&line)) };
            let num = |i: usize| {
                form_caps[i].as_deref().and_then(tonumber).map_or(LuaValue::Nil, LuaValue::Num)
            };
            mod_value = LuaValue::List(vec![num(0), num(1)]);
            mod_name = Some(Names::many(vec![format!("{d}Min"), format!("{d}Max")]));
            let kw = match form {
                "DMGATTACKS" => Some(KeywordFlags::Attack),
                "DMGSPELLS" => Some(KeywordFlags::Spell),
                "DMGBOTH" => Some(KeywordFlags::Attack | KeywordFlags::Spell),
                _ => None,
            };
            if let (Some(kw), None) = (kw, &mod_flag) {
                mod_flag = Some(Spec { keyword_flags: kw.bits(), ..Spec::default() });
            }
        }
        "FLAG" => match &flag_table {
            Some(v) => {
                mod_name = v.get("name").and_then(str_of).map(Names::one);
                mod_type = vec![
                    v.get("type")
                        .and_then(str_of)
                        .and_then(ModType::from_name)
                        .unwrap_or(ModType::Flag),
                ];
                mod_value = v.get("value").map_or(LuaValue::Bool(true), |x| match x {
                    Value::Number(n) => LuaValue::Num(n.as_f64().unwrap_or(0.0)),
                    Value::Bool(b) => LuaValue::Bool(*b),
                    _ => LuaValue::Nil,
                });
            }
            None => {
                mod_name = match &mod_value {
                    LuaValue::Str(s) => Some(Names::one(s.clone())),
                    _ => None,
                };
                mod_type = vec![ModType::Flag];
                mod_value = LuaValue::Bool(true);
            }
        },
        "OVERRIDE" => mod_type = vec![ModType::Override],
        "DOUBLED" => {
            let name_string = mod_name.as_ref().and_then(|m| m.names.first().cloned());
            if let Some(n) = name_string {
                let mut names = mod_name.as_ref().map(Names::as_vec).unwrap_or_default();
                if names.len() < 2 {
                    names.resize(2, String::new());
                }
                names[1] = format!("Multiplier:{n}Doubled");
                let spec = mod_name.as_ref().and_then(|m| m.spec.clone()).unwrap_or_default();
                mod_name = Some(Names { names, spec: Some(spec) });
                mod_type = vec![ModType::More, ModType::Override];
                mod_value = LuaValue::List(vec![LuaValue::Num(100.0), LuaValue::Num(1.0)]);
                extra_tags = Some(ExtraTags::PerMod(vec![Some(Tag::Multiplier {
                    var: Some(format!("{n}Doubled").as_str().into()),
                    var_list: None,
                    actor: None,
                    div: None,
                    div_var: None,
                    base: None,
                    limit: None,
                    limit_var: None,
                    limit_stat: None,
                    limit_actor: None,
                    limit_total: false,
                    limit_neg_total: false,
                    invert: false,
                    no_floor: false,
                    global_limit: Some(100.0),
                    global_limit_key: Some(format!("{n}DoubledLimit")),
                })]));
            }
        }
        _ => {}
    }

    let Some(mod_name) = mod_name else { return Ok(empty(&line)) };

    // Combine flags and tags, in PoB's order:
    // { modName, preFlag, modFlag, modTag, modTag2, skillTag, modExtraTags }.
    let mut flags = 0u64;
    let mut keyword_flags = 0u64;
    let mut tag_list: Vec<Tag> = Vec::new();
    let mut per_mod_tags: Option<Vec<Vec<Tag>>> = None;
    let mut misc = serde_json::Map::new();
    let name_spec = mod_name.spec.clone();
    for spec in
        [&name_spec, &pre_flag, &mod_flag, &mod_tag, &mod_tag2, &skill_tag].into_iter().flatten()
    {
        flags |= spec.flags;
        keyword_flags |= spec.keyword_flags;
        if let Some(tag) = &spec.tag {
            tag_list.push(tag.clone());
        } else if let Some(list) = &spec.tag_list {
            tag_list.extend(list.iter().cloned());
        }
        for (k, v) in &spec.raw {
            misc.insert(k.clone(), v.clone());
        }
    }
    match extra_tags {
        Some(ExtraTags::Single(tag)) => tag_list.push(tag),
        Some(ExtraTags::PerMod(tags)) => {
            per_mod_tags = Some(tags.into_iter().map(|t| t.into_iter().collect()).collect());
        }
        None => {}
    }

    // Generate the mod list.
    let names = mod_name.as_vec();
    let suffix = mod_suffix
        .or_else(|| misc.get("modSuffix").and_then(str_of).map(str::to_string))
        .unwrap_or_default();
    let mut mods = Vec::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        let ty =
            if mod_type.len() > 1 { mod_type.get(i).copied() } else { mod_type.first().copied() };
        let value = match &mod_value {
            LuaValue::List(v) => v.get(i).unwrap_or(&LuaValue::Nil).clone(),
            other => other.clone(),
        };
        let Some(value) = value.to_mod_value() else {
            // A mod without a value: PoB would build one with `value = nil`, which a typed
            // `Mod` can't hold, so we return no mods instead.
            return Ok(empty(&line));
        };
        let mut m =
            Mod::new(ModName::new(&format!("{name}{suffix}")), ty.unwrap_or(ModType::Base), value);
        m.ty = ty;
        m.flags = ModFlags::from_bits_retain(flags);
        m.keyword_flags = KeywordFlags::from_bits_retain(keyword_flags);
        m.tags = tag_list.clone();
        if let Some(per) = &per_mod_tags
            && let Some(extra) = per.get(i)
        {
            m.tags.extend(extra.iter().cloned());
        }
        mods.push(m);
    }

    // Special handling for various modifier types: wrap the mods for auras, minions, skills
    // or enemies, as the flags merged into `misc` ask.
    let flag =
        |k: &str| misc.get(k).is_some_and(|v| !matches!(v, Value::Bool(false) | Value::Null));
    let tag_of = |k: &str| misc.get(k).and_then(|v| serde_json::from_value::<Tag>(v.clone()).ok());
    let tags_of = |k: &str| -> Vec<Tag> {
        match misc.get(k) {
            Some(Value::Array(a)) => {
                a.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect()
            }
            _ => Vec::new(),
        }
    };
    if !mods.is_empty() {
        if flag("addToAura") {
            let banner = flag("onlyAddToBanners");
            mods = mods
                .into_iter()
                .map(|m| {
                    let tags = if banner {
                        vec![Tag::SkillType {
                            skill_type: Some(SkillType::Banner),
                            skill_type_list: None,
                            neg: false,
                        }]
                    } else {
                        Vec::new()
                    };
                    wrap("ExtraAuraEffect", m, false, tags)
                })
                .collect();
        } else if flag("newAura") {
            let only_allies = flag("newAuraOnlyAllies");
            mods = mods
                .into_iter()
                .map(|mut m| {
                    let tags = std::mem::take(&mut m.tags);
                    wrap("ExtraAura", m, only_allies, tags)
                })
                .collect();
        } else if flag("addToMinion") {
            mods = mods
                .into_iter()
                .map(|m| {
                    let mut tags = Vec::new();
                    tags.extend(tag_of("playerTag"));
                    tags.extend(tag_of("addToMinionTag"));
                    tags.extend(tags_of("playerTagList"));
                    wrap("MinionModifier", m, false, tags)
                })
                .collect();
        } else if flag("addToSkill") {
            let skill = tag_of("addToSkill");
            mods = mods
                .into_iter()
                .map(|m| wrap("ExtraSkillMod", m, false, skill.clone().into_iter().collect()))
                .collect();
        } else if flag("applyToEnemy") {
            let actor_enemy = flag("actorEnemy");
            mods = mods
                .into_iter()
                .map(|mut m| {
                    let mut tags = Vec::new();
                    tags.extend(tag_of("playerTag"));
                    tags.extend(tags_of("playerTagList"));
                    if actor_enemy && let Some(first) = m.tags.first_mut() {
                        set_actor(first, ActorRef::Enemy);
                    }
                    wrap("EnemyModifier", m, false, tags)
                })
                .collect();
        }
    }
    let rest = String::from_utf8_lossy(&line).into_owned();
    let extra = rest.bytes().any(|b| !b.is_ascii_whitespace()).then_some(rest);
    let _ = ModSource::Unset;
    Ok(Parsed { mods: Some(mods), extra })
}

/// `return { }, line`: no mods, with the rest of the line as the leftover.
fn empty(line: &[u8]) -> Parsed {
    Parsed { mods: Some(Vec::new()), extra: Some(String::from_utf8_lossy(line).into_owned()) }
}

/// `modExtraTags`: one tag added to every mod, or a separate tag per mod (the DOUBLED form).
enum ExtraTags {
    Single(Tag),
    PerMod(Vec<Option<Tag>>),
}

/// Sets the actor of a tag, for the tag kinds that have an actor field. PoB does this to the
/// first tag of mods applied to the enemy.
fn set_actor(tag: &mut Tag, actor: ActorRef) {
    match tag {
        Tag::Condition { actor: a, .. }
        | Tag::Multiplier { actor: a, .. }
        | Tag::MultiplierThreshold { actor: a, .. }
        | Tag::PerStat { actor: a, .. }
        | Tag::PercentStat { actor: a, .. } => *a = Some(actor),
        Tag::ActorCondition { actor: a, .. } => *a = Some(actor),
        _ => {}
    }
}
