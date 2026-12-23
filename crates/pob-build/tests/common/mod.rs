//! What the tests against Path of Building's state after loading or importing share.

use std::io::Read;
use std::path::PathBuf;

use serde_json::{Value, json};

/// Reads `tests/fixtures/<name>.json.gz`.
pub fn fixture(name: &str) -> Value {
    let path = format!("crates/pob-build/tests/fixtures/{name}.json.gz");
    let file = std::fs::File::open(root().join(path)).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Drops nulls, turns numbers into one form and treats an empty list like an empty map (Lua
/// has one empty table).
pub fn norm(v: &Value) -> Value {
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
pub fn diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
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
        (Value::Array(x), Value::Array(y)) => {
            let only = |a: &[Value], b: &[Value]| {
                let extra: Vec<String> =
                    a.iter().filter(|v| !b.contains(v)).map(Value::to_string).collect();
                extra.join(" ")
            };
            out.push(format!("{path}: only ours [{}], only pob [{}]", only(x, y), only(y, x)));
        }
        _ if a != b => out.push(format!("{path}: ours {a}, pob {b}")),
        _ => {}
    }
}

/// Applies the loose comparisons to PoB's state: it marks every empty jewel socket of the active spec with
/// item 0, and those are dropped.
pub fn loosen(pob: &mut Value) {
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
