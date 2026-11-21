//! `data/poe1/minions.json` and `spectres.json` (upstream `src/Data/Minions.lua`, `Spectres.lua`).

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
    /// Multipliers relative to the base monster tables (`Misc.lua` monster life/damage etc.).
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
}

pub fn parse_monsters(file: &str, json: &str) -> Result<BTreeMap<String, RawMonster>, DataError> {
    parse_json(file, json)
}

/// Loads `minions.json` and `spectres.json` as (minions, spectres).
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
