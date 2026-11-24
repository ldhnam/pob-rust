//! Config option `apply` functions checked against Path of Building.
//!
//! The fixture `tests/fixtures/config_apply.json.gz` runs every option's `apply` function in a
//! new PoB build for sample values (each list choice, two numbers, `true`) and records the
//! player and enemy mods it adds and the placeholders and inputs it changes. Regenerate it with
//! `cargo run -p pob-export -- export --only config_apply`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use pob_build::config_mods::ConfigEnv;
use pob_build::model::{ConfigSet, ConfigValue, LoadContext};
use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn value(v: &Value) -> Option<ConfigValue> {
    match v {
        Value::Bool(b) => Some(ConfigValue::Bool(*b)),
        Value::Number(n) => n.as_f64().map(ConfigValue::Number),
        Value::String(s) => Some(ConfigValue::String(s.clone())),
        _ => None,
    }
}

fn values(v: &Value) -> BTreeMap<String, ConfigValue> {
    v.as_object().into_iter().flatten().filter_map(|(k, x)| Some((k.clone(), value(x)?))).collect()
}

/// What changed from `before` to `after`, in the fixture's form (`"<nil>"` for removed).
fn changes(before: &BTreeMap<String, ConfigValue>, after: &BTreeMap<String, ConfigValue>) -> Value {
    let json = |v: &ConfigValue| match v {
        ConfigValue::Number(n) => serde_json::json!(n),
        ConfigValue::String(s) => serde_json::json!(s),
        ConfigValue::Bool(b) => serde_json::json!(b),
    };
    let mut out = serde_json::Map::new();
    for (k, v) in after {
        if before.get(k) != Some(v) {
            out.insert(k.clone(), json(v));
        }
    }
    for k in before.keys().filter(|k| !after.contains_key(*k)) {
        out.insert(k.clone(), Value::from("<nil>"));
    }
    Value::Object(out)
}

/// Numbers in one form; an empty list equals an empty map (Lua has one empty table).
fn norm(v: &Value) -> Value {
    match v {
        Value::Number(n) => serde_json::json!(n.as_f64().unwrap()),
        Value::Array(a) if a.is_empty() => serde_json::json!({}),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), norm(v))).collect()),
        other => other.clone(),
    }
}

#[test]
fn config_options_apply_like_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-build/tests/fixtures/config_apply.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let level = fixture["characterLevel"].as_u64().unwrap() as u32;
    let base = ConfigSet {
        input: values(&fixture["input"]),
        placeholder: values(&fixture["placeholder"]),
        ..ConfigSet::default()
    };
    let cases = fixture["cases"].as_array().unwrap();
    let mut failures = Vec::new();
    let mut stubs = 0;
    for case in cases {
        let var = case["var"].as_str().unwrap();
        let position = case["position"].as_u64().unwrap() as usize;
        let val = value(&case["value"]).unwrap();
        let mut set = base.clone();
        set.input.insert(var.to_string(), val.clone());
        let env = ConfigEnv::new(&set, level, &ctx);
        let (mods, enemy) = (ConfigEnv::new_mod_list(), ConfigEnv::new_mod_list());
        if let Err(e) = env.apply(position, &val, &mods, &enemy) {
            if e.contains("isn't ported") {
                stubs += 1;
            } else {
                failures.push(format!("{var} = {val:?}: {e}"));
            }
            continue;
        }
        let what = format!("{var} = {val:?}");
        let ours = ConfigEnv::mods_in(&mods).unwrap();
        let theirs = mods_from_json(case["mods"].clone()).unwrap_or_default();
        if !same_mods(&Some(ours.clone()), &Some(theirs.clone())) {
            failures.push(format!("{what}: mods\n      ours {ours:?}\n      pob  {theirs:?}"));
        }
        let ours = ConfigEnv::mods_in(&enemy).unwrap();
        let theirs = mods_from_json(case["enemyMods"].clone()).unwrap_or_default();
        if !same_mods(&Some(ours.clone()), &Some(theirs.clone())) {
            failures
                .push(format!("{what}: enemy mods\n      ours {ours:?}\n      pob  {theirs:?}"));
        }
        let ph = changes(&set.placeholder, &env.placeholder());
        if norm(&ph) != norm(&case["placeholders"]) {
            failures.push(format!("{what}: placeholders ours {ph}, pob {}", case["placeholders"]));
        }
        let mut after = env.input();
        after.insert(var.to_string(), val.clone());
        let inputs = changes(&set.input, &after);
        if norm(&inputs) != norm(&case["inputs"]) {
            failures.push(format!("{what}: inputs ours {inputs}, pob {}", case["inputs"]));
        }
        if (env.enemy_level() - case["enemyLevel"].as_f64().unwrap()).abs() > 1e-9 {
            failures.push(format!(
                "{what}: enemy level {} vs {}",
                env.enemy_level(),
                case["enemyLevel"]
            ));
        }
    }
    for f in failures.iter().take(30) {
        eprintln!("{f}");
    }
    eprintln!("{} cases, {stubs} for options not ported yet", cases.len());
    assert!(failures.is_empty(), "{} of {} cases differ", failures.len(), cases.len());
}
