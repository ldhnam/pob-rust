//! The stat differences in the tooltips of controls that change the build, checked against
//! Path of Building.
//!
//! The fixture `tests/fixtures/change_compare.json.gz` holds the lines PoB shows for a gem's
//! enabled box and quality, gems in the picker, config options, custom modifier groups and
//! other passive trees, on some calc test builds. Regenerate it with
//! `cargo run -p pob-export -- export --only change_compare`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{Build, ConfigValue, LoadContext, load_build};
use pob_calc::compare::{BuildChange, compare_change, compare_gem};
use pob_calc::env::GemOverride;
use pob_calc::gem_sort::gem_level;
use pob_calc::output::MiscCalculator;
use pob_calc::sidebar::NumberFormat;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/change_compare.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// A case's build file, with another build's tree added after its own where the export did so.
fn build_xml(case: &Value) -> String {
    let read = |v: &Value| std::fs::read_to_string(root().join(v.as_str().unwrap())).unwrap();
    let xml = read(&case["file"]);
    if case["tree"].is_null() {
        return xml;
    }
    let other = read(&case["tree"]);
    let start = other.find("<Spec ").unwrap();
    let end = other.find("</Spec>").unwrap() + "</Spec>".len();
    xml.replacen("</Tree>", &format!("{}</Tree>", &other[start..end]), 1)
}

/// The change a case is about, or `None` for a gem in the picker.
fn change(case: &Value) -> Option<BuildChange> {
    let n = |key: &str| case[key].as_u64().unwrap() as usize;
    Some(match case["kind"].as_str().unwrap() {
        "toggleGem" => BuildChange::ToggleGem { group: n("group"), gem: n("gem") },
        "gemQuality" => BuildChange::GemQuality { group: n("group"), gem: n("gem") },
        "toggleModGroup" => BuildChange::ToggleModGroup(n("index")),
        "tree" => BuildChange::Tree(n("index")),
        "config" => BuildChange::Config {
            var: case["var"].as_str().unwrap().to_string(),
            value: match &case["value"] {
                Value::Bool(b) => ConfigValue::Bool(*b),
                Value::String(s) => ConfigValue::String(s.clone()),
                v => ConfigValue::Number(v.as_f64().unwrap()),
            },
        },
        _ => return None,
    })
}

/// Compares one build's cases; returns the differences.
fn check_build(cases: &[Value], ctx: &LoadContext<'_>) -> Vec<String> {
    let build = load_build(&build_xml(&cases[0]), ctx).unwrap();
    // The changed builds come first: they have to outlive the calculator.
    let changed: Vec<Option<(Build, &str)>> = cases
        .iter()
        .map(|case| change(case).map(|c| c.apply(&build, ctx).expect("the change applies")))
        .collect();
    let calc = MiscCalculator::new(&build, ctx);
    let nf = NumberFormat::default();
    let mut failures = Vec::new();
    for (case, changed) in cases.iter().zip(&changed) {
        let ours = match changed {
            Some((changed, header)) => compare_change(&calc, changed, header, &nf),
            None => {
                let id = case["gemId"].as_str().unwrap();
                let gem = GemOverride {
                    group: case["group"].as_u64().unwrap() as usize,
                    index: case["gem"].as_u64().unwrap() as usize,
                    gem_id: id.to_string(),
                    level: gem_level(ctx, id, &build.skills.default_gem_level, build.level),
                    quality: f64::from(build.skills.default_gem_quality.unwrap_or(0)),
                };
                compare_gem(&calc, gem, case["fullDps"] == true, &nf)
            }
        };
        // An empty Lua table is exported as an empty object.
        let pob: Vec<&str> =
            case["lines"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if ours != pob {
            let at = ours.iter().zip(&pob).take_while(|(a, b)| a == *b).count();
            let mut what = case.clone();
            what.as_object_mut().unwrap().remove("lines");
            failures.push(format!(
                "{what}: {} lines, PoB {}; first difference: ours {:?}, PoB {:?}",
                ours.len(),
                pob.len(),
                ours.get(at),
                pob.get(at),
            ));
        }
    }
    failures
}

#[test]
fn change_comparisons_match_pob() {
    let fixture = fixture();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let cases = fixture["cases"].as_array().unwrap();
    // A thread per build: a scope lets the threads borrow the fixture and the game data.
    let failures: Vec<String> = std::thread::scope(|s| {
        let threads: Vec<_> = cases
            .chunk_by(|a, b| a["file"] == b["file"])
            .map(|group| s.spawn(|| check_build(group, &ctx)))
            .collect();
        threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    // Per kind: the cases, and those where something changes.
    let mut kinds: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for case in cases {
        let count = kinds.entry(case["kind"].as_str().unwrap()).or_default();
        count.0 += 1;
        count.1 += usize::from(case["lines"].as_array().is_some_and(|l| !l.is_empty()));
    }
    eprintln!("cases and changes {kinds:?}; {} differences", failures.len());
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert_eq!(kinds.len(), 6, "every kind of change is covered");
    assert!(kinds.values().all(|k| k.1 > 0), "every kind has a case that changes something");
    assert!(failures.is_empty(), "{} differences", failures.len());
}
