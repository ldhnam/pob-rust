//! ModCache conformance: every line of Path of Building's (PoB's) parsed-mod cache must parse
//! to exactly PoB's result.
//!
//! For the full report, run `cargo run --release -p pob-modparser --example conformance`.

use pob_modparser::conformance::{load_fixture, run};
use pob_modparser::{ParseStats, parse_line};
use pob_mods::{ModValue, Tag};
use pob_types::{ModName, ModType};

/// The conformance gate: every line of PoB's ModCache parses to exactly PoB's result.
/// There are no known differences to exempt (`tests/known_diffs.toml` would list them).
#[test]
fn modcache_conforms_fully() {
    let fixture = load_fixture();
    let report = run(&fixture, 1);
    if report.pass != report.total {
        eprintln!("{report}");
    }
    assert_eq!(report.mismatch, 0, "lines whose result differs from upstream");
    assert_eq!(report.unported, 0, "lines needing an unported function entry");
    assert_eq!(report.runtime_errors, 0, "lines whose function failed at runtime");
    assert_eq!(report.ambiguous, 0, "lines with an exact pattern tie");
    assert_eq!(report.pass, report.total);
    assert_eq!(report.total, fixture.len());
}

#[test]
fn comparisons_see_mod_contents() {
    // A generic-pipeline line: form, tag, name and flags all contribute.
    let mut stats = ParseStats::default();
    let parsed = parse_line("10% increased Fire Damage while on Low Life", &mut stats).unwrap();
    let mods = parsed.mods.unwrap();
    assert_eq!(parsed.extra, None);
    assert_eq!(mods.len(), 1);
    assert_eq!(mods[0].name, ModName::new("FireDamage"));
    assert_eq!(mods[0].ty, Some(ModType::Inc));
    assert_eq!(mods[0].value, ModValue::Number(10.0));
    assert!(
        matches!(&mods[0].tags[..], [Tag::Condition { var: Some(v), .. }] if v.as_str() == "LowLife")
    );

    // A changed value must not compare equal to the fixture.
    let fixture = load_fixture();
    let line = "+10 to Strength";
    let expected = fixture[line].mods.clone().unwrap();
    let mut ours = parse_line(line, &mut stats).unwrap().mods.unwrap();
    assert_eq!(ours, expected);
    ours[0].value = ModValue::Number(11.0);
    assert_ne!(ours, expected);
}

#[test]
fn leftover_text_is_reported() {
    let mut stats = ParseStats::default();
    let parsed = parse_line("(10-15)% increased Energy Shield Recharge Rate", &mut stats).unwrap();
    assert_eq!(parsed.mods, None);
    assert_eq!(parsed.extra.as_deref(), Some("(10-15)% increased Energy Shield Recharge Rate "));
}

#[test]
fn parsing_is_order_independent() {
    // Function entries share their captured values between calls (as PoB's upvalues do), so a
    // function that changed them would make results depend on what was parsed before. Parsing
    // a sample forwards and backwards must give the same results.
    let fixture = load_fixture();
    let lines: Vec<&String> = fixture.keys().step_by(11).collect();
    let parse = |line: &str| {
        let mut stats = ParseStats::default();
        format!("{:?}", parse_line(line, &mut stats))
    };
    let forward: Vec<String> = lines.iter().map(|l| parse(l)).collect();
    let backward: Vec<String> = lines.iter().rev().map(|l| parse(l)).collect();
    for (i, (f, b)) in forward.iter().zip(backward.iter().rev()).enumerate() {
        assert_eq!(f, b, "{:?} parses differently on a second pass", lines[i]);
    }
}
