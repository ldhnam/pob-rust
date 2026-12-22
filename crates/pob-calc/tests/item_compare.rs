//! The stat differences in item tooltips checked against Path of Building.
//!
//! The fixture `tests/fixtures/item_compare.json.gz` holds the lines PoB's
//! `ItemsTab:AddItemStatDifferences` adds ("Equipping this item in Ring 1 will give you: ...")
//! for the items of some calc test builds and for a few new items, and the comparison flags of
//! its display stats. Regenerate it with
//! `cargo run -p pob-export -- export --only item_compare`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::compare::{compare_item, comparison_stats};
use pob_calc::output::MiscCalculator;
use pob_calc::sidebar::NumberFormat;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/item_compare.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn item_comparisons_match_pob() {
    let fixture = fixture();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let nf = NumberFormat::default();
    let cases = fixture["cases"].as_array().unwrap();
    let mut failures = Vec::new();
    let mut lines_checked = 0;
    // The cases of one build follow each other, so its calculator is made once.
    for group in cases.chunk_by(|a, b| a["file"] == b["file"]) {
        let file = group[0]["file"].as_str().unwrap();
        let xml = std::fs::read_to_string(root().join(file)).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let calc = MiscCalculator::new(&build, &ctx);
        // The abyss jewels' tables aren't in this repo, only in PoB's checkout.
        let missing = game.timeless_tables.take_wanted();
        if !missing.is_empty() {
            let checkout = root().join("upstream/PathOfBuilding/src/Data/TimelessJewelData");
            assert!(!checkout.exists(), "no table for jewel types {missing:?}");
            eprintln!("{file} skipped: its timeless jewel table isn't here");
            continue;
        }
        for case in group {
            let item = match case["id"].as_u64() {
                Some(id) => build.items.items[&(id as u32)].clone(),
                None => {
                    let raw = case["item"].as_str().unwrap();
                    let mut item = pob_items::parse_item(raw, None, false, &ctx.items);
                    item.normalise_quality(&ctx.items);
                    item.build_mod_list(&ctx.items);
                    item
                }
            };
            let ours = compare_item(&calc, &item, case["slot"].as_str(), &nf);
            // An empty Lua table is exported as an empty object.
            let pob: Vec<&str> =
                case["lines"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            lines_checked += pob.len();
            if ours != pob {
                let at = ours.iter().zip(&pob).take_while(|(a, b)| a == *b).count();
                failures.push(format!(
                    "{file}: {} (slot {}): {} lines, PoB {}; first difference: ours {:?}, PoB {:?}",
                    item.name,
                    case["slot"],
                    ours.len(),
                    pob.len(),
                    ours.get(at),
                    pob.get(at),
                ));
            }
        }
    }
    eprintln!(
        "{} item tooltips, {lines_checked} lines checked; {} differences",
        cases.len(),
        failures.len()
    );
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(lines_checked > 500, "only {lines_checked} lines");
    assert!(failures.is_empty(), "{} differences", failures.len());
}

#[test]
fn comparison_flags_match_pob() {
    let fixture = fixture();
    for (ours, key) in comparison_stats().into_iter().zip(["player", "minion"]) {
        let pob: Vec<(&str, bool, bool)> = fixture[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                let flag = |k: &str| s[k].as_bool().unwrap();
                (s["stat"].as_str().unwrap(), flag("percent"), flag("lower"))
            })
            // Our list leaves out the full DPS rows, which the sidebar draws itself.
            .filter(|s| s.0 != "SkillDPS")
            .collect();
        assert_eq!(ours, pob, "{key} display stats");
    }
}
