//! `apply_range` checked against Path of Building's `itemLib.applyRange`.
//!
//! The fixture `tests/fixtures/apply_range.json` holds a sample of unique and affix mod lines,
//! each with PoB's result at several ranges and scalars (or the error PoB raised). Regenerate it
//! with `cargo run -p pob-export -- export --only apply_range`.

use std::path::PathBuf;

use pob_items::range::{ModScalability, Range, apply_range};
use serde_json::Value;

#[test]
fn apply_range_matches_pob() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(root.join("tests/fixtures/apply_range.json")).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let scal_text =
        std::fs::read_to_string(root.join("../../data/poe1/mod_scalability.json")).unwrap();
    let table = ModScalability::from_json(&serde_json::from_str(&scal_text).unwrap()).unwrap();
    let combos: Vec<(Range, Option<f64>, Option<f64>)> = fixture["combos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let range = match &c["range"] {
                Value::Array(a) => Range::Each(a.iter().map(|x| x.as_f64().unwrap()).collect()),
                v => Range::All(v.as_f64().unwrap()),
            };
            (range, c["valueScalar"].as_f64(), c["baseValueScalar"].as_f64())
        })
        .collect();
    let mut failures = Vec::new();
    let mut checked = 0;
    for case in fixture["cases"].as_array().unwrap() {
        let line = case["line"].as_str().unwrap();
        for (i, (range, vs, bvs)) in combos.iter().enumerate() {
            let expected = case["out"][i].as_str().unwrap();
            let ours = apply_range(line, range, *vs, *bvs, &table);
            checked += 1;
            let ok = match &ours {
                Ok(s) => s == expected,
                Err(_) => expected.starts_with("error: "),
            };
            if !ok {
                failures
                    .push(format!("{line:?} combo {i}:\n    ours {ours:?}\n    pob  {expected:?}"));
            }
        }
    }
    for f in failures.iter().take(20) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {checked} results differ", failures.len());
}
