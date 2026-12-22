//! The item browser's "Sort by" a stat checked against Path of Building.
//!
//! The fixture `tests/fixtures/item_sort.json.gz` holds PoB's sorted unique lists
//! (`ItemDBControl:ListBuilder`) for some stats on calc test builds, with each item's power,
//! and the stats PoB offers. Regenerate it with `cargo run -p pob-export -- export --only
//! item_sort`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::item_sort::{Progress, item_power, power_order};
use pob_calc::power::power_stats;
use pob_items::db::{DbCharacter, DbFilter, ItemDb};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn same(a: f64, b: f64) -> bool {
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

#[test]
fn item_sort_matches_pob() {
    let path = root().join("crates/pob-calc/tests/fixtures/item_sort.json.gz");
    let mut text = String::new();
    let file = std::fs::File::open(&path).unwrap();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let uniques = ItemDb::uniques(&game, &ctx.items);

    // PoB offers "Name", then every stat of the node power list that has an output.
    let offered: Vec<String> = std::iter::once("Sort by Name".to_string())
        .chain(
            power_stats()
                .iter()
                .filter(|s| s.stat.is_some())
                .map(|s| format!("Sort by {}", s.label)),
        )
        .collect();
    let theirs: Vec<&str> =
        fixture["stats"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(offered, theirs);

    let mut failures = Vec::new();
    let mut compared = 0;
    for case in fixture["cases"].as_array().unwrap() {
        let (file, stat) = (case["file"].as_str().unwrap(), case["stat"].as_str().unwrap());
        let what = format!("{} by {stat}", file.rsplit('/').next().unwrap());
        let xml = std::fs::read_to_string(root().join(file)).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let filter = DbFilter {
            slot: case["slot"].as_u64().unwrap() as usize - 1,
            search: case["search"].as_str().unwrap().to_string(),
            ..DbFilter::default()
        };
        let listed = uniques.matching(&filter, &DbCharacter::default(), &ctx.items);
        let items: Vec<_> = listed.iter().map(|i| &uniques.items[*i]).collect();
        let stat = power_stats().iter().find(|s| s.stat == Some(stat)).unwrap();
        let powers = item_power(&build, &ctx, &items, stat, &Progress::default());
        let mut ours: Vec<_> = items.iter().map(|i| i.name.as_str()).zip(powers).collect();
        // Stable, so items with the same power stay in the list's order, by name.
        ours.sort_by(|a, b| power_order(a.1, b.1));
        let pob = case["list"].as_array().unwrap();
        assert_eq!(ours.len(), pob.len(), "{what}: items listed");
        let before = failures.len();
        for item in pob {
            compared += 1;
            let name = item["name"].as_str().unwrap();
            let theirs = item["power"].as_f64();
            let power = ours.iter().find(|(n, _)| *n == name).and_then(|(_, p)| *p);
            let equal = match (power, theirs) {
                (Some(a), Some(b)) => same(a, b),
                (a, b) => a.is_none() && b.is_none(),
            };
            if !equal {
                failures.push(format!("{what}: {name} ours {power:?} PoB {theirs:?}"));
            }
        }
        if failures.len() == before {
            let place = ours.iter().zip(pob).position(|(a, b)| Some(a.0) != b["name"].as_str());
            if let Some(i) = place {
                failures.push(format!("{what}: place {i} ours {:?} PoB {}", ours[i], pob[i]));
            }
        }
    }
    println!("{compared} items compared, {} failures", failures.len());
    assert!(compared > 1000, "{compared} items");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(25)].join("\n"));
}
