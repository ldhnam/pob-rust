//! Radius jewel functions compared with Path of Building (PoB).
//!
//! A radius jewel changes the passive nodes near it; its line parses to a `JewelFunc` mod.
//! PoB's ModCache leaves those lines out, so a separate fixture (`tests/fixtures/jewelfuncs.json`,
//! from `pob-export export --only jewelfuncs`) records what PoB's own functions do: every jewel
//! line from the unique items (plus a sample line per `jewelFuncList` key) runs on the same
//! made-up nodes, called the way PoB's calc setup calls them. We run each line the same way and
//! compare every step.

use pob_modparser::conformance::same_mods;
use pob_modparser::lua_rt::{self as rt, LV};
use pob_modparser::{
    JewelFunc, JewelNode, ParseStats, Parsed, jewel_func, mods_from_json, parse_line,
};
use pob_mods::{ListValue, Mod, ModValue};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Fixture {
    nodes: Vec<NodeSpec>,
    cases: Vec<Case>,
}

/// A test node. `rename_all = "camelCase"` maps JSON keys like `isTattoo` to `is_tattoo`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NodeSpec {
    id: u32,
    #[serde(rename = "type")]
    node_type: String,
    is_tattoo: bool,
    mods: Vec<Mod>,
}

/// One jewel line and PoB's results for it.
#[derive(Deserialize)]
struct Case {
    line: String,
    #[serde(rename = "type")]
    kind: String,
    steps: Vec<Step>,
    /// The numeric fields of `data` after the final call (not for `Other`); `[]` when none.
    data: Option<Value>,
}

/// The result of one call: the node's mods afterwards, or the error message.
#[derive(Deserialize)]
struct Step {
    /// Lua serializes an empty list as `{}`, so this is a list or an empty object.
    mods: Option<Value>,
    error: Option<String>,
}

fn load() -> Fixture {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/jewelfuncs.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).expect("jewelfuncs.json parses")
}

fn step_mods(v: &Value) -> Vec<Mod> {
    match v {
        Value::Object(o) if o.is_empty() => Vec::new(),
        v => mods_from_json(v.clone()).expect("step mods parse"),
    }
}

/// Runs one case with our parser: the steps and final `data` numbers, or why it can't run.
///
/// `Other` functions get a fresh `data` table per node; the other kinds share one across all
/// nodes and finish with a `None` call.
fn run_case(case: &Case, nodes: &[NodeSpec]) -> Result<(Vec<Step>, Option<Value>), String> {
    let mut stats = ParseStats::default();
    let Parsed { mods, extra } =
        parse_line(&case.line, &mut stats).map_err(|u| format!("unported: {u:?}"))?;
    if extra.is_some() {
        return Err(format!("leftover text {extra:?}"));
    }
    let mods = mods.unwrap_or_default();
    let [m] = mods.as_slice() else { return Err(format!("expected one mod, got {mods:?}")) };
    let ModValue::List(list) = &m.value else { return Err(format!("not a list mod: {m:?}")) };
    let ListValue::JewelFunc(r) = list.as_ref() else {
        return Err(format!("not a JewelFunc: {m:?}"));
    };
    if r.kind != case.kind {
        return Err(format!("type {} (upstream {})", r.kind, case.kind));
    }
    let func: JewelFunc = jewel_func(r).map_err(|u| format!("jewel_func: {u:?}"))?;

    let run = |node: Option<&NodeSpec>, data: &LV| -> Step {
        let jn = node.map(|n| JewelNode {
            id: n.id,
            node_type: &n.node_type,
            mods: &n.mods,
            is_tattoo: n.is_tattoo,
            conquered: false,
        });
        let mut out = node.map(|n| n.mods.clone()).unwrap_or_default();
        match func.run(jn.as_ref(), &mut out, data) {
            Ok(()) => Step { mods: Some(serde_json::to_value(&out).unwrap()), error: None },
            Err(e) => Step { mods: None, error: Some(e.0) },
        }
    };
    let source = "Item:1:Jewel";
    if case.kind == "Other" {
        let steps = nodes.iter().map(|n| run(Some(n), &JewelFunc::new_data(source))).collect();
        return Ok((steps, None));
    }
    let data = JewelFunc::new_data(source);
    let mut steps: Vec<Step> = nodes.iter().map(|n| run(Some(n), &data)).collect();
    steps.push(run(None, &data));
    let numbers: serde_json::Map<String, Value> = match rt::to_json(&data) {
        Value::Object(o) => o.into_iter().filter(|(_, v)| v.is_number()).collect(),
        _ => serde_json::Map::new(),
    };
    Ok((steps, Some(Value::Object(numbers))))
}

/// Compares the numbers of two `data` objects at 14 significant digits, as everywhere we
/// compare with PoB's values (see docs/upstream-quirks.md, Q16).
fn same_numbers(a: &Value, b: &Value) -> bool {
    let norm = |v: &Value| -> Vec<(String, String)> {
        let mut out: Vec<_> = v
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), rt::fmt_num(v.as_f64().unwrap_or(f64::NAN))))
            .collect();
        out.sort();
        out
    };
    norm(a) == norm(b)
}

#[test]
fn jewel_functions_match_upstream() {
    let fixture = load();
    assert!(fixture.cases.len() >= 160, "fixture lost cases: {}", fixture.cases.len());
    let mut failures = Vec::new();
    for case in &fixture.cases {
        let (steps, data) = match run_case(case, &fixture.nodes) {
            Ok(r) => r,
            Err(e) => {
                failures.push(format!("{:?}: {e}", case.line));
                continue;
            }
        };
        assert_eq!(steps.len(), case.steps.len(), "{:?}: step count", case.line);
        for (i, (ours, theirs)) in steps.iter().zip(&case.steps).enumerate() {
            let ok = match (&ours.mods, &theirs.mods, &ours.error, &theirs.error) {
                (Some(a), Some(b), _, _) => same_mods(&Some(step_mods(a)), &Some(step_mods(b))),
                (None, None, Some(_), Some(_)) => true,
                _ => false,
            };
            if !ok {
                failures.push(format!(
                    "{:?} step {i}:\n    ours     {}\n    upstream {}",
                    case.line,
                    ours.mods
                        .as_ref()
                        .map_or_else(|| format!("{:?}", ours.error), Value::to_string),
                    theirs
                        .mods
                        .as_ref()
                        .map_or_else(|| format!("{:?}", theirs.error), Value::to_string),
                ));
                break;
            }
        }
        if let (Some(ours), Some(theirs)) = (&data, &case.data) {
            if !same_numbers(ours, theirs) {
                failures.push(format!("{:?}: data {ours} (upstream {theirs})", case.line));
            }
        }
    }
    for f in failures.iter().take(20) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{}/{} jewel lines differ", failures.len(), fixture.cases.len());
}

/// `ExtraJewelFunc` (a passive that changes jewels near it) isn't in PoB's ModCache either. Its
/// function is rebuilt from the entry that parsed the line, and runs like a `JewelFunc`.
#[test]
fn extra_jewel_funcs_rebuild_and_run() {
    let line = "Non-Unique Jewels cause Small and Notable Passive Skills in a Large Radius to also grant +4 to Strength";
    let mut stats = ParseStats::default();
    let Parsed { mods, extra } = parse_line(line, &mut stats).unwrap();
    assert_eq!(extra, None);
    let mods = mods.unwrap();
    let ModValue::List(list) = &mods[0].value else { panic!("not a list mod") };
    let ListValue::ExtraJewelFunc(r) = list.as_ref() else { panic!("not an ExtraJewelFunc") };
    assert_eq!((r.radius.as_str(), r.kind.as_str()), ("Large", "Other"));
    let func = pob_modparser::extra_jewel_func(r).unwrap();
    let data = JewelFunc::new_data("Item:1:Jewel");
    let mut out = Vec::new();
    let node = |node_type, conquered| JewelNode {
        id: 1,
        node_type,
        mods: &[],
        is_tattoo: false,
        conquered,
    };
    func.run(Some(&node("Notable", false)), &mut out, &data).unwrap();
    func.run(Some(&node("Keystone", false)), &mut out, &data).unwrap();
    func.run(Some(&node("Notable", true)), &mut out, &data).unwrap();
    // Only the notable that no timeless jewel conquered gets +4 Strength, with the jewel as its
    // source.
    let json = serde_json::to_value(&out).unwrap();
    assert_eq!(
        json,
        serde_json::json!([{"name": "Str", "type": "BASE", "value": 4.0, "flags": 0,
            "keywordFlags": 0, "source": "Item:1:Jewel"}])
    );
}
