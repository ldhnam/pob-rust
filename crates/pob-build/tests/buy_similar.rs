//! "Buy Similar" checked against Path of Building's: the rows of the window and the trade search
//! it makes, for items of the committed builds and some unique ones.
//!
//! Regenerate the fixture with `cargo run --release -p pob-export -- export --only buy_similar`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::trade::{BuySearch, Limits, TradeStats};
use pob_data::GameData;
use pob_items::{ItemData, load_item};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Value {
    let file = std::fs::File::open(root().join("tests/fixtures/buy_similar.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The search in one of PoB's links; the exporter leaves it unpacked.
fn pob_query(url: &Value) -> Value {
    let url = url.as_str().unwrap();
    let start = url.find('{').unwrap();
    assert_eq!(&url[..start], "https://www.pathofexile.com/trade/search/Mirage/");
    serde_json::from_str(&url[start..]).unwrap()
}

/// Every number as a float, so that `10` and `10.0` are the same.
fn norm(value: &Value) -> Value {
    match value {
        Value::Number(n) => serde_json::json!(n.as_f64().unwrap()),
        Value::Array(list) => list.iter().map(norm).collect(),
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), norm(v))).collect(),
        other => other.clone(),
    }
}

#[test]
fn searches_match_pob() {
    let data = GameData::load(&root().join("../../data/poe1")).unwrap();
    let items = ItemData::from_game_data(&data);
    let stats = TradeStats::new(&data);
    let cases = fixture();
    let cases = cases.as_array().unwrap();
    let (mut failures, mut wrong_names) = (Vec::new(), Vec::new());
    for case in cases {
        let (text, slot) = (case["text"].as_str().unwrap(), case["slot"].as_str().unwrap());
        let item = load_item(text, None, false, &items);
        let mut search = BuySearch::new(&item, slot, &items, &stats, &data);
        let mut check = |what: &str, ours: Value, pob: Value| {
            if ours != pob {
                failures
                    .push(format!("{} ({slot}) {what}:\n  ours {ours}\n  pob  {pob}", item.name));
            }
        };
        check("heading", search.heading.clone().into(), case["heading"].clone());
        let row = |label: String, limits: Option<&Limits>| {
            let mut row = serde_json::json!({ "label": label });
            if let Some(limits) = limits {
                row["min"] = limits.min.clone().into();
            }
            row
        };
        let defences = search.defences.iter();
        let defences = defences.map(|d| row(format!("^7{}", d.label), Some(&d.limits))).collect();
        check("defences", defences, case["defences"].clone());
        let mods = search.mods.iter();
        let mods = mods.map(|m| row(m.labels().join("\n"), m.has_limits().then_some(&m.limits)));
        check("mods", mods.collect(), case["mods"].clone());
        // PoB can take another item's name that is a part of this one's (Q114).
        let mut query = |url: &Value| {
            let mut query = norm(&pob_query(url));
            if let Some(name) =
                query["name"].as_str().filter(|n| *n != item.title.as_ref().unwrap())
            {
                let whole = item.name.to_lowercase();
                assert!(whole.contains(&name.to_lowercase()), "{name} for {}", item.name);
                query["name"] = item.title.clone().unwrap().into();
                wrong_names.push(item.name.clone());
            }
            query
        };
        let (plain, ticked) = (query(&case["plain"]), query(&case["ticked"]));
        check("plain", norm(&search.query("securable")), plain);
        search.use_base = true;
        search.item_level.min = "80".into();
        for (i, defence) in search.defences.iter_mut().enumerate() {
            defence.on = true;
            defence.limits.max = if i == 0 { "2000".into() } else { String::new() };
        }
        for (i, row) in search.mods.iter_mut().enumerate() {
            row.on = row.can_search();
            row.limits.max = if i == 0 { "150.5".into() } else { String::new() };
        }
        check("ticked", norm(&search.query("online")), ticked);
    }
    for failure in failures.iter().take(15) {
        eprintln!("{failure}");
    }
    assert!(failures.is_empty(), "{} differences in {} items", failures.len(), cases.len());
    assert!(wrong_names.iter().any(|n| n.starts_with("Replica")), "Q114 shows: {wrong_names:?}");
}
