//! Types for `data/poe1/mods/*.json`, the affix tables.
//!
//! An *affix* is a mod that can roll on an item: a prefix or a suffix. [`RawAffix`] is one affix
//! definition. Most files are maps keyed by mod id ([`parse_affixes`]); the crafting bench file
//! `master.json` is a plain list ([`parse_affix_list`]). The data comes from Path of Building's
//! mod tables, plus the Watcher's Eye mods.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{DataError, parse_json};

/// Affix table files under `mods/` (without `.json`), each keyed by mod id.
///
/// `master` is missing because it is a list (see [`parse_affix_list`]). `map` is missing because
/// it holds map mods with Lua functions, not affixes.
pub const AFFIX_FILES: &[&str] = &[
    "explicit",
    "item_exclusive",
    "corrupted",
    "delve",
    "synthesis",
    "scourge",
    "eldritch",
    "flask",
    "tincture",
    "graft",
    "jewel",
    "jewel_abyss",
    "jewel_cluster",
    "jewel_charm",
    "foulborn",
    "mercenary",
    "veiled",
    "necropolis",
    "beastcraft",
    "watchers_eye",
];

/// An item affix (or implicit / unique mod) definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawAffix {
    /// `Prefix`, `Suffix`, `Corrupted`, ... (absent for some special mods).
    // `type` is a Rust keyword, so the field is renamed.
    #[serde(rename = "type")]
    pub affix_type: Option<String>,
    /// Affix name shown on items, e.g. "of the Brute" (empty for implicits and unique mods).
    pub affix: String,
    /// Mod text lines, with roll ranges, e.g. "+(8-12) to Strength".
    pub lines: Vec<String>,
    /// Stat ordering keys (one per line), used to sort mod lines like the game does. A key can
    /// be fractional where PoB slots its own stat between two game stats (e.g. `4694.1`).
    pub stat_order: Vec<f64>,
    pub level: u32,
    /// Mod group: only one affix per group can be on an item.
    pub group: String,
    #[serde(default)]
    pub mod_tags: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Spawn weights: `weight_val[i]` applies to items with tag `weight_key[i]` (first match wins).
    #[serde(default)]
    pub weight_key: Vec<String>,
    #[serde(default)]
    pub weight_val: Vec<f64>,
    #[serde(default)]
    pub weight_multiplier_key: Vec<String>,
    #[serde(default)]
    pub weight_multiplier_val: Vec<f64>,
    /// Trade site stat hash mapped to the mod lines it covers.
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub trade_hashes: BTreeMap<String, Vec<String>>,
    /// Crafting bench mods only: item types the craft applies to (a set).
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub types: BTreeMap<String, bool>,
}

/// Parses an affix table keyed by mod id; `file` names it in errors (e.g. `"explicit"`).
pub fn parse_affixes(file: &str, json: &str) -> Result<BTreeMap<String, RawAffix>, DataError> {
    parse_json(&format!("mods/{file}.json"), json)
}

/// Parses an affix list (`mods/master.json`; crafting bench mods have no ids in PoB).
pub fn parse_affix_list(file: &str, json: &str) -> Result<Vec<RawAffix>, DataError> {
    parse_json(&format!("mods/{file}.json"), json)
}

/// Loads all keyed affix tables, by file name.
#[cfg(feature = "fs")]
pub fn load_affixes(
    data_dir: &std::path::Path,
) -> Result<BTreeMap<String, BTreeMap<String, RawAffix>>, DataError> {
    let mut all = BTreeMap::new();
    for file in AFFIX_FILES {
        let text = crate::read_file(data_dir, &format!("mods/{file}.json"))?;
        all.insert((*file).to_string(), parse_affixes(file, &text)?);
    }
    Ok(all)
}

/// Loads `mods/master.json` (the crafting bench options).
#[cfg(feature = "fs")]
pub fn load_master_mods(data_dir: &std::path::Path) -> Result<Vec<RawAffix>, DataError> {
    parse_affix_list("master", &crate::read_file(data_dir, "mods/master.json")?)
}
