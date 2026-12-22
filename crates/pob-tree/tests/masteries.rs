//! Masteries and other ways to load a tree, checked against Path of Building.
//!
//! The fixture `tests/fixtures/masteries.json` records, for every exported tree version, PoB's
//! mastery effects, each mastery's options, and PoB's state after loading official links, PoE
//! Planner links and saved node lists. Regenerate it with
//! `cargo run -p pob-export -- export --only tree_masteries`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use pob_tree::{ClassChoice, PassiveSpec, TreeGraph, poeplanner_tree_version};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Value {
    let text = std::fs::read_to_string(root().join("tests/fixtures/masteries.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn graph(ver: &str) -> TreeGraph {
    let tree = pob_data::raw::load_tree(&root().join("../../data/poe1"), ver).unwrap();
    TreeGraph::from_raw(&tree)
}

/// A JSON object of numbers keyed by id. PoB's exporter writes an empty table as `[]`.
fn id_map(v: &Value) -> BTreeMap<u32, u32> {
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.parse().unwrap(), v.as_u64().unwrap() as u32))
        .collect()
}

fn ids(v: &Value) -> Vec<u32> {
    v.as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u32).collect()
}

/// Compares our spec with PoB's recorded state.
fn check(graph: &TreeGraph, spec: &PassiveSpec, expected: &Value, what: &str) {
    let r = expected;
    assert_eq!(spec.class_id, r["classId"].as_u64().unwrap() as u8, "{what}: class");
    assert_eq!(spec.ascend_id, r["ascendClassId"].as_u64().unwrap() as u8, "{what}: ascendancy");
    let alloc: Vec<u32> = spec.alloc.iter().copied().collect();
    assert_eq!(alloc, ids(&r["allocated"]), "{what}: allocated nodes");
    assert_eq!(spec.mastery_effects, id_map(&r["selections"]), "{what}: mastery selections");
    assert_eq!(spec.subgraph_nodes, ids(&r["subgraphNodes"]), "{what}: subgraph nodes");
    let c = spec.counts(graph);
    assert_eq!(c.masteries, r["masteryCount"].as_u64().unwrap() as u32, "{what}: masteries");
    assert_eq!(c.mastery_types.len() as u64, r["masteryTypeCount"].as_u64().unwrap(), "{what}");
    let types: BTreeMap<String, u32> = r["masteryTypes"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_u64().unwrap() as u32))
        .collect();
    assert_eq!(c.mastery_types, types, "{what}: mastery types");
    assert_eq!(c.notables, r["notableCount"].as_u64().unwrap() as u32, "{what}: notables");
    assert_eq!(c.keystones, r["keystoneCount"].as_u64().unwrap() as u32, "{what}: keystones");
}

#[test]
fn mastery_effects_and_options_match_pob() {
    for (ver, v) in fixture()["versions"].as_object().unwrap() {
        let g = graph(ver);
        let effects: BTreeMap<u32, Vec<String>> = v["effects"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, lines)| {
                let lines = lines.as_array().unwrap();
                (k.parse().unwrap(), lines.iter().map(|l| l.as_str().unwrap().into()).collect())
            })
            .collect();
        assert_eq!(g.mastery_effects, effects, "{ver}: mastery effects");
        let masteries = v["masteries"].as_object().unwrap();
        let ours = g.nodes.values().filter(|n| n.kind == pob_tree::NodeKind::Mastery).count();
        assert_eq!(ours, masteries.len(), "{ver}: mastery count");
        for (id, m) in masteries {
            let node = &g.nodes[&id.parse::<u32>().unwrap()];
            assert_eq!(node.name, m["name"].as_str().unwrap(), "{ver} {id}");
            assert_eq!(node.mastery_options, ids(&m["options"]), "{ver} {id}: options");
        }
    }
}

#[test]
fn loading_matches_pob() {
    let mut checked = 0;
    for (ver, v) in fixture()["versions"].as_object().unwrap() {
        let g = graph(ver);
        for case in v["cases"].as_array().unwrap() {
            let url = case["url"].as_str().unwrap_or_default();
            let what = format!("{ver} {} {url}", case["kind"]);
            match case["kind"].as_str().unwrap() {
                // The spec PoB built and encoded: decoding its link must give the same state.
                "built" | "url" => {
                    let mut spec = PassiveSpec::decode_url(&g, url).unwrap();
                    spec.refresh_masteries(&g);
                    check(&g, &spec, &case["result"], &what);
                }
                "planner" => {
                    assert_eq!(
                        poeplanner_tree_version(url).unwrap(),
                        case["version"].as_str().unwrap()
                    );
                    let mut spec = PassiveSpec::decode_poeplanner_url(&g, url).unwrap();
                    spec.refresh_masteries(&g);
                    check(&g, &spec, &case["result"], &what);
                }
                "planner_version" => {
                    let err = poeplanner_tree_version(url).unwrap_err().to_string();
                    assert_eq!(err, case["version"].as_str().unwrap(), "{what}");
                }
                "node_list" => {
                    let class = match case["className"].as_str() {
                        Some(name) => ClassChoice::Name(name),
                        None => ClassChoice::Ids {
                            class_id: case["classId"].as_u64().unwrap() as u8,
                            ascend_id: case["ascendClassId"].as_u64().unwrap() as u8,
                        },
                    };
                    let spec = PassiveSpec::from_node_list(
                        &g,
                        class,
                        0,
                        &ids(&case["nodes"]),
                        &id_map(&case["masteryEffects"]),
                        BTreeMap::new(),
                    )
                    .unwrap();
                    check(&g, &spec, &case["result"], &what);
                }
                other => panic!("unknown case kind {other}"),
            }
            checked += 1;
        }
    }
    assert!(checked >= 60, "too few cases: {checked}");
}

#[test]
fn unknown_class_names_are_errors() {
    let g = graph("3_30");
    let err = PassiveSpec::from_node_list(
        &g,
        ClassChoice::Name("Nobody"),
        0,
        &[],
        &BTreeMap::new(),
        BTreeMap::new(),
    );
    assert_eq!(err.unwrap_err().to_string(), "unknown class or ascendancy name 'Nobody'");
}
