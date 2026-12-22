//! "Add Implicit..." checked against Path of Building's (PoB's) popup.
//!
//! The fixture `tests/fixtures/item_implicit.json.gz` holds which items have the button, what the
//! popup lists for items of every type, eldritch armour and uniques, and the item's text after
//! using it. Regenerate it with `cargo run -p pob-export -- export --only item_implicit`.

use std::io::Read;
use std::path::PathBuf;

use pob_data::GameData;
use pob_items::implicit::ImplicitMod;
use pob_items::{ItemData, load_item};
use serde_json::Value;

fn load() -> (Value, ItemData) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(root.join("tests/fixtures/item_implicit.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let game = GameData::load(&root.join("../../data/poe1")).unwrap();
    (serde_json::from_str(&text).unwrap(), ItemData::from_game_data(&game))
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn texts(v: &Value) -> Vec<&str> {
    array(v).iter().filter_map(Value::as_str).collect()
}

#[test]
fn implicits_match_pob() {
    let (fixture, data) = load();
    let mut failures = Vec::new();
    for case in array(&fixture["buttons"]) {
        let raw = case["raw"].as_str().unwrap();
        let ours = load_item(raw, None, false, &data).can_add_implicit();
        if Some(ours) != case["shown"].as_bool() {
            failures.push(format!("button {ours} on\n{raw}"));
        }
    }

    // A list by its number in the fixture.
    let list = |n: &Value| texts(&fixture["lists"][n.as_u64().unwrap() as usize - 1]);
    let row = |m: &ImplicitMod| match &m.unique {
        Some(unique) => format!("{}|{unique}", m.label),
        None => m.label.clone(),
    };
    let (mut rows, mut added) = (0, 0);
    for case in array(&fixture["cases"]) {
        let raw = case["raw"].as_str().unwrap();
        let item = load_item(raw, None, false, &data);
        let sources = item.implicit_sources(&data);
        let names: Vec<&str> = sources.iter().map(|s| s.kind.name()).chain(["Custom"]).collect();
        let pob = array(&case["sources"]);
        let theirs: Vec<&str> = pob.iter().filter_map(|s| s["name"].as_str()).collect();
        if names != theirs {
            failures.push(format!("sources {names:?}, PoB {theirs:?} of\n{raw}"));
            continue;
        }
        for (n, pob) in pob.iter().enumerate() {
            let source = sources.get(n);
            // PoB's group in each place, as a place in ours.
            let mut places = Vec::new();
            if let Some(source) = source {
                let ours: Vec<(String, String, Vec<String>)> = (source.groups.iter())
                    .map(|g| {
                        let mods: Vec<String> = g.mods.iter().map(row).collect();
                        let vestigial = g.mods[0].unique.is_some();
                        let label = if vestigial { mods[0].clone() } else { g.label.clone() };
                        (label, g.shown.lines.join("/"), mods)
                    })
                    .collect();
                rows += ours.iter().map(|g| g.2.len()).sum::<usize>();
                let labels = list(&pob["groups"]);
                let (shown, lists) = (texts(&pob["shown"]), array(&pob["lists"]));
                // Q82: PoB's sort leaves groups that tie in any order. Those are the same mod, once
                // plain and once for a unique enemy's presence.
                let plain =
                    |s: &str| s.rsplit_once("Presence, ").map_or(s, |(_, rest)| rest).to_string();
                for (i, label) in labels.iter().enumerate() {
                    let found = ours.iter().position(|(l, s, mods)| {
                        l == label && *s == shown[i] && *mods == list(&lists[i])
                    });
                    let same_place = ours.get(i).is_some_and(|g| plain(&g.0) == plain(label));
                    places.extend(found.filter(|_| same_place));
                }
                if places.len() != ours.len() || labels.len() != ours.len() {
                    let names: Vec<&String> = ours.iter().map(|g| &g.0).collect();
                    failures.push(format!("groups {names:#?}\nPoB {labels:#?} of\n{raw}"));
                    continue;
                }
            }
            for add in array(&pob["added"]) {
                added += 1;
                let mut new = item.clone();
                let place = |key: &str| add[key].as_u64().unwrap() as usize;
                match source {
                    Some(source) => {
                        let text = &source.groups[places[place("group")]].mods[place("row")].text;
                        new.add_implicit(&data, source.kind, text);
                    }
                    None => new.add_custom_implicit(&data, add["text"].as_str().unwrap()),
                }
                let (ours, theirs) = (new.build_raw(), add["raw"].as_str().unwrap());
                if ours != theirs {
                    failures.push(format!(
                        "{} on\n{raw}\n--- ours\n{ours}\n--- PoB\n{theirs}",
                        names[n]
                    ));
                }
            }
        }
    }
    println!("{rows} rows, {added} implicits added, {} failures", failures.len());
    assert!(rows > 1000 && added > 100, "{rows} {added}");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(4)].join("\n\n"));
}
