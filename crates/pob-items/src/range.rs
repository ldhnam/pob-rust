//! Item mod values: turns a mod line with roll ranges, like `+(10-20) to Strength`, into the
//! line for one roll, like `+15 to Strength`. A port of Path of Building's `itemLib.applyRange`.
//!
//! A *range* is where the roll sits between its minimum and maximum: 0 is the lowest roll, 1 the
//! highest. Two optional scalars change the result:
//! - `value_scalar`: catalyst quality and "increased modifier magnitudes" effects multiply the
//!   value (rounded towards zero);
//! - `base_value_scalar`: the scalar PoB applies first, for corrupted roll bonuses.
//!
//! Which numbers in a line may scale, and how they're displayed (e.g. "per minute" values shown
//! per second), comes from PoB's mod scalability table ([`ModScalability`]). Lines missing from
//! it use PoB's older rules. The text rewriting uses Lua patterns through `pob-lua-pattern`, so
//! every match behaves exactly as in PoB.

use std::collections::HashMap;

use pob_lua_pattern::{Capture, Replacement, gsub, match_};
use pob_modparser::lua_rt::fmt_num;
use pob_mods::{ListValue, ModValue};
use serde::Deserialize;

/// PoB's scalability entry for one number of a mod line.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scalability {
    /// Whether catalysts and magnitude effects change this number.
    #[serde(default)]
    pub is_scalable: bool,
    /// Display formats, e.g. `per_minute_to_per_second` or `divide_by_one_hundred`.
    #[serde(default)]
    pub formats: Vec<String>,
}

/// PoB's mod scalability table: a mod line with `#` for each number → one entry per `#`.
#[derive(Debug, Clone, Default)]
pub struct ModScalability(pub HashMap<String, Vec<Scalability>>);

impl ModScalability {
    /// Reads `mod_scalability.json` (as loaded into `GameData::tables`).
    pub fn from_json(json: &serde_json::Value) -> Result<ModScalability, serde_json::Error> {
        Ok(ModScalability(serde_json::from_value(json.clone())?))
    }
}

/// Where each roll sits between its minimum and maximum.
#[derive(Debug, Clone, PartialEq)]
pub enum Range {
    /// One value for every `(min-max)` in the line.
    All(f64),
    /// One value per `(min-max)`, in order; missing ones are 0.5. PoB uses this for mods whose
    /// numbers roll independently.
    Each(Vec<f64>),
}

/// A line PoB's `applyRange` would raise an error on (e.g. a per-roll range on a line missing
/// from the scalability table).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("applyRange failed: {0}")]
pub struct RangeError(pub String);

/// The text of a capture (`""` for a position capture, which these patterns don't use).
fn cap(c: &Capture<'_>) -> String {
    String::from_utf8_lossy(c.as_bytes().unwrap_or_default()).into_owned()
}

/// Lua's `s:gsub(pat, f, n)` with a function replacement. `f` gets the captures and returns
/// the replacement text (`None` keeps the match).
fn gsub_fn(
    s: &str,
    pat: &str,
    max_n: Option<usize>,
    mut f: impl FnMut(&[Capture<'_>]) -> Option<String>,
) -> String {
    let mut repl = |caps: &[Capture<'_>]| f(caps).map(String::into_bytes);
    let (out, _) = gsub(s.as_bytes(), pat.as_bytes(), Replacement::Fn(&mut repl), max_n)
        .expect("item range patterns are valid");
    String::from_utf8_lossy(&out).into_owned()
}

/// Lua's `s:gsub(pat, repl)` with a replacement string.
fn gsub_str(s: &str, pat: &str, repl: &str, max_n: Option<usize>) -> String {
    let (out, _) = gsub(s.as_bytes(), pat.as_bytes(), Replacement::Str(repl.as_bytes()), max_n)
        .expect("item range patterns are valid");
    String::from_utf8_lossy(&out).into_owned()
}

/// Lua's `tonumber` on a number PoB's patterns captured.
fn num(s: &str) -> f64 {
    pob_modparser::tonumber(s).unwrap_or(0.0)
}

/// PoB's `round(val)`: halves go up.
fn round(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// PoB's `roundSymmetric(val, dec)`: halves go away from zero.
fn round_symmetric(v: f64, dec: i32) -> f64 {
    let f = 10f64.powi(dec);
    if v >= 0.0 { (v * f + 0.5).floor() / f } else { (v * f - 0.5).ceil() / f }
}

/// PoB's `floorSymmetric(val)`: towards zero.
fn floor_symmetric(v: f64) -> f64 {
    v.trunc()
}

/// PoB's `alwaysPositiveRound(val)`.
fn always_positive_round(v: f64) -> f64 {
    floor_symmetric(v + 0.5)
}

/// Swaps a negative percentage's word for its opposite: `-10% increased` → `10% reduced`
/// (PoB's `antonymFunc`).
fn antonym(caps: &[Capture<'_>]) -> Option<String> {
    let (n, word) = (cap(&caps[0]), cap(&caps[1]));
    let opposite = match word.as_str() {
        "increased" => Some("reduced"),
        "reduced" => Some("increased"),
        "more" => Some("less"),
        "less" => Some("more"),
        _ => None,
    };
    Some(match opposite {
        Some(o) => format!("{n} {o}"),
        None => format!("-{n} {word}"),
    })
}

/// PoB's `itemLib.formatValue`: one scalable number, scaled and formatted for display.
fn format_value(
    value: f64,
    base_scalar: f64,
    value_scalar: f64,
    precision: f64,
    display_precision: Option<i32>,
    if_required: bool,
) -> String {
    let mut v = round_symmetric(value * precision, 0);
    if base_scalar != 1.0 {
        v = always_positive_round(v * base_scalar);
    }
    if value_scalar != 1.0 {
        v = floor_symmetric(v * value_scalar);
    }
    v /= precision;
    if let Some(dp) = display_precision {
        v = round_symmetric(v, dp);
        if !if_required {
            return format!("{v:.*}", dp as usize);
        }
        return fmt_num(v);
    }
    let dec = 2.min((precision.log10() + 0.001).floor() as i32);
    fmt_num(round_symmetric(v, dec))
}

/// `(precision, display decimals, show decimals only if needed)` for a scalability entry's
/// formats, as PoB's `applyRange` reads them.
fn format_precision(formats: &[String]) -> (Option<f64>, Option<i32>, bool) {
    let (mut p, mut dp, mut if_req) = (None, None, false);
    for f in formats {
        match f.as_str() {
            "divide_by_two_0dp" => (p, dp, if_req) = (Some(2.0), Some(0), true),
            "divide_by_three" => p = Some(3.0),
            "divide_by_four" => p = Some(4.0),
            "divide_by_five" => p = Some(5.0),
            "divide_by_six" => p = Some(6.0),
            "divide_by_ten_0dp" => (p, dp) = (Some(10.0), Some(0)),
            "divide_by_ten_1dp" => (p, dp) = (Some(10.0), Some(1)),
            "divide_by_ten_1dp_if_required" => (p, dp, if_req) = (Some(10.0), Some(1), true),
            "divide_by_twelve" => p = Some(12.0),
            "divide_by_fifteen_0dp" => (p, dp) = (Some(15.0), Some(0)),
            "divide_by_twenty" => p = Some(20.0),
            "divide_by_twenty_then_double_0dp" => (p, dp) = (Some(10.0), Some(0)),
            "divide_by_one_hundred" | "divide_by_one_hundred_and_negate" => p = Some(100.0),
            "divide_by_one_hundred_0dp" => (p, dp) = (Some(100.0), Some(0)),
            "divide_by_one_hundred_1dp" => (p, dp) = (Some(100.0), Some(1)),
            "divide_by_one_hundred_2dp" => (p, dp) = (Some(100.0), Some(2)),
            "divide_by_one_hundred_2dp_if_required" => {
                (p, dp, if_req) = (Some(100.0), Some(2), true)
            }
            "divide_by_one_thousand" => p = Some(1000.0),
            "divide_by_ten_thousand_1dp" => (p, dp) = (Some(10000.0), Some(1)),
            "per_minute_to_per_second" => p = Some(60.0),
            "per_minute_to_per_second_0dp" => (p, dp) = (Some(60.0), Some(0)),
            "per_minute_to_per_second_1dp" => (p, dp) = (Some(60.0), Some(1)),
            "per_minute_to_per_second_2dp" => (p, dp) = (Some(60.0), Some(2)),
            "per_minute_to_per_second_2dp_if_required" => {
                (p, dp, if_req) = (Some(60.0), Some(2), true)
            }
            "milliseconds_to_seconds" | "milliseconds_to_seconds_halved" => p = Some(1000.0),
            "milliseconds_to_seconds_0dp" => (p, dp) = (Some(1000.0), Some(0)),
            "milliseconds_to_seconds_1dp" => (p, dp) = (Some(1000.0), Some(1)),
            "milliseconds_to_seconds_2dp" => (p, dp) = (Some(1000.0), Some(2)),
            "locations_to_metres" => (p, dp) = (Some(10.0), Some(1)),
            "milliseconds_to_seconds_2dp_if_required" => {
                (p, dp, if_req) = (Some(1000.0), Some(2), true)
            }
            "deciseconds_to_seconds" => p = Some(10.0),
            _ => {}
        }
    }
    (p, dp, if_req)
}

/// The scalability key for a line: `+#` written as `#`.
fn key(line: &str) -> String {
    gsub_str(line, "+#", "#", None)
}

/// Replaces the `n`th `#` (1-based) in `line` with `value`.
fn replace_nth_hash(line: &str, value: &str, n: usize) -> String {
    let mut count = 0;
    gsub_fn(line, "#", None, |_| {
        count += 1;
        (count == n).then(|| value.to_string())
    })
}

/// PoB's `findScalableLine`: puts some of the numbers back into the `#` line until the result is
/// in the scalability table, trying the most numbers first. Returns the line and the numbers
/// that stay `#` (the scalable ones).
fn find_scalable_line(
    line: &str,
    values: &[String],
    table: &ModScalability,
) -> Option<(String, Vec<String>)> {
    // Recursively picks `count` value indices in increasing order (lexicographic order, like
    // PoB's recursion), testing each complete choice.
    fn choose(
        line: &str,
        values: &[String],
        table: &ModScalability,
        start: usize,
        count: usize,
        picked: &mut Vec<usize>,
    ) -> Option<(String, Vec<String>)> {
        if picked.len() == count {
            let mut modified = line.to_string();
            for (substituted, &i) in picked.iter().enumerate() {
                // Earlier substitutions removed `#`s, so the target's position moves left.
                modified = replace_nth_hash(&modified, &values[i], i + 1 - substituted);
            }
            if table.0.contains_key(&key(&modified)) {
                let rest =
                    values.iter().enumerate().filter(|(i, _)| !picked.contains(i)).map(|(_, v)| v);
                return Some((modified, rest.cloned().collect()));
            }
            return None;
        }
        for j in start..values.len() {
            picked.push(j);
            if let Some(found) = choose(line, values, table, j + 1, count, picked) {
                return Some(found);
            }
            picked.pop();
        }
        None
    }
    for count in (1..=values.len()).rev() {
        if let Some(found) = choose(line, values, table, 0, count, &mut Vec::new()) {
            return Some(found);
        }
    }
    table.0.contains_key(&key(line)).then(|| (line.to_string(), values.to_vec()))
}

/// The line for one roll (PoB's `itemLib.applyRange`). See the module docs.
pub fn apply_range(
    line: &str,
    range: &Range,
    value_scalar: Option<f64>,
    base_value_scalar: Option<f64>,
    table: &ModScalability,
) -> Result<String, RangeError> {
    const RANGE_PAT: &str = "([%+-]?)%((%-?%d+%.?%d*)%-(%-?%d+%.?%d*)%)";
    let mut values: Vec<String> = Vec::new();
    let mut range_index = 0;
    let stripped = gsub_fn(line, RANGE_PAT, None, |c| {
        range_index += 1;
        let r = match range {
            Range::All(r) => *r,
            Range::Each(rs) => rs.get(range_index - 1).copied().unwrap_or(0.5),
        };
        let (sign, min, max) = (cap(&c[0]), num(&cap(&c[1])), num(&cap(&c[2])));
        let mut value = min + r * (max - min);
        if sign == "-" {
            value *= -1.0;
        }
        Some(if sign == "+" && value > 0.0 {
            format!("+{}", fmt_num(value))
        } else {
            fmt_num(value)
        })
    });
    let stripped = gsub_fn(&stripped, "%-(%d+%.?%d*%%) (%a+)", None, antonym);
    let stripped = gsub_fn(&stripped, "(%-?%d+%.?%d*)", None, |c| {
        values.push(cap(&c[0]));
        Some("#".into())
    });

    if let Some((mut scalable_line, mut scalable)) = find_scalable_line(&stripped, &values, table) {
        let entries = &table.0[&key(&scalable_line)];
        let vs = value_scalar.unwrap_or(1.0);
        let bvs = base_value_scalar.unwrap_or(1.0);
        for (i, s) in entries.iter().enumerate() {
            let (precision, dp, if_req) = format_precision(&s.formats);
            // PoB does arithmetic on the missing value here and raises an error.
            let Some(v) = scalable.get(i) else {
                return Err(RangeError(format!("no value for scalability entry {i}")));
            };
            let v = num(v);
            scalable[i] = if s.is_scalable && (bvs != 1.0 || vs != 1.0) {
                format_value(v, bvs, vs, precision.unwrap_or(1.0), dp, if_req)
            } else {
                format_value(v, 1.0, 1.0, precision.unwrap_or(1.0), dp, if_req)
            };
        }
        for r in &scalable {
            scalable_line = gsub_str(&scalable_line, "#", r, Some(1));
        }
        return Ok(scalable_line);
    }

    // The older rules, for lines missing from the scalability table.
    let r = match range {
        Range::All(r) => *r,
        Range::Each(_) if has_range_group(line) => {
            return Err(RangeError("a per-roll range on an unlisted line".into()));
        }
        Range::Each(_) => 0.0,
    };
    let mut precision_same = true;
    let test_line = if !line.contains('-') {
        line.to_string()
    } else {
        let t = gsub_fn(line, "(%+?)%((%-?%d+%.?%d*)%-(%-?%d+%.?%d*)%)", None, |c| {
            let (plus, min, max) = (cap(&c[0]), num(&cap(&c[1])), num(&cap(&c[2])));
            let max_precision = min + r * (max - min);
            let min_precision = (max_precision + 0.5).floor();
            if min_precision != max_precision {
                precision_same = false;
            }
            let plus = if min_precision < 0.0 { "" } else { plus.as_str() };
            Some(format!("{plus}{}", fmt_num(min_precision)))
        });
        gsub_fn(&t, "%-(%d+%%) (%a+)", None, antonym)
    };
    let no_scalars =
        value_scalar.is_none_or(|v| v == 1.0) && base_value_scalar.is_none_or(|v| v == 1.0);
    if precision_same && no_scalars {
        return Ok(test_line);
    }
    let mut precision: Option<u32> = None;
    let mut stats = pob_modparser::ParseStats::default();
    if let Ok(pob_modparser::Parsed { mods: Some(mods), extra: None }) =
        pob_modparser::parse_line(&test_line, &mut stats)
    {
        for m in &mods {
            let sub = match &m.value {
                ModValue::List(l) => match l.as_ref() {
                    ListValue::Mod(p) => p.inner.as_ref(),
                    _ => m,
                },
                _ => m,
            };
            if let (ModValue::Number(_), Some(ty)) = (&sub.value, sub.ty)
                && let Some(p) = pob_mods::precision::high_precision(sub.name, ty)
            {
                precision = Some(p);
            }
        }
    }
    if precision.is_none() && matches!(match_(line.as_bytes(), b"(%d+%.%d*)", 1), Ok(Some(_))) {
        precision = Some(pob_mods::precision::DEFAULT_HIGH_PRECISION);
    }
    let mut numbers = 0;
    let power = 10f64.powi(precision.unwrap_or(0) as i32);
    let ranged = gsub_fn(line, "(%+?)%((%-?%d+%.?%d*)%-(%-?%d+%.?%d*)%)", None, |c| {
        numbers += 1;
        let (plus, min, max) = (cap(&c[0]), num(&cap(&c[1])), num(&cap(&c[2])));
        let v = ((min + r * (max - min)) * power + 0.5).floor() / power;
        let plus = if v < 0.0 { "" } else { plus.as_str() };
        Some(format!("{plus}{}", fmt_num(v)))
    });
    let ranged = gsub_fn(&ranged, "%-(%d+%%) (%a+)", None, antonym);
    if numbers == 0 && matches!(match_(ranged.as_bytes(), b"(%d+%.?%d*)%%? ", 1), Ok(Some(_))) {
        numbers = 1;
    }
    Ok(apply_value_scalar(&ranged, value_scalar, base_value_scalar, numbers, precision))
}

/// Whether the line has a `(min-max)` group PoB's fallback would do arithmetic on.
fn has_range_group(line: &str) -> bool {
    matches!(match_(line.as_bytes(), b"%(%-?%d+%.?%d*%-%-?%d+%.?%d*%)", 1), Ok(Some(_)))
}

/// PoB's `itemLib.applyValueScalar`: scales the first `numbers` numbers of a line.
fn apply_value_scalar(
    line: &str,
    value_scalar: Option<f64>,
    base_value_scalar: Option<f64>,
    numbers: usize,
    precision: Option<u32>,
) -> String {
    let vs = value_scalar.unwrap_or(1.0);
    if vs == 1.0 && base_value_scalar.is_none_or(|b| b == 1.0) {
        return line.to_string();
    }
    let power = 10f64.powi(precision.unwrap_or(0) as i32);
    let scale = |n: &str| -> String {
        let mut v = num(n);
        if let Some(b) = base_value_scalar.filter(|b| *b != 1.0) {
            v = round(v * b * power) / power;
        }
        let nudge = if precision.is_some() { 0.0 } else { 0.001 };
        fmt_num((v * vs * power + nudge).floor() / power)
    };
    if precision.is_some() {
        gsub_fn(line, "(%d+%.?%d*)", Some(numbers), |c| Some(scale(&cap(&c[0]))))
    } else {
        gsub_fn(line, "(%d+)([^%.])", Some(numbers), |c| {
            Some(format!("{}{}", scale(&cap(&c[0])), cap(&c[1])))
        })
    }
}
