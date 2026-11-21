//! Smaller tables kept as JSON until the calc port needs them: they get strict types when first
//! used (enchantments, essences, cluster jewels, pantheons, costs, bosses, rares, misc, map mods).

use serde_json::Value as Json;

use crate::{DataError, parse_json};

/// Files (relative to the data dir) loaded by [`parse_table`] / [`load_table`].
pub const JSON_TABLES: &[&str] = &[
    "enchantments.json",
    "essences.json",
    "cluster_jewels.json",
    "pantheons.json",
    "costs.json",
    "bosses.json",
    "rares.json",
    "misc.json",
    "mods/map.json",
];

/// Parses one of [`JSON_TABLES`]; `file` names it in errors.
pub fn parse_table(file: &str, json: &str) -> Result<Json, DataError> {
    parse_json(file, json)
}

#[cfg(feature = "fs")]
pub fn load_table(data_dir: &std::path::Path, file: &str) -> Result<Json, DataError> {
    parse_table(file, &crate::read_file(data_dir, file)?)
}
