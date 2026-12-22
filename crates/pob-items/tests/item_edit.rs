//! Editing the shown item, checked against the controls of Path of Building's (PoB's) Items tab.
//!
//! The fixture `tests/fixtures/item_edit.json.gz` holds the text of new items, uniques and items
//! copied from the game after each of a row of edits: quality, catalyst, influences, affixes,
//! sockets and links, variants and rolls. Regenerate it with
//! `cargo run -p pob-export -- export --only item_edit`.

use std::io::Read;
use std::path::PathBuf;

use pob_data::GameData;
use pob_items::{ItemData, ParsedItem, load_item};
use serde_json::Value;

/// Does one edit of the fixture, which PoB did with the shown item's controls.
fn edit(item: &mut ParsedItem, data: &ItemData, step: &Value) {
    let a = step["a"].as_u64().unwrap_or(0) as usize;
    let (b, number) = (step["b"].as_u64().unwrap_or(0) as usize, step["b"].as_f64());
    match step["op"].as_str().unwrap() {
        "influence" => {
            let names = item.influence_choices();
            let keys: Vec<&str> =
                [a, b].iter().filter(|i| **i > 0).map(|i| names[i - 1].0).collect();
            item.set_influences(data, &keys);
        }
        "quality" => item.set_quality(data, a as u32),
        "catalyst" => item.set_catalyst(data, a),
        "catalystQuality" => item.set_catalyst_quality(data, a as u32),
        "colour" => item.set_socket_colour(data, a - 1, ["R", "G", "B", "W"][b - 1]),
        "link" => item.set_link(data, a - 1, step["b"].as_bool().unwrap()),
        "addSocket" => item.add_socket(data),
        "affix" => {
            let slot = item.affix_slots()[a - 1];
            let choices = item.affix_choices(data, slot);
            let row = (step["row"].as_u64().unwrap() as usize).min(choices.len());
            let roll = choices[row - 1].roll(number.unwrap(), item.affix_pool(data).unwrap());
            item.set_affix(data, slot, Some(roll));
        }
        "variant" => {
            let choices = item.variant_choices();
            item.choose_variant(data, &choices[a - 1], b - 1);
        }
        "range" => {
            let mut lines = item.range_lines().into_iter().filter(|l| l.0.slider);
            let place = lines.nth(a - 1).unwrap().0;
            item.set_range(data, place, number.unwrap());
        }
        op => panic!("unknown edit {op}"),
    }
}

#[test]
fn edits_match_pob() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(root.join("tests/fixtures/item_edit.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let data = ItemData::from_game_data(&GameData::load(&root.join("../../data/poe1")).unwrap());

    let (mut edits, mut failures) = (0, Vec::new());
    for case in fixture["edits"].as_array().unwrap() {
        let what = case["base"].as_str().or(case["unique"].as_str()).unwrap();
        let mut item = load_item(case["raw"].as_str().unwrap(), None, false, &data);
        for (i, step) in case["steps"].as_array().into_iter().flatten().enumerate() {
            edit(&mut item, &data, step);
            edits += 1;
            let (ours, pob) = (item.build_raw(), step["raw"].as_str().unwrap());
            if ours != pob {
                failures
                    .push(format!("{what}, edit {i} {step}:\n--- ours\n{ours}\n--- PoB\n{pob}"));
                break;
            }
        }
    }
    println!("{edits} edits, {} failures", failures.len());
    assert!(edits > 250, "the fixture is too small");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(12)].join("\n\n"));
}
