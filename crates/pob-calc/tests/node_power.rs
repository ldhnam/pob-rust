//! Node power checked against Path of Building.
//!
//! The fixture `tests/fixtures/node_power.json.gz` holds PoB's `node.power` for every node of
//! the calc test builds with passive trees, with the default (offence and defence) and with
//! life, up to two points away, and with life the cluster jewel notables' power. Regenerate it
//! with `cargo run -p pob-export -- export --only
//! node_power`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::power::{NodePower, POWER_STATS, node_power, node_power_with_report};
use pob_calc::sidebar::NumberFormat;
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

/// The fixture, unzipped.
fn fixture() -> Value {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/node_power.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn node_power_matches_pob() {
    let fixture = fixture();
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
        // The cluster jewel notables, by name (fixtures exported before they were added have
        // none: rerun the export to check them).
        if let Some(clusters) = run["clusters"].as_array() {
            let spec = &build.tree.specs[build.tree.active_spec.saturating_sub(1)];
            let tree = ctx.tree(&spec.tree_version).unwrap();
            let ids = pob_tree::cluster_node_map(&tree.raw);
            for c in clusters {
                let name = c["name"].as_str().unwrap();
                let what = format!("{file} {} cluster node {name}", run["stat"]);
                let Some(id) = ids.get(name) else {
                    failures.push(format!("{what}: missing"));
                    continue;
                };
                let ours = powers.get(id).and_then(|p| p.single_stat);
                if !same(ours, &c["singleStat"]) {
                    failures.push(format!("{what} ours {ours:?} pob {}", c["singleStat"]));
                }
                nodes += 1;
            }
        } else if run["stat"] != "offDef" {
            eprintln!("{file}: no cluster notables in the fixture; rerun the export");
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

/// The power report (PoB's `BuildPowerReportList`) writes PoB's node power from the fixture
/// the way PoB does: each row's change, its change per point and its points, coloured by sign
/// in the stat's format, the most powerful first.
#[test]
fn power_report_writes_node_power() {
    let fixture = fixture();
    let file = "07-passives-duelist.xml";
    let run = fixture["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["file"].as_str().unwrap().ends_with(file) && r["stat"] == "Life")
        .unwrap();
    let theirs: std::collections::BTreeMap<u32, &Value> = run["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_u64().unwrap() as u32, n))
        .collect();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let xml = std::fs::read_to_string(root().join(run["file"].as_str().unwrap())).unwrap();
    let build = load_build(&xml, &ctx).unwrap();
    let st = POWER_STATS.iter().find(|s| s.stat == Some("Life"));
    let result = node_power_with_report(&build, &ctx, st, Some(2.0), &NumberFormat::default());
    let report = result.report.expect("a stat was chosen");
    assert!(report.windows(2).all(|w| w[0].power >= w[1].power), "most powerful first");
    assert!(report.iter().any(|r| r.allocated), "allocated nodes are listed");
    assert!(report.iter().any(|r| !r.allocated && r.power > 0.0), "some node adds life");
    let close = |a: f64, b: f64| a == b || format!("{a:.13e}") == format!("{b:.13e}");
    let num = |v: &Value| v.as_f64().unwrap_or(0.0);
    let mut checked = 0;
    assert!(report.iter().any(|r| r.cluster), "cluster notables are listed");
    for row in &report {
        // Cluster notables: no points and no path power ("Cluster" and "--" in PoB's list);
        // their power is checked by `node_power_matches_pob`.
        if row.cluster {
            assert!(row.points == 0 && row.path_power_str == "--" && !row.allocated, "{row:?}");
            continue;
        }
        assert!(row.points >= 1, "{row:?}");
        // Masteries have a row per effect; nodes with known differences are left out.
        let known = KNOWN_ORDER.iter().any(|k| k.0 == file && k.2 == row.id);
        if row.kind == "Mastery" || known {
            continue;
        }
        let node = theirs[&row.id];
        assert!(close(row.power, num(&node["singleStat"])), "{row:?} pob {node}");
        let per_point = num(&node["pathPower"]) / f64::from(row.points);
        assert!(close(row.path_power, per_point), "{row:?} pob {node}");
        if !row.allocated && let Some(d) = node["distance"].as_f64() {
            assert_eq!(f64::from(row.points), d, "{row:?}");
        }
        // Life is written as a whole number ("d"), green when it grows, red when it shrinks.
        let colour = match row.power {
            p if p > 0.0 => "^x33FF77",
            p if p < 0.0 => "^xDD0022",
            _ => "",
        };
        let digits: String = row.power_str[colour.len()..].chars().filter(|c| *c != ',').collect();
        assert!(row.power_str.starts_with(colour), "{row:?}");
        assert_eq!(digits, (row.power.trunc() as i64).to_string(), "{row:?}");
        checked += 1;
    }
    assert!(checked > 0);
    eprintln!("{} rows, {checked} checked", report.len());
}
