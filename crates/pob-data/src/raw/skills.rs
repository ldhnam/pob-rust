//! Types for `data/poe1/skills/*.json` and `skill_stat_map.json`.
//!
//! A *granted effect* is what a gem (or item, or passive) actually gives you: an active skill
//! or a support. [`RawSkill`] holds one, with its per-level numbers in [`RawSkillLevel`].
//! The skill stat map says how shared skill stats become mods (see `mods.rs`). Path of Building
//! keeps the same data in its Lua skill files and stat map.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::mods::{RawModOrGroup, RawStatMapEntry};
use crate::{DataError, parse_json};

/// The skill files, in the order PoB loads them. Each is `skills/<name>.json`.
pub const SKILL_FILES: &[&str] = &[
    "act_str", "act_dex", "act_int", "other", "glove", "minion", "spectre", "sup_str", "sup_dex",
    "sup_int",
];

/// A granted effect (active skill or support), keyed by skill id.
///
/// Some fields (`preDamageFunc`, ...) hold Lua functions in PoB. JSON can't store code, so the
/// export writes a marker string such as `"<function Data/Skills/act_dex.lua:1234-1250>"`
/// instead. The logic behind it must be ported to Rust by hand.
///
/// `#[serde(default)]` on a field means a missing key gives an empty `Vec`/map instead of an
/// error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawSkill {
    pub name: String,
    pub base_type_name: Option<String>,
    pub description: Option<String>,
    /// Gem color: 1 = red, 2 = green, 3 = blue, 4 = white.
    pub color: Option<u8>,
    pub support: Option<bool>,
    pub hidden: Option<bool>,
    pub legacy: Option<bool>,
    pub from_item: Option<bool>,
    pub from_tree: Option<bool>,
    pub hide_from_gem_list: Option<bool>,
    /// A support that only comes imbued on a gem (PoB leaves it out of the support gem list).
    pub imbued_only: Option<bool>,
    pub is_trigger: Option<bool>,
    pub cannot_be_supported: Option<bool>,
    pub support_gems_only: Option<bool>,
    pub ignore_minion_types: Option<bool>,
    pub minion_has_item_set: Option<bool>,
    pub plus_version_of: Option<String>,
    pub skill_totem_id: Option<u32>,

    pub base_effectiveness: Option<f64>,
    pub incremental_effectiveness: Option<f64>,
    pub cast_time: Option<f64>,

    /// Skill types of this skill, by PoB's `SkillType` name.
    #[serde(default)]
    pub skill_types: Vec<String>,
    #[serde(default)]
    pub minion_skill_types: Vec<String>,
    /// Support only: skill type expression (RPN with `AND`/`OR`/`NOT`) a skill must match.
    #[serde(default)]
    pub require_skill_types: Vec<String>,
    /// Support only: types added to supported skills.
    #[serde(default)]
    pub add_skill_types: Vec<String>,
    /// Support only: skill type expression that excludes skills.
    #[serde(default)]
    pub exclude_skill_types: Vec<String>,
    /// Weapon types the skill can be used with (set).
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub weapon_types: BTreeMap<String, bool>,

    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub base_flags: BTreeMap<String, bool>,
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub add_flags: BTreeMap<String, bool>,
    #[serde(default)]
    pub base_mods: Vec<RawModOrGroup>,
    #[serde(default)]
    pub level_mods: Vec<RawModOrGroup>,
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub stat_map: BTreeMap<String, RawStatMapEntry>,
    pub stat_description_scope: Option<String>,
    /// Stat ids, in the order of each level's `values`.
    #[serde(default)]
    pub stats: Vec<String>,
    /// Stats with fixed values: `[stat, value]`.
    #[serde(default)]
    pub constant_stats: Vec<(String, f64)>,
    /// Stats gained per quality: `[stat, value per 1% quality]`.
    #[serde(default)]
    pub quality_stats: Vec<(String, f64)>,
    #[serde(default)]
    pub not_minion_stat: Vec<String>,
    #[serde(default)]
    pub levels: Vec<RawSkillLevel>,
    /// Skill parts (e.g. different hit modes), each a table of part properties.
    #[serde(default)]
    pub parts: Vec<Json>,

    /// Minions the skill summons. `Some(empty)` (Raise Spectre) means the build's spectres;
    /// `None` means the skill summons nothing.
    pub minion_list: Option<Vec<String>>,
    #[serde(default)]
    pub add_minion_list: Vec<String>,
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub minion_uses: BTreeMap<String, Json>,
    #[serde(default)]
    pub flavour_text: Vec<String>,

    // Lua functions in PoB, exported as marker strings; to be ported by hand.
    pub pre_damage_func: Option<String>,
    pub initial_func: Option<String>,
    pub post_crit_func: Option<String>,
    pub pre_skill_type_func: Option<String>,
    pub explosive_arrow_func: Option<String>,
}

/// One gem level of a skill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawSkillLevel {
    pub level: u32,
    /// Stat values, in the skill's `stats` order (`null` where PoB's Lua array has a gap).
    #[serde(default)]
    pub values: Vec<Option<f64>>,
    /// How each value scales with effectiveness (1 = fixed, 2 = linear, 3 = effectiveness-scaled).
    #[serde(default)]
    pub stat_interpolation: Vec<u8>,
    pub level_requirement: Option<u32>,
    #[serde(default, deserialize_with = "crate::serde_util::map_or_empty")]
    pub cost: BTreeMap<String, f64>,
    pub crit_chance: Option<f64>,
    pub damage_effectiveness: Option<f64>,
    pub base_multiplier: Option<f64>,
    pub attack_speed_multiplier: Option<f64>,
    pub attack_time: Option<f64>,
    pub cooldown: Option<f64>,
    pub duration: Option<f64>,
    pub stored_uses: Option<f64>,
    pub vaal_stored_uses: Option<f64>,
    pub soul_prevention_duration: Option<f64>,
    pub mana_multiplier: Option<f64>,
    pub mana_reservation_flat: Option<f64>,
    pub mana_reservation_percent: Option<f64>,
    pub life_reservation_percent: Option<f64>,
    // The JSON key doesn't follow camelCase, so it's renamed by hand.
    #[serde(rename = "PvPDamageMultiplier")]
    pub pvp_damage_multiplier: Option<f64>,
}

/// Parses the text of one skill file; `file` (e.g. `"act_int"`) is used in error messages.
pub fn parse_skills(file: &str, json: &str) -> Result<BTreeMap<String, RawSkill>, DataError> {
    parse_json(&format!("skills/{file}.json"), json)
}

/// Parses the text of `skill_stat_map.json`.
pub fn parse_skill_stat_map(json: &str) -> Result<BTreeMap<String, RawStatMapEntry>, DataError> {
    parse_json("skill_stat_map.json", json)
}

/// Loads all `skills/*.json` files and merges them in PoB's load order. A skill defined in two
/// files keeps the later definition, as in PoB (see docs/upstream-quirks.md, Q40).
#[cfg(feature = "fs")]
pub fn load_skills(data_dir: &std::path::Path) -> Result<BTreeMap<String, RawSkill>, DataError> {
    let mut all = BTreeMap::new();
    for file in SKILL_FILES {
        let text = crate::read_file(data_dir, &format!("skills/{file}.json"))?;
        all.extend(parse_skills(file, &text)?);
    }
    Ok(all)
}

/// Loads `skill_stat_map.json`.
#[cfg(feature = "fs")]
pub fn load_skill_stat_map(
    data_dir: &std::path::Path,
) -> Result<BTreeMap<String, RawStatMapEntry>, DataError> {
    parse_skill_stat_map(&crate::read_file(data_dir, "skill_stat_map.json")?)
}
