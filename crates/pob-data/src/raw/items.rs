//! `data/poe1/bases.json` (upstream `src/Data/Bases/*.lua`) and `uniques.json`
//! (upstream `src/Data/Uniques/**`, as loaded into `data.uniques`).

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
    /// Influence name → tag used for influenced affixes.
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
    #[serde(default, deserialize_with = "crate::serde_util::struct_or_empty")]
    pub req: RawRequirements,
    pub weapon: Option<RawWeaponProps>,
    #[serde(default, deserialize_with = "crate::serde_util::struct_or_empty")]
    pub armour: RawArmourProps,
    pub flask: Option<RawFlaskProps>,
    pub tincture: Option<RawTinctureProps>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawRequirements {
    pub level: Option<u32>,
    pub str: Option<u32>,
    pub dex: Option<u32>,
    pub int: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct RawWeaponProps {
    pub physical_min: Option<f64>,
    pub physical_max: Option<f64>,
    pub crit_chance_base: Option<f64>,
    pub attack_rate_base: Option<f64>,
    pub range: Option<f64>,
}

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawTinctureProps {
    pub cooldown: Option<f64>,
    pub mana_burn: Option<f64>,
}

/// Unique item texts grouped as upstream's `data.uniques` (item type file name, or `race`,
/// `generated`, `new`). Each text is parsed later by the item model.
pub type RawUniques = BTreeMap<String, Vec<String>>;

/// Parses the text of `bases.json`.
pub fn parse_bases(json: &str) -> Result<BTreeMap<String, RawItemBase>, DataError> {
    parse_json("bases.json", json)
}

/// Parses the text of `uniques.json`.
pub fn parse_uniques(json: &str) -> Result<RawUniques, DataError> {
    parse_json("uniques.json", json)
}

#[cfg(feature = "fs")]
pub fn load_bases(data_dir: &std::path::Path) -> Result<BTreeMap<String, RawItemBase>, DataError> {
    parse_bases(&crate::read_file(data_dir, "bases.json")?)
}

#[cfg(feature = "fs")]
pub fn load_uniques(data_dir: &std::path::Path) -> Result<RawUniques, DataError> {
    parse_uniques(&crate::read_file(data_dir, "uniques.json")?)
}
