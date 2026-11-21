//! `data/poe1/gems.json`, exported from upstream `src/Data/Gems.lua`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{DataError, parse_json};

const FILE: &str = "gems.json";

/// A gem item, keyed by gem id (its metadata path, e.g. `Metadata/Items/Gems/SkillGemFireball`).
///
/// Upstream adds Vaal "AltX"/"AltY" variants at load time (`Data.lua` setupGem); those are not in
/// the file and are generated later by the processed data layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawGem {
    pub name: String,
    /// Display base type, when different handling is needed (absent on many gems).
    pub base_type_name: Option<String>,
    /// Game metadata id shared by a gem and its alternate variants.
    pub game_id: String,
    pub variant_id: String,
    /// Skill (granted effect) this gem grants.
    pub granted_effect_id: String,
    /// Second skill granted by Vaal and hybrid gems.
    pub secondary_granted_effect_id: Option<String>,
    pub secondary_effect_name: Option<String>,
    pub vaal_gem: Option<bool>,
    /// Gem tags as a set (`tag -> true` in upstream).
    #[serde(deserialize_with = "crate::serde_util::map_or_empty")]
    pub tags: BTreeMap<String, bool>,
    /// Tags as displayed, e.g. "Projectile, Spell, AoE, Fire".
    pub tag_string: String,
    pub req_str: u32,
    pub req_dex: u32,
    pub req_int: u32,
    pub natural_max_level: u32,
}

/// Parses the text of `gems.json`.
pub fn parse_gems(json: &str) -> Result<BTreeMap<String, RawGem>, DataError> {
    parse_json(FILE, json)
}

/// Loads `gems.json` from a data directory (e.g. `data/poe1`).
#[cfg(feature = "fs")]
pub fn load_gems(data_dir: &std::path::Path) -> Result<BTreeMap<String, RawGem>, DataError> {
    parse_gems(&crate::read_file(data_dir, FILE)?)
}
