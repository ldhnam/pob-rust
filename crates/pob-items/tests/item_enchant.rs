//! Enchantments and anoints checked against Path of Building's (PoB's) popups.
//!
//! The fixture `tests/fixtures/item_enchant.json.gz` holds, for items of every type with none, one
//! and more enchantments, what the popups list and the item's text after using them. Regenerate
//! it with `cargo run -p pob-export -- export --only item_enchant`.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::PathBuf;

use pob_data::GameData;
use pob_items::enchant::{anoint_notables, search_notables, skill_names};
use pob_items::{ItemData, load_item};
use serde_json::Value;

#[test]
fn enchantments_and_anoints_match_pob() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(root.join("tests/fixtures/item_enchant.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = GameData::load(&root.join("../../data/poe1")).unwrap();
    let data = ItemData::from_game_data(&game);
    let list = |place: &Value| -> Vec<&str> {
        let list = fixture["lists"][place.as_u64().unwrap() as usize - 1].as_array();
        list.into_iter().flatten().map(|l| l.as_str().unwrap()).collect()
    };
    let array = |v: &'static str, of: &Value| of[v].as_array().cloned().unwrap_or_default();

    let (mut enchants, mut anoints) = (0, 0);
    for case in fixture["cases"].as_array().unwrap() {
        let raw = case["raw"].as_str().unwrap();
        let item = load_item(raw, None, false, &data);
        assert_eq!(item.missing_anoints(&data), case["missing"].as_u64().unwrap() as usize);
        let slots = |uses: &[Value]| -> Vec<usize> {
            let slots: BTreeSet<u64> = uses.iter().map(|u| u["slot"].as_u64().unwrap()).collect();
            slots.into_iter().map(|s| s as usize).collect()
        };

        let uses = array("enchants", case);
        assert_eq!(item.enchant_slots(&data), slots(&uses), "enchantment buttons of\n{raw}");
        for used in &uses {
            enchants += 1;
            let choices = item.enchantments(&data).unwrap();
            let pick = used["pick"].as_str();
            if pick.is_some() {
                let sources = choices.sources(used["skill"].as_str());
                let names: Vec<&str> = sources.iter().map(|(name, _)| *name).collect();
                assert_eq!(names, list(&used["sources"]), "sources of\n{raw}");
                let (_, rows) = sources[used["source"].as_u64().unwrap() as usize];
                assert_eq!(rows, list(&used["rows"]), "enchantments of\n{raw}");
            }
            if let Some(skills) = case.get("skills") {
                assert_eq!(choices.skills(&BTreeSet::new(), false), list(skills));
            }
            let mut new = item.clone();
            new.enchant(&data, used["slot"].as_u64().unwrap() as usize, pick);
            assert_eq!(new.build_raw(), used["raw"].as_str().unwrap(), "{pick:?} on\n{raw}");
        }

        let uses = array("anoints", case);
        assert_eq!(item.anoint_slots(&data), slots(&uses), "anoint buttons of\n{raw}");
        for used in &uses {
            anoints += 1;
            let (slot, node) = (used["slot"].as_u64().unwrap() as usize, used["node"].as_str());
            let label = item.anoint_label(&data, slot, node);
            assert_eq!(label, used["label"].as_str().unwrap(), "on\n{raw}");
            let mut new = item.clone();
            new.anoint(&data, slot, node);
            assert_eq!(new.build_raw(), used["raw"].as_str().unwrap(), "{node:?} on\n{raw}");
        }
    }

    // The skills listed for a build with these gems.
    for case in array("byGems", &fixture) {
        let gems = array("gems", &case);
        let used = skill_names(&game, gems.iter().map(|g| g.as_str().unwrap()));
        let helmets = &data.enchantments["Helmet"];
        assert_eq!(helmets.skills(&used, false), list(&case["skills"]));
        assert_eq!(helmets.has_any(&used), case["canChoose"].as_bool().unwrap());
    }

    let notables = anoint_notables(&game.trees[fixture["tree"].as_str().unwrap()]);
    for search in array("searches", &fixture) {
        let (text, mode) = (search["text"].as_str().unwrap(), search["mode"].as_u64().unwrap());
        let found = search_notables(&notables, text, mode as usize);
        let names: Vec<&str> = found.iter().map(|i| notables[*i].name.as_str()).collect();
        assert_eq!(names, list(&search["rows"]), "search {text:?}, mode {mode}");
    }
    println!("{enchants} enchantments, {anoints} anoints, {} notables", notables.len());
    assert!(enchants > 500 && anoints > 100 && notables.len() > 300, "the fixture is too small");
}
