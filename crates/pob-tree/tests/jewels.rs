//! Jewel radius and jewel allocation rules checked against Path of Building.
//!
//! The fixture `tests/fixtures/jewels.json` records, on the latest tree, the nodes in every
//! radius of every jewel socket and keystone, and scenarios with Intuitive Leap, Thread of Hope,
//! Impossible Escape and Split Personality socketed, and checksums of the radius sets of three
//! older trees. Regenerate it with
//! `cargo run -p pob-export -- export --only tree_jewels`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use pob_tree::{PassiveSpec, RadiusJewel, TreeGraph};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load() -> (TreeGraph, Value) {
    let text = std::fs::read_to_string(root().join("tests/fixtures/jewels.json")).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let ver = fixture["treeVersion"].as_str().unwrap();
    let tree = pob_data::raw::load_tree(&root().join("../../data/poe1"), ver).unwrap();
    (TreeGraph::from_raw(&tree), fixture)
}

fn id_set(v: &Value) -> BTreeSet<u32> {
    v.as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u32).collect()
}

fn radius_lists(v: &Value) -> Vec<BTreeSet<u32>> {
    v.as_array().unwrap().iter().map(id_set).collect()
}

#[test]
fn radius_sets_match_pob() {
    let (graph, fixture) = load();
    let sockets = fixture["sockets"].as_object().unwrap();
    assert_eq!(graph.radius.sockets.len(), sockets.len(), "socket count");
    for (id, expected) in sockets {
        let ours = &graph.radius.sockets[&id.parse::<u32>().unwrap()];
        assert_eq!(ours, &radius_lists(expected), "socket {id}");
    }
    let keystones = fixture["keystones"].as_object().unwrap();
    for (name, expected) in keystones {
        let (id, sets) = &graph.radius.keystones[&name.to_lowercase()];
        assert_eq!(*id as u64, expected["id"].as_u64().unwrap(), "keystone {name}: node");
        assert_eq!(sets, &radius_lists(&expected["radius"]), "keystone {name}");
    }
}

/// Trees before 3.16 use other radius sizes. The fixture has the number of nodes and the sum of
/// their ids for each radius of each socket.
#[test]
fn older_trees_radius_sets_match_pob() {
    let (_, fixture) = load();
    let dir = root().join("../../data/poe1");
    let data = pob_data::GameData::load(&dir).unwrap();
    let text = data.old_trees_text();
    for (version, expected) in fixture["otherTrees"].as_object().unwrap() {
        let tree = pob_data::old_tree_in(&text, version).unwrap().unwrap();
        let radii = expected["radii"].as_u64().unwrap() as usize;
        assert_eq!(pob_tree::radii_of(&tree).len(), radii, "{version}: radius sizes");
        let graph = TreeGraph::from_raw(&tree);
        let sockets = expected["sockets"].as_object().unwrap();
        assert_eq!(graph.radius.sockets.len(), sockets.len(), "{version}: socket count");
        for (id, sums) in sockets {
            let ours: Vec<[u64; 2]> = graph.radius.sockets[&id.parse::<u32>().unwrap()]
                .iter()
                .map(|set| [set.len() as u64, set.iter().map(|n| u64::from(*n)).sum()])
                .collect();
            let pob: Vec<[u64; 2]> = sums
                .as_array()
                .unwrap()
                .iter()
                .map(|s| [s[0].as_u64().unwrap(), s[1].as_u64().unwrap()])
                .collect();
            assert_eq!(ours, pob, "{version}: socket {id}");
        }
    }
}

/// Jewels keep today's ring numbers on older trees, so number 8 ("Large Ring") is a wider ring
/// there, and numbers 9 and 10 are no ring at all (see docs/upstream-quirks.md, Q72).
#[test]
fn ring_numbers_mean_other_rings_on_older_trees() {
    let (now, old) = (&pob_tree::JEWEL_RADII, &pob_tree::OLD_JEWEL_RADII);
    assert_eq!((old[7].inner, old[7].outer), (1750.0, 2000.0));
    assert!(now[7] != old[7]);
    assert!(old.get(8).is_none() && now.get(9).is_some());
    // The named sizes keep their numbers, so items can look a label up in either list.
    for (a, b) in now.iter().zip(old).take(3) {
        assert_eq!(a.label, b.label);
    }
}

/// Checks one recorded step against our spec.
fn check_step(graph: &TreeGraph, spec: &PassiveSpec, socket: u32, step: &Value, what: &str) {
    assert_eq!(spec.alloc, id_set(&step["allocated"]), "{what}: allocated");
    assert_eq!(
        spec.distance_to_class_start(graph, socket) as u64,
        step["socketDistance"].as_u64().unwrap(),
        "{what}: socket distance to the class start"
    );
    let path = spec.shortest_path_to_class_start(graph, socket).unwrap_or_default();
    assert_eq!(path, id_set(&step["splitPath"]), "{what}: path to the class start");
    if let Some(expected) = step["pathDist"].as_object() {
        let expected: BTreeMap<u32, u32> = expected
            .iter()
            .map(|(k, v)| (k.parse().unwrap(), v.as_u64().unwrap() as u32))
            .collect();
        let ours: BTreeMap<u32, u32> =
            spec.paths(graph).dist.iter().map(|(k, v)| (*k, *v)).collect();
        assert_eq!(ours, expected, "{what}: path distances");
    }
}

#[test]
fn jewel_scenarios_match_pob() {
    let (graph, fixture) = load();
    for sc in fixture["scenarios"].as_array().unwrap() {
        let j = &sc["jewel"];
        let name = j["name"].as_str().unwrap();
        let socket = sc["socket"].as_u64().unwrap() as u32;
        let jewel = RadiusJewel {
            radius: j["radiusIndex"].as_u64().map(|r| r as usize),
            intuitive_leap_like: j["intuitiveLeapLike"].as_bool().unwrap(),
            keystone_only: j["keystoneOnly"].as_bool().unwrap(),
            impossible_escape_keystones: j["impossibleEscapeKeystones"]
                .as_array()
                .unwrap()
                .iter()
                .map(|k| k.as_str().unwrap().to_string())
                .collect(),
            split_personality: j["splitPersonality"].as_bool().unwrap(),
        };
        let mut spec = PassiveSpec::new(&graph, sc["class"].as_u64().unwrap() as u8);
        assert!(spec.alloc_node(&graph, socket), "{name}: socket reachable");
        spec.jewels.insert(socket, jewel);
        spec.refresh(&graph);
        for step in sc["steps"].as_array().unwrap() {
            let label = step["label"].as_str().unwrap();
            if let Some(id) = label.strip_prefix("alloc ") {
                assert!(spec.alloc_node(&graph, id.parse().unwrap()), "{name}: {label}");
            } else if let Some(id) = label.strip_prefix("dealloc ") {
                spec.dealloc_node(&graph, id.parse().unwrap());
            }
            check_step(&graph, &spec, socket, step, &format!("{name}, {label}"));
        }
    }
}
