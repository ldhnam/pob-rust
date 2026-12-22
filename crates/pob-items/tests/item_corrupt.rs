//! Corruption and Foulborn mods checked against Path of Building's (PoB's) Items tab.
//!
//! The fixture `tests/fixtures/item_corrupt.json.gz` holds, for items of every type and many
//! uniques, what "Corrupt..." lists and the item's text after using it, and every unique's text
//! after ticking its Foulborn check boxes. Regenerate it with
//! `cargo run -p pob-export -- export --only item_corrupt`.

use std::io::Read;
use std::path::PathBuf;

use pob_data::GameData;
use pob_items::corrupt::{corrupt_knob, corrupt_scale};
use pob_items::item::AffixInfo;
use pob_items::{ItemData, load_item};
use serde_json::Value;

fn load() -> (Value, ItemData) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::open(root.join("tests/fixtures/item_corrupt.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let game = GameData::load(&root.join("../../data/poe1")).unwrap();
    (serde_json::from_str(&text).unwrap(), ItemData::from_game_data(&game))
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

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
fn corruption_matches_pob() {
    let (fixture, data) = load();
    let (mut corrupted, mut rolls, mut failures) = (0, 0, Vec::new());
    for case in array(&fixture["cases"]) {
        let raw = case["raw"].as_str().unwrap();
        let item = load_item(raw, None, false, &data);
        assert!(item.can_corrupt(), "{raw}");
        let sources = item.corrupt_sources();
        let names: Vec<&str> = sources.iter().map(|s| s.name()).collect();
        let pob = array(&case["sources"]);
        let pob_names: Vec<&str> = pob.iter().map(|s| s["name"].as_str().unwrap()).collect();
        assert_eq!(names, pob_names, "sources of\n{raw}");
        for (source, pob) in sources.into_iter().zip(pob) {
            corrupted += 1;
            let what = format!("{} on\n{raw}", source.name());
            let slots = array(&pob["slots"]);
            assert_eq!(item.corrupt_slots(source), slots.len(), "implicits of {what}");
            let mut chosen: Vec<Option<&AffixInfo>> = vec![None; slots.len()];
            for (n, slot) in slots.iter().enumerate() {
                let choices = item.corrupt_choices(&data, source, n);
                let allowed = choices
                    .into_iter()
                    .filter(|m| pob_items::ParsedItem::corrupt_allows(source, n, &chosen, m));
                let allowed: Vec<&AffixInfo> = allowed.collect();
                let rows: Vec<String> =
                    allowed.iter().map(|m| format!("{}|{}", m.lines.join("/"), m.level)).collect();
                let list = array(&fixture["lists"][slot["rows"].as_u64().unwrap() as usize - 1]);
                // The first row is "None".
                let list: Vec<&str> = list[1..].iter().map(|r| r.as_str().unwrap()).collect();
                // PoB leaves mods with the same text (but for numbers) and level in any order.
                let blurred = |row: &str| -> String {
                    let (text, level) = row.rsplit_once('|').unwrap();
                    let line = text.split('/').next().unwrap().to_ascii_lowercase();
                    let letters: String =
                        line.chars().filter(|c| c.is_ascii_alphabetic()).collect();
                    format!("{letters}|{level}")
                };
                let (mut sorted, mut pob_sorted) = (rows.clone(), list.clone());
                sorted.sort_unstable();
                pob_sorted.sort_unstable();
                let same_order = rows.iter().zip(&list).all(|(a, b)| blurred(a) == blurred(b));
                if sorted != pob_sorted || !same_order {
                    failures.push(format!("rows {n} of {what}\n{rows:?}\nPoB {list:?}"));
                    break;
                }
                let pick = slot["pick"].as_u64().unwrap() as usize;
                if pick > 0 {
                    let at = rows.iter().position(|r| r == list[pick - 1]).unwrap();
                    chosen[n] = Some(allowed[at]);
                }
            }
            let mods: Vec<&AffixInfo> = chosen.into_iter().flatten().collect();
            let mut new = item.clone();
            new.corrupt(&data, source, &mods);
            let pob = pob["raw"].as_str().unwrap();
            if sorted_bases(&new.build_raw()) != sorted_bases(pob) {
                failures.push(format!("{what}\n--- ours\n{}\n--- PoB\n{pob}", new.build_raw()));
            }
        }

        let pob = array(&case["rolls"]);
        let ours = item.corrupt_rolls(&data);
        let places: Vec<usize> = ours.iter().map(|(place, _)| *place).collect();
        let pob_places: Vec<usize> =
            pob.iter().map(|r| r["place"].as_u64().unwrap() as usize).collect();
        if places != pob_places {
            failures.push(format!("scaled lines {places:?}, PoB {pob_places:?} of\n{raw}"));
            continue;
        }
        let mut new_rolls = ours;
        for ((place, scale), pob) in new_rolls.iter_mut().zip(pob) {
            rolls += 1;
            let start = pob["start"].as_f64().unwrap();
            assert!((corrupt_knob(*scale) - start).abs() < 1e-9, "slider of\n{raw}");
            if let Some(knob) = pob["knob"].as_f64() {
                *scale = corrupt_scale(knob);
            }
            assert_eq!(format!("^7{scale:.2}"), pob["value"].as_str().unwrap());
            let text = format!("^7{}", item.corrupt_roll_text(&data, *place, *scale));
            let pob = pob["text"].as_str().unwrap();
            if text.replace('\n', " ") != pob {
                failures.push(format!("line {text:?}, PoB {pob:?}"));
            }
        }
        if let Some(pob) = case["rolledRaw"].as_str() {
            let mut new = item.clone();
            new.corrupt_with_rolls(&data, &new_rolls);
            if sorted_bases(&new.build_raw()) != sorted_bases(pob) {
                failures.push(format!("rolls:\n--- ours\n{}\n--- PoB\n{pob}", new.build_raw()));
            }
        }
    }
    println!("{corrupted} corruptions, {rolls} scaled lines, {} failures", failures.len());
    assert!(corrupted > 400 && rolls > 400, "the fixture is too small");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(6)].join("\n\n"));
}

#[test]
fn foulborn_mods_match_pob() {
    let (fixture, data) = load();
    let (mut switched, mut failures) = (0, Vec::new());
    for case in array(&fixture["foulborn"]) {
        let raw = case["raw"].as_str().unwrap();
        let item = load_item(raw, None, false, &data);
        let lines = item.range_lines().into_iter().map(|(place, ..)| place);
        let places: Vec<_> = lines.filter(|p| item.foulborn_line(*p).is_some()).collect();
        let pob = array(&case["switched"]);
        assert_eq!(places.len(), pob.len(), "Foulborn lines of\n{raw}");
        for (place, pob) in places.into_iter().zip(pob) {
            switched += 1;
            let mut new = item.clone();
            new.switch_foulborn(&data, place);
            let (ours, pob_raw) = (new.build_raw(), pob["raw"].as_str().unwrap());
            if sorted_bases(&ours) != sorted_bases(pob_raw) {
                failures.push(format!("--- ours\n{ours}\n--- PoB\n{pob_raw}"));
            }
            assert_eq!(new.range_lines().len() as u64, pob["lines"].as_u64().unwrap(), "{ours}");
        }
    }
    println!("{switched} Foulborn switches, {} failures", failures.len());
    assert!(switched > 200, "the fixture is too small");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(6)].join("\n\n"));
}
