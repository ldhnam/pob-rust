//! `parity compare`: pob-calc's player outputs against PoB's (the oracle's) for each build.
//!
//! Every output PoB has that is a number, a flag or text is compared, at 14 significant digits
//! for numbers (PoB's cache precision). Attacks' per-hand tables (`MainHand`, `OffHand`) are
//! compared key by key as `MainHand.<key>`. Other tables (lists of skills, breakdown data) are
//! skipped. An output only one side has counts as missing (PoB's only) or extra (ours only).

use serde_json::{Map, Value as Json};

/// How one build's outputs compare.
#[derive(Debug, Default)]
pub struct BuildResult {
    /// Outputs compared: PoB's, plus ours that PoB doesn't have.
    pub total: usize,
    pub equal: usize,
    /// Outputs both have with different values: name, ours, PoB's.
    pub differ: Vec<(String, Json, Json)>,
    /// Outputs only PoB has, and only we have.
    pub missing: Vec<String>,
    pub extra: Vec<String>,
}

impl BuildResult {
    /// The share of outputs that match, in percent.
    pub fn percent(&self) -> f64 {
        if self.total == 0 { 100.0 } else { self.equal as f64 * 100.0 / self.total as f64 }
    }
}

/// Numbers equal at 14 significant digits (and -0 equal to 0).
fn same_number(a: f64, b: f64) -> bool {
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

/// A JSON number, also from the oracle's `"inf"` and `"-inf"`.
fn as_number(v: &Json) -> Option<f64> {
    match v.as_str() {
        Some("inf") => Some(f64::INFINITY),
        Some("-inf") => Some(f64::NEG_INFINITY),
        _ => v.as_f64(),
    }
}

fn same(a: &Json, b: &Json) -> bool {
    match (as_number(a), as_number(b)) {
        (Some(x), Some(y)) => same_number(x, y),
        _ => a == b,
    }
}

/// The comparable outputs of an output table: plain values by name, and the per-hand tables'
/// values as `MainHand.<key>` / `OffHand.<key>`.
pub fn flatten(table: &Map<String, Json>) -> Map<String, Json> {
    let mut out = Map::new();
    for (k, v) in table {
        match v {
            Json::Object(hand) if k == "MainHand" || k == "OffHand" => {
                for (hk, hv) in hand {
                    if !hv.is_object() && !hv.is_array() && !hv.is_null() {
                        out.insert(format!("{k}.{hk}"), hv.clone());
                    }
                }
            }
            Json::Object(_) | Json::Array(_) | Json::Null => {}
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out
}

/// Compares our flattened outputs with PoB's.
pub fn compare(ours: &Map<String, Json>, theirs: &Map<String, Json>) -> BuildResult {
    let mut r = BuildResult::default();
    for (k, t) in theirs {
        r.total += 1;
        match ours.get(k) {
            Some(o) if same(o, t) => r.equal += 1,
            Some(o) => r.differ.push((k.clone(), o.clone(), t.clone())),
            None => r.missing.push(k.clone()),
        }
    }
    for k in ours.keys().filter(|k| !theirs.contains_key(*k)) {
        r.total += 1;
        r.extra.push(k.clone());
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_numbers_flags_and_hands() {
        let theirs = serde_json::json!({
            "Life": 100, "Mana": "inf", "Flag": true, "Gone": 1,
            "MainHand": { "Speed": 1.5 }, "SkillDPS": [1, 2],
        });
        let ours = serde_json::json!({
            "Life": 100.00000000000001, "Mana": "inf", "Flag": false, "New": 2,
            "MainHand.Speed": 1.5,
        });
        let r = compare(ours.as_object().unwrap(), &flatten(theirs.as_object().unwrap()));
        assert_eq!(r.equal, 3); // Life, Mana, MainHand.Speed
        assert_eq!(r.differ.len(), 1); // Flag
        assert_eq!(r.missing, ["Gone"]);
        assert_eq!(r.extra, ["New"]);
        assert_eq!(r.total, 6);
    }
}
