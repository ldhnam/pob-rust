//! Lua value conventions that upstream's mod tables rely on.

use serde::{Deserialize, Deserializer, Serialize, de};

/// A number as upstream stores it. Parser captures sometimes stay strings (`div = "4"`,
/// `value = "10"`); Lua converts numeric strings in arithmetic, so we read them as numbers
/// (quirk Q11).
#[derive(Deserialize)]
#[serde(untagged)]
enum NumOrString<'a> {
    Num(f64),
    #[serde(borrow)]
    Str(std::borrow::Cow<'a, str>),
}

/// Parses a Lua numeric string the way `tonumber` does for the forms upstream produces
/// (decimal integers and floats, surrounding spaces allowed). `"inf"` and `"-inf"` are how the
/// JSON export writes `math.huge` (JSON has no infinity), so they parse to infinities.
pub fn parse_number(s: &str) -> Option<f64> {
    match s.trim() {
        "inf" => Some(f64::INFINITY),
        "-inf" => Some(f64::NEG_INFINITY),
        t => t.parse::<f64>().ok().filter(|v| v.is_finite()),
    }
}

pub fn number<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    match NumOrString::deserialize(d)? {
        NumOrString::Num(n) => Ok(n),
        NumOrString::Str(s) => {
            parse_number(&s).ok_or_else(|| de::Error::custom(format!("not a number: {s:?}")))
        }
    }
}

pub fn opt_number<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    number(d).map(Some)
}

/// Upstream's actor references in tags (`actor = "enemy"`). `Parent` is relative: the minion's
/// parent is the player, the player's parent is unset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorRef {
    Player,
    Minion,
    Enemy,
    Parent,
}
