//! ModParser's lookup tables in typed form.
//!
//! The generated module [`crate::generated::tables`] stores each table entry as JSON text.
//! [`tables`] parses all of them into a [`Tables`] value once, on first use. Pattern tables
//! become [`PatternTable`]s, whose entries carry a [`Prefilter`] and are indexed by a
//! [`LiteralIndex`] so `scan` can skip patterns that can't match.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use pob_mods::{Mod, Tag};
use serde_json::{Map, Value};

use crate::generated::tables as generated_tables;
use crate::scan::{LiteralIndex, Prefilter};

/// A table entry's value: plain data, or a Lua function.
#[derive(Debug, Clone)]
pub enum Entry<T> {
    Data(T),
    /// The value is (or contains) a Lua function. The parser looks up its transpiled version
    /// by table name and pattern; where it can't run one, the line reports [`crate::Unported`].
    Func,
}

/// One pattern of a table, with its prefilter.
#[derive(Debug)]
pub struct Pattern<T> {
    pub pattern: &'static str,
    pub prefilter: Prefilter,
    pub value: Entry<T>,
}

/// A pattern table, with entries sorted by pattern text.
///
/// PoB walks these tables with `pairs`, whose order is unspecified; sorting gives us a fixed
/// order. Only exact ties are affected (see `ParseStats::ambiguous`).
#[derive(Debug)]
pub struct PatternTable<T> {
    pub name: &'static str,
    pub entries: Vec<Pattern<T>>,
    /// Patterns are plain text, searched with `find(..., plain)` (`scan(line, list, true)` in
    /// the Lua code).
    pub plain: bool,
    /// The entries' prefilter literals, for finding candidates in one pass.
    pub index: LiteralIndex,
}

/// A name list value: one mod name (`"Str"`), several (`{ "Str", "Dex", "StrDex" }`), or names
/// with flags and tags (`{ "ProjectileCount", keywordFlags = KeywordFlag.Arrow }`).
#[derive(Debug, Clone)]
pub struct Names {
    pub names: Vec<String>,
    /// Set when the value was a table (PoB merges its flags, tags and keys like a spec).
    pub spec: Option<Spec>,
}

impl Names {
    pub fn one(name: impl Into<String>) -> Names {
        Names { names: vec![name.into()], spec: None }
    }

    pub fn many(names: Vec<String>) -> Names {
        Names { names, spec: Some(Spec::default()) }
    }

    pub fn as_vec(&self) -> Vec<String> {
        self.names.clone()
    }
}

/// A flag/tag specification (`modFlagList`, `preFlagList`, `modTagList`, skill name lists):
/// `{ flags = ..., keywordFlags = ..., tag = {...}, tagList = {...}, <misc> }`.
#[derive(Debug, Clone, Default)]
pub struct Spec {
    pub flags: u64,
    pub keyword_flags: u64,
    pub tag: Option<Tag>,
    pub tag_list: Option<Vec<Tag>>,
    /// Every key, for PoB's `misc[k] = v` merge (`addToMinion`, `playerTag`, ...).
    pub raw: Map<String, Value>,
}

/// All the tables the parser uses, built by [`tables`].
pub struct Tables {
    pub form: PatternTable<String>,
    pub mod_name: PatternTable<Names>,
    pub mod_flag: PatternTable<Spec>,
    pub pre_flag: PatternTable<Spec>,
    pub mod_tag: PatternTable<Spec>,
    pub special_mod: PatternTable<Vec<Mod>>,
    pub suffix: PatternTable<Names>,
    pub pen: PatternTable<Names>,
    pub cost: PatternTable<Names>,
    pub base_cost: PatternTable<Names>,
    pub flag_types: PatternTable<Value>,
    pub skill_name: PatternTable<Spec>,
    pub pre_skill_name: PatternTable<Spec>,
    pub regen: HashMap<String, Names>,
    pub degen: HashMap<String, Names>,
    pub unsupported: HashSet<String>,
    pub cluster_jewel_skills: HashMap<String, Vec<Mod>>,
    /// `jewelFuncList` patterns, each with its prefilter (every entry is a function).
    pub jewel_funcs: Vec<(&'static str, Prefilter)>,
    /// The `jewel_funcs` prefilter literals.
    pub jewel_index: LiteralIndex,
    /// `nearbyRewrites`: (pattern, replacement).
    pub nearby_rewrites: Vec<(String, String)>,
}

/// Moves a Lua mod table's tags from positional keys ("1", "2", ...) into a `tags` array, so
/// the JSON deserializes as a typed mod.
///
/// Works recursively, since nested mods in LIST values have them too.
pub fn normalize_lua_mods(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(normalize_lua_mods),
        Value::Object(o) => {
            for x in o.values_mut() {
                normalize_lua_mods(x);
            }
            let looks_like_mod = o.contains_key("name") && o.contains_key("type");
            if looks_like_mod {
                let mut positional: Vec<(usize, Value)> = o
                    .iter()
                    .filter_map(|(k, x)| k.parse::<usize>().ok().map(|i| (i, x.clone())))
                    .collect();
                if !positional.is_empty() {
                    positional.sort_by_key(|(i, _)| *i);
                    o.retain(|k, _| k.parse::<usize>().is_err());
                    // Lua `ipairs` stops at the first gap.
                    let mut tags = Vec::new();
                    for (n, (i, x)) in positional.into_iter().enumerate() {
                        if i != n + 1 {
                            break;
                        }
                        tags.push(x);
                    }
                    o.insert("tags".into(), Value::Array(tags));
                }
            }
        }
        _ => {}
    }
}

/// A list of mods from exported JSON. An empty Lua table may export as `{}` or `[]`; both mean
/// no mods.
pub fn mods_from_json(mut v: Value) -> Result<Vec<Mod>, String> {
    normalize_lua_mods(&mut v);
    match v {
        Value::Array(_) => serde_json::from_value(v).map_err(|e| e.to_string()),
        Value::Object(o) if o.is_empty() => Ok(Vec::new()),
        other => Err(format!("not a mod list: {other}")),
    }
}

/// A `modNameList`-style value: a name, an array of names, or a table of names plus spec keys.
fn names_from_json(v: &Value) -> Result<Names, String> {
    match v {
        Value::String(s) => Ok(Names::one(s.clone())),
        Value::Array(a) => Ok(Names::many(
            a.iter()
                .map(|x| x.as_str().map(str::to_string).ok_or("non-string name"))
                .collect::<Result<_, _>>()?,
        )),
        Value::Object(o) => {
            // Names at "1", "2", ... plus spec keys.
            let mut positional: Vec<(usize, String)> = o
                .iter()
                .filter_map(|(k, x)| Some((k.parse::<usize>().ok()?, x.as_str()?.to_string())))
                .collect();
            positional.sort();
            let mut spec_obj = o.clone();
            spec_obj.retain(|k, _| k.parse::<usize>().is_err());
            Ok(Names {
                names: positional.into_iter().map(|(_, n)| n).collect(),
                spec: Some(spec_from_json(&Value::Object(spec_obj))?),
            })
        }
        other => Err(format!("not a name list: {other}")),
    }
}

/// A flag/tag spec from a JSON object (an empty Lua table may come out as `[]`).
pub fn spec_from_json(v: &Value) -> Result<Spec, String> {
    let raw = match v {
        Value::Object(o) => o.clone(),
        Value::Array(a) if a.is_empty() => Map::new(),
        other => return Err(format!("not a spec: {other}")),
    };
    let tag_of = |x: &Value| -> Result<Tag, String> {
        serde_json::from_value(x.clone()).map_err(|e| format!("tag {x}: {e}"))
    };
    Ok(Spec {
        flags: raw.get("flags").and_then(Value::as_u64).unwrap_or(0),
        keyword_flags: raw.get("keywordFlags").and_then(Value::as_u64).unwrap_or(0),
        tag: raw.get("tag").map(tag_of).transpose()?,
        tag_list: match raw.get("tagList") {
            Some(Value::Array(a)) => Some(a.iter().map(tag_of).collect::<Result<_, _>>()?),
            _ => None,
        },
        raw,
    })
}

/// Builds a [`PatternTable`]: converts each data entry with `f`, adds the function entries,
/// sorts by pattern and builds the literal index.
///
/// `impl Fn(Value) -> ...` takes any closure as the converter. The generated JSON is trusted,
/// so a bad entry panics.
fn build<T>(
    t: &'static generated_tables::Table,
    plain: bool,
    f: impl Fn(Value) -> Result<T, String>,
) -> PatternTable<T> {
    let mut entries: Vec<Pattern<T>> = t
        .data
        .iter()
        .map(|(p, v)| {
            let value: Value = serde_json::from_str(v).expect("generated JSON is valid");
            let value = f(value).unwrap_or_else(|e| panic!("{}[{p:?}]: {e}", t.name));
            Pattern {
                pattern: p,
                prefilter: Prefilter::new(p.as_bytes(), plain),
                value: Entry::Data(value),
            }
        })
        .chain(t.functions.iter().map(|p| Pattern {
            pattern: p,
            prefilter: Prefilter::new(p.as_bytes(), plain),
            value: Entry::Func,
        }))
        .collect();
    entries.sort_by(|a, b| a.pattern.cmp(b.pattern));
    let index = LiteralIndex::new(entries.iter().map(|e| &e.prefilter));
    PatternTable { name: t.name, entries, plain, index }
}

/// Builds an exact-match table (looked up by the whole key, not scanned).
fn map<T>(
    t: &'static generated_tables::Table,
    f: impl Fn(Value) -> Result<T, String>,
) -> HashMap<String, T> {
    t.data
        .iter()
        .map(|(k, v)| {
            let value = f(serde_json::from_str(v).expect("generated JSON is valid"))
                .unwrap_or_else(|e| panic!("{}[{k:?}]: {e}", t.name));
            (k.to_string(), value)
        })
        .collect()
}

/// The tables, built on first use.
///
/// `OnceLock` runs the closure once (even if several threads ask at the same time) and then
/// returns the same `&'static` reference every time.
pub fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let names = |v: Value| names_from_json(&v);
        let spec = |v: Value| spec_from_json(&v);
        let rewrites: Vec<Vec<String>> =
            serde_json::from_str(generated_tables::NEARBY_REWRITES).expect("valid JSON");
        let jewel_funcs: Vec<(&'static str, Prefilter)> = generated_tables::JEWEL_FUNC_LIST
            .functions
            .iter()
            .map(|p| (*p, Prefilter::new(p.as_bytes(), false)))
            .collect();
        Tables {
            form: build(&generated_tables::FORM_LIST, false, |v| {
                v.as_str().map(str::to_string).ok_or_else(|| format!("form {v}"))
            }),
            mod_name: build(&generated_tables::MOD_NAME_LIST, true, names),
            mod_flag: build(&generated_tables::MOD_FLAG_LIST, true, spec),
            pre_flag: build(&generated_tables::PRE_FLAG_LIST, false, spec),
            mod_tag: build(&generated_tables::MOD_TAG_LIST, false, spec),
            special_mod: build(&generated_tables::SPECIAL_MOD_LIST, false, mods_from_json),
            suffix: build(&generated_tables::SUFFIX_TYPES, true, names),
            pen: build(&generated_tables::PEN_TYPES, true, names),
            cost: build(&generated_tables::COST_TYPES, true, names),
            base_cost: build(&generated_tables::BASE_COST_TYPES, true, names),
            flag_types: build(&generated_tables::FLAG_TYPES, false, Ok),
            skill_name: build(&generated_tables::SKILL_NAME_LIST, false, spec),
            pre_skill_name: build(&generated_tables::PRE_SKILL_NAME_LIST, false, spec),
            regen: map(&generated_tables::REGEN_TYPES, names),
            degen: map(&generated_tables::DEGEN_TYPES, names),
            unsupported: generated_tables::UNSUPPORTED_MOD_LIST
                .data
                .iter()
                .map(|(k, _)| k.to_string())
                .collect(),
            cluster_jewel_skills: map(&generated_tables::CLUSTER_JEWEL_SKILLS, mods_from_json),
            jewel_index: LiteralIndex::new(jewel_funcs.iter().map(|(_, pre)| pre)),
            jewel_funcs,
            nearby_rewrites: rewrites.into_iter().map(|r| (r[0].clone(), r[1].clone())).collect(),
        }
    })
}
