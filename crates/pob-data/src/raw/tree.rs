//! Types for `data/poe1/tree/<version>/tree.json` and `sprites.json`.
//!
//! The *passive tree* is the big skill web a character spends points on. [`RawTree`] is one
//! version of it: classes, groups of nodes, and the nodes themselves ([`RawTreeNode`]).
//!
//! This is the file exactly as Path of Building ships it. PoB then filters it while loading: it
//! removes the nodes (and groups) of the old alternate ascendancies (Warden, Warlock,
//! Primalist), and the `root` node. The tree model in `pob-tree` must apply the same filters.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{DataError, parse_json};

/// Tree versions exported to `data/poe1/tree/`.
pub const TREE_VERSIONS: &[&str] = &["3_28", "3_29", "3_30"];

/// The folder with the pictures of passives that timeless jewels change, next to the tree
/// versions' folders and laid out like them (`data/poe1/tree/`, `assets/tree/`).
pub const LEGION_ART: &str = "legion";

/// Pictures the tree view uses for jewels, the same in every tree version (`assets/tree/jewels/`,
/// each a `.png` with PoB's name): the thin and the shaded rings, the timeless jewels' circles, and
/// the jewels in their sockets.
pub const JEWEL_PICTURES: &[&str] = &[
    "ring",
    "ShadedOuterRing",
    "ShadedOuterRingFlipped",
    "ShadedInnerRing",
    "ShadedInnerRingFlipped",
    "PassiveSkillScreenEternalEmpireJewelCircle1",
    "PassiveSkillScreenEternalEmpireJewelCircle2",
    "PassiveSkillScreenKalguuranJewelCircle1",
    "PassiveSkillScreenKalguuranJewelCircle2",
    "PassiveSkillScreenKaruiJewelCircle1",
    "PassiveSkillScreenKaruiJewelCircle2",
    "PassiveSkillScreenMarakethJewelCircle1",
    "PassiveSkillScreenMarakethJewelCircle2",
    "PassiveSkillScreenTemplarJewelCircle1",
    "PassiveSkillScreenTemplarJewelCircle2",
    "PassiveSkillScreenVaalJewelCircle1",
    "PassiveSkillScreenVaalJewelCircle2",
    "CharmSocketActiveDex",
    "CharmSocketActiveInt",
    "CharmSocketActiveStr",
    "JewelSocketActiveAbyss",
    "JewelSocketActiveAbyssAlt",
    "JewelSocketActiveAltBlue",
    "JewelSocketActiveAltPurple",
    "JewelSocketActiveAltRed",
    "JewelSocketActiveBlightCore",
    "JewelSocketActiveBlue",
    "JewelSocketActiveBlueAlt",
    "JewelSocketActiveGreen",
    "JewelSocketActiveGreenAlt",
    "JewelSocketActiveLegion",
    "JewelSocketActiveLegionAlt",
    "JewelSocketActivePrismatic",
    "JewelSocketActivePrismaticAlt",
    "JewelSocketActiveRed",
    "JewelSocketActiveRedAlt",
];

/// Every other tree version PoB supports, xz-compressed, one `{"version", "tree"}` JSON
/// object per line (see `GameData::old_tree`).
pub const OLD_TREES_FILE: &str = "tree/old_trees.jsonl.xz";

/// A passive tree version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawTree {
    /// Tree name, e.g. "Default" (absent before game version 3.16).
    #[serde(default)]
    pub tree: String,
    /// A Ruthless-mode tree (some older versions say so).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruthless: Option<bool>,
    pub classes: Vec<RawTreeClass>,
    /// Bloodline / alternate ascendancies (trees from game version 3.25 on).
    // `rename_all = "camelCase"` would expect `alternateAscendancies`, but this JSON key is
    // snake_case, so `rename` sets it back. The same goes for `min_x` and friends below.
    #[serde(default, rename = "alternate_ascendancies")]
    pub alternate_ascendancies: Vec<RawAscendancy>,
    /// Layout constants: orbit radii, skills per orbit, class ids, attribute ids.
    pub constants: BTreeMap<String, Json>,
    /// Groups keyed by group id.
    pub groups: BTreeMap<String, RawTreeGroup>,
    /// Nodes keyed by node id (`"root"` is a fake node that PoB removes).
    pub nodes: BTreeMap<String, RawTreeNode>,
    /// Node ids of jewel sockets, in socket order.
    pub jewel_slots: Vec<u32>,
    /// Passive and ascendancy point totals (absent before game version 3.17).
    #[serde(default)]
    pub points: RawTreePoints,
    /// Bounding box of the whole tree, in tree coordinates.
    #[serde(rename = "min_x")]
    pub min_x: f64,
    #[serde(rename = "min_y")]
    pub min_y: f64,
    #[serde(rename = "max_x")]
    pub max_x: f64,
    #[serde(rename = "max_y")]
    pub max_y: f64,
}

/// A character class, with its starting attributes and ascendancies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawTreeClass {
    pub name: String,
    #[serde(rename = "base_str")]
    pub base_str: u32,
    #[serde(rename = "base_dex")]
    pub base_dex: u32,
    #[serde(rename = "base_int")]
    pub base_int: u32,
    #[serde(default)]
    pub ascendancies: Vec<RawAscendancy>,
}

/// An ascendancy: a sub-class with its own small tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawAscendancy {
    pub id: String,
    pub name: String,
    pub flavour_text: Option<String>,
    pub flavour_text_colour: Option<String>,
    pub flavour_text_rect: Option<BTreeMap<String, f64>>,
}

/// How many passive and ascendancy points a character can spend.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawTreePoints {
    pub total_points: u32,
    pub ascendancy_points: u32,
}

/// A group: a cluster of nodes arranged in circles (orbits) around one centre point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawTreeGroup {
    pub x: f64,
    pub y: f64,
    /// Orbit indices used by nodes in this group.
    #[serde(default)]
    pub orbits: Vec<u32>,
    /// Node ids in this group, as strings. A few PoB files write a number instead, so a custom
    /// deserializer accepts both (see docs/upstream-quirks.md, Q8).
    #[serde(default, deserialize_with = "crate::serde_util::id_list")]
    pub nodes: Vec<String>,
    pub is_proxy: Option<bool>,
    pub background: Option<BTreeMap<String, Json>>,
}

/// A passive tree node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawTreeNode {
    /// Node id (same as the map key, except for `root`).
    pub skill: Option<u32>,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub group: Option<u32>,
    pub orbit: Option<u32>,
    pub orbit_index: Option<u32>,
    /// Stat lines granted by the node (turned into mods by the mod parser).
    #[serde(default)]
    pub stats: Vec<String>,
    #[serde(default)]
    pub reminder_text: Vec<String>,
    #[serde(default)]
    pub flavour_text: Vec<String>,
    /// Ids of connected nodes. `in` is a Rust keyword, so the field is renamed.
    #[serde(default, rename = "in")]
    pub in_nodes: Vec<String>,
    #[serde(default)]
    pub out: Vec<String>,
    pub is_notable: Option<bool>,
    pub is_keystone: Option<bool>,
    pub is_mastery: Option<bool>,
    pub is_jewel_socket: Option<bool>,
    pub is_ascendancy_start: Option<bool>,
    pub is_multiple_choice: Option<bool>,
    pub is_multiple_choice_option: Option<bool>,
    pub is_blighted: Option<bool>,
    pub is_bloodline: Option<bool>,
    pub is_proxy: Option<bool>,
    pub ascendancy_name: Option<String>,
    /// Class index for class start nodes.
    pub class_start_index: Option<u32>,
    pub granted_strength: Option<u32>,
    pub granted_dexterity: Option<u32>,
    pub granted_intelligence: Option<u32>,
    pub granted_passive_points: Option<u32>,
    #[serde(default)]
    pub mastery_effects: Vec<RawMasteryEffect>,
    pub expansion_jewel: Option<RawExpansionJewel>,
    /// Blight anointment recipe (oil names).
    #[serde(default)]
    pub recipe: Vec<String>,
    pub proxy_key: Option<String>,
    pub active_icon: Option<String>,
    pub inactive_icon: Option<String>,
    pub active_effect_image: Option<String>,
}

/// One effect a mastery node can be set to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RawMasteryEffect {
    pub effect: u32,
    pub stats: Vec<String>,
    #[serde(default)]
    pub reminder_text: Vec<String>,
}

/// Cluster jewel socket info.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawExpansionJewel {
    pub size: u32,
    pub index: u32,
    pub proxy: String,
    pub parent: Option<String>,
}

/// Parses the text of one tree version's `tree.json`; `version` is e.g. `"3_30"`.
pub fn parse_tree(version: &str, json: &str) -> Result<RawTree, DataError> {
    parse_json(&format!("tree/{version}/tree.json"), json)
}

/// Parses sprite sheet metadata for the GUI (kept as untyped JSON until the GUI needs it).
pub fn parse_tree_sprites(version: &str, json: &str) -> Result<Json, DataError> {
    parse_json(&format!("tree/{version}/sprites.json"), json)
}

/// Loads `tree/<version>/tree.json` from a data directory.
#[cfg(feature = "fs")]
pub fn load_tree(data_dir: &std::path::Path, version: &str) -> Result<RawTree, DataError> {
    parse_tree(version, &crate::read_file(data_dir, &format!("tree/{version}/tree.json"))?)
}

/// Loads `tree/<version>/sprites.json` from a data directory.
#[cfg(feature = "fs")]
pub fn load_tree_sprites(data_dir: &std::path::Path, version: &str) -> Result<Json, DataError> {
    parse_tree_sprites(
        version,
        &crate::read_file(data_dir, &format!("tree/{version}/sprites.json"))?,
    )
}
