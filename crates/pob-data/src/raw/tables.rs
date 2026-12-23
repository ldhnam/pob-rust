//! Smaller tables kept as untyped JSON for now.
//!
//! These are enchantments, essences, cluster jewels, pantheons, costs, bosses, rares, misc and
//! map mods. Each one gets strict types once the calculation code first needs it.

use serde_json::Value as Json;

use crate::{DataError, parse_json};

/// Files (relative to the data dir) loaded by [`parse_table`] / [`load_table`].
pub const JSON_TABLES: &[&str] = &[
    "enchantments.json",
    "essences.json",
    "delve_drop_only.json",
    "incursion_drop_only.json",
    "cluster_jewels.json",
    "pantheons.json",
    "costs.json",
    "bosses.json",
    "rares.json",
    "mod_scalability.json",
    "foulborn_map.json",
    "rare_like_uniques.json",
    "crucible.json",
    "crucible_tag_uniques.json",
    "vestigial.json",
    "tattoo_passives.json",
    "legion_keystones.json",
    "config_options.json",
    "data_misc.json",
    "curse_priority.json",
    "calc_sections.json",
    "misc.json",
    "trade_stats.json",
    "mods/map.json",
];

/// Parses one of [`JSON_TABLES`]; `file` names it in errors.
pub fn parse_table(file: &str, json: &str) -> Result<Json, DataError> {
    parse_json(file, json)
}

/// Loads one of [`JSON_TABLES`] from a data directory.
#[cfg(feature = "fs")]
pub fn load_table(data_dir: &std::path::Path, file: &str) -> Result<Json, DataError> {
    parse_table(file, &crate::read_file(data_dir, file)?)
}
