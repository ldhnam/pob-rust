//! Types for `data/poe1/bases.json` and `uniques.json`.
//!
//! An *item base* is the plain item before any mods, like "Rusted Sword". [`RawItemBase`] holds
//! one, with optional weapon, armour, flask and tincture stats. [`RawUniques`] holds every unique
//! item as raw text, grouped the way Path of Building groups them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{DataError, parse_json};

/// An item base, keyed by base name (e.g. "Rusted Sword").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawItemBase {
    /// Game metadata id (absent on a few PoB-only bases, e.g. "Mycelium Core").
    pub base_id: Option<String>,
    /// Item type, e.g. "One Handed Sword", "Body Armour".
    // `type` is a Rust keyword, so the field is renamed.
    #[serde(rename = "type")]
    pub item_type: String,
    /// Sub type, e.g. "Armour/Evasion" or "Life".
    pub sub_type: Option<String>,
    pub socket_limit: Option<u32>,
    pub hidden: Option<bool>,
    pub cannot_be_anointed: Option<bool>,
    /// Tags used for affix weighting (set).
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub tags: BTreeMap<String, bool>,
    /// Influence name mapped to the tag used for influenced affixes.
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub influence_tags: BTreeMap<String, String>,
    /// Implicit mod text (lines separated by `\n`).
    pub implicit: Option<String>,
    #[serde(default)]
    pub implicit_ids: Vec<String>,
    #[serde(default)]
    pub implicit_mod_types: Vec<Vec<String>>,
    /// Built-in enchant text (e.g. on some special bases).
    pub enchant: Option<String>,
    #[serde(default)]
    pub enchant_ids: Vec<String>,
    #[serde(default)]
    pub enchant_mod_types: Vec<Vec<String>>,
    #[serde(default)]
    pub flavour_text: Vec<String>,
    /// Requirements. PoB may write an empty table as `[]`, so a custom deserializer accepts that
    /// too, and a missing key gives the default (all `None`).
    #[serde(default, deserialize_with = "crate::serde_util::struct_or_empty")]
    pub req: RawRequirements,
    pub weapon: Option<RawWeaponProps>,
    /// Armour stats, `None` when the base has none. PoB treats an empty table (`[]`) as
    /// present, so that reads as `Some` with every value unset.
    #[serde(default, deserialize_with = "crate::serde_util::opt_struct_or_empty")]
    pub armour: Option<RawArmourProps>,
    pub flask: Option<RawFlaskProps>,
    pub tincture: Option<RawTinctureProps>,
}

/// Level and attribute requirements to equip an item.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawRequirements {
    pub level: Option<u32>,
    pub str: Option<u32>,
    pub dex: Option<u32>,
    pub int: Option<u32>,
}

/// Base weapon stats. The JSON keys are PascalCase (`PhysicalMin`), hence `rename_all`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct RawWeaponProps {
    pub physical_min: Option<f64>,
    pub physical_max: Option<f64>,
    pub crit_chance_base: Option<f64>,
    pub attack_rate_base: Option<f64>,
    pub range: Option<f64>,
}

/// Base defence stats of armour and shields (PascalCase keys, like the weapon stats).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct RawArmourProps {
    pub armour_base_min: Option<f64>,
    pub armour_base_max: Option<f64>,
    pub evasion_base_min: Option<f64>,
    pub evasion_base_max: Option<f64>,
    pub energy_shield_base_min: Option<f64>,
    pub energy_shield_base_max: Option<f64>,
    pub ward_base_min: Option<f64>,
    pub ward_base_max: Option<f64>,
    pub block_chance: Option<f64>,
    pub movement_penalty: Option<f64>,
}

/// Base flask stats: recovery, duration and charges.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawFlaskProps {
    pub life: Option<f64>,
    pub mana: Option<f64>,
    pub duration: Option<f64>,
    pub charges_used: Option<f64>,
    pub charges_max: Option<f64>,
    /// Buff mod lines granted by utility flasks.
    #[serde(default)]
    pub buff: Vec<String>,
}

/// Base tincture stats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawTinctureProps {
    pub cooldown: Option<f64>,
    pub mana_burn: Option<f64>,
}

/// Unique item texts, grouped like PoB's `data.uniques` table.
///
/// The key is the item type file name, or `race`, `generated` or `new`. Each text is parsed
/// later by the item model.
pub type RawUniques = BTreeMap<String, Vec<String>>;

/// Parses the text of `bases.json`.
pub fn parse_bases(json: &str) -> Result<BTreeMap<String, RawItemBase>, DataError> {
    parse_json("bases.json", json)
}

/// Parses the text of `uniques.json`.
pub fn parse_uniques(json: &str) -> Result<RawUniques, DataError> {
    parse_json("uniques.json", json)
}

/// Loads `bases.json` from a data directory.
#[cfg(feature = "fs")]
pub fn load_bases(data_dir: &std::path::Path) -> Result<BTreeMap<String, RawItemBase>, DataError> {
    parse_bases(&crate::read_file(data_dir, "bases.json")?)
}

/// Loads `uniques.json` from a data directory.
#[cfg(feature = "fs")]
pub fn load_uniques(data_dir: &std::path::Path) -> Result<RawUniques, DataError> {
    parse_uniques(&crate::read_file(data_dir, "uniques.json")?)
}
