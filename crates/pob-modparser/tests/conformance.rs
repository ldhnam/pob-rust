//! ModCache conformance (T3.3): a sample of upstream's parsed-mod cache must parse to exactly
//! upstream's result. The full report: `cargo run --release -p pob-modparser --example conformance`.

use pob_modparser::conformance::{load_fixture, run};
use pob_modparser::{ParseStats, parse_line};
use pob_mods::{ModValue, Tag};
use pob_types::{ModName, ModType};

#[test]
fn modcache_sample_has_no_mismatches() {
    let fixture = load_fixture();
    // Every 7th line keeps the debug-build test quick; the example runs them all.
    let report = run(&fixture, 7);
    eprintln!("{report}");
    assert_eq!(report.mismatch, 0, "lines whose result differs from upstream");
    assert_eq!(report.ambiguous, 0, "lines with an exact pattern tie");
    // Ratchet: ported function entries only ever raise this.
    assert!(
        report.pass * 100 >= report.total * 80,
        "pass rate fell: {}/{}",
        report.pass,
        report.total
    );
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
