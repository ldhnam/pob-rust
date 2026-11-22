//! Checks that every mod in Path of Building's ModCache reads into our typed structs.
//!
//! The ModCache is PoB's cache of parsed mod lines (the mod parser's test fixture, as JSON).
//! Every entry must deserialize into `Mod`, `Tag` and `ModValue` with no unknown tag types,
//! fields or value shapes, and must survive a serialize/deserialize round trip.

use std::collections::{BTreeMap, HashMap};

use pob_mods::{ActorRef, ListValue, Mod, ModSource, ModValue, Tag};
use pob_types::{ModFlags, ModName, ModType, StatKey, Var};
use serde::Deserialize;

/// One ModCache line: its mods (`None` if the line didn't parse) and any unparsed extra text.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheEntry {
    mods: Option<Vec<Mod>>,
    #[allow(dead_code)]
    extra: Option<String>,
}

/// Loads the fixture, failing with every line that doesn't deserialize.
fn load() -> BTreeMap<String, CacheEntry> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pob-modparser/tests/fixtures/modcache.json");
    let text = std::fs::read_to_string(path).unwrap();
    let raw: BTreeMap<String, serde_json::Value> = serde_json::from_str(&text).unwrap();
    let mut failures = Vec::new();
    let mut cache = BTreeMap::new();
    for (line, value) in raw {
        match CacheEntry::deserialize(&value) {
            Ok(entry) => {
                cache.insert(line, entry);
            }
            Err(e) => failures.push(format!("{line:?}: {e}")),
        }
    }
    assert!(failures.is_empty(), "{} lines failed:\n{}", failures.len(), failures.join("\n"));
    cache
}

/// The mods for one line. `'a` says the returned slice borrows from `cache`.
fn mods<'a>(cache: &'a BTreeMap<String, CacheEntry>, line: &str) -> &'a [Mod] {
    cache[line].mods.as_deref().unwrap()
}

#[test]
fn every_modcache_entry_deserializes() {
    let cache = load();
    assert_eq!(cache.len(), 23277);
    let all: Vec<&Mod> = cache.values().flat_map(|e| e.mods.iter().flatten()).collect();
    assert_eq!(all.len(), 23400, "mods in upstream v2.68.1 Data/ModCache.lua");

    // The tag types PoB uses show up, with the counts from an audit of the data.
    let mut tag_counts: HashMap<&str, usize> = HashMap::new();
    for m in &all {
        for t in &m.tags {
            *tag_counts.entry(t.type_name()).or_default() += 1;
        }
    }
    // 2942 in the data, minus 3 after a nil hole (see docs/upstream-quirks.md, Q10).
    assert_eq!(tag_counts["Condition"], 2939);
    assert_eq!(tag_counts["SocketedIn"], 1467);
    assert_eq!(tag_counts["Multiplier"], 701);
    assert_eq!(tag_counts["MeleeProximity"], 1);
    // 22 of the 26 tag types; SkillPart, BaseFlag, Limit and MonsterTag come from other data.
    assert_eq!(tag_counts.len(), 22, "tag types in the ModCache: {tag_counts:?}");

    // Mod types appear, including CHANCE and the mixed-case "Flag"
    // (see docs/upstream-quirks.md, Q9).
    let mut type_counts: HashMap<Option<ModType>, usize> = HashMap::new();
    for m in &all {
        *type_counts.entry(m.ty).or_default() += 1;
    }
    assert_eq!(type_counts[&Some(ModType::Chance)], 10);
    assert_eq!(type_counts[&Some(ModType::NumericFlag)], 9);
    assert_eq!(type_counts[&Some(ModType::List)], 4590);
}

#[test]
fn values_and_tags_are_typed() {
    let cache = load();

    let m = &mods(&cache, "+10 to Strength")[0];
    assert_eq!(m.name, ModName::new("Str"));
    assert_eq!(m.ty, Some(ModType::Base));
    assert_eq!(m.value, ModValue::Number(10.0));
    assert!(m.tags.is_empty());
    assert_eq!(m.source, ModSource::Unset);

    // A Multiplier tag with a global limit.
    let doubled = &mods(&cache, "(2-4)% chance to deal Double Damage")[0];
    match &doubled.tags[..] {
        [Tag::Multiplier { var, global_limit, global_limit_key, .. }] => {
            assert_eq!(*var, Some(Var::new("DamageDoubled")));
            assert_eq!(*global_limit, Some(100.0));
            assert_eq!(global_limit_key.as_deref(), Some("DamageDoubledLimit"));
        }
        other => panic!("{other:?}"),
    }

    // Nested mods in LIST payloads keep their own tags and flags.
    let minion = cache
        .values()
        .flat_map(|e| e.mods.iter().flatten())
        .find(|m| m.name == "MinionModifier")
        .unwrap();
    match &minion.value {
        ModValue::List(l) => assert!(matches!(**l, ListValue::Mod(_))),
        other => panic!("{other:?}"),
    }

    // A source string.
    let kitava = cache
        .values()
        .flat_map(|e| e.mods.iter().flatten())
        .find(|m| m.name == "KitavaTriggerChance")
        .unwrap();
    assert_eq!(kitava.source, ModSource::Other("Kitava's Thirst".into()));

    // An actor reference and a stat key.
    let per_stat = cache
        .values()
        .flat_map(|e| e.mods.iter().flatten())
        .flat_map(|m| &m.tags)
        .find_map(|t| match t {
            Tag::PerStat { actor: Some(a), stat: Some(s), .. } => Some((*a, *s)),
            _ => None,
        })
        .unwrap();
    assert!(matches!(per_stat.0, ActorRef::Player | ActorRef::Enemy | ActorRef::Parent));
    assert!(StatKey::get(per_stat.1.as_str()).is_some());
    assert_eq!(ModFlags::default(), ModFlags::empty());
}

#[test]
fn ipairs_holes_drop_later_tags() {
    // The parser passes `nil` before the tag, so Lua's `ipairs` stops before it and PoB
    // ignores the Sacrificial Zeal condition (see docs/upstream-quirks.md, Q10).
    let cache = load();
    let m = &mods(
        &cache,
        "Hits have 15% chance to ignore Enemy Physical Damage Reduction while you have Sacrificial Zeal",
    )[0];
    assert_eq!(m.name, ModName::new("ChanceToIgnoreEnemyPhysicalDamageReduction"));
    assert!(m.tags.is_empty());
}

#[test]
fn numeric_strings_are_numbers() {
    // Captures left as strings ("4", "10") act as numbers in Lua arithmetic
    // (see docs/upstream-quirks.md, Q11).
    let cache = load();
    let m = &mods(&cache, "Bone Offering has 11% increased Effect")[0];
    assert_eq!(m.value, ModValue::Number(11.0));
    let rage = &mods(&cache, "1% less Damage taken per 5 Rage, up to a maximum of 30%")[0];
    match &rage.tags[..] {
        [Tag::Multiplier { div, limit, limit_neg_total, .. }] => {
            assert_eq!(*div, Some(5.0));
            assert_eq!(*limit, Some(-30.0));
            assert!(*limit_neg_total);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn source_strings_round_trip() {
    for s in ["Tree:47175", "Item:3:Kaom's Heart", "Skill:Fireball", "Base", "Kitava's Thirst"] {
        assert_eq!(ModSource::parse(s).to_string(), s);
    }
    assert_eq!(ModSource::parse("Tree:47175").kind(), "Tree");
    assert_eq!(ModSource::parse("Item:3:Kaom's Heart").kind(), "Item");
    assert_eq!(ModSource::parse("Config:abc").kind(), "Config");
    assert_eq!(ModSource::parse("Tree:notanumber"), ModSource::Other("Tree:notanumber".into()));
}

#[test]
fn unknown_fields_and_tags_are_rejected() {
    let bad_field = r#"{"name":"Life","type":"BASE","value":1,"flags":0,"keywordFlags":0,"tags":[{"type":"Condition","var":"X","bogus":1}]}"#;
    assert!(serde_json::from_str::<Mod>(bad_field).is_err());
    let bad_tag = r#"{"name":"Life","type":"BASE","value":1,"tags":[{"type":"NoSuchTag"}]}"#;
    assert!(serde_json::from_str::<Mod>(bad_tag).is_err());
    let bad_value = r#"{"name":"Life","type":"BASE","value":"lots"}"#;
    assert!(serde_json::from_str::<Mod>(bad_value).is_err());
    let ok = r#"{"name":"Life","type":"BASE","value":1}"#;
    assert!(serde_json::from_str::<Mod>(ok).is_ok());
}

#[test]
fn every_mod_round_trips_through_serialize() {
    let cache = load();
    let mut bad = Vec::new();
    for (line, e) in &cache {
        for m in e.mods.iter().flatten() {
            let json = serde_json::to_value(m).unwrap();
            match serde_json::from_value::<Mod>(json.clone()) {
                Ok(back) if &back == m => {}
                Ok(back) => bad.push(format!("{line:?}: {m:?} != {back:?}")),
                Err(err) => bad.push(format!("{line:?}: {json} -> {err}")),
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} mods don't round-trip:\n{}",
        bad.len(),
        bad[..bad.len().min(10)].join("\n")
    );
}
