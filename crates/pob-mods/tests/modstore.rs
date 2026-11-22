//! Checks that `ModList`, `ModDb` and the query engine match Path of Building.
//!
//! The cases in `tests/fixtures/modstore.json` were computed by PoB's own Lua `ModList`,
//! `ModDB` and `MatchKeywordFlags` (exported by `cargo run -p pob-export -- export --only
//! modstore`). These tests replay keyword flag matching, store operations (add, replace,
//! convert, merge) and queries, and compare. A final property test checks that `ModDb` and
//! `ModList` always give the same query results.

use pob_mods::{
    Mod, ModDb, ModList, ModStorage, ModStorageDyn, convert_mod_chain, match_keyword_flags,
    replace_mod_chain,
};
use pob_types::{KeywordFlags, ModName};
use serde_json::{Map, Value};

/// Loads the fixture as untyped JSON.
fn fixture() -> Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/modstore.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Each case is `[query flags, mod flags, expected (0 or 1)]`.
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

/// Reads a mod from the fixture.
///
/// PoB's mod tables keep tags at numbered keys ("1", "2", ...), so this moves them into a
/// `tags` array, in order, before deserializing.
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

/// A store of either kind, chosen by the case (`"ModDB"` or `"ModList"`).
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

    /// The store as a trait object, so it can go into a mixed chain.
    fn dyn_mut(&mut self) -> &mut dyn ModStorageDyn {
        match self {
            Store::Db(s) => s,
            Store::List(s) => s,
        }
    }

    /// Lists the store's mods in the same order as the Lua side's `dumpStore`.
    ///
    /// A `ModDb` goes name by name (sorted by bytes, skipping empty buckets), then insertion
    /// order within a name. A `ModList` is in insertion order.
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

/// The fields of a mod that the fixture records. List values are dumped as `null`.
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

/// Normalizes PoB's dump for comparison: numbers as `f64`, and a missing source as `""`.
fn normalize(v: &Value) -> Value {
    let mut o = v.as_object().unwrap().clone();
    if let Some(n) = o.get("value").and_then(Value::as_f64) {
        o.insert("value".into(), serde_json::json!(n));
    }
    o.entry("source").or_insert(Value::String(String::new()));
    Value::Object(o)
}

/// Each case runs a list of operations on a store (and maybe a parent store), then compares
/// both stores' contents.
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
                    // `chain` borrows `store` mutably; drop it first so we can borrow again.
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

/// `ModStorage` works as a generic bound (`impl ModStorage`), including `add_list`.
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

// ---- Queries ----

use pob_mods::{ModCfg, ModQuery, ModRead, ModValue};
use pob_types::{ModFlags, ModType, Var};

/// Builds a [`ModCfg`] from a fixture cfg. `false` in the fixture means "no cfg" (`None`).
fn cfg_from(v: &Value) -> Option<ModCfg> {
    if v == &Value::Bool(false) {
        return None;
    }
    Some(ModCfg {
        flags: ModFlags::from_bits_retain(v.get("flags").and_then(Value::as_u64).unwrap_or(0)),
        keyword_flags: KeywordFlags::from_bits_retain(
            v.get("keywordFlags").and_then(Value::as_u64).unwrap_or(0),
        ),
        source: v.get("source").and_then(Value::as_str).map(str::to_string),
        ..ModCfg::default()
    })
}

/// A value as the fixture writes it. List values other than strings use their debug text.
fn value_json(v: &ModValue) -> Value {
    match v {
        ModValue::Number(n) => serde_json::json!(n),
        ModValue::Bool(b) => serde_json::json!(b),
        ModValue::List(l) => match &**l {
            pob_mods::ListValue::Str(s) => serde_json::json!(s),
            other => serde_json::json!(format!("{other:?}")),
        },
    }
}

/// A number, or the string `"nil"` for `None` (how the fixture writes a missing result).
fn num_or_nil(v: Option<f64>) -> Value {
    v.map_or(serde_json::json!("nil"), |n| serde_json::json!(n))
}

/// Numbers compare as f64 (the fixture writes integral floats as integers).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

/// Runs one fixture query (`call["fn"]` names it, e.g. `"Sum"`) and returns its result as JSON.
///
/// PoB's `ModList` has no `HasMod`, so the Lua side writes `"skip"` for it unless every store
/// in the chain is a `ModDB`; `has_mod_ok` mirrors that.
fn run_call(q: &ModQuery, call: &Value, cfg: Option<&ModCfg>, has_mod_ok: bool) -> Value {
    let names: Vec<pob_types::ModName> = call
        .get("names")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|n| pob_types::ModName::new(n.as_str().unwrap())).collect())
        .unwrap_or_default();
    let ty = || call.get("type").and_then(Value::as_str).map(|t| ModType::from_name(t).unwrap());
    let var = || Var::new(call["var"].as_str().unwrap());
    match call["fn"].as_str().unwrap() {
        "Sum" => serde_json::json!(q.sum(ty().unwrap(), cfg, &names)),
        "More" => serde_json::json!(q.more(cfg, &names)),
        "Flag" => serde_json::json!(q.flag(cfg, &names)),
        "Override" => q.override_value(cfg, &names).map_or(serde_json::json!("nil"), |v| value_json(&v)),
        "List" => Value::Array(q.list(cfg, &names).iter().map(value_json).collect()),
        "Tabulate" => Value::Array(
            q.tabulate(ty(), cfg, &names)
                .iter()
                .map(|r| serde_json::json!({ "value": value_json(&r.value), "name": r.m.name.as_str(), "source": r.m.source.to_string() }))
                .collect(),
        ),
        "Max" => num_or_nil(q.max(cfg, &names)),
        "Min" => num_or_nil(q.min(cfg, &names)),
        "HasMod" if has_mod_ok => serde_json::json!(q.has_mod(ty().unwrap(), cfg, &names)),
        "HasMod" => serde_json::json!("skip"),
        "GetCondition" => serde_json::json!(q.get_condition(var(), cfg, false)),
        "GetMultiplier" => serde_json::json!(q.get_multiplier(var(), cfg, false)),
        other => panic!("unknown call {other}"),
    }
}

/// Runs every fixture query against every store layout (`ModDb` or `ModList`, with or
/// without a parent) and compares the results.
#[test]
fn queries_match_upstream() {
    let f = fixture();
    let mods: Vec<Mod> = f["query_mods"].as_array().unwrap().iter().map(parse_mod).collect();
    let cfgs: Vec<Option<ModCfg>> =
        f["query_cfgs"].as_array().unwrap().iter().map(cfg_from).collect();
    let mut total = 0;
    let mut wrong = Vec::new();
    for layout in f["queries"].as_array().unwrap() {
        let mut store = Store::new(layout["kind"].as_str().unwrap());
        let mut parent = layout.get("parent").and_then(Value::as_str).map(Store::new);
        // Same split as the Lua side: with a parent, odd (1-based) mods go to the parent.
        for (i, m) in mods.iter().enumerate() {
            let target = match parent.as_mut() {
                Some(p) if (i + 1) % 2 == 1 => p,
                _ => &mut store,
            };
            target.dyn_mut().add_dyn(m.clone());
        }
        set_vars(&mut store, "SetOnStore", 3.0);
        if let Some(p) = parent.as_mut() {
            set_vars(p, "SetOnParent", 4.0);
        }
        let has_mod_ok =
            layout["kind"] == "ModDB" && layout.get("parent").is_none_or(|p| p == "ModDB");
        let mut q = ModQuery::new(store.read());
        if let Some(p) = &parent {
            q = q.with_parent(p.read());
        }
        for r in layout["results"].as_array().unwrap() {
            total += 1;
            let cfg = cfgs[r["cfg"].as_u64().unwrap() as usize - 1].as_ref();
            let got = run_call(&q, &r["call"], cfg, has_mod_ok);
            if !same(&got, &r["result"]) {
                wrong.push(format!(
                    "{} cfg#{} {}: upstream {}, ours {}",
                    layout["name"], r["cfg"], r["call"], r["result"], got
                ));
            }
        }
    }
    assert_eq!(total, 1536);
    assert!(
        wrong.is_empty(),
        "{} of {total} queries differ:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(25)].join("\n")
    );
}

/// Sets one condition and the `Stored` multiplier directly on a store, as the Lua side does.
fn set_vars(store: &mut Store, condition: &str, stored: f64) {
    let (conds, mults) = match store {
        Store::Db(s) => (&mut s.conditions, &mut s.multipliers),
        Store::List(s) => (&mut s.conditions, &mut s.multipliers),
    };
    conds.insert(Var::new(condition), true);
    mults.insert(Var::new("Stored"), stored);
}

impl Store {
    /// The store as a read-only trait object, for building a [`ModQuery`].
    fn read(&self) -> &dyn ModRead {
        match self {
            Store::Db(s) => s,
            Store::List(s) => s,
        }
    }
}

/// Deterministic pseudo-random numbers for the property test (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// A random element of `items`. `T: Copy` lets us return it by value.
    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[(self.next() % items.len() as u64) as usize]
    }
}

/// Property test: random mods go into both a `ModDb` and a `ModList`, and every query must
/// give the same answer on both.
#[test]
fn mod_db_and_mod_list_give_equal_results() {
    let names = ["Life", "Mana", "Damage", "Speed", "SupportManaMultiplier", "Keystone"];
    let types = [
        ModType::Base,
        ModType::Inc,
        ModType::More,
        ModType::Flag,
        ModType::Override,
        ModType::Max,
        ModType::Min,
        ModType::List,
        ModType::Chance,
    ];
    let flag_sets = [
        ModFlags::empty(),
        ModFlags::Attack,
        ModFlags::Attack | ModFlags::Melee,
        ModFlags::Spell,
        ModFlags::Hit,
    ];
    let kw_sets = [
        KeywordFlags::empty(),
        KeywordFlags::Hit,
        KeywordFlags::Attack | KeywordFlags::Spell,
        KeywordFlags::Attack | KeywordFlags::Spell | KeywordFlags::MatchAll,
    ];
    let sources = ["Tree:1", "Item:2:Ring", "Skill:Fireball", "Config"];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..300 {
        let mut db = ModDb::new();
        let mut list = ModList::new();
        for _ in 0..(rng.next() % 40) {
            let ty = rng.pick(&types);
            let value: ModValue = match ty {
                ModType::Flag => ModValue::Bool(rng.next() % 3 != 0),
                ModType::List => serde_json::from_value::<pob_mods::ListValue>(serde_json::json!(
                    "Ancestral Bond"
                ))
                .map(|l| ModValue::List(Box::new(l)))
                .unwrap(),
                _ => ModValue::Number((rng.next() % 2001) as f64 / 10.0 - 50.0),
            };
            let m = Mod::new(rng.pick(&names), ty, value)
                .with_flags(rng.pick(&flag_sets))
                .with_keyword_flags(rng.pick(&kw_sets))
                .with_source(rng.pick(&sources));
            db.add_mod(m.clone());
            list.add_mod(m);
        }
        for _ in 0..20 {
            let cfg = ModCfg {
                flags: rng.pick(&flag_sets) | rng.pick(&flag_sets),
                keyword_flags: rng.pick(&kw_sets),
                source: (rng.next() % 3 == 0)
                    .then(|| rng.pick(&["Tree", "Item", "Skill"]).to_string()),
                ..ModCfg::default()
            };
            let cfg = (rng.next() % 5 != 0).then_some(cfg);
            let picked: Vec<pob_types::ModName> = (0..1 + rng.next() % 3)
                .map(|_| pob_types::ModName::new(rng.pick(&names)))
                .collect();
            let (a, b) = (db.query(), list.query());
            let c = cfg.as_ref();
            let ctx = format!("round {round}, cfg {cfg:?}, names {picked:?}");
            for ty in types {
                assert_eq!(a.sum(ty, c, &picked), b.sum(ty, c, &picked), "sum {ty} {ctx}");
                assert_eq!(
                    a.has_mod(ty, c, &picked),
                    b.has_mod(ty, c, &picked),
                    "has_mod {ty} {ctx}"
                );
                assert_eq!(
                    a.tabulate(Some(ty), c, &picked),
                    b.tabulate(Some(ty), c, &picked),
                    "tabulate {ty} {ctx}"
                );
            }
            assert_eq!(a.more(c, &picked), b.more(c, &picked), "more {ctx}");
            assert_eq!(a.flag(c, &picked), b.flag(c, &picked), "flag {ctx}");
            assert_eq!(
                a.override_value(c, &picked),
                b.override_value(c, &picked),
                "override {ctx}"
            );
            assert_eq!(a.list(c, &picked), b.list(c, &picked), "list {ctx}");
            assert_eq!(a.max(c, &picked), b.max(c, &picked), "max {ctx}");
            assert_eq!(a.min(c, &picked), b.min(c, &picked), "min {ctx}");
            assert_eq!(
                a.tabulate(None, c, &picked),
                b.tabulate(None, c, &picked),
                "tabulate any {ctx}"
            );
        }
    }
}
