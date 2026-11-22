//! Checks that our tree layout matches Path of Building's.
//!
//! The fixtures `tests/fixtures/node_positions_<version>.json` hold PoB's node positions.
//! Regenerate them with `cargo run -p pob-export -- export --only tree_positions`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use pob_tree::TreeLayout;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn positions_match_upstream() {
    for ver in pob_data::raw::TREE_VERSIONS {
        let tree = pob_data::raw::load_tree(&root().join("../../data/poe1"), ver).unwrap();
        let layout = TreeLayout::from_raw(&tree);
        let fixture = root().join(format!("tests/fixtures/node_positions_{ver}.json"));
        let expected: BTreeMap<String, [f64; 2]> =
            serde_json::from_str(&std::fs::read_to_string(fixture).unwrap()).unwrap();

        assert_eq!(layout.nodes.len(), expected.len(), "{ver}: positioned node count");
        for (id, [x, y]) in &expected {
            let n = layout
                .node(id.parse().unwrap())
                .unwrap_or_else(|| panic!("{ver}: node {id} missing"));
            assert!(
                (n.x - x).abs() < 1e-3 && (n.y - y).abs() < 1e-3,
                "{ver} node {id}: ({}, {}) vs ({x}, {y})",
                n.x,
                n.y
            );
        }
        assert!(!layout.edges.is_empty());
    }
}

#[test]
fn connectors_follow_orbits() {
    let tree = pob_data::raw::load_tree(&root().join("../../data/poe1"), "3_30").unwrap();
    let layout = TreeLayout::from_raw(&tree);
    let mut arcs = 0;
    for &(a, b) in &layout.edges {
        if let pob_tree::ConnectorShape::Arc { cx, cy, radius, start, sweep } =
            layout.connector(a, b)
        {
            arcs += 1;
            assert!(sweep > 0.0 && sweep <= std::f64::consts::PI);
            // Both endpoints lie on the arc's circle, and one of them is at the start angle.
            for n in [&layout.nodes[a], &layout.nodes[b]] {
                let d = ((n.x - cx).powi(2) + (n.y - cy).powi(2)).sqrt();
                assert!((d - radius).abs() < 1e-6);
            }
            let sx = cx + start.sin() * radius;
            let sy = cy - start.cos() * radius;
            let at_start = [&layout.nodes[a], &layout.nodes[b]]
                .iter()
                .any(|n| (n.x - sx).abs() < 1e-6 && (n.y - sy).abs() < 1e-6);
            assert!(at_start);
        }
    }
    assert!(arcs > 500, "most in-group connections are arcs ({arcs})");
    assert!(layout.groups.values().any(|g| g.is_ascendancy_start && g.ascendancy.is_some()));
}

/// The nodes we draw are exactly the nodes PoB's passive spec uses, which is also what our
/// allocation graph has. Proxy nodes and cluster jewel sub-sockets are hidden.
#[test]
fn drawn_nodes_match_spec_nodes() {
    for ver in pob_data::raw::TREE_VERSIONS {
        let tree = pob_data::raw::load_tree(&root().join("../../data/poe1"), ver).unwrap();
        let layout = TreeLayout::from_raw(&tree);
        let graph = pob_tree::TreeGraph::from_raw(&tree);
        let mut drawn: Vec<u32> = layout.nodes.iter().filter(|n| n.in_spec).map(|n| n.id).collect();
        let mut spec: Vec<u32> = graph.nodes.keys().copied().collect();
        drawn.sort_unstable();
        spec.sort_unstable();
        assert_eq!(drawn, spec, "{ver}");
        for &(a, b) in &layout.edges {
            assert!(
                layout.nodes[a].in_spec && layout.nodes[b].in_spec,
                "{ver}: edge to a hidden node"
            );
        }
    }
}
