//! Node mods checked against Path of Building.
//!
//! The fixture `tests/fixtures/node_stats.json` records, for every exported tree version, each
//! node's stat lines and the mods PoB's `ProcessStats` made from them, plus every mastery
//! effect's. Older versions only list entries that differ from the latest tree. Regenerate it
//! with `cargo run -p pob-export -- export --only tree_stats`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use pob_tree::{NodeStats, TreeGraph, mastery_effect_stats, tree_node_stats};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Compares one node (or effect) with PoB's record. Returns a description of the difference.
fn diff(ours: &NodeStats, pob: &Value) -> Option<String> {
    let lines: Vec<String> =
        pob["sd"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_string()).collect();
    if ours.lines != lines {
        return Some(format!("lines {:?} vs {lines:?}", ours.lines));
    }
    if ours.unknown != pob["unknown"].as_bool().unwrap()
        || ours.extra != pob["extra"].as_bool().unwrap()
    {
        return Some(format!("flags unknown={} extra={} vs {pob}", ours.unknown, ours.extra));
    }
    let mods = mods_from_json(pob["mods"].clone()).unwrap();
    if !same_mods(&Some(ours.mods.clone()), &Some(mods.clone())) {
        return Some(format!("mods\n    ours {:?}\n    pob  {mods:?}", ours.mods));
    }
    let keystone = match &pob["keystone"] {
        Value::Null => None,
        k => Some(mods_from_json(Value::Array(vec![k.clone()])).unwrap().remove(0)),
    };
    (ours.keystone != keystone).then(|| format!("keystone {:?} vs {keystone:?}", ours.keystone))
}

#[test]
fn node_mods_match_pob() {
    let text = std::fs::read_to_string(root().join("tests/fixtures/node_stats.json")).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let latest = &fixture["versions"][fixture["latest"].as_str().unwrap()];
    let mut failures = Vec::new();
    let mut checked = 0;
    for (ver, v) in fixture["versions"].as_object().unwrap() {
        let tree = pob_data::raw::load_tree(&root().join("../../data/poe1"), ver).unwrap();
        let nodes = tree_node_stats(&tree);
        let ids: Vec<u32> = nodes.keys().copied().collect();
        let expected_ids: Vec<u32> =
            v["nodeIds"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u32).collect();
        assert_eq!(ids, expected_ids, "{ver}: nodes with stat lines");
        for (id, ours) in &nodes {
            let key = id.to_string();
            let pob = v["nodes"].get(&key).unwrap_or(&latest["nodes"][&key]);
            checked += 1;
            if let Some(d) = diff(ours, pob) {
                failures.push(format!("{ver} node {id}: {d}"));
            }
        }
        let effects = mastery_effect_stats(&TreeGraph::from_raw(&tree).mastery_effects);
        let effect_ids: BTreeMap<u32, ()> = effects.keys().map(|k| (*k, ())).collect();
        assert_eq!(effect_ids.len(), v["effectIds"].as_array().unwrap().len(), "{ver}: effects");
        for (id, ours) in &effects {
            let key = id.to_string();
            let pob = v["masteryEffects"].get(&key).unwrap_or(&latest["masteryEffects"][&key]);
            checked += 1;
            if let Some(d) = diff(ours, pob) {
                failures.push(format!("{ver} effect {id}: {d}"));
            }
        }
    }
    for f in failures.iter().take(80) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {checked} nodes/effects differ", failures.len());
    assert!(checked > 9000, "too few checked: {checked}");
}
