//! Crafting checked against Path of Building's (PoB's) "Craft item..." popup and affix boxes.
//!
//! The fixture `tests/fixtures/item_craft.json.gz` holds, from PoB's Items tab: the bases to
//! choose from, the new item on every base, what each affix place offers for every kind of
//! base (also with an influence, for each cluster jewel type, and for uniques crafted like
//! rares), and the item's text after choosing affixes. Regenerate it with
//! `cargo run -p pob-export -- export --only item_craft`.

use std::io::Read;
use std::path::PathBuf;

use pob_data::GameData;
use pob_items::craft::AffixGroup;
use pob_items::{ItemData, ParsedItem, Rarity, load_item};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Value {
    let file = std::fs::File::open(root().join("tests/fixtures/item_craft.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The fixture writes each row and list once; cases have their places, from 1.
struct Lists<'a>(&'a Value);

impl Lists<'_> {
    fn rows(&self, list: &Value) -> Vec<AffixGroup> {
        let rows = &self.0["lists"][list.as_u64().unwrap() as usize - 1];
        let group = |i: &Value| {
            let g = &self.0["groups"][i.as_u64().unwrap() as usize - 1];
            AffixGroup {
                label: g["label"].as_str().unwrap().to_string(),
                mods: g["mods"].as_str().unwrap().split(',').map(String::from).collect(),
                has_range: g["range"].as_bool().unwrap(),
            }
        };
        rows.as_array().into_iter().flatten().map(group).collect()
    }

    /// The first difference between what the item's affix places offer and PoB's lists.
    fn difference(&self, item: &ParsedItem, data: &ItemData, lists: &Value) -> Option<String> {
        let slots = item.affix_slots();
        let lists = lists.as_array().unwrap();
        if slots.len() != lists.len() {
            return Some(format!("{} affix places, PoB has {}", slots.len(), lists.len()));
        }
        for (slot, list) in slots.into_iter().zip(lists) {
            let (ours, pob) = (item.affix_choices(data, slot), self.rows(list));
            if ours != pob {
                let i = ours.iter().zip(&pob).take_while(|(a, b)| a == b).count();
                return Some(format!(
                    "{slot:?} row {i} of {} (PoB {}):\n  ours {:?}\n  PoB  {:?}",
                    ours.len(),
                    pob.len(),
                    ours.get(i),
                    pob.get(i)
                ));
            }
        }
        None
    }
}

fn close(a: f64, b: f64) -> bool {
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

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
            let place = item.range_lines()[a - 1].0;
            item.set_range(data, place, number.unwrap());
        }
        op => panic!("unknown edit {op}"),
    }
}

#[test]
fn crafting_matches_pob() {
    let game = GameData::load(&root().join("../../data/poe1")).unwrap();
    let data = ItemData::from_game_data(&game);
    let fixture = fixture();
    let lists = Lists(&fixture);

    // The popup's types and bases.
    let types = data.base_types();
    let names: Vec<&str> = types.keys().map(String::as_str).collect();
    let pob: Vec<&str> =
        fixture["types"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(names, pob);
    for (ty, bases) in &types {
        let pob: Vec<&str> =
            fixture["bases"][ty].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(*bases, pob, "{ty}");
    }

    let mut failures = Vec::new();
    let mut text = |what: &str, ours: &str, pob: &Value| {
        let same = ours == pob.as_str().unwrap();
        if !same {
            failures.push(format!("{what}:\n--- ours\n{ours}\n--- PoB\n{}", pob.as_str().unwrap()));
        }
        same
    };
    let new = fixture["new"].as_array().unwrap();
    for case in new {
        let base = case["base"].as_str().unwrap();
        let item = data.new_item(base, Rarity::Normal, "").unwrap();
        text(base, &item.build_raw(), &case["raw"]);
    }

    let (mut picks, mut offered) = (0, 0);
    let mut others = Vec::new();
    let cases = fixture["cases"].as_array().unwrap();
    for case in cases {
        let what = ["base", "unique", "influence", "skill"]
            .iter()
            .filter_map(|k| case[*k].as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let rarity = if case["rarity"] == 2 { Rarity::Magic } else { Rarity::Rare };
        let what = format!("{what} {rarity:?}");
        // Cluster jewels and uniques start from PoB's text; anything else from nothing.
        let mut item = match case["base"].as_str().filter(|_| case["skill"].is_null()) {
            Some(base) => data.new_item(base, rarity, "").unwrap(),
            None => load_item(case["raw"].as_str().unwrap(), None, false, &data),
        };
        if let Some(influence) = case["influence"].as_str() {
            item.influences.push(influence.to_string());
            item.craft(&data);
        }
        if !text(&format!("{what} new"), &item.build_raw(), &case["raw"]) {
            continue;
        }
        if let Some(d) = lists.difference(&item, &data, &case["lists"]) {
            others.push(format!("{what} new: {d}"));
            continue;
        }
        let slots = item.affix_slots();
        for pick in case["picks"].as_array().into_iter().flatten() {
            let slot = slots[pick["place"].as_u64().unwrap() as usize - 1];
            let choices = item.affix_choices(&data, slot);
            offered += choices.len();
            let Some(group) = choices.get(pick["row"].as_u64().unwrap() as usize - 1) else {
                others.push(format!("{what} {slot:?}: no row {}", pick["row"]));
                break;
            };
            let pool = item.affix_pool(&data).unwrap();
            let (id, range) = group.roll(pick["value"].as_f64().unwrap(), pool);
            if id != pick["id"].as_str().unwrap() || !close(range, pick["range"].as_f64().unwrap())
            {
                others.push(format!("{what} {slot:?}: rolled {id} {range}, PoB {pick}"));
            }
            item.set_affix(&data, slot, Some((id, range)));
            let slider = group.slider(item.affix(slot).unwrap());
            if group.has_range && !close(slider, pick["slider"].as_f64().unwrap()) {
                others.push(format!("{what} {slot:?}: slider at {slider}, PoB {pick}"));
            }
            let knob = group.knob(item.affix(slot).unwrap(), pool);
            let value = pick["value"].as_f64().unwrap();
            // The place between two tiers belongs to both.
            if group.has_range && (knob - value).abs() > 1e-3 {
                others.push(format!("{what} {slot:?}: knob at {knob}, not {value}"));
            }
            picks += 1;
        }
        text(&format!("{what} crafted"), &item.build_raw(), &case["crafted"]);
        if let Some(d) = lists.difference(&item, &data, &case["after"]) {
            others.push(format!("{what} crafted: {d}"));
        }
    }
    let mut edits = 0;
    for case in fixture["edits"].as_array().unwrap() {
        let what = case["base"].as_str().or(case["unique"].as_str()).unwrap();
        let mut item = load_item(case["raw"].as_str().unwrap(), None, false, &data);
        for (i, step) in case["steps"].as_array().into_iter().flatten().enumerate() {
            edit(&mut item, &data, step);
            edits += 1;
            let what = format!("{what}, edit {i} {} {} {}", step["op"], step["a"], step["b"]);
            if !text(&what, &item.build_raw(), &step["raw"]) {
                break;
            }
        }
    }
    failures.extend(others);
    println!(
        "{} new items, {} crafted ones, {picks} affixes chosen from {offered} rows, {edits} edits, {} failures",
        new.len(),
        cases.len(),
        failures.len()
    );
    assert!(
        new.len() > 900 && cases.len() > 300 && picks > 1000 && edits > 250,
        "the fixture is too small"
    );
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(12)].join("\n\n"));
}
