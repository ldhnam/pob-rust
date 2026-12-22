//! Cluster jewel subgraphs checked against Path of Building.
//!
//! The fixture `tests/fixtures/clusters.json.gz` records PoB's subgraphs for cluster jewels of
//! every size (with various node, socket and notable counts, nested clusters, a keystone
//! cluster, added mods and small passive effect), plus allocations through them and the tree
//! link. Regenerate it with `cargo run -p pob-export -- export --only tree_clusters`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use pob_items::{ItemData, load_item};
use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use pob_tree::{
    ClassChoice, ClusterJewelData, ClusterJewels, ConnectorShape, NodeKind, PassiveSpec, Subgraph,
    TreeGraph, TreeLayout,
};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The tree's view of a cluster jewel item (its `jewelData`).
fn cluster_data(text: &str, data: &ItemData) -> ClusterJewelData {
    let item = load_item(text, None, false, data);
    let jd = item.mods.as_ref().and_then(|m| m.jewel_data.clone()).unwrap_or_default();
    let v = &jd.values;
    let num = |k: &str| v.get(k).and_then(Value::as_f64).map(|n| n as u32);
    let truthy = |k: &str| v.get(k).is_some_and(|x| !x.is_null() && x != &Value::Bool(false));
    ClusterJewelData {
        base: item.base_name.clone().unwrap_or_default(),
        keystone: v.get("clusterJewelKeystone").and_then(Value::as_str).map(String::from),
        notables: jd.cluster_jewel_notables.clone().unwrap_or_default(),
        skill: v.get("clusterJewelSkill").and_then(Value::as_str).map(String::from),
        socket_count: num("clusterJewelSocketCount"),
        socket_count_override: num("clusterJewelSocketCountOverride"),
        node_count: num("clusterJewelNodeCount"),
        nothingness_count: num("clusterJewelNothingnessCount"),
        added_mods: jd.cluster_jewel_added_mods.clone().unwrap_or_default(),
        inc_effect: v.get("clusterJewelIncEffect").and_then(Value::as_f64),
        grows: jd.blightcore_notables.map(|names| {
            let text = |n: &pob_mods::ListValue| match n {
                pob_mods::ListValue::Str(name) => name.to_string(),
                other => panic!("{other:?}"),
            };
            names.iter().map(text).collect()
        }),
        valid: truthy("clusterJewelValid"),
    }
}

fn kind_name(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Normal => "Normal",
        NodeKind::Notable => "Notable",
        NodeKind::Keystone => "Keystone",
        NodeKind::Mastery => "Mastery",
        NodeKind::JewelSocket => "Socket",
        NodeKind::ClassStart => "ClassStart",
        NodeKind::AscendancyStart => "AscendClassStart",
    }
}

fn ids(v: &Value) -> Vec<u32> {
    v.as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u32).collect()
}

fn compare_subgraphs(ours: &[Subgraph], pob: &Value, what: &str, failures: &mut Vec<String>) {
    let pob = pob.as_array().unwrap();
    let by_id: BTreeMap<u32, &Subgraph> = ours.iter().map(|s| (s.id, s)).collect();
    if by_id.len() != pob.len() {
        failures.push(format!("{what}: {} subgraphs, pob {}", by_id.len(), pob.len()));
        return;
    }
    for p in pob {
        let key = p["key"].as_u64().unwrap() as u32;
        let Some(sg) = by_id.get(&key) else {
            failures.push(format!("{what}: no subgraph {key}"));
            continue;
        };
        let f = |n: &str, ok: bool, failures: &mut Vec<String>| {
            if !ok {
                failures.push(format!("{what} subgraph {key}: {n}"));
            }
        };
        f(
            "parent socket",
            sg.parent_socket as u64 == p["parentSocket"].as_u64().unwrap(),
            failures,
        );
        f("entrances", sg.entrances == ids(&p["entrances"]), failures);
        f("kind", sg.grown == p["grown"].as_bool().unwrap(), failures);
        f("group position", (sg.group_x - p["groupX"].as_f64().unwrap()).abs() < 1e-9, failures);
        let pn = p["nodes"].as_array().unwrap();
        if sg.nodes.len() != pn.len() {
            failures.push(format!(
                "{what} subgraph {key}: {} nodes, pob {}",
                sg.nodes.len(),
                pn.len()
            ));
            continue;
        }
        for (n, q) in sg.nodes.iter().zip(pn) {
            let mut linked = n.linked.clone();
            linked.sort_unstable();
            let stats: Vec<String> = q["sd"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| x.as_str().unwrap().to_string())
                .collect();
            let close = |a: f64, b: &Value| (a - b.as_f64().unwrap_or(f64::NAN)).abs() < 1e-6;
            let checks = [
                ("id", n.id as u64 == q["id"].as_u64().unwrap()),
                ("type", kind_name(n.kind) == q["type"].as_str().unwrap()),
                ("name", n.name == q["dn"].as_str().unwrap_or_default()),
                ("stats", n.stats == stats),
                ("orbit", n.orbit as u64 == q["o"].as_u64().unwrap()),
                ("orbit index", n.orbit_index as u64 == q["oidx"].as_u64().unwrap()),
                ("x", close(n.x, &q["x"])),
                ("y", close(n.y, &q["y"])),
                ("linked", linked == ids(&q["linked"])),
            ];
            for (name, ok) in checks {
                if !ok {
                    failures
                        .push(format!("{what} node {}: {name} (ours {n:?})\n      pob {q}", n.id));
                }
            }
            let mods = mods_from_json(q["mods"].clone()).unwrap_or_default();
            if !same_mods(&Some(n.mods.mods.clone()), &Some(mods.clone())) {
                failures.push(format!(
                    "{what} node {}: mods ours {:?} pob {mods:?}",
                    n.id, n.mods.mods
                ));
            }
        }
    }
}

/// Checks the drawn tree: where the rings' passives are, their background and the connections.
fn compare_layout(layout: &TreeLayout, pob: &Value, what: &str, failures: &mut Vec<String>) {
    for sg in pob.as_array().unwrap() {
        let key = sg["key"].as_u64().unwrap() as u32;
        // What a Putrid Seed grows has no background.
        if sg["grown"] == false {
            let group = &layout.groups[&key];
            let (x, y) = (sg["groupX"].as_f64().unwrap(), sg["groupY"].as_f64().unwrap());
            if !group.is_cluster || (group.x - x).hypot(group.y - y) > 1e-9 {
                failures.push(format!("{what} ring {key}: {group:?}, pob {x}, {y}"));
            }
            // PoB lists orbit 0 only for a mastery, and its number changes nothing.
            let orbits = |list: &[u32]| list.iter().copied().filter(|o| *o > 0).collect::<Vec<_>>();
            if orbits(&group.orbits) != orbits(&ids(&sg["orbits"])) {
                failures.push(format!(
                    "{what} ring {key}: orbits {:?}, pob {}",
                    group.orbits, sg["orbits"]
                ));
            }
        } else if layout.groups.contains_key(&key) {
            failures.push(format!("{what}: a background for {key}"));
        }
        for n in sg["nodes"].as_array().unwrap() {
            let ours = layout.node(n["id"].as_u64().unwrap() as u32).unwrap();
            let (x, y) = (n["x"].as_f64().unwrap(), n["y"].as_f64().unwrap());
            if !ours.in_spec || (ours.x - x).hypot(ours.y - y) > 1e-6 {
                failures.push(format!("{what}: {ours:?}, pob {n}"));
            }
        }
    }
    let edge = |&(a, b): &(usize, usize)| {
        let (n, m) = (&layout.nodes[a], &layout.nodes[b]);
        let arc = matches!(layout.connector(a, b), ConnectorShape::Arc { .. });
        let own = n.is_grown || m.is_grown || n.group.max(m.group) >= 0x10000;
        (n.id.min(m.id), n.id.max(m.id), arc, own)
    };
    // Only the jewels' own: rings have the highest group ids.
    let mut ours: Vec<(u32, u32, bool)> =
        layout.edges.iter().map(edge).filter(|e| e.3).map(|(a, b, arc, _)| (a, b, arc)).collect();
    let line = |l: &Value| {
        let id = |k: &str| l[k].as_u64().unwrap() as u32;
        (id("a"), id("b"), l["arc"].as_bool().unwrap())
    };
    let lines = pob.as_array().unwrap().iter().flat_map(|sg| sg["lines"].as_array().unwrap());
    let mut theirs: Vec<(u32, u32, bool)> = lines.map(line).collect();
    ours.sort_unstable();
    theirs.sort_unstable();
    if ours != theirs {
        failures.push(format!("{what}: connections {ours:?}\n      pob {theirs:?}"));
    }
}

/// A map with node ids as keys; Lua's empty table is exported as an empty list.
fn by_node(v: &Value) -> BTreeMap<u32, u32> {
    let entries = v.as_object().into_iter().flatten();
    entries.map(|(k, item)| (k.parse().unwrap(), item.as_u64().unwrap() as u32)).collect()
}

#[test]
fn cluster_subgraphs_match_pob() {
    let file = std::fs::File::open(root().join("tests/fixtures/clusters.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("../../data/poe1")).unwrap();
    let item_data = ItemData::from_game_data(&game);
    let defs = ClusterJewels::from_json(&game.tables["cluster_jewels.json"]);
    let tree = &game.trees[fixture["treeVersion"].as_str().unwrap()];
    let base = TreeGraph::from_raw(tree);
    let layout = TreeLayout::from_raw(tree);
    let mut failures = Vec::new();
    let mut moved = 0;
    let scenarios = fixture["scenarios"].as_array().unwrap();
    for sc in scenarios {
        let what = sc["label"].as_str().unwrap();
        let socket = sc["socket"].as_u64().unwrap() as u32;
        let jewels: BTreeMap<u32, ClusterJewelData> = sc["jewels"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, t)| (k.parse().unwrap(), cluster_data(t.as_str().unwrap(), &item_data)))
            .collect();
        let mut spec = PassiveSpec::new(&base, sc["class"].as_u64().unwrap() as u8);
        assert!(spec.alloc_node(&base, socket), "{what}: socket reachable");
        let (mut graph, mut subgraphs) = spec.build_cluster_graphs(
            &base,
            tree,
            &defs,
            &BTreeMap::from([(socket, jewels[&socket].clone())]),
        );
        // Like the fixture: allocate the lowest empty sub-socket that gets a jewel, socket it,
        // rebuild, and repeat.
        let mut socketed = BTreeMap::from([(socket, jewels[&socket].clone())]);
        loop {
            let target = subgraphs
                .iter()
                .flat_map(|s| &s.nodes)
                .filter(|n| n.kind == NodeKind::JewelSocket && !socketed.contains_key(&n.id))
                .map(|n| n.id)
                .min();
            let Some(target) = target.filter(|t| jewels.contains_key(t)) else { break };
            assert!(spec.alloc_node(&graph, target), "{what}: sub-socket {target} reachable");
            socketed.insert(target, jewels[&target].clone());
            (graph, subgraphs) = spec.build_cluster_graphs(&base, tree, &defs, &socketed);
        }
        compare_subgraphs(&subgraphs, &sc["subgraphs"], what, &mut failures);
        compare_layout(
            &layout.with_subgraphs(tree, &subgraphs),
            &sc["subgraphs"],
            what,
            &mut failures,
        );
        let alloc: Vec<u32> = spec.alloc.iter().copied().collect();
        if alloc != ids(&sc["allocatedBefore"]) {
            failures.push(format!(
                "{what}: allocated {alloc:?}\n      pob {:?}",
                ids(&sc["allocatedBefore"])
            ));
        }
        if let Some(t) = sc["allocTarget"].as_u64() {
            assert!(spec.alloc_node(&graph, t as u32), "{what}: notable {t} reachable");
        }
        let alloc: Vec<u32> = spec.alloc.iter().copied().collect();
        if alloc != ids(&sc["allocatedAfter"]) {
            failures.push(format!(
                "{what}: after allocating {:?}: {alloc:?}\n      pob {:?}",
                sc["allocTarget"],
                ids(&sc["allocatedAfter"])
            ));
        }
        // The same build loaded from a file with old node numbers.
        for (i, old) in sc["old"].as_array().into_iter().flatten().enumerate() {
            let what = format!("{what}, old numbers {i}");
            // The items are told apart by id; the jewel texts are listed by today's sockets.
            let mut items = by_node(&old["jewels"]);
            let texts = by_node(&sc["old"][0]["jewels"]);
            let jewel = |item: &u32| {
                let socket = texts.iter().find(|(_, i)| *i == item).unwrap().0;
                jewels[socket].clone()
            };
            let clusters = items.iter().map(|(socket, item)| (*socket, jewel(item))).collect();
            let class =
                ClassChoice::Ids { class_id: sc["class"].as_u64().unwrap() as u8, ascend_id: 0 };
            let none = BTreeMap::new();
            let mut spec = PassiveSpec::from_node_list(
                &base,
                class,
                0,
                &ids(&old["nodes"]),
                &none,
                BTreeMap::new(),
            )
            .unwrap();
            let (_, rings) = spec.convert_cluster_graphs(&base, tree, &defs, &clusters, &mut items);
            compare_subgraphs(&rings, &old["subgraphs"], &what, &mut failures);
            let alloc: Vec<u32> = spec.alloc.iter().copied().collect();
            if alloc != ids(&old["allocated"]) {
                failures
                    .push(format!("{what}: allocated {alloc:?}\n      pob {}", old["allocated"]));
            }
            if items != by_node(&old["jewelsAfter"]) {
                failures
                    .push(format!("{what}: jewels {items:?}\n      pob {}", old["jewelsAfter"]));
            }
            moved += usize::from(old["nodes"] != old["allocated"]);
        }
        if spec.encode_url(&graph) != sc["url"].as_str().unwrap() {
            failures.push(format!("{what}: url {} vs {}", spec.encode_url(&graph), sc["url"]));
        }
    }
    println!("{} scenarios, {moved} builds with changed numbers", scenarios.len());
    for f in failures.iter().take(25) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} differences in {} scenarios", failures.len(), scenarios.len());
}
