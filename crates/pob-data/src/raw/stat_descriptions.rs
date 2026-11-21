//! `data/poe1/stat_descriptions/*.json` (upstream `src/Data/StatDescriptions/*.lua`): how stat
//! values are turned into display text, per scope (e.g. `skill_stat_descriptions`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{DataError, parse_json};

/// One stat description scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawStatScope {
    /// Scope this one falls back to (e.g. `skill_stat_descriptions` → `stat_descriptions`).
    pub parent: Option<String>,
    /// Descriptors; upstream index `i` is `descriptions[i - 1]`.
    pub descriptions: Vec<RawStatDescriptor>,
    /// Stat id → upstream descriptor index (1-based).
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RawLimitBound {
    Number(f64),
    Symbol(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawStatSpecial {
    /// Transform name, e.g. `negate`, `milliseconds_to_seconds_2dp_if_required`.
    pub k: String,
    /// Usually the 1-based stat index the transform applies to.
    pub v: Json,
}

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
