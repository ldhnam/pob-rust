//! The public API checked against Path of Building, through its JSON as other programs see it.
//!
//! It uses the calc engine's fixture (`pob-calc/tests/fixtures/calc_output.json.gz`), with each
//! build passed as a share code.

use std::io::Read;
use std::path::PathBuf;

use pob_engine::{Engine, Error, GameData};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Equal, with numbers compared at 14 significant digits as everywhere in this project.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b || format!("{a:.13e}") == format!("{b:.13e}"),
        _ => a == b,
    }
}

fn compare(what: &str, ours: &Value, pob: &Value, failures: &mut Vec<String>) {
    let (ours, pob) = (ours.as_object().unwrap(), pob.as_object().unwrap());
    for name in ours.keys().chain(pob.keys().filter(|k| !ours.contains_key(*k))) {
        let (a, b) = (ours.get(name), pob.get(name));
        if !a.zip(b).is_some_and(|(a, b)| same(a, b)) {
            failures.push(format!("{what} {name}: ours {a:?} pob {b:?}"));
        }
    }
}

#[test]
fn results_match_pob() {
    let file = root().join("crates/pob-calc/tests/fixtures/calc_output.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(file).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = GameData::load(&root().join("data/poe1")).unwrap();
    let engine = Engine::new(&game);

    let (mut checked, mut minions) = (0, 0);
    let mut failures = Vec::new();
    // Every third build is enough here: `pob-calc` checks them all.
    for pob in fixture["builds"].as_array().unwrap().iter().skip(1).step_by(3) {
        let name = pob["file"].as_str().unwrap();
        let xml = std::fs::read_to_string(root().join(name)).unwrap();
        let result = engine.calc(&pob_build::code::encode(&xml)).unwrap();
        if !result.missing_tables.is_empty() {
            continue;
        }
        let ours = serde_json::to_value(&result).unwrap();
        compare(&format!("{name}: player"), &ours["player"], &pob["player"], &mut failures);
        compare(&format!("{name}: enemy"), &ours["enemy"], &pob["enemy"], &mut failures);
        if let Some(theirs) = pob["minion"].get("output") {
            minions += 1;
            compare(&format!("{name}: minion"), &ours["minion"]["stats"], theirs, &mut failures);
        }
        checked += 1;
    }
    assert!(checked >= 30 && minions > 0, "{checked} builds and {minions} minions checked");
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn bad_input_is_an_error() {
    let game = GameData::load(&root().join("data/poe1")).unwrap();
    let engine = Engine::new(&game);
    assert!(matches!(engine.calc("not a code"), Err(Error::BadCode(_))));
    assert!(matches!(engine.calc(""), Err(Error::BadCode(_))));
    assert!(matches!(engine.calc("<Other/>"), Err(Error::BadBuild(_))));
    assert!(matches!(engine.add_timeless_table(1, b"junk"), Err(Error::BadTable(_))));
}
