//! Fuzz target: a passive tree link (`PassiveSpec::decode_url`), for every tree version.
//! Decoding must never panic, and a decoded spec must encode again.
//!
//! Run from `fuzz/`: `cargo +nightly fuzz run tree_link`.

#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use pob_tree::{PassiveSpec, TreeGraph};

fn graphs() -> &'static Vec<TreeGraph> {
    static GRAPHS: OnceLock<Vec<TreeGraph>> = OnceLock::new();
    GRAPHS.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/poe1");
        let game = pob_data::GameData::load(&dir).expect("game data");
        game.trees.values().map(TreeGraph::from_raw).collect()
    })
}

fuzz_target!(|bytes: &[u8]| {
    let Ok(link) = std::str::from_utf8(bytes) else { return };
    for graph in graphs() {
        if let Ok(spec) = PassiveSpec::decode_url(graph, link) {
            let _ = spec.encode_url(graph);
        }
    }
});
