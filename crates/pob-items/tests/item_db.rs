//! The item browser checked against Path of Building's (`ItemDBControl`).
//!
//! The fixture `tests/fixtures/item_db.json.gz` holds PoB's lists of uniques and rare templates,
//! the templates' text (which `Item:Craft` writes from their affixes), and the items each
//! filter choice and some searches list. Regenerate it with
//! `cargo run -p pob-export -- export --only item_db`.

use std::io::Read;
use std::path::PathBuf;

use pob_data::GameData;
use pob_items::ItemData;
use pob_items::db::{self, DbCharacter, DbFilter, ItemDb};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Value {
    let file = std::fs::File::open(root().join("tests/fixtures/item_db.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

#[test]
fn item_browser_matches_pob() {
    let game = GameData::load(&root().join("../../data/poe1")).unwrap();
    let data = ItemData::from_game_data(&game);
    let fixture = fixture();
    let uniques = ItemDb::uniques(&game, &data);
    let rares = ItemDb::rares(&game, &data);
    let mut failures = Vec::new();

    for (name, ours) in [("unique", &uniques), ("rare", &rares)] {
        let pob = &fixture["dbs"][name];
        let mut names: Vec<&str> = ours.items.iter().map(|i| i.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, strings(&pob["names"]), "{name}: items");
        assert_eq!(ours.types, strings(&pob["types"]), "{name}: types");
        assert_eq!(db::SLOTS.to_vec(), strings(&pob["slots"]), "{name}: slots");
        assert_eq!(db::SEARCH_MODES.to_vec(), strings(&pob["searchModes"]));
        if name == "unique" {
            assert_eq!(ours.leagues, strings(&pob["leagues"]));
            assert_eq!(db::SOURCES.to_vec(), strings(&pob["sources"]));
            assert_eq!(db::REQUIREMENTS.to_vec(), strings(&pob["requirements"]));
        }
        for (item, raw) in strings(&pob["names"]).iter().zip(strings(&pob["raws"])) {
            let ours = ours.items.iter().find(|i| i.name == *item).unwrap().build_raw();
            if ours != raw {
                failures.push(format!("{item}:\n--- ours\n{ours}\n--- PoB\n{raw}"));
            }
        }
    }

    let c = &fixture["character"];
    let number = |k: &str| c[k].as_f64().unwrap();
    let character = DbCharacter {
        level: number("level"),
        str: number("str"),
        dex: number("dex"),
        int: number("int"),
    };
    let cases = fixture["cases"].as_array().unwrap();
    for case in cases {
        let choices = &case["choices"];
        // PoB counts from 1.
        let place = |k: &str| choices[k].as_u64().map_or(0, |n| n as usize - 1);
        let filter = DbFilter {
            slot: place("slot"),
            item_type: place("type"),
            league: place("league"),
            requirement: place("requirement"),
            source: place("obtainable"),
            search: choices["search"].as_str().unwrap_or_default().to_string(),
            search_mode: place("searchMode"),
        };
        let name = case["db"].as_str().unwrap();
        let ours = if name == "unique" { &uniques } else { &rares };
        let names = strings(&fixture["dbs"][name]["names"]);
        let listed: Vec<&str> = case["listed"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|n| names[n.as_u64().unwrap() as usize - 1])
            .collect();
        let found: Vec<&str> = ours
            .matching(&filter, &character, &data)
            .into_iter()
            .map(|i| ours.items[i].name.as_str())
            .collect();
        if found != listed {
            let only = |a: &[&str], b: &[&str]| -> Vec<String> {
                a.iter().filter(|x| !b.contains(x)).take(4).map(|x| (*x).to_string()).collect()
            };
            failures.push(format!(
                "{name} {choices}: ours {} PoB {}; only ours {:?}; only PoB {:?}",
                found.len(),
                listed.len(),
                only(&found, &listed),
                only(&listed, &found),
            ));
        }
    }
    println!("{} cases, {} failures", cases.len(), failures.len());
    assert!(cases.len() > 200, "{} cases", cases.len());
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(12)].join("\n"));
}
