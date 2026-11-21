//! Node positions must match upstream's PassiveTree (fixture exported by
//! `cargo run -p pob-export -- export --only tree_positions`).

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
