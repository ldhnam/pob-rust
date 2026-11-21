//! Mod store conformance (T2.3): replays upstream-computed cases from
//! `tests/fixtures/modstore.json` (exported by `cargo run -p pob-export -- export --only
//! modstore`, which runs upstream's own `ModList`/`ModDB`/`MatchKeywordFlags`).

use pob_mods::{
    Mod, ModDb, ModList, ModStorage, ModStorageDyn, convert_mod_chain, match_keyword_flags,
    replace_mod_chain,
};
use pob_types::{KeywordFlags, ModName};
use serde_json::{Map, Value};

fn fixture() -> Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/modstore.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn keyword_flags_match_upstream() {
    let f = fixture();
    let cases = f["keyword_flags"].as_array().unwrap();
    assert!(cases.len() > 10_000);
    let mut wrong = Vec::new();
    for c in cases {
        let [q, m, expected] = [0, 1, 2].map(|i| c[i].as_u64().unwrap());
        let got = match_keyword_flags(
            KeywordFlags::from_bits_retain(q),
            KeywordFlags::from_bits_retain(m),
        );
        if got != (expected == 1) {
            wrong.push(format!("query {q:#x} mod {m:#x}: upstream {expected}, ours {got}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} mismatches:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(20)].join("\n")
    );
}

/// Upstream mod tables keep tags at positional keys ("1", "2", ...); move them into `tags`.
fn parse_mod(v: &Value) -> Mod {
    let mut obj: Map<String, Value> = v.as_object().unwrap().clone();
    let mut positional: Vec<(usize, Value)> =
        obj.iter().filter_map(|(k, v)| k.parse::<usize>().ok().map(|i| (i, v.clone()))).collect();
    positional.sort_by_key(|(i, _)| *i);
    obj.retain(|k, _| k.parse::<usize>().is_err());
    if !positional.is_empty() {
        obj.insert("tags".into(), Value::Array(positional.into_iter().map(|(_, v)| v).collect()));
    }
    serde_json::from_value(Value::Object(obj)).unwrap()
}

enum Store {
    Db(ModDb),
    List(ModList),
}

impl Store {
    fn new(kind: &str) -> Store {
        match kind {
            "ModDB" => Store::Db(ModDb::new()),
            "ModList" => Store::List(ModList::new()),
            other => panic!("unknown store kind {other}"),
        }
    }

    fn dyn_mut(&mut self) -> &mut dyn ModStorageDyn {
        match self {
            Store::Db(s) => s,
            Store::List(s) => s,
        }
    }

    /// Same layout as the Lua `dumpStore`: a ModDB by name (byte order, non-empty buckets), then
    /// insertion order; a ModList in insertion order.
    fn dump(&self) -> Vec<Value> {
        let mods: Vec<&Mod> = match self {
            Store::List(l) => l.iter().collect(),
            Store::Db(db) => {
                let mut names: Vec<&ModName> =
                    db.mods.iter().filter(|(_, v)| !v.is_empty()).map(|(k, _)| k).collect();
                names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                names.into_iter().flat_map(|n| db.mods_named(*n)).collect()
            }
        };
        mods.into_iter().map(dump_mod).collect()
    }
}

fn dump_mod(m: &Mod) -> Value {
    let value = match &m.value {
        pob_mods::ModValue::Number(n) => serde_json::json!(n),
        pob_mods::ModValue::Bool(b) => serde_json::json!(b),
        pob_mods::ModValue::List(_) => Value::Null,
    };
    serde_json::json!({
        "name": m.name.as_str(),
        "type": m.ty.map(|t| t.name()),
        "value": value,
        "flags": m.flags.bits(),
        "keywordFlags": m.keyword_flags.bits(),
        "source": m.source.to_string(),
        "replaced": m.is_replaced(),
        "converted": m.is_converted(),
        "tagCount": m.tags.len(),
    })
}

/// Normalizes upstream's dump for comparison (numbers as f64, missing source as "").
fn normalize(v: &Value) -> Value {
    let mut o = v.as_object().unwrap().clone();
    if let Some(n) = o.get("value").and_then(Value::as_f64) {
        o.insert("value".into(), serde_json::json!(n));
    }
    o.entry("source").or_insert(Value::String(String::new()));
    Value::Object(o)
}

#[test]
fn store_operations_match_upstream() {
    let f = fixture();
    for case in f["store_ops"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut store = Store::new(case["kind"].as_str().unwrap());
        let mut parent = case.get("parent").and_then(Value::as_str).map(Store::new);
        for op in case["ops"].as_array().unwrap() {
            let m = op.get("mod").map(parse_mod);
            let mut chain: Vec<&mut dyn ModStorageDyn> = vec![store.dyn_mut()];
            if let Some(p) = parent.as_mut() {
                chain.push(p.dyn_mut());
            }
            match op["op"].as_str().unwrap() {
                "add" => chain[0].add_dyn(m.unwrap()),
                "parent_add" => chain[1].add_dyn(m.unwrap()),
                "replace" => replace_mod_chain(&mut chain, m.unwrap()),
                "convert" => {
                    let old = ModName::new(op["old"].as_str().unwrap());
                    convert_mod_chain(&mut chain, old, m.unwrap());
                }
                "merge" => {
                    drop(chain);
                    let Store::List(list) = &mut store else { panic!("merge needs a ModList") };
                    list.merge_mod(
                        m.unwrap(),
                        op.get("skip").and_then(Value::as_bool).unwrap_or(false),
                    );
                }
                other => panic!("unknown op {other}"),
            }
        }
        let expected: Vec<Value> =
            case["result"].as_array().unwrap().iter().map(normalize).collect();
        assert_eq!(store.dump(), expected, "case {name:?}");
        if let Some(p) = &parent {
            let expected: Vec<Value> =
                case["parentResult"].as_array().unwrap().iter().map(normalize).collect();
            assert_eq!(p.dump(), expected, "case {name:?} (parent)");
        }
    }
}

#[test]
fn storage_trait_is_usable_generically() {
    fn fill(s: &mut impl ModStorage) {
        s.add_list([Mod::new("Life", pob_types::ModType::Base, 1.0)]);
    }
    let mut db = ModDb::new();
    fill(&mut db);
    let mut list = ModList::new();
    fill(&mut list);
    assert_eq!(list.len(), 1);
    assert_eq!(db.iter().count(), 1);
}
