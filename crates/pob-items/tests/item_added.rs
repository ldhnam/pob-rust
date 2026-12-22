//! "Add modifier..." checked against Path of Building's (PoB's) popup.
//!
//! The fixture `tests/fixtures/item_added.json.gz` holds, for items of every type, the popup's
//! sources, the mods each lists, and the item's text after adding one of them. Regenerate it
//! with `cargo run -p pob-export -- export --only item_added`.

use std::io::Read;
use std::path::PathBuf;

use pob_data::GameData;
use pob_items::{ItemData, load_item};
use serde_json::Value;

#[test]
fn added_mods_match_pob() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(root.join("tests/fixtures/item_added.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let data = ItemData::from_game_data(&GameData::load(&root.join("../../data/poe1")).unwrap());

    let (mut added, mut rows, mut failures) = (0, 0, Vec::new());
    for case in fixture["cases"].as_array().unwrap() {
        let what = case["what"].as_str().unwrap();
        let item = load_item(case["raw"].as_str().unwrap(), None, false, &data);
        assert!(item.takes_added_mods(&data), "{what}");
        let ours = item.added_sources(&data);
        let pob = case["sources"].as_array().unwrap();
        let names: Vec<&str> = ours.iter().map(|s| s.name).chain(["Custom"]).collect();
        let pob_names: Vec<&str> = pob.iter().map(|s| s["name"].as_str().unwrap()).collect();
        if names != pob_names {
            failures.push(format!("{what}: sources {names:?}, PoB {pob_names:?}"));
            continue;
        }
        for (i, source) in pob.iter().enumerate() {
            let what = format!("{what}, {}", names[i]);
            let mut new = item.clone();
            if let Some(ours) = ours.get(i) {
                let list = &fixture["lists"][source["rows"].as_u64().unwrap() as usize - 1];
                let list: Vec<&str> =
                    list.as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
                let labels: Vec<&str> = ours.mods.iter().map(|m| m.label.as_str()).collect();
                rows += labels.len();
                // PoB sorts mods with the same stats and level in a random order.
                let (mut sorted, mut pob_sorted) = (labels.clone(), list.clone());
                sorted.sort_unstable();
                pob_sorted.sort_unstable();
                let moved = labels.iter().zip(&list).position(|(a, b)| a != b);
                if sorted != pob_sorted {
                    let extra = labels.iter().find(|l| !list.contains(l));
                    let missing = list.iter().find(|l| !labels.contains(l));
                    failures.push(format!("{what}: extra {extra:?}, missing {missing:?}"));
                    continue;
                }
                if let Some(at) = moved.filter(|_| !matches!(names[i], "Prefix" | "Suffix")) {
                    failures.push(format!("{what} row {at}: {}, PoB {}", labels[at], list[at]));
                }
                let pick = list[source["pick"].as_u64().unwrap() as usize - 1];
                let pick = ours.mods.iter().find(|m| m.label == pick).unwrap();
                new.add_mod(&data, pick);
            } else {
                new.add_custom_mod(&data, "+10 to Strength");
            }
            added += 1;
            let (raw, pob) = (new.build_raw(), source["raw"].as_str().unwrap());
            if raw != pob {
                failures.push(format!("{what}:\n--- ours\n{raw}\n--- PoB\n{pob}"));
                continue;
            }
            // Taking it off again gives the item back.
            while let Some((place, ..)) = new.added_lines(&data).last() {
                new.remove_added(&data, *place);
            }
            if new.explicit_mod_lines.len() != item.explicit_mod_lines.len()
                || new.quality != item.quality
            {
                failures.push(format!("{what}: removing the mod doesn't give the item back"));
            }
        }
    }
    println!("{added} mods added, {rows} rows, {} failures", failures.len());
    assert!(added > 300 && rows > 5000, "the fixture is too small");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(12)].join("\n\n"));
}
