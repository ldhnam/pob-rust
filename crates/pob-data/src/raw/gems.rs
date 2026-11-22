//! Types for `data/poe1/gems.json`, the list of skill and support gems.
//!
//! [`RawGem`] is one gem item. Path of Building keeps this data in its Lua gem table. The gem
//! points to the skill it grants (see `skills.rs`) by `granted_effect_id`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{DataError, parse_json};

const FILE: &str = "gems.json";

/// A gem item, keyed by gem id (its metadata path, e.g. `Metadata/Items/Gems/SkillGemFireball`).
///
/// PoB adds alternate "AltX"/"AltY" gem variants while loading (the Lua function `setupGem`).
/// Those variants are not in the file; a later processing layer will generate them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawGem {
    pub name: String,
    /// Base type name shown in the game, when it differs from `name` (absent on many gems).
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
    /// Gem tags as a set. PoB writes a set as a table of `tag -> true`, and an empty one as `[]`,
    /// which the custom deserializer `serde_util::map_or_empty` accepts.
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
