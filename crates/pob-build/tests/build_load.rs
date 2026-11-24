//! Whole-build loading checked against Path of Building.
//!
//! The fixture `tests/fixtures/build_load.json.gz` holds PoB's state after loading each
//! committed build file (the hand corpus, PoB-saved files and `tests/fixtures/load/`), taken just
//! before its first calculation. Regenerate it with
//! `cargo run -p pob-export -- export --only build_load`.
//!
//! Compared loosely:
//! - Placeholders of the active config set, and the `enemyDamageType` input: option `apply`
//!   functions (not ported yet) compute them.
//! - Jewel sockets: PoB marks every empty socket of the active spec with item 0; those are
//!   dropped before comparing.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Drops nulls, turns numbers into one form and treats an empty list like an empty map (Lua
/// has one empty table).
fn norm(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(a) if a.is_empty() => json!({}),
        Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
        Value::Object(o) => Value::Object(
            o.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), norm(v))).collect(),
        ),
        other => other.clone(),
    }
}

/// Lists the differences between two JSON values.
fn diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                let n = Value::Null;
                diff(&format!("{path}.{k}"), x.get(k).unwrap_or(&n), y.get(k).unwrap_or(&n), out);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff(&format!("{path}[{i}]"), p, q, out);
            }
        }
        _ if a != b => out.push(format!("{path}: ours {a}, pob {b}")),
        _ => {}
    }
}

/// Applies the loose comparisons described at the top of the file to PoB's state.
fn loosen(pob: &mut Value) {
    for spec in pob["tree"]["specs"].as_array_mut().unwrap() {
        if let Some(j) = spec["jewels"].as_object_mut() {
            j.retain(|_, v| v.as_f64() != Some(0.0));
        }
    }
    // A slot's `active` false and empty `pbURL` mean the same as unset ones.
    for set in pob["items"]["itemSets"].as_array_mut().unwrap() {
        for slot in set["slots"].as_object_mut().into_iter().flat_map(|o| o.values_mut()) {
            if let Some(o) = slot.as_object_mut() {
                o.retain(|k, v| {
                    !(k == "active" && v == &json!(false)) && !(k == "pbURL" && v == &json!(""))
                });
            }
        }
    }
}

#[test]
fn builds_load_like_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-build/tests/fixtures/build_load.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let builds = fixture["builds"].as_array().unwrap();
    for pob in builds {
        let name = pob["file"].as_str().unwrap();
        let xml = std::fs::read_to_string(root().join(name)).unwrap();
        let build = match load_build(&xml, &ctx) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        let mut mine = norm(&build.to_json());
        let mut theirs = norm(pob);
        // PoB recomputes the active config set's placeholders, and the boss preset option
        // writes `enemyDamageType`; both come from option `apply` functions (not ported yet).
        for v in [&mut mine, &mut theirs] {
            let active = v["config"]["activeConfigSet"].clone();
            for set in v["config"]["sets"].as_array_mut().unwrap() {
                if set["id"] == active {
                    set["placeholder"] = json!({});
                }
                if let Some(input) = set["input"].as_object_mut() {
                    input.remove("enemyDamageType");
                }
            }
        }
        loosen(&mut theirs);
        theirs.as_object_mut().unwrap().remove("file");
        let mut d = Vec::new();
        diff("", &mine, &theirs, &mut d);
        if !d.is_empty() {
            failures.push(format!("{name}:\n    {}", d.join("\n    ")));
        }
    }
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} builds differ", failures.len(), builds.len());
}
