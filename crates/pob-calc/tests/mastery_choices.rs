//! The mastery popup checked against Path of Building.
//!
//! The fixture `tests/fixtures/mastery_choices.json.gz` holds, for masteries of some calc test
//! builds, the closed tooltip's lines, the effects PoB's popup offers and each one's tooltip with
//! its stat changes; then the tree after a few masteries were given an effect in turn. Regenerate
//! it with `cargo run -p pob-export -- export --only mastery_choices`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::compare::compare_mastery;
use pob_calc::output::MiscCalculator;
use pob_calc::sidebar::NumberFormat;
use pob_tree::stats::mastery_tooltip;
use pob_tree::{PassiveSpec, TreeGraph};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/mastery_choices.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn number(v: &Value) -> u32 {
    v.as_u64().unwrap() as u32
}

/// A list of text or ids; Lua's empty table is exported as an empty object.
fn list<'v, T>(v: &'v Value, read: impl Fn(&'v Value) -> T) -> Vec<T> {
    v.as_array().into_iter().flatten().map(read).collect()
}

/// PoB's tooltip lines after the node's name, without the empty line under it.
fn under_name(v: &Value) -> Vec<&str> {
    let mut lines = list(v, |l| l.as_str().unwrap());
    lines.remove(0);
    if lines.first() == Some(&"") {
        lines.remove(0);
    }
    // Runegrafts can't be edited here yet, so our tooltip doesn't have the tip for it.
    lines.retain(|l| *l != "^x80A080Tip: Right click to edit the runegraft for this node");
    lines
}

/// The closed tooltip and the offered effects of a mastery.
fn check_offer(
    graph: &TreeGraph,
    spec: &PassiveSpec,
    case: &Value,
    at: &str,
    wrong: &mut Vec<String>,
) {
    let id = number(&case["id"]);
    let closed = mastery_tooltip(graph, spec, id, spec.mastery_effects.get(&id).copied());
    let theirs = under_name(&case["closed"]);
    if closed != theirs {
        wrong.push(format!("{at} closed\n  ours {closed:?}\n  PoB  {theirs:?}"));
    }
    let label = |effect: &u32| graph.mastery_effects[effect].join(" / ");
    let ours: Vec<(u32, String)> =
        spec.mastery_choices(graph, id).iter().map(|e| (*e, label(e))).collect();
    let theirs =
        list(&case["offered"], |r| (number(&r["id"]), r["label"].as_str().unwrap().to_string()));
    if ours != theirs {
        wrong.push(format!("{at} offers\n  ours {ours:?}\n  PoB  {theirs:?}"));
    }
}

/// Returns how many effects and stat change lines were compared, and what was wrong.
fn check_build(case: &Value, ctx: &LoadContext<'_>) -> (usize, usize, Vec<String>) {
    let file = case["file"].as_str().unwrap();
    let build = load_build(&std::fs::read_to_string(root().join(file)).unwrap(), ctx).unwrap();
    let calc = MiscCalculator::new(&build, ctx);
    let nf = NumberFormat::default();
    let spec = &build.tree.specs[build.tree.active_spec - 1];
    let tree = ctx.tree(&spec.tree_version).unwrap();
    // The masteries here aren't in cluster jewels, so the tree's own graph has their paths.
    let graph = &tree.graph;
    let (mut effects, mut changes, mut wrong) = (0, 0, Vec::new());
    for mastery in case["masteries"].as_array().unwrap() {
        let id = number(&mastery["id"]);
        let at = format!("{file} {} {id}", mastery["name"]);
        assert_eq!(spec.spec.alloc.contains(&id), mastery["alloc"] == true, "{at}");
        check_offer(graph, &spec.spec, mastery, &at, &mut wrong);
        let path = list(&mastery["path"], number);
        for row in mastery["offered"].as_array().into_iter().flatten() {
            let effect = number(&row["id"]);
            let mut ours = mastery_tooltip(graph, &spec.spec, id, Some(effect));
            let lines = compare_mastery(&calc, id, effect, Some(&path), &nf);
            effects += 1;
            changes += lines.iter().filter(|l| !l.starts_with("^7")).count();
            ours.extend(lines);
            let theirs = under_name(&row["tooltip"]);
            if ours != theirs {
                wrong.push(format!("{at} effect {effect}\n  ours {ours:?}\n  PoB  {theirs:?}"));
            }
        }
    }
    let mut spec = spec.spec.clone();
    for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let id = number(&step["id"]);
        let at = format!("{file} step {i} {id}");
        check_offer(graph, &spec, step, &at, &mut wrong);
        if step["effect"].is_u64() {
            assert!(spec.choose_mastery(graph, id, number(&step["effect"])), "{at}");
        }
        // PoB can take another of several equally short paths (docs/upstream-quirks.md, Q7), so
        // the number of passives has to match, and the next step starts from PoB's tree.
        let theirs = list(&step["alloc"], number);
        let selected: BTreeMap<String, u32> =
            spec.mastery_effects.iter().map(|(n, e)| (n.to_string(), *e)).collect();
        if spec.alloc.len() != theirs.len()
            || !theirs.contains(&id)
            || serde_json::to_value(&selected).unwrap() != step["selected"]
        {
            wrong.push(format!("{at}: ours {:?} {selected:?}\n  PoB  {step}", spec.alloc));
        }
        spec.alloc = theirs.into_iter().collect();
    }
    // A mastery that gets another effect counts twice (docs/upstream-quirks.md, Q86).
    if let Some(case) = case.get("six") {
        let (id, effect) = (number(&case["id"]), number(&case["effect"]));
        let mut build = build.clone();
        let spec = &mut build.tree.specs[build.tree.active_spec - 1].spec;
        spec.alloc = list(&case["alloc"], number).into_iter().collect();
        spec.mastery_effects = serde_json::from_value(case["selected"].clone()).unwrap();
        let mut ours = mastery_tooltip(graph, spec, id, Some(effect));
        ours.extend(compare_mastery(&MiscCalculator::new(&build, ctx), id, effect, None, &nf));
        let theirs = under_name(&case["tooltip"]);
        assert!(theirs.iter().any(|l| l.contains("Total Life")), "{theirs:?}");
        if ours != theirs {
            wrong.push(format!("{file} six masteries\n  ours {ours:?}\n  PoB  {theirs:?}"));
        }
    }
    (effects, changes, wrong)
}

#[test]
fn mastery_choices_match_pob() {
    let fixture = fixture();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    // A thread per build: a scope lets the threads borrow the fixture and the game data.
    let results: Vec<_> = std::thread::scope(|s| {
        let threads: Vec<_> = fixture["builds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|case| s.spawn(|| check_build(case, &LoadContext::new(&game))))
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let effects: usize = results.iter().map(|r| r.0).sum();
    let changes: usize = results.iter().map(|r| r.1).sum();
    let wrong: Vec<String> = results.into_iter().flat_map(|r| r.2).collect();
    println!("{effects} effects, {changes} stat change lines, {} wrong", wrong.len());
    assert!(effects > 80 && changes > 100, "{effects} effects, {changes} stat change lines");
    assert!(wrong.is_empty(), "{}", wrong[..wrong.len().min(8)].join("\n"));
}
