//! Mods as written in upstream data files (built there by `mod()`, `flag()` and `skill()`).

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

/// A mod: `{ name, type, value, flags, keywordFlags, tags... }`.
///
/// `value` and `tags` stay as JSON here; the mod system (`pob-mods`, milestone M2) gives them
/// proper types once every tag shape has been audited.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawMod {
    pub name: String,
    /// `BASE`, `INC`, `MORE`, `FLAG`, `OVERRIDE`, `LIST`, ... Absent in a few upstream mods
    /// written with shifted arguments (see docs/upstream-quirks.md).
    #[serde(rename = "type")]
    pub mod_type: Option<String>,
    /// Absent when upstream passes `nil` (filled in later from a stat value).
    pub value: Option<Json>,
    pub flags: RawFlags,
    pub keyword_flags: RawFlags,
    #[serde(default)]
    pub tags: Vec<Json>,
    /// Source label, set on a few mods built by ModParser (e.g. the unique that grants a skill).
    pub source: Option<String>,
}

/// A mod's `flags` / `keywordFlags`: normally a bitmask.
///
/// A few upstream mods pass a tag table in the flags position by mistake (see
/// docs/upstream-quirks.md); `Misplaced` keeps that value so the port can reproduce upstream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RawFlags {
    Bits(u64),
    Misplaced(Json),
}

impl RawFlags {
    /// The bitmask, or `None` for a misplaced value.
    pub fn bits(&self) -> Option<u64> {
        match self {
            RawFlags::Bits(b) => Some(*b),
            RawFlags::Misplaced(_) => None,
        }
    }
}

/// An entry of a mod list: a single mod, or a group of mods sharing one stat value (upstream uses
/// groups when the same stat value needs different scalars).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RawModOrGroup {
    Mod(RawMod),
    Group(RawModGroup),
}

/// A group of mods with its own value scaling: `{ mods, value?, mult?, div?, base? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawModGroup {
    pub mods: Vec<RawMod>,
    pub value: Option<f64>,
    pub mult: Option<f64>,
    pub div: Option<f64>,
    pub base: Option<f64>,
}

/// How a stat maps to mods: `{ mods, value?, mult?, div?, base?, skillFlag? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawStatMapEntry {
    #[serde(default)]
    pub mods: Vec<RawModOrGroup>,
    /// Skill flag set when the stat is present (e.g. `permanentMinion`).
    pub skill_flag: Option<String>,
    /// Fixed value used instead of the stat's value.
    pub value: Option<f64>,
    /// The stat value is multiplied by this.
    pub mult: Option<f64>,
    /// The stat value is divided by this.
    pub div: Option<f64>,
    /// Added to the (scaled) stat value.
    pub base: Option<f64>,
}
