//! The misc calculator checked against Path of Building.
//!
//! The fixture `tests/fixtures/calc_calculator.json.gz` holds PoB's player outputs from
//! `calcs.getMiscCalculator` (what node power and item comparisons use) on some calc test
//! builds, with no override, a condition, a node added, a node removed and an amulet swapped in.
//! Regenerate it with `cargo run -p pob-export -- export --only calc_calculator`.
//!
//! Each case's output table must match PoB's in full: every output PoB has, with the same
//! value, and no other.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::env::{CalcOverride, OutputValue};
use pob_calc::output::MiscCalculator;
use serde_json::Value;

/// Numbers equal at 14 significant digits, as PoB's outputs are compared everywhere.
fn same_number(a: f64, b: f64) -> bool {
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn misc_calculator_matches_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/calc_calculator.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let cases = fixture["cases"].as_array().unwrap();
    for case in cases {
        let name = format!("{} ({})", case["file"].as_str().unwrap(), case["case"]);
        let xml = std::fs::read_to_string(root().join(case["file"].as_str().unwrap())).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let mut ov = CalcOverride::default();
        for c in case["conditions"].as_array().into_iter().flatten() {
            ov.conditions.push(c.as_str().unwrap().to_string());
        }
        if let Some(id) = case["addNode"].as_u64() {
            ov.add_nodes.insert(id as u32);
        }
        if let Some(id) = case["removeNode"].as_u64() {
            ov.remove_nodes.insert(id as u32);
        }
        if let Some(raw) = case["item"].as_str() {
            let mut item = pob_items::parse_item(raw, None, false, &ctx.items);
            item.build_mod_list(&ctx.items);
            ov.rep_slot = Some((case["slot"].as_str().unwrap().to_string(), Some(item)));
        }
        let calculator = MiscCalculator::new(&build, &ctx);
        let env = calculator.calc(ov, true);
        let theirs = case["player"].as_object().unwrap();
        let missing: Vec<&String> =
            theirs.keys().filter(|k| !env.player.output.contains_key(k.as_str())).collect();
        if !missing.is_empty() {
            failures.push(format!("{name}: missing {missing:?}"));
        }
        for (field, ours) in &env.player.output {
            let theirs = &theirs.get(field).cloned().unwrap_or(Value::Null);
            let theirs_num = match theirs.as_str() {
                Some("inf") => Some(f64::INFINITY),
                Some("-inf") => Some(f64::NEG_INFINITY),
                _ => theirs.as_f64(),
            };
            let same = match ours {
                OutputValue::Num(a) => theirs_num.is_some_and(|b| same_number(*a, b)),
                OutputValue::Bool(a) => theirs.as_bool() == Some(*a),
                OutputValue::Str(a) => theirs.as_str() == Some(a.as_str()),
            };
            if !same {
                failures.push(format!("{name}: {field} ours {ours:?} pob {theirs}"));
            }
        }
    }
    eprintln!("{} calculator cases checked; {} differences", cases.len(), failures.len());
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(cases.len() >= 30, "only {} cases", cases.len());
    assert!(failures.is_empty(), "{} differences", failures.len());
}
