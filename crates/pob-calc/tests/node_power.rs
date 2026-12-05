//! Node power checked against Path of Building.
//!
//! The fixture `tests/fixtures/node_power.json.gz` holds PoB's `node.power` for every node of
//! the calc test builds with passive trees, with the default (offence and defence) and with
//! life, up to two points away. Regenerate it with `cargo run -p pob-export -- export --only
//! node_power`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::power::{NodePower, POWER_STATS, node_power};
use serde_json::Value;

fn same(a: Option<f64>, b: &Value) -> bool {
    match (a, b.as_f64()) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b || format!("{a:.13e}") == format!("{b:.13e}"),
        _ => false,
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn compare(what: &str, ours: &NodePower, theirs: &Value, failures: &mut Vec<String>) {
    let fields = [
        ("singleStat", ours.single_stat),
        ("pathPower", ours.path_power),
        ("offence", ours.offence),
        ("defence", ours.defence),
        ("distance", ours.distance),
    ];
    for (name, value) in fields {
        if !same(value, &theirs[name]) {
            failures.push(format!("{what} {name} ours {value:?} pob {}", theirs[name]));
        }
    }
}

/// Nodes whose power depends on Lua's `pairs` order in PoB, which can't be reproduced, with
/// the field and the reason: a path chosen among equally short ones (docs/upstream-quirks.md,
/// Q7), or the first of the nodes sharing a mod key whose calculation the others reuse, where
/// a radius jewel changes one of them (Q69).
const KNOWN_ORDER: &[(&str, &str, u32, &str, &str)] = &[
    ("07-passives-duelist.xml", "Life", 5197, "pathPower", "Q7"),
    ("10-jewels-witch.xml", "Life", 11730, "pathPower", "Q7"),
    ("10-jewels-witch.xml", "Life", 27575, "pathPower", "Q7"),
    ("10-jewels-witch.xml", "Life", 21301, "singleStat", "Q69"),
    ("10-jewels-witch.xml", "Life", 31875, "singleStat", "Q69"),
];

#[test]
fn node_power_matches_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/node_power.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let mut nodes = 0;
    // Which known differences still occur: one that doesn't is stale.
    let mut used = vec![false; KNOWN_ORDER.len()];
    for run in fixture["runs"].as_array().unwrap() {
        let file = run["file"].as_str().unwrap();
        let xml = std::fs::read_to_string(root().join(file)).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let st = match run["stat"].as_str().unwrap() {
            "offDef" => None,
            name => POWER_STATS.iter().find(|s| s.stat == Some(name)),
        };
        let (powers, _max) = node_power(&build, &ctx, st, Some(2.0));
        for node in run["nodes"].as_array().unwrap() {
            let id = node["id"].as_u64().unwrap() as u32;
            let what = format!("{file} {} node {id}", run["stat"]);
            let Some(ours) = powers.get(&id) else {
                failures.push(format!("{what}: missing"));
                continue;
            };
            let mut node_failures = Vec::new();
            compare(&what, ours, node, &mut node_failures);
            let stat = run["stat"].as_str().unwrap();
            node_failures.retain(|f| {
                let known = KNOWN_ORDER.iter().position(|(k_file, k_stat, k_id, field, _)| {
                    file.ends_with(k_file)
                        && *k_stat == stat
                        && *k_id == id
                        && f.contains(&format!(" {field} "))
                });
                if let Some(i) = known {
                    used[i] = true;
                }
                known.is_none()
            });
            failures.extend(node_failures);
            for effect in node["masteryEffects"].as_array().into_iter().flatten() {
                let eid = effect["effect"].as_u64().unwrap() as u32;
                match ours.mastery_effects.get(&eid) {
                    Some(e) => compare(&format!("{what} effect {eid}"), e, effect, &mut failures),
                    None => failures.push(format!("{what}: effect {eid} missing")),
                }
            }
            nodes += 1;
        }
    }
    for (k, hit) in KNOWN_ORDER.iter().zip(&used) {
        if !hit {
            failures.push(format!("known difference {k:?} no longer occurs"));
        }
    }
    eprintln!("{nodes} nodes checked; {} differences", failures.len());
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} differences", failures.len());
}
