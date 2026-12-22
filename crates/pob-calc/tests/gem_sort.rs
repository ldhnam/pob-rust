//! "Sort gems by DPS" checked against Path of Building.
//!
//! The fixture `tests/fixtures/gem_sort.json.gz` holds PoB's gem sort cache
//! (`GemSelectControl:UpdateSortCache` and `DPSBuilder`) for gem slots of calc test builds:
//! the gems the picker offers, the supports that fit the group, the DPS and colour of each gem
//! PoB calculated, and the picker's sorted list. Regenerate it with `cargo run -p pob-export
//! -- export --only gem_sort`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::gem_sort::{GemSortInput, gem_level, gem_sort, sort_gem_list};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn same(a: f64, b: f64) -> bool {
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect()
}

#[test]
fn gem_sort_matches_pob() {
    let path = root().join("crates/pob-calc/tests/fixtures/gem_sort.json.gz");
    let file = std::fs::File::open(&path).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let mut gems_checked = 0;
    for case in fixture["cases"].as_array().unwrap() {
        let file = case["file"].as_str().unwrap();
        let (group, slot, field) = (&case["group"], &case["slot"], &case["field"]);
        let what = format!("{file} group {group} slot {slot} {field}");
        let xml = std::fs::read_to_string(root().join(file)).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let gems = strings(&case["gems"]);
        let input = GemSortInput {
            group: case["group"].as_u64().unwrap() as usize - 1,
            index: case["slot"].as_u64().unwrap() as usize - 1,
            dps_field: case["field"].as_str().unwrap(),
            default_level: case["defaultLevel"].as_str().unwrap(),
            default_quality: case["defaultQuality"].as_f64().unwrap(),
        };
        let ours = gem_sort(&build, &ctx, &input, &gems);
        let base = case["baseDPS"].as_f64().unwrap();
        if !same(ours.base_dps, base) {
            failures.push(format!("{what}: base DPS ours {} pob {base}", ours.base_dps));
        }
        let theirs: std::collections::BTreeSet<String> =
            strings(&case["canSupport"]).into_iter().collect();
        for id in theirs.symmetric_difference(&ours.can_support) {
            let side = if theirs.contains(id) { "PoB only" } else { "ours only" };
            failures.push(format!("{what}: can support {id} ({side})"));
        }
        let mut calculated = std::collections::BTreeSet::new();
        for g in case["calculated"].as_array().into_iter().flatten() {
            let id = g["id"].as_str().unwrap();
            calculated.insert(id.to_string());
            let dps = g["dps"].as_f64().unwrap();
            let ours_dps = ours.dps.get(id).copied().unwrap_or(f64::NAN);
            if !same(ours_dps, dps) {
                failures.push(format!("{what}: {id} DPS ours {ours_dps} pob {dps}"));
            }
            let colour = g["colour"].as_str().unwrap();
            let ours_colour = ours.colours.get(id).copied();
            if ours_colour != Some(colour) {
                failures.push(format!("{what}: {id} colour ours {ours_colour:?} pob {colour}"));
            }
            gems_checked += 1;
        }
        for id in ours.colours.keys().filter(|id| !calculated.contains(*id)) {
            failures.push(format!("{what}: {id} calculated here, not in PoB"));
        }
        // PoB notices General's Cry's global effect late (docs/upstream-quirks.md, Q70); the
        // export makes sure it has.
        assert!(calculated.contains("Metadata/Items/Gems/SkillGemGeneralsCry"), "{what}");
        // The picker's list, sorted again from PoB's order of names.
        let pob_list = strings(&case["list"]);
        let mut list = pob_list.clone();
        list.sort();
        let name = |id: &str| ctx.skills.gems.get(id).map_or("", |g| g.name.as_str());
        sort_gem_list(&mut list, &ours, true, name);
        if list != pob_list {
            let at = list.iter().zip(&pob_list).position(|(a, b)| a != b);
            failures.push(format!("{what}: sorted list differs first at {at:?}"));
        }
    }
    eprintln!("{gems_checked} gems checked; {} differences", failures.len());
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} differences", failures.len());
}

/// The default gem level follows PoB's `ProcessGemLevel`.
#[test]
fn default_gem_level() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let (id, gem) = ctx
        .skills
        .gems
        .iter()
        .find(|(_, g)| g.name == "Fireball")
        .expect("Fireball is in the gem data");
    let level = |choice: &str, character: u32| gem_level(&ctx, id, choice, character);
    let max = gem.natural_max_level;
    assert_eq!(level("normalMaximum", 100), max);
    assert_eq!(level("corruptedMaximum", 100), max + 1);
    assert_eq!(level("awakenedMaximum", 100), max + 1);
    assert_eq!(level("levelOne", 100), 1);
    // A level 100 character can use the gem's normal maximum; a level 1 character level 1.
    assert_eq!(level("characterLevel", 100), max);
    assert_eq!(level("characterLevel", 1), 1);
}
