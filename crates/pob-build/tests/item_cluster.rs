//! Crafting cluster jewels, checked against the controls of Path of Building's (PoB's) Items tab.
//!
//! The fixture `tests/fixtures/item_cluster.json.gz` holds the text of cluster jewels of each size
//! after a row of choices (bonus, number of passives, affixes), the positions of their notables,
//! and which jewels each notable can be on. Regenerate it with
//! `cargo run -p pob-export -- export --only item_cluster`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::cluster_jewel_data;
use pob_data::GameData;
use pob_items::{ItemData, ParsedItem, load_item};
use pob_tree::ClusterJewels;
use serde_json::{Value, json};

fn positions(item: &ParsedItem, clusters: &ClusterJewels) -> Value {
    let jewel = cluster_jewel_data(item).expect("a cluster jewel");
    let all = clusters.notable_positions(&jewel).into_iter();
    all.map(|(name, place)| json!([name, format!("{place:?}")])).collect()
}

#[test]
fn crafted_cluster_jewels_match_pob() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(root.join("tests/fixtures/item_cluster.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = GameData::load(&root.join("../../data/poe1")).unwrap();
    let data = ItemData::from_game_data(&game);
    let clusters = ClusterJewels::from_json(&game.tables["cluster_jewels.json"]);

    let (mut steps, mut failures) = (0, Vec::new());
    for jewel in fixture["jewels"].as_array().unwrap() {
        let base = jewel["base"].as_str().unwrap();
        let info = &data.cluster_jewels[base];
        if let Some(skills) = jewel["skills"].as_array() {
            let ours: Vec<&str> = info.choices().into_iter().map(|(_, name)| name).collect();
            assert_eq!(&ours, skills, "{base}: bonuses");
        }
        let raw = jewel["raw"].as_str().unwrap();
        let mut item = load_item(raw, None, false, &data);
        // Showing the jewel doesn't change what PoB already wrote.
        item.craft_cluster(&data);
        let mut check = |item: &ParsedItem, what: &str, pob: &Value| {
            steps += 1;
            let (text, theirs) = (item.build_raw(), pob["raw"].as_str().unwrap());
            if text != theirs {
                failures.push(format!("{base}, {what}:\n--- ours\n{text}\n--- PoB\n{theirs}"));
            }
            let places = positions(item, &clusters);
            let none = pob["positions"].as_array().is_none_or(Vec::is_empty);
            if places != pob["positions"] && !(none && places == json!([])) {
                failures.push(format!("{base}, {what}: {places}, PoB {}", pob["positions"]));
            }
        };
        check(&item, "as shown", jewel);
        for step in jewel["steps"].as_array().into_iter().flatten() {
            let a = step["a"].as_f64().unwrap();
            match step["op"].as_str().unwrap() {
                "skill" => item.set_cluster_skill(&data, info.choices()[a as usize - 1].0),
                "passives" => {
                    let count = a * (info.max_nodes - info.min_nodes) + info.min_nodes;
                    item.set_cluster_passives(&data, count.round() as u32);
                }
                _ => {
                    let slot = item.affix_slots()[a as usize - 1];
                    let group =
                        &item.affix_choices(&data, slot)[step["b"].as_u64().unwrap() as usize - 1];
                    let pool = item.affix_pool(&data).unwrap();
                    let affix = group.roll(step["roll"].as_f64().unwrap(), pool);
                    item.set_affix(&data, slot, Some(affix));
                }
            }
            check(&item, &step["op"].to_string(), step);
        }
    }
    for (notable, on) in fixture["on"].as_object().unwrap() {
        let ours: serde_json::Map<String, Value> = data
            .jewels_with_notable(notable)
            .into_iter()
            .map(|(base, skills)| (base.to_string(), json!(skills)))
            .collect();
        if Value::Object(ours.clone()) != *on {
            failures.push(format!("{notable}: on {ours:?}, PoB {on}"));
        }
    }
    println!("{steps} jewels, {} failures", failures.len());
    assert!(steps > 300, "the fixture is too small");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(6)].join("\n\n"));
}
