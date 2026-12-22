//! Checks that `EvalMod` and `ScaleAddMod` give the same results as Path of Building.
//!
//! `tests/fixtures/modstore.json` holds cases with results computed by running PoB's Lua code
//! (exported by `pob-export`). These tests replay the `eval` and `scale` cases with mock actors
//! ([`MockActor`]) and items ([`MockItem`]) and compare our results with PoB's.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use pob_mods::{
    Actor, ActorRef, GemInfo, ItemView, ListValue, Mod, ModCfg, ModDb, ModList, ModQuery, ModRead,
    ModStorage, ModValue,
};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType, SkillType, SkillTypes, StatKey, Var};
use serde_json::{Map, Value};

/// Loads the fixture as untyped JSON.
fn fixture() -> Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/modstore.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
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

/// A test item with fixed properties and mod lines.
#[derive(Debug)]
struct MockItem {
    name: String,
    rarity: String,
    item_type: String,
    corrupted: bool,
    shaper: bool,
    elder: bool,
    lines: Vec<String>,
}

impl ItemView for MockItem {
    fn name(&self) -> &str {
        &self.name
    }
    fn rarity(&self) -> &str {
        &self.rarity
    }
    fn item_type(&self) -> &str {
        &self.item_type
    }
    fn corrupted(&self) -> bool {
        self.corrupted
    }
    fn shaper(&self) -> bool {
        self.shaper
    }
    fn elder(&self) -> bool {
        self.elder
    }
    fn find_modifier_substring(&self, substring: &str, _slot: &str) -> bool {
        self.lines.iter().any(|l| l.to_lowercase().contains(substring))
    }
}

/// Builds a [`MockItem`] from a fixture item; missing fields default to empty or false.
fn mock_item(v: &Value) -> MockItem {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    MockItem {
        name: s("name"),
        rarity: s("rarity"),
        item_type: s("type"),
        corrupted: b("corrupted"),
        shaper: b("shaper"),
        elder: b("elder"),
        lines: v
            .get("lines")
            .and_then(Value::as_array)
            .map_or(Vec::new(), |a| a.iter().map(|l| l.as_str().unwrap().to_string()).collect()),
    }
}

/// The store a case runs against: a `ModDb` or a `ModList`, as the case asks.
enum MockStore {
    Db(ModDb),
    List(ModList),
}

/// A test actor with a store, fixed outputs, optional items, and links to other actors.
struct MockActor {
    store: MockStore,
    output: HashMap<StatKey, f64>,
    /// Links to other actors. Player and enemy link to each other, so the links are added
    /// after both exist: `RefCell` allows that change through a shared reference.
    /// The actors are leaked (see [`leak`]) so the links can be `&'static`.
    links: RefCell<HashMap<ActorRef, &'static MockActor>>,
    /// Varunastra's added weapon conditions (see `Actor::all_one_hand_added`).
    added: HashMap<Var, bool>,
    items: Option<Vec<(String, MockItem)>>,
    monster_tags: Option<Vec<String>>,
}

impl MockActor {
    fn new(store: MockStore) -> MockActor {
        MockActor {
            store,
            output: HashMap::new(),
            links: RefCell::new(HashMap::new()),
            added: HashMap::new(),
            items: None,
            monster_tags: None,
        }
    }
    /// The store as a `&dyn ModRead`, whichever kind it is.
    fn read(&self) -> &dyn ModRead {
        match &self.store {
            MockStore::Db(s) => s,
            MockStore::List(s) => s,
        }
    }
}

impl Actor for MockActor {
    fn mod_query(&self) -> ModQuery<'_> {
        ModQuery::new(self.read()).with_actor(self)
    }
    fn link(&self, which: ActorRef) -> Option<&dyn Actor> {
        self.links.borrow().get(&which).map(|a| *a as &dyn Actor)
    }
    fn output(&self, stat: StatKey) -> Option<f64> {
        self.output.get(&stat).copied()
    }
    fn all_one_hand_added(&self, var: Var) -> Option<bool> {
        self.added.get(&var).copied()
    }
    fn has_item_list(&self) -> bool {
        self.items.is_some()
    }
    fn item(&self, slot: &str) -> Option<&dyn ItemView> {
        self.items.as_ref()?.iter().find(|(s, _)| s == slot).map(|(_, i)| i as &dyn ItemView)
    }
    fn items(&self) -> Vec<(String, &dyn ItemView)> {
        self.items.iter().flatten().map(|(s, i)| (s.clone(), i as &dyn ItemView)).collect()
    }
    fn monster_tags(&self) -> Option<&[String]> {
        self.monster_tags.as_deref()
    }
}

/// The `(key, value)` pairs of a JSON object, or nothing if it is missing.
fn vars(v: Option<&Value>) -> impl Iterator<Item = (String, Value)> {
    v.and_then(Value::as_object).cloned().unwrap_or_default().into_iter()
}

/// Builds a [`ModCfg`] from a fixture `cfg` object (`None` when the case has no cfg).
fn cfg_from(spec: Option<&Value>) -> Option<ModCfg> {
    let spec = spec?;
    let s = |k: &str| spec.get(k).and_then(Value::as_str).map(str::to_string);
    let n = |k: &str| spec.get(k).and_then(Value::as_f64);
    let mut cfg = ModCfg {
        flags: ModFlags::from_bits_retain(spec.get("flags").and_then(Value::as_u64).unwrap_or(0)),
        keyword_flags: KeywordFlags::from_bits_retain(
            spec.get("keywordFlags").and_then(Value::as_u64).unwrap_or(0),
        ),
        skill_name: s("skillName"),
        summon_skill_name: s("summonSkillName"),
        skill_id: s("skillId"),
        skill_dist: n("skillDist"),
        skill_part: n("skillPart").map(|v| v as u32),
        slot_name: s("slotName"),
        socket_num: n("socketNum").map(|v| v as u32),
        socket_color: s("socketColor"),
        strength_gems: n("strengthGems"),
        dexterity_gems: n("dexterityGems"),
        intelligence_gems: n("intelligenceGems"),
        actor: s("actor"),
        ..ModCfg::default()
    };
    if let Some(types) = spec.get("skillTypes").and_then(Value::as_array) {
        cfg.skill_types = Some(
            types
                .iter()
                .map(|t| SkillType::from_id(t.as_u64().unwrap() as u8).unwrap())
                .collect::<SkillTypes>(),
        );
    }
    if let Some(flags) = spec.get("baseFlags").and_then(Value::as_array) {
        cfg.base_flags = Some(flags.iter().map(|f| f.as_str().unwrap().to_string()).collect());
    }
    for (k, v) in vars(spec.get("skillCond")) {
        cfg.skill_cond.insert(Var::new(&k), v.as_bool().unwrap());
    }
    for (k, v) in vars(spec.get("skillStats")) {
        cfg.skill_stats.insert(StatKey::new(&k), v.as_f64().unwrap());
    }
    if let Some(g) = spec.get("skillGem") {
        cfg.skill_gem = Some(GemInfo {
            name: g["name"].as_str().unwrap().to_string(),
            tags: g["tags"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t.as_str().unwrap().to_string())
                .collect(),
        });
    }
    Some(cfg)
}

/// Moves an actor to the heap and never frees it, giving a `&'static` reference.
/// Fine in a test; it keeps the actor links simple.
fn leak(a: MockActor) -> &'static MockActor {
    Box::leak(Box::new(a))
}

/// The number in a value, looking inside nested-mod and keyed-data list values.
fn number_of(v: &ModValue) -> Option<f64> {
    match v {
        ModValue::Number(n) => Some(*n),
        ModValue::List(l) => match &**l {
            ListValue::Mod(p) => p.inner.value.as_number(),
            ListValue::Data(d) => match d.value {
                Some(pob_mods::DataValue::Number(n)) => Some(n),
                _ => None,
            },
            _ => None,
        },
        ModValue::Bool(_) => None,
    }
}

/// Each case builds a store and actors, then runs `sum`, `more` or `tabulate` on the mod's
/// name and compares the result.
#[test]
fn eval_mod_matches_upstream() {
    let f = fixture();
    let mut wrong = Vec::new();
    for case in f["eval"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mods: Vec<Mod> = std::iter::once(&case["mod"])
            .chain(case.get("extra").and_then(Value::as_array).into_iter().flatten())
            .map(parse_mod)
            .collect();
        let conditions: HashMap<Var, bool> = vars(case.get("conditions"))
            .map(|(k, v)| (Var::new(&k), v.as_bool().unwrap()))
            .collect();
        let multipliers: HashMap<Var, f64> = vars(case.get("multipliers"))
            .map(|(k, v)| (Var::new(&k), v.as_f64().unwrap()))
            .collect();
        let store = match case.get("kind").and_then(Value::as_str) {
            Some("ModList") => {
                let mut l = ModList::new();
                l.add_list(mods);
                l.conditions = conditions.into_iter().collect();
                l.multipliers = multipliers.into_iter().collect();
                MockStore::List(l)
            }
            _ => {
                let mut d = ModDb::new();
                d.add_list(mods);
                d.conditions = conditions.into_iter().collect();
                d.multipliers = multipliers.into_iter().collect();
                MockStore::Db(d)
            }
        };
        let mut player = MockActor::new(store);
        for (k, v) in vars(case.get("output")) {
            player.output.insert(StatKey::new(&k), v.as_f64().unwrap());
        }
        for (k, v) in vars(case.get("weaponAdded")) {
            player.added.insert(Var::new(&k), v.as_bool().unwrap());
        }
        if let Some(items) = case.get("items") {
            player.items =
                Some(vars(Some(items)).map(|(slot, spec)| (slot, mock_item(&spec))).collect());
        }
        player.monster_tags = case
            .get("monsterTags")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|t| t.as_str().unwrap().to_string()).collect());
        let player = leak(player);
        if let Some(e) = case.get("enemy") {
            let mut db = ModDb::new();
            for (k, v) in vars(e.get("conditions")) {
                db.conditions.insert(Var::new(&k), v.as_bool().unwrap());
            }
            for (k, v) in vars(e.get("multipliers")) {
                db.multipliers.insert(Var::new(&k), v.as_f64().unwrap());
            }
            let mut enemy = MockActor::new(MockStore::Db(db));
            for (k, v) in vars(e.get("output")) {
                enemy.output.insert(StatKey::new(&k), v.as_f64().unwrap());
            }
            let enemy = leak(enemy);
            enemy.links.borrow_mut().insert(ActorRef::Player, player);
            player.links.borrow_mut().insert(ActorRef::Enemy, enemy);
        }
        let cfg = cfg_from(case.get("cfg"));
        let q = player.mod_query();
        let mod_name = ModName::new(case["mod"]["name"].as_str().unwrap());
        let got: Value = match case.get("sum").and_then(Value::as_str) {
            Some("MORE") => serde_json::json!(q.more(cfg.as_ref(), &[mod_name])),
            Some(ty) => serde_json::json!(q.sum(ModType::from_name(ty).unwrap(), cfg.as_ref(), &[mod_name])),
            None => Value::Array(
                q.tabulate(None, cfg.as_ref(), &[mod_name])
                    .iter()
                    .map(|r| serde_json::json!({ "source": r.m.source.to_string(), "value": number_of(&r.value) }))
                    .collect(),
            ),
        };
        if !same(&got, &case["result"]) {
            wrong.push(format!("{name}: upstream {}, ours {got}", case["result"]));
        }
    }
    assert!(wrong.is_empty(), "{} cases differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Compares JSON values. Numbers compare as `f64`, and an empty Lua table may come out as
/// `[]` or `{}`, so those two count as equal.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Array(x), Value::Object(y)) | (Value::Object(y), Value::Array(x)) => {
            x.is_empty() && y.is_empty()
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

/// Each case scales one mod into a `ModDb` (optionally replacing an existing mod) and compares
/// the resulting values and sources.
#[test]
fn scale_add_mod_matches_upstream() {
    let f = fixture();
    let mut wrong = Vec::new();
    for case in f["scale"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let m = parse_mod(&case["mod"]);
        let mut db = ModDb::new();
        if let Some(e) = case.get("existing") {
            db.add_mod(parse_mod(e));
        }
        let replace = case.get("replace").and_then(Value::as_bool).unwrap_or(false);
        db.scale_add_mod(m.clone(), case["scale"].as_f64().unwrap(), replace);
        let got: Vec<Value> = db
            .mods_named(m.name)
            .iter()
            .map(|m| {
                let value = match &m.value {
                    ModValue::Number(n) => serde_json::json!(n),
                    ModValue::List(l) => match &**l {
                        ListValue::Mod(p) => {
                            serde_json::json!({ "modValue": p.inner.value.as_number() })
                        }
                        ListValue::Data(d) => match d.value {
                            Some(pob_mods::DataValue::Number(n)) => {
                                serde_json::json!({ "value": n })
                            }
                            _ => Value::Null,
                        },
                        _ => Value::Null,
                    },
                    ModValue::Bool(b) => serde_json::json!(b),
                };
                serde_json::json!({ "value": value, "source": m.source.to_string() })
            })
            .collect();
        let got = Value::Array(got);
        if !same(&got, &case["result"]) {
            wrong.push(format!("{name}: upstream {}, ours {got}", case["result"]));
        }
    }
    assert!(wrong.is_empty(), "{} cases differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Guards the fixture: every tag type that `EvalMod` handles must have at least one case.
#[test]
fn every_eval_tag_type_has_an_upstream_case() {
    let f = fixture();
    let mut seen: HashSet<&'static str> = HashSet::new();
    for case in f["eval"].as_array().unwrap().iter().chain(f["scale"].as_array().unwrap()) {
        for t in &parse_mod(&case["mod"]).tags {
            seen.insert(t.type_name());
        }
    }
    let evaluated = [
        "Multiplier",
        "MultiplierThreshold",
        "PerStat",
        "PercentStat",
        "StatThreshold",
        "DistanceRamp",
        "MeleeProximity",
        "Limit",
        "Condition",
        "ActorCondition",
        "ItemCondition",
        "SocketedIn",
        "SkillName",
        "SkillId",
        "SkillPart",
        "SkillType",
        "BaseFlag",
        "SlotName",
        "ModFlagOr",
        "KeywordFlagAnd",
        "MonsterTag",
        "Global",
        "GlobalEffect",
    ];
    let missing: Vec<_> = evaluated.iter().filter(|t| !seen.contains(*t)).collect();
    assert!(missing.is_empty(), "no upstream case for {missing:?}");
}
