//! Helpers for Lua value habits that Path of Building's mod tables rely on.
//!
//! Lua quietly turns numeric strings into numbers, so [`parse_number`] and the serde helpers
//! [`number`] and [`opt_number`] accept both. [`ActorRef`] names an actor in a tag.

use serde::{Deserialize, Deserializer, Serialize, de};

/// A number as PoB stores it: either a real number or a numeric string.
///
/// Parser captures sometimes stay strings (`div = "4"`, `value = "10"`). Lua converts numeric
/// strings in arithmetic, so we read them as numbers (see docs/upstream-quirks.md, Q11).
/// The `'a` lifetime and `#[serde(borrow)]` let the string borrow from the input text.
#[derive(Deserialize)]
#[serde(untagged)]
enum NumOrString<'a> {
    Num(f64),
    #[serde(borrow)]
    Str(std::borrow::Cow<'a, str>),
}

/// Parses a numeric string the way Lua's `tonumber` does, for the forms PoB produces.
///
/// That means decimal integers and floats, with surrounding spaces allowed. `"inf"` and
/// `"-inf"` are how the JSON export writes Lua's `math.huge` (JSON has no infinity), so they
/// parse to infinities. Other non-finite results such as `"NaN"` give `None`.
pub fn parse_number(s: &str) -> Option<f64> {
    match s.trim() {
        "inf" => Some(f64::INFINITY),
        "-inf" => Some(f64::NEG_INFINITY),
        t => t.parse::<f64>().ok().filter(|v| v.is_finite()),
    }
}

/// Serde helper for `#[serde(deserialize_with = ...)]`: reads a number or a numeric string.
pub fn number<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    match NumOrString::deserialize(d)? {
        NumOrString::Num(n) => Ok(n),
        NumOrString::Str(s) => {
            parse_number(&s).ok_or_else(|| de::Error::custom(format!("not a number: {s:?}")))
        }
    }
}

/// Like [`number`], for an `Option<f64>` field (a missing field is handled by `default`).
pub fn opt_number<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    number(d).map(Some)
}

/// An actor named in a tag, e.g. `actor = "enemy"`.
///
/// `Parent` is relative: the minion's parent is the player, and the player has no parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorRef {
    Player,
    Minion,
    Enemy,
    Parent,
    /// The party tab's members (PoB's `actor.partyMembers`), which links from the party tab
    /// read instead of the parent.
    #[serde(rename = "partyMembers")]
    PartyMembers,
}
