//! The "Compare Power Report" against Path of Building: its rows for pairs of committed builds.
//!
//! The fixture `tests/fixtures/compare_power.json.gz` holds PoB's rows
//! (`cargo run -p pob-export -- export --only compare_power`).

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::build_compare::{
    Categories, PowerRow, SortBy, power_report, prepare, sort_power_rows,
};
use pob_calc::item_sort::Progress;
use pob_calc::power::power_stats;
use pob_calc::sidebar::NumberFormat;
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/compare_power.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// What a row shows.
fn text(row: &PowerRow) -> Value {
    json!([
        row.node,
        format!("{}{}", row.color, row.category.label()),
        row.name,
        row.impact_text,
        row.points,
        row.points.map(|_| &row.per_point_text),
    ])
}

fn pob_text(row: &Value) -> Value {
    let number = |key: &str| json!(row.get(key).and_then(Value::as_f64).map(|n| n as u32));
    let text = |key: &str| row.get(key).cloned().unwrap_or_default();
    json!([
        number("node"),
        text("category"),
        text("name"),
        text("text"),
        number("points"),
        text("perPointText"),
    ])
}

/// Whether two numbers are the same, give or take what floating point loses.
fn close(ours: Option<f64>, pob: Option<f64>) -> bool {
    match (ours, pob) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0),
        (a, b) => a.is_none() == b.is_none(),
    }
}

/// The boxes above the list, its orders, and stopping it.
#[test]
fn reports_can_be_filtered_sorted_and_stopped() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let load = |name: &str| {
        let file = root().join("crates/pob-calc/tests/fixtures/builds").join(name);
        load_build(&std::fs::read_to_string(file).unwrap(), &ctx).unwrap()
    };
    let primary = load("67-full-dps-ranger.xml");
    let mut other = load("80-two-timeless-ranger.xml");
    prepare(&mut other);
    let stat = power_stats().iter().find(|s| s.stat == Some("Life")).unwrap();
    let report = |categories, progress: &Progress| {
        power_report(&primary, &other, &ctx, stat, categories, &NumberFormat::default(), progress)
    };
    let mut all = report(Categories::default(), &Progress::default()).unwrap();
    let only_tree = Categories {
        tree: true,
        items: false,
        skill_gems: false,
        support_gems: false,
        config: false,
    };
    let tree = report(only_tree, &Progress::default()).unwrap();
    assert!(!tree.is_empty() && tree.len() < all.len());
    assert!(tree.iter().all(|row| row.category.label() == "Tree"));

    let none = f64::NEG_INFINITY;
    sort_power_rows(&mut all, SortBy::Impact);
    assert!(all.is_sorted_by(|a, b| a.impact >= b.impact));
    sort_power_rows(&mut all, SortBy::Category);
    assert!(all.is_sorted_by_key(|row| row.category.label()));
    sort_power_rows(&mut all, SortBy::Points);
    assert!(all.is_sorted_by_key(|row| row.points.unwrap_or(u32::MAX)));
    sort_power_rows(&mut all, SortBy::PerPoint);
    let per_point = |row: &PowerRow| row.per_point.unwrap_or(none);
    assert!(all.is_sorted_by(|a, b| per_point(a) >= per_point(b)));

    let stopped = Progress::default();
    stopped.cancel();
    assert!(report(Categories::default(), &stopped).is_none());
}

#[test]
fn reports_match_pob() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    for report in fixture()["reports"].as_array().unwrap() {
        let load = |side: &str| {
            let file = report[side].as_str().unwrap();
            load_build(&std::fs::read_to_string(root().join(file)).unwrap(), &ctx).unwrap()
        };
        let (primary, mut other) = (load("primary"), load("compare"));
        prepare(&mut other);
        let stat = report["stat"].as_str().unwrap();
        let power_stat = power_stats().iter().find(|s| s.stat == Some(stat)).unwrap();
        let (all, nf) = (Categories::default(), NumberFormat::default());
        let progress = Progress::default();
        let ours = power_report(&primary, &other, &ctx, power_stat, all, &nf, &progress).unwrap();
        // An empty Lua table is written as an object.
        let pob = report["rows"].as_array().cloned().unwrap_or_default();
        let texts: Vec<Value> = ours.iter().map(text).collect();
        let pob_texts: Vec<Value> = pob.iter().map(pob_text).collect();
        let mut wrong: Vec<String> = Vec::new();
        wrong.extend(texts.iter().filter(|t| !pob_texts.contains(t)).map(|t| format!("ours {t}")));
        wrong.extend(pob_texts.iter().filter(|t| !texts.contains(t)).map(|t| format!("pob  {t}")));
        if wrong.is_empty() && texts != pob_texts {
            wrong.push("the same rows in another order".into());
        }
        if wrong.is_empty() {
            for (a, b) in ours.iter().zip(&pob) {
                let number = |key: &str| b.get(key).and_then(Value::as_f64);
                if !close(Some(a.impact), number("impact")) {
                    wrong.push(format!("{}: {} is {:?} in PoB", a.name, a.impact, b["impact"]));
                }
                if !close(a.per_point, number("perPoint")) {
                    wrong.push(format!("{}: {:?} per point", a.name, a.per_point));
                }
            }
        }
        if !wrong.is_empty() {
            let count = wrong.len();
            wrong.truncate(8);
            let name = |side: &str| report[side].as_str().unwrap().rsplit('/').next().unwrap();
            failures.push(format!(
                "{} | {} {stat}: {} rows, PoB {}; {count} wrong\n  {}",
                name("primary"),
                name("compare"),
                ours.len(),
                pob.len(),
                wrong.join("\n  ")
            ));
        }
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}
