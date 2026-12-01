//! Types for `data/poe1/minions.json` and `spectres.json`.
//!
//! *Minions* are creatures a player summons; *spectres* are enemy monsters a player raises.
//! Both use [`RawMonster`], which matches Path of Building's minion and spectre tables.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::mods::RawModOrGroup;
use crate::{DataError, parse_json};

/// Monster data for a minion or spectre, keyed by monster id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawMonster {
    pub name: String,
    #[serde(default)]
    pub monster_tags: Vec<String>,
    /// Multiplier on the base monster life. This and the stats below are relative to PoB's base
    /// monster tables (life, damage, and so on, by level).
    pub life: Option<f64>,
    pub energy_shield: Option<f64>,
    pub armour: Option<f64>,
    pub evasion: Option<f64>,
    pub damage: Option<f64>,
    pub damage_spread: Option<f64>,
    pub damage_fixup: Option<f64>,
    pub accuracy: Option<f64>,
    pub attack_time: Option<f64>,
    pub attack_range: Option<f64>,
    /// Movement speed in tenths of a metre per second (PoB shows `/ 10` m/s in minion tooltips).
    pub base_movement_speed: Option<f64>,
    pub fire_resist: Option<f64>,
    pub cold_resist: Option<f64>,
    pub lightning_resist: Option<f64>,
    pub chaos_resist: Option<f64>,
    /// Which life scaling table applies (e.g. "UberMap").
    pub life_scaling: Option<String>,
    pub weapon_type1: Option<String>,
    pub weapon_type2: Option<String>,
    pub base_damage_ignores_attack_speed: Option<bool>,
    pub hostile: Option<bool>,
    /// Mod name of the summon limit (e.g. "ActiveZombieLimit").
    pub limit: Option<String>,
    /// Skill ids the monster uses.
    #[serde(default)]
    pub skill_list: Vec<String>,
    #[serde(default)]
    pub mod_list: Vec<RawModOrGroup>,
    /// Monster family for PoB's spectre list: `Beast`, `Humanoid`, `Eldritch`, `Construct`,
    /// `Demon` or `Undead`.
    pub monster_category: Option<String>,
    /// Areas where the monster appears.
    #[serde(default)]
    pub spawn_location: Vec<String>,
    /// The monster's corpse exists as an item (Necropolis).
    pub itemised_corpse: Option<bool>,
    /// Extra markers for PoB's spectre list.
    pub extra_flags: Option<MonsterExtraFlags>,
}

/// Extra monster markers (PoB's `extraFlags`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MonsterExtraFlags {
    /// PoB marks the spectre as recommended in its list.
    #[serde(default)]
    pub recommended_spectre: bool,
}

/// Parses the text of `minions.json` or `spectres.json`; `file` names it in errors.
pub fn parse_monsters(file: &str, json: &str) -> Result<BTreeMap<String, RawMonster>, DataError> {
    parse_json(file, json)
}

/// Loads `minions.json` and `spectres.json` as (minions, spectres).
// `allow(clippy::type_complexity)` silences the lint about the long tuple return type.
#[cfg(feature = "fs")]
#[allow(clippy::type_complexity)]
pub fn load_monsters(
    data_dir: &std::path::Path,
) -> Result<(BTreeMap<String, RawMonster>, BTreeMap<String, RawMonster>), DataError> {
    Ok((
        parse_monsters("minions.json", &crate::read_file(data_dir, "minions.json")?)?,
        parse_monsters("spectres.json", &crate::read_file(data_dir, "spectres.json")?)?,
    ))
}
