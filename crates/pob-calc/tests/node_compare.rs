//! The stat differences in passive tooltips checked against Path of Building.
//!
//! The fixture `tests/fixtures/node_compare.json.gz` holds the lines PoB's
//! `PassiveTreeView:AddNodeTooltip` adds ("Allocating this node will give you: ...") for nodes
//! of some calc test builds. Regenerate it with
//! `cargo run -p pob-export -- export --only node_compare`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::compare::compare_node;
use pob_calc::output::MiscCalculator;
use pob_calc::sidebar::NumberFormat;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/node_compare.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Compares one build's nodes; returns the lines checked and the differences.
fn check_build(cases: &[Value], ctx: &LoadContext<'_>) -> (usize, Vec<String>) {
    let file = cases[0]["file"].as_str().unwrap();
    let mut xml = std::fs::read_to_string(root().join(file)).unwrap();
    // A build with one line swapped, as the export did it.
    if let Some([from, to]) = cases[0]["swap"].as_array().map(Vec::as_slice) {
        xml = xml.replacen(from.as_str().unwrap(), to.as_str().unwrap(), 1);
    }
    let build = load_build(&xml, ctx).unwrap();
    let calc = MiscCalculator::new(&build, ctx);
    let nf = NumberFormat::default();
    let mut lines_checked = 0;
    let mut failures = Vec::new();
    for case in cases {
        let id = case["id"].as_u64().unwrap() as u32;
        // PoB's own path: among equally short ones it can take another than we do
        // (docs/upstream-quirks.md, Q7). An allocated node ignores it.
        let path: Vec<u32> = case["path"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_u64().map(|n| n as u32))
            .collect();
        let ours = compare_node(&calc, id, Some(&path), &nf);
        // An empty Lua table is exported as an empty object.
        let pob: Vec<&str> =
            case["lines"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        lines_checked += pob.len();
        if ours != pob {
            let at = ours.iter().zip(&pob).take_while(|(a, b)| a == *b).count();
            failures.push(format!(
                "{file}: node {id} (allocated {}, granted {}): {} lines, PoB {}; first \
                 difference: ours {:?}, PoB {:?}",
                case["alloc"],
                case["granted"],
                ours.len(),
                pob.len(),
                ours.get(at),
                pob.get(at),
            ));
        }
        // Without a path given, the shortest one is as long as PoB's.
        if case["alloc"] == false && !path.is_empty() {
            let spec = &build.tree.specs[build.tree.active_spec - 1];
            let tree = ctx.tree(&spec.tree_version).unwrap();
            if tree.graph.nodes.contains_key(&id) && spec.spec.subgraph_nodes.is_empty() {
                let len = spec.spec.paths(&tree.graph).path.get(&id).map_or(0, Vec::len);
                if len != path.len() {
                    failures.push(format!("{file}: node {id}: path {len}, PoB {}", path.len()));
                }
            }
        }
    }
    (lines_checked, failures)
}

#[test]
fn node_comparisons_match_pob() {
    let fixture = fixture();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    let groups: Vec<&[Value]> =
        cases.chunk_by(|a, b| a["file"] == b["file"] && a["swap"] == b["swap"]).collect();
    // A thread per build: a scope lets the threads borrow the fixture and the game data.
    let results: Vec<(usize, Vec<String>)> = std::thread::scope(|s| {
        let threads: Vec<_> = groups
            .iter()
            .map(|group| s.spawn(|| check_build(group, &LoadContext::new(&game))))
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let lines_checked: usize = results.iter().map(|r| r.0).sum();
    let failures: Vec<String> = results.into_iter().flat_map(|r| r.1).collect();
    eprintln!(
        "{} node tooltips, {lines_checked} lines checked; {} differences",
        cases.len(),
        failures.len()
    );
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(lines_checked > 1000, "only {lines_checked} lines");
    let count = |key: &str| cases.iter().filter(|c| c[key] == true).count();
    assert!(count("alloc") > 50 && count("granted") > 0, "every kind of node is covered");
    assert!(failures.is_empty(), "{} differences", failures.len());
}
