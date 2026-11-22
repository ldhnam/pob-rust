//! The ModCache conformance harness: parses every line of upstream's parsed-mod cache
//! (`tests/fixtures/modcache.json`) and compares with upstream's result.

use std::collections::{BTreeMap, HashMap};

use pob_mods::Mod;
use serde::Deserialize;

use crate::{ParseStats, Parsed, parse_line};

/// One cache entry: upstream's mods (or none) and leftover text.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    pub mods: Option<Vec<Mod>>,
    pub extra: Option<String>,
}

/// Loads the fixture.
pub fn load_fixture() -> BTreeMap<String, Expected> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/modcache.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).expect("modcache.json parses")
}

/// How a line came out.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    Pass,
    /// Needs a Lua function entry that isn't ported: (table, pattern).
    Unported(&'static str, &'static str),
    /// Our result differs from upstream's.
    Mismatch,
}

/// The harness result.
#[derive(Debug, Default)]
pub struct Report {
    pub total: usize,
    pub pass: usize,
    pub mismatch: usize,
    pub unported: usize,
    /// Lines where a scan had an exact pattern tie (upstream's pick depends on `pairs` order).
    pub ambiguous: usize,
    /// Unported lines per (table, pattern).
    pub unported_by_pattern: HashMap<(&'static str, &'static str), usize>,
    /// Unported lines per table.
    pub unported_by_table: BTreeMap<&'static str, usize>,
    /// Some mismatches: (line, ours, upstream).
    pub mismatch_examples: Vec<(String, String, String)>,
}

fn show(mods: &Option<Vec<Mod>>, extra: &Option<String>) -> String {
    format!("mods={mods:?} extra={extra:?}")
}

/// Runs every `step`-th line (1 = all).
pub fn run(fixture: &BTreeMap<String, Expected>, step: usize) -> Report {
    let mut r = Report::default();
    for (i, (line, expected)) in fixture.iter().enumerate() {
        if i % step != 0 {
            continue;
        }
        r.total += 1;
        let mut stats = ParseStats::default();
        let outcome = match parse_line(line, &mut stats) {
            Err(u) => Outcome::Unported(u.table, u.pattern),
            Ok(Parsed { mods, extra }) => {
                if mods == expected.mods && extra == expected.extra {
                    Outcome::Pass
                } else {
                    if r.mismatch_examples.len() < 60 {
                        r.mismatch_examples.push((
                            line.clone(),
                            show(&mods, &extra),
                            show(&expected.mods, &expected.extra),
                        ));
                    }
                    Outcome::Mismatch
                }
            }
        };
        if stats.ambiguous {
            r.ambiguous += 1;
        }
        match outcome {
            Outcome::Pass => r.pass += 1,
            Outcome::Mismatch => r.mismatch += 1,
            Outcome::Unported(table, pattern) => {
                r.unported += 1;
                *r.unported_by_pattern.entry((table, pattern)).or_default() += 1;
                *r.unported_by_table.entry(table).or_default() += 1;
            }
        }
    }
    r
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pct = |n: usize| 100.0 * n as f64 / self.total.max(1) as f64;
        writeln!(f, "ModCache conformance: {} lines", self.total)?;
        writeln!(f, "  pass       {:6} ({:5.1}%)", self.pass, pct(self.pass))?;
        writeln!(
            f,
            "  unported   {:6} ({:5.1}%)  needs a Lua function entry ported",
            self.unported,
            pct(self.unported)
        )?;
        writeln!(f, "  mismatch   {:6} ({:5.1}%)", self.mismatch, pct(self.mismatch))?;
        writeln!(
            f,
            "  ambiguous  {:6}           lines with an exact pattern tie in some scan",
            self.ambiguous
        )?;
        writeln!(f, "Unported by table:")?;
        for (t, n) in &self.unported_by_table {
            writeln!(f, "  {t:20} {n:6}")?;
        }
        let mut top: Vec<_> = self.unported_by_pattern.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        writeln!(f, "Most needed function entries ({} distinct):", top.len())?;
        for ((t, p), n) in top.iter().take(25) {
            writeln!(f, "  {n:5}  {t}: {p:?}")?;
        }
        if !self.mismatch_examples.is_empty() {
            writeln!(f, "Mismatch examples:")?;
            for (line, ours, theirs) in self.mismatch_examples.iter().take(15) {
                writeln!(f, "  {line:?}\n    ours     {ours}\n    upstream {theirs}")?;
            }
        }
        Ok(())
    }
}
