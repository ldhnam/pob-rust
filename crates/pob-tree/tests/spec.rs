//! Checks that our allocation logic matches Path of Building's.
//!
//! The fixture `tests/fixtures/spec_3_30.json` records PoB's results: path distances per class
//! and scripted allocate/deallocate scenarios with their tree URLs. Regenerate it with
//! `cargo run -p pob-export -- export --only tree_spec`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use pob_tree::{PassiveSpec, TreeGraph};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load() -> (TreeGraph, Value) {
    let fixture: Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("tests/fixtures/spec_3_30.json")).unwrap(),
    )
    .unwrap();
    let ver = fixture["treeVersion"].as_str().unwrap();
    let tree = pob_data::raw::load_tree(&root().join("../../data/poe1"), ver).unwrap();
    (TreeGraph::from_raw(&tree), fixture)
}

fn ids(v: &Value) -> Vec<u32> {
    v.as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u32).collect()
}

#[test]
fn path_distances_match_upstream() {
    let (graph, fixture) = load();
    for (class, expected) in fixture["pathDist"].as_object().unwrap() {
        let spec = PassiveSpec::new(&graph, class.parse().unwrap());
        let paths = spec.paths(&graph);
        let expected: BTreeMap<u32, u32> = expected
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.parse().unwrap(), v.as_u64().unwrap() as u32))
            .collect();
        let actual: BTreeMap<u32, u32> = paths.dist.iter().map(|(k, v)| (*k, *v)).collect();
        assert_eq!(actual, expected, "class {class}");
    }
}

/// Replays PoB's scenarios.
///
/// These must match exactly: the URL codec both ways, point counts, and which nodes each step
/// allocates *when there's only one shortest path*. When several shortest paths tie, PoB's pick
/// depends on Lua table order (see docs/upstream-quirks.md, Q7). For those steps we only check
/// that the same number of nodes gets allocated.
#[test]
fn scenarios_match_upstream() {
    let (graph, fixture) = load();
    for sc in fixture["scenarios"].as_array().unwrap() {
        let class = sc["class"].as_u64().unwrap() as u8;
        let url = sc["url"].as_str().unwrap();

        // URL codec: must match exactly both ways on PoB's final allocation.
        let upstream_final = ids(&sc["steps"].as_array().unwrap().last().unwrap()["allocated"]);
        let decoded = PassiveSpec::decode_url(&graph, url).unwrap();
        assert_eq!(
            decoded.alloc.iter().copied().collect::<Vec<_>>(),
            upstream_final,
            "class {class} decode"
        );
        assert_eq!(decoded.encode_url(&graph), url, "class {class} re-encode");
        let full = format!("https://www.pathofexile.com/passive-skill-tree/{url}");
        assert_eq!(PassiveSpec::decode_url(&graph, &full).unwrap(), decoded);
        let (used, asc) = decoded.count_alloc(&graph);
        assert_eq!(
            (used, asc),
            (sc["used"].as_u64().unwrap() as u32, sc["ascUsed"].as_u64().unwrap() as u32)
        );

        // Step by step, starting each step from PoB's previous state.
        let mut spec = PassiveSpec::new(&graph, class);
        spec.select_ascend(&graph, sc["ascend"].as_u64().unwrap() as u8);
        let mut prev: Vec<u32> = spec.alloc.iter().copied().collect();
        for step in sc["steps"].as_array().unwrap() {
            let node = step["node"].as_u64().unwrap() as u32;
            let expected = ids(&step["allocated"]);
            spec.alloc = prev.iter().copied().collect();
            // Run the step; `unique_path` says whether the exact result can be compared.
            let unique_path = match step["action"].as_str().unwrap() {
                "alloc" => {
                    let paths = spec.paths(&graph);
                    let dist = paths.dist[&node];
                    assert!(spec.alloc_node(&graph, node));
                    assert_eq!(
                        spec.alloc.len(),
                        prev.len() + dist as usize,
                        "class {class} alloc {node}: path length"
                    );
                    count_shortest_paths(&graph, &prev, node) == 1
                }
                _ => {
                    spec.dealloc_node(&graph, node);
                    true
                }
            };
            let actual: Vec<u32> = spec.alloc.iter().copied().collect();
            if unique_path {
                assert_eq!(actual, expected, "class {class}, {} {node}", step["action"]);
            } else {
                assert_eq!(
                    actual.len(),
                    expected.len(),
                    "class {class}, {} {node}",
                    step["action"]
                );
            }
            prev = expected;
        }
    }
}

/// Number of distinct shortest paths from the allocated set to `target`.
fn count_shortest_paths(graph: &TreeGraph, alloc: &[u32], target: u32) -> u64 {
    let spec = PassiveSpec { alloc: alloc.iter().copied().collect(), ..Default::default() };
    let dist = spec.paths(graph).dist;
    // Count paths backwards: ways(n) = sum of ways(m) for neighbours m one step closer.
    // `memo` caches results so each node is counted once. `ways` is a nested `fn`, not a
    // closure, because a closure can't call itself recursively.
    let mut memo = std::collections::HashMap::new();
    fn ways(
        graph: &TreeGraph,
        dist: &std::collections::HashMap<u32, u32>,
        alloc: &[u32],
        n: u32,
        memo: &mut std::collections::HashMap<u32, u64>,
    ) -> u64 {
        if dist.get(&n) == Some(&0) {
            return 1;
        }
        if let Some(&w) = memo.get(&n) {
            return w;
        }
        let d = dist[&n];
        let mut total = 0;
        for &m in &graph.nodes[&n].linked {
            let cost = u32::from(!alloc.contains(&n));
            if let Some(&dm) = dist.get(&m) {
                if dm + cost == d && graph.nodes[&m].kind != pob_tree::NodeKind::Mastery {
                    total += ways(graph, dist, alloc, m, memo);
                }
            }
        }
        memo.insert(n, total);
        total
    }
    ways(graph, &dist, alloc, target, &mut memo)
}

#[test]
fn bad_urls_are_rejected() {
    let (graph, _) = load();
    assert!(PassiveSpec::decode_url(&graph, "AAAA").is_err());
    assert!(PassiveSpec::decode_url(&graph, "AAAABwEB").is_err(), "version 7");
    assert!(PassiveSpec::decode_url(&graph, "AAAABgkB").is_err(), "class 9");
}
