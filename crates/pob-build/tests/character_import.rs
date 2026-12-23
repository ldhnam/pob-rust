//! Character imports checked against Path of Building.
//!
//! The fixture `tests/fixtures/character_import.json.gz` holds characters as the game's API gives
//! them (made-up ones, and the sample of PoB's own tests), and what a build holds after PoB
//! imported each. Regenerate it with
//! `cargo run --release -p pob-export -- export --only character_import`.

mod common;

use common::{diff, fixture, loosen, norm, root};
use pob_build::character::ItemImportOptions;
use pob_build::model::{LoadContext, load_build};
use serde_json::{Value, json};

#[test]
fn characters_import_like_pob() {
    let fixture = fixture("character_import");
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let (mut steps, mut listed_twice) = (0, 0);
    for case in fixture["cases"].as_array().unwrap() {
        let mut build = load_build(case["xml"].as_str().unwrap(), &ctx).unwrap();
        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            steps += 1;
            let who = step["character"].as_str().unwrap();
            let on = |option: &str| step[option] == json!(true);
            let options = ItemImportOptions {
                clear_items: on("clearItems"),
                clear_skills: on("clearSkills"),
                ignore_weapon_swap: on("ignoreWeaponSwap"),
            };
            build.import_items_and_skills(&fixture["characters"][who], options, &ctx).unwrap();
            // PoB lists the Animated Guardian's new item set twice (docs/upstream-quirks.md, Q95).
            listed_twice += step["setsListedTwice"].as_u64().unwrap();

            let ours = norm(&build.to_json());
            let mut pob = norm(&step["state"]);
            loosen(&mut pob);
            pob.as_object_mut().unwrap().remove("configMods");
            let mut differences = Vec::new();
            diff("", &ours, &pob, &mut differences);
            if !differences.is_empty() {
                let name = case["name"].as_str().unwrap();
                failures.push(format!(
                    "{name}, {}. {who}:\n    {}",
                    i + 1,
                    differences.join("\n    ")
                ));
            }
        }
    }
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {steps} imports differ", failures.len());
    assert_eq!(listed_twice, 2, "PoB no longer lists the guardian's set twice?");
}

/// Whatever the network sends, an import ends without a panic.
#[test]
fn odd_characters_are_harmless() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let item =
        json!({ "frameType": 2, "name": "A", "typeLine": "Iron Ring", "inventoryId": "Ring" });
    let with = |field: &str, value: Value| {
        let mut item = item.clone();
        item[field] = value;
        json!({ "level": 1e9, "equipment": [item, null, 3] })
    };
    let odd = [
        json!(null),
        json!([]),
        json!({ "equipment": "x", "guardian": [{}], "wickerman": { "a": 1 }, "level": "9" }),
        with("properties", json!([null, {}, { "name": "Quality", "values": [[]] }])),
        with(
            "properties",
            json!([{ "name": "Quality", "values": [["99999999999999999999%", 0]] }]),
        ),
        with("sockets", json!([{ "group": -1 }, { "sColour": 5 }])),
        with(
            "socketedItems",
            json!([{ "typeLine": "Fireball", "socket": 9 }, { "abyssJewel": true }]),
        ),
        with("flavourText", json!(["}{", "{é}", "é{"])),
        with("explicitMods", json!([{}, { "description": 5 }, "{", "\n\n", "é".repeat(100_000)])),
        with("inventoryId", json!("Flask")),
        with("name", json!("<<>>{}")),
    ];
    for character in odd {
        let xml = "<PathOfBuilding><Build/></PathOfBuilding>";
        let mut build = load_build(xml, &ctx).unwrap();
        build.import_items_and_skills(&character, ItemImportOptions::default(), &ctx).unwrap();
        assert!((1..=100).contains(&build.level), "{character}");
    }
}
