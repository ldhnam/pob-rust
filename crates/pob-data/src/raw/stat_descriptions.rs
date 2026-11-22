//! Types for `data/poe1/stat_descriptions/*.json`.
//!
//! A *stat description* turns raw stat values into the text the game shows, like
//! `"+12 to Strength"`. Descriptions are grouped into *scopes* (one file each, e.g.
//! `skill_stat_descriptions`). [`RawStatScope`] holds one scope, made of
//! [`RawStatDescriptor`]s, each with text [`RawStatVariant`]s. The data comes from Path of
//! Building's stat description tables.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{DataError, parse_json};

/// One stat description scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawStatScope {
    /// Scope to fall back to (e.g. `skill_stat_descriptions` falls back to `stat_descriptions`).
    pub parent: Option<String>,
    /// Descriptors. Lua arrays start at 1, so PoB's index `i` is `descriptions[i - 1]` here.
    pub descriptions: Vec<RawStatDescriptor>,
    /// Stat id mapped to its descriptor index in PoB (1-based).
    pub index: BTreeMap<String, usize>,
}

/// Describes one stat or a group of stats shown together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawStatDescriptor {
    pub name: Option<String>,
    pub stats: Vec<String>,
    /// Text variants, chosen by the first whose `limit` matches the stat values.
    #[serde(default)]
    pub variants: Vec<RawStatVariant>,
}

/// One text form of a descriptor, used when the stat values fall within its limits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawStatVariant {
    /// One `[min, max]` pair per stat. `"#"` means unbounded; `["!", x]` means "not equal to x".
    pub limit: Vec<[RawLimitBound; 2]>,
    /// Text with `{0}`, `{1}`... placeholders.
    pub text: String,
    /// Value transforms applied before formatting, e.g. `{ k: "negate", v: 1 }`.
    #[serde(default)]
    pub special: Vec<RawStatSpecial>,
    /// Only used when describing gem quality.
    pub gem_quality: Option<bool>,
}

/// A limit bound: a number, `"#"` (any) or `"!"` (negation marker).
///
/// `untagged`: serde reads a JSON number as `Number` and a string as `Symbol`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RawLimitBound {
    Number(f64),
    Symbol(String),
}

/// A value transform applied before the text is formatted, e.g. negating a value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawStatSpecial {
    /// Transform name, e.g. `negate`, `milliseconds_to_seconds_2dp_if_required`.
    pub k: String,
    /// Usually the 1-based stat index the transform applies to.
    pub v: Json,
}

/// Parses the text of one scope file; `scope` names it in errors.
pub fn parse_stat_scope(scope: &str, json: &str) -> Result<RawStatScope, DataError> {
    parse_json(&format!("stat_descriptions/{scope}.json"), json)
}

/// Loads every scope in `stat_descriptions/`, by scope name.
#[cfg(feature = "fs")]
pub fn load_stat_descriptions(
    data_dir: &std::path::Path,
) -> Result<BTreeMap<String, RawStatScope>, DataError> {
    let dir = data_dir.join("stat_descriptions");
    let entries =
        std::fs::read_dir(&dir).map_err(|source| DataError::Io { path: dir.clone(), source })?;
    let mut scopes = BTreeMap::new();
    for entry in entries {
        let entry = entry.map_err(|source| DataError::Io { path: dir.clone(), source })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(scope) = name.strip_suffix(".json") {
            let text = crate::read_file(data_dir, &format!("stat_descriptions/{name}"))?;
            scopes.insert(scope.to_string(), parse_stat_scope(scope, &text)?);
        }
    }
    Ok(scopes)
}
