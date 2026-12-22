//! Node power checked against Path of Building.
//!
//! The fixture `tests/fixtures/node_power.json.gz` holds PoB's `node.power` for every node of
//! the calc test builds with passive trees, with the default (offence and defence) and with
//! life, up to two points away, and with life the cluster jewel notables' power. Regenerate it
//! with `cargo run -p pob-export -- export --only
//! node_power`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::power::{NodePower, ReportEntry, node_power_with_report, power_stats};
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
    let (mut nodes, mut rows) = (0, 0);
    // Which known differences still occur: one that doesn't is stale.
    let mut used = vec![false; KNOWN_ORDER.len()];
    for run in fixture["runs"].as_array().unwrap() {
        let file = run["file"].as_str().unwrap();
        let xml = std::fs::read_to_string(root().join(file)).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let st = match run["stat"].as_str().unwrap() {
            "offDef" => None,
            name => power_stats().iter().find(|s| s.stat == Some(name)),
        };
        let result = node_power_with_report(&build, &ctx, st, Some(2.0), &NumberFormat::default());
        let powers = result.powers;
        // A report only comes with a stat, as in PoB.
        assert_eq!(result.report.is_some(), st.is_some());
        if let Some(report) = result.report {
            rows += report.len();
            compare_report(file, report, &run["report"], &mut failures);
        }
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
        // The cluster jewel notables, by name (with a stat only).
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
            failures.push(format!("{file}: no cluster notables in the fixture"));
        }
    }
    for (k, hit) in KNOWN_ORDER.iter().zip(&used) {
        if !hit {
            failures.push(format!("known difference {k:?} no longer occurs"));
        }
    }
    eprintln!("{nodes} nodes, {rows} report rows checked; {} differences", failures.len());
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} differences", failures.len());
}

/// Compares the power report with PoB's (`BuildPowerReportList`), row by row: name, type,
/// powers as numbers and as written, points and whether it is allocated.
fn compare_report(file: &str, report: Vec<ReportEntry>, theirs: &Value, out: &mut Vec<String>) {
    assert!(report.windows(2).all(|w| w[0].power >= w[1].power), "most powerful first");
    let mut ours: BTreeMap<(u32, String), ReportEntry> =
        report.into_iter().map(|r| ((r.id, r.name.clone()), r)).collect();
    for row in theirs.as_array().unwrap() {
        let id = row["id"].as_u64().unwrap() as u32;
        let name = row["name"].as_str().unwrap();
        let Some(o) = ours.remove(&(id, name.to_string())) else {
            out.push(format!("{file} report {id} {name}: missing"));
            continue;
        };
        let known = |field: &str| {
            KNOWN_ORDER.iter().any(|k| file.ends_with(k.0) && k.2 == id && k.3 == field)
        };
        let points = match row["pathDist"].as_f64() {
            Some(d) => !o.cluster && f64::from(o.points) == d,
            None => o.cluster && row["pathDist"] == "Cluster",
        };
        let power = same(Some(o.power), &row["power"]) && row["powerStr"] == *o.power_str;
        let path_power =
            same(Some(o.path_power), &row["pathPower"]) && row["pathPowerStr"] == *o.path_power_str;
        if row["type"] != o.kind
            || row["allocated"] != o.allocated
            || !points
            || !(power || known("singleStat"))
            || !(path_power || known("pathPower"))
        {
            out.push(format!("{file} report ours {o:?} pob {row}"));
        }
    }
    out.extend(ours.keys().map(|k| format!("{file} report {k:?}: not in PoB")));
}

/// The heat map offers PoB's stats (`data.powerStatList`), the minion's included.
#[test]
fn power_stats_match_pob() {
    let fixture = fixture();
    let theirs = fixture["stats"].as_array().unwrap();
    assert_eq!(power_stats().len(), theirs.len());
    for (o, t) in power_stats().iter().zip(theirs) {
        assert_eq!((o.stat, Some(o.label)), (t["stat"].as_str(), t["label"].as_str()));
        assert_eq!(t["negate"], o.negate, "{}", o.label);
    }
}
