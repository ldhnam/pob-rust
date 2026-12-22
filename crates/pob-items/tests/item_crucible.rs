//! "Add Crucible mod..." checked against Path of Building's (PoB's) popup.
//!
//! The fixture `tests/fixtures/item_crucible.json.gz` holds, for every weapon and shield type and
//! the uniques with rules of their own, the mods listed for each node, the ones the item has, and
//! its text after choosing others. Regenerate it with
//! `cargo run -p pob-export -- export --only item_crucible`.

use std::io::Read;
use std::path::PathBuf;

use pob_data::GameData;
use pob_items::{ItemData, load_item};
use serde_json::Value;

/// An item's text with the lines of its variants' bases sorted: PoB writes them in no fixed order.
fn sorted_bases(raw: &str) -> String {
    let mut lines: Vec<&str> = raw.lines().collect();
    let end = lines.iter().position(|l| l.starts_with("Implicits:")).unwrap_or(0);
    if let Some(start) = lines[..end].iter().position(|l| l.starts_with("{variant:")) {
        let count = lines[start..end].iter().take_while(|l| l.starts_with("{variant:")).count();
        lines[start..start + count].sort_unstable();
    }
    lines.join("\n")
}

#[test]
fn crucible_mods_match_pob() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(root.join("tests/fixtures/item_crucible.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = GameData::load(&root.join("../../data/poe1")).unwrap();
    let data = ItemData::from_game_data(&game);
    let tree = game.trees.get(fixture["tree"].as_str().unwrap());

    let (mut items, mut rows, mut kept, mut failures) = (0, 0, 0, Vec::new());
    for case in fixture["cases"].as_array().unwrap() {
        items += 1;
        let raw = case["raw"].as_str().unwrap();
        let item = load_item(raw, None, false, &data);
        assert!(item.takes_crucible_mods(&data), "{raw}");
        let choices = item.crucible_choices(&data, tree);
        let mut picks = Vec::new();
        for (n, node) in case["nodes"].as_array().unwrap().iter().enumerate() {
            let ours = &choices.nodes[n];
            let list = &fixture["lists"][node["rows"].as_u64().unwrap() as usize - 1];
            let list: Vec<&str> =
                list.as_array().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
            let labels: Vec<&str> =
                std::iter::once("None").chain(ours.iter().map(|(l, _)| l.as_str())).collect();
            rows += labels.len();
            if labels != list {
                let at = labels.iter().zip(&list).position(|(a, b)| a != b);
                let (mut a, mut b) = (labels.clone(), list.clone());
                a.sort_unstable();
                b.sort_unstable();
                failures.push(format!(
                    "node {} of\n{raw}\n{} rows, PoB {}, first other row {at:?}, same rows: {}",
                    n + 1,
                    labels.len(),
                    list.len(),
                    a == b
                ));
                continue;
            }
            let selected = choices.selected[n].map_or(0, |r| r + 1);
            kept += usize::from(selected > 0);
            if selected as u64 != node["selected"].as_u64().unwrap() {
                failures.push(format!("node {} has {selected}, PoB {node} of\n{raw}", n + 1));
            }
            let pick = node["pick"].as_u64().unwrap() as usize;
            picks.extend(pick.checked_sub(1).map(|p| ours[p].1));
        }
        let mut new = item.clone();
        new.set_crucible(&data, tree, &picks);
        let pob = case["result"].as_str().unwrap();
        if sorted_bases(&new.build_raw()) != sorted_bases(pob) {
            failures.push(format!("--- ours\n{}\n--- PoB\n{pob}", new.build_raw()));
        }
    }
    println!("{items} items, {rows} rows, {kept} kept mods, {} failures", failures.len());
    assert!(items > 50 && rows > 5000 && kept > 20, "the fixture is too small");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(6)].join("\n\n"));
}
