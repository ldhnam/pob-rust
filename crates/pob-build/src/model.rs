//! The whole build as Path of Building holds it after loading a build file.
//!
//! [`load_build`] reads every section PoB's loaders read, the way they read it:
//! - `<Build>`: level, bandit, pantheons, main socket group, spectres, timeless jewel search
//!   settings (PoB's `buildMode:Load`).
//! - `<Tree>`: every passive tree spec (`TreeTab:Load`, `PassiveSpec:Load`), including jewel
//!   sockets, tattoo overrides and cluster jewel subgraphs (`PassiveSpec:PostLoad`).
//! - `<Items>`: every item, fully parsed by `pob-items`, and every item set (`ItemsTab:Load`).
//! - `<Skills>`: every skill set, with each gem matched to game data (`SkillsTab:Load`).
//! - `<Config>`: every config set's inputs, placeholders and custom mods (`ConfigTab:Load`).
//! - `<Notes>`.
//!
//! Like PoB, sections load in file order except `<Tree>`, which loads last because tree
//! allocation depends on the socketed jewels.
//!
//! Not here yet: what PoB's config tab fills in from its option defaults (see `TASKS.md`, the
//! config options task) and changes made by the calculations (such as socket groups for
//! skills granted by items).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use pob_data::GameData;
use pob_data::raw::RawTree;
use pob_items::item::RollRange;
use pob_items::{ItemData, ParsedItem, escape_ggg_string, parse_item_onto, sanitise_text};
use pob_skills::{GemInstance, ProcessedGem, SkillData, process_gem};
use pob_tree::{ClusterJewelData, ClusterJewels, PassiveSpec, RadiusJewel, TreeGraph};
use serde_json::Value;

use crate::BuildError;
use crate::xml::{self, Element, Node};

/// Game data a build loads against, prepared once and shared between loads.
pub struct LoadContext<'a> {
    pub game: &'a GameData,
    pub items: ItemData,
    pub skills: SkillData,
    /// Passive trees by version (`3_30`, ...), built the first time a version is needed (see
    /// [`LoadContext::tree`]). `Mutex` lets several threads share the context.
    trees: Mutex<BTreeMap<String, Arc<TreeData>>>,
    /// The old tree bundle, unpacked on first use.
    old_trees: OnceLock<String>,
    pub clusters: ClusterJewels,
    /// The newest tree version (PoB's `latestTreeVersion`), used when a spec names none.
    pub latest_tree: String,
    /// The config tab's options, in PoB's order.
    pub config_options: Vec<ConfigOption>,
}

/// One passive tree version: the raw data and the graph built from it.
pub struct TreeData {
    pub raw: RawTree,
    pub graph: TreeGraph,
    /// The tree's jewel sockets, in order (`sockets::tree_sockets`).
    pub sockets: Vec<u32>,
    node_stats: pob_tree::NodeStatsTable,
    conquered: Recent<Conquered>,
    clusters: Recent<ClusterGraph>,
    keystones: OnceLock<Arc<Keystones>>,
}

/// A few results worked out before, newest last, by what they depend on.
#[derive(Debug)]
struct Recent<T>(Mutex<Vec<(String, Arc<T>)>>);

impl<T> Recent<T> {
    fn new() -> Self {
        Recent(Mutex::new(Vec::new()))
    }

    /// The result kept under `key`, or else what `make` gives.
    fn get(&self, key: String, make: impl FnOnce() -> T) -> Arc<T> {
        let list = || self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, found)) = list().iter().find(|(k, _)| *k == key) {
            return Arc::clone(found);
        }
        // Not locked while working it out, so other threads aren't held up.
        let made = Arc::new(make());
        let mut list = list();
        if list.len() >= 16 {
            list.remove(0);
        }
        list.push((key, Arc::clone(&made)));
        made
    }
}

/// Keystones by name, with their mods (PoB's `tree.keystoneMap`).
pub type Keystones = BTreeMap<String, Vec<pob_mods::Mod>>;

/// A tree with the passives that a build's cluster jewels and Putrid Seed add.
#[derive(Debug)]
pub struct ClusterGraph {
    pub graph: TreeGraph,
    /// The added passives' stats, by node id.
    pub stats: BTreeMap<u32, pob_tree::stats::NodeStats>,
}

/// The passives timeless jewels change, by node id.
pub type Conquered = BTreeMap<u32, pob_tree::timeless::NodeState>;

impl TreeData {
    pub fn new(raw: RawTree) -> TreeData {
        TreeData {
            sockets: crate::sockets::tree_sockets(&raw),
            graph: TreeGraph::from_raw(&raw),
            node_stats: pob_tree::NodeStatsTable::new(&raw),
            raw,
            conquered: Recent::new(),
            clusters: Recent::new(),
            keystones: OnceLock::new(),
        }
    }

    /// The passives a build's timeless jewels change, worked out by `make` unless a recent call
    /// had the same `key`. (Node power calculates the same tree a thousand times over, and
    /// parsing the passives' new lines would take most of that time.)
    pub fn conquered(&self, key: String, make: impl FnOnce() -> Conquered) -> Arc<Conquered> {
        self.conquered.get(key, make)
    }

    /// The tree with the passives these jewels add (each in an allocated socket), kept like
    /// [`TreeData::conquered`]; `None` when they add none.
    pub fn cluster_graph(
        &self,
        defs: &ClusterJewels,
        jewels: &BTreeMap<u32, ClusterJewelData>,
    ) -> Option<Arc<ClusterGraph>> {
        if jewels.is_empty() {
            return None;
        }
        let made = self.clusters.get(format!("{jewels:?}"), || {
            let sockets = jewels.keys().copied().collect();
            let rings = pob_tree::build_subgraphs(&self.raw, defs, &sockets, &[], jewels);
            let stats = rings.iter().flat_map(|r| &r.nodes).map(|n| (n.id, n.mods.clone()));
            ClusterGraph { stats: stats.collect(), graph: self.graph.with_subgraphs(&rings) }
        });
        (!made.stats.is_empty()).then_some(made)
    }

    /// The tree's keystones, worked out by `make` the first time.
    pub fn keystones(&self, make: impl FnOnce() -> Keystones) -> Arc<Keystones> {
        Arc::clone(self.keystones.get_or_init(|| Arc::new(make())))
    }

    /// A node's parsed stats (PoB's `node.modList` and `node.keystoneMod`), if it has stat lines.
    pub fn node_stats(&self, id: u32) -> Option<&pob_tree::NodeStats> {
        self.node_stats.get(&self.raw, id)
    }
}

/// One config tab option (from PoB's `ConfigOptions.lua`, without its functions).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigOption {
    /// Position in PoB's option list (1-based, section headings included).
    pub position: usize,
    pub var: String,
    /// `check`, `count`, `integer`, `countAllowZero`, `float`, `list` or `text`.
    pub kind: String,
    pub default_state: Option<ConfigValue>,
    /// 1-based index into `list` of the default choice.
    pub default_index: Option<usize>,
    pub default_placeholder: Option<ConfigValue>,
    /// A list option's choices (their values).
    pub list: Vec<ConfigValue>,
    /// The option turns its value into mods (an `apply` function in PoB).
    pub has_apply: bool,
}

impl ConfigValue {
    fn from_json(v: &Value) -> Option<ConfigValue> {
        match v {
            Value::Bool(b) => Some(ConfigValue::Bool(*b)),
            Value::Number(n) => n.as_f64().map(ConfigValue::Number),
            Value::String(s) => Some(ConfigValue::String(s.clone())),
            _ => None,
        }
    }
}

/// Reads `config_options.json` (entries without a `var` are section headings).
fn config_options(json: Option<&Value>) -> Vec<ConfigOption> {
    let entries = json.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            Some(ConfigOption {
                position: i + 1,
                var: e.get("var")?.as_str()?.to_string(),
                kind: e.get("type").and_then(Value::as_str).unwrap_or_default().to_string(),
                default_state: e.get("defaultState").and_then(ConfigValue::from_json),
                default_index: e.get("defaultIndex").and_then(Value::as_u64).map(|i| i as usize),
                default_placeholder: e
                    .get("defaultPlaceholderState")
                    .and_then(ConfigValue::from_json),
                list: e
                    .get("list")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|i| i.get("val").and_then(ConfigValue::from_json))
                    .collect(),
                has_apply: e.get("hasApply") == Some(&Value::Bool(true)),
            })
        })
        .collect()
}

impl LoadContext<'_> {
    /// A new config set with every option's default, like PoB's `NewConfigSet`. Options are
    /// applied in order, so a later option with the same name wins (and one without a default
    /// clears it).
    pub fn new_config_set(&self, title: Option<&str>) -> ConfigSet {
        let mut set = ConfigSet {
            title: title.map(String::from),
            custom_mods: vec![CustomModBlock::first("")],
            ..ConfigSet::default()
        };
        for o in &self.config_options {
            let input = match o.default_index {
                Some(i) => o.list.get(i.wrapping_sub(1)).cloned(),
                None => o.default_state.clone(),
            };
            match input {
                Some(v) => set.input.insert(o.var.clone(), v),
                None => set.input.remove(&o.var),
            };
            match &o.default_placeholder {
                Some(v) => set.placeholder.insert(o.var.clone(), v.clone()),
                None => set.placeholder.remove(&o.var),
            };
        }
        set
    }

    /// An option's default value for saving (PoB's `defaultState` table): its `defaultState`,
    /// or the empty value of its type, or a list's default choice. The last option with the
    /// name wins.
    pub fn config_default(&self, var: &str) -> Option<ConfigValue> {
        let o = self.config_options.iter().rev().find(|o| o.var == var)?;
        match o.kind.as_str() {
            "check" => Some(o.default_state.clone().unwrap_or(ConfigValue::Bool(false))),
            "count" | "integer" | "countAllowZero" | "float" => {
                Some(o.default_state.clone().unwrap_or(ConfigValue::Number(0.0)))
            }
            "list" => o.list.get(o.default_index.unwrap_or(1).wrapping_sub(1)).cloned(),
            "text" => Some(o.default_state.clone().unwrap_or(ConfigValue::String(String::new()))),
            _ => o.default_state.clone(),
        }
    }

    /// A new build's config tab: one set called "Default".
    pub fn default_config(&self) -> ConfigSection {
        ConfigSection {
            // PoB's config tab makes its first set without a title.
            sets: BTreeMap::from([(1, self.new_config_set(None))]),
            order: BTreeMap::from([(1, 1)]),
            active_config_set: 1,
        }
    }
}

impl<'a> LoadContext<'a> {
    pub fn new(game: &'a GameData) -> LoadContext<'a> {
        // Versions look like `3_30`; compare them as numbers so `3_9` sorts before `3_10`.
        let latest_tree = game
            .trees
            .keys()
            .max_by_key(|v| v.split('_').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>())
            .cloned()
            .unwrap_or_default();
        LoadContext {
            game,
            items: ItemData::from_game_data(game),
            skills: SkillData::from_game_data(game),
            trees: Mutex::new(BTreeMap::new()),
            old_trees: OnceLock::new(),
            clusters: ClusterJewels::from_json(&game.tables["cluster_jewels.json"]),
            latest_tree,
            config_options: config_options(game.tables.get("config_options.json")),
        }
    }

    fn old_trees_text(&self) -> &str {
        self.old_trees.get_or_init(|| self.game.old_trees_text())
    }

    /// Whether this tree version can be loaded (shipped as plain JSON or in the old tree
    /// bundle).
    pub fn has_tree(&self, version: &str) -> bool {
        self.game.trees.contains_key(version)
            || pob_data::old_tree_versions_in(self.old_trees_text()).iter().any(|v| v == version)
    }

    /// A tree version, built on first use. `None` if the version is unknown or its data can't
    /// be read (the oldest versions, before game version 3.10, use a layout not supported yet).
    pub fn tree(&self, version: &str) -> Option<Arc<TreeData>> {
        // A poisoned lock (a panic while holding it) still holds a usable map.
        let mut cache = self.trees.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = cache.get(version) {
            return Some(t.clone());
        }
        let raw = match self.game.trees.get(version) {
            Some(raw) => raw.clone(),
            None => pob_data::old_tree_in(self.old_trees_text(), version)?.ok()?,
        };
        let data = Arc::new(TreeData::new(raw));
        cache.insert(version.to_string(), data.clone());
        Some(data)
    }
}

/// A loaded build.
#[derive(Debug, Clone, Default)]
pub struct Build {
    /// PoB's `targetVersion`: always `3_0` once loaded (see `converted_from`).
    pub target_version: String,
    /// The game version an old build was made for (`2_6` when the file doesn't say). PoB asks
    /// whether to convert such a build and loads it only if the user agrees; we load it as
    /// converted and keep the old version here so the app can say so.
    pub converted_from: Option<String>,
    /// The tab the build was saved on (`TREE` when the file doesn't say).
    pub view_mode: String,
    pub level: u32,
    pub level_auto_mode: bool,
    pub bandit: String,
    pub pantheon_major_god: String,
    pub pantheon_minor_god: String,
    /// 1-based index of the main socket group.
    pub main_socket_group: usize,
    /// Spectre monster ids, in file order (unknown ids are dropped).
    pub spectres: Vec<String>,
    pub timeless: TimelessData,
    pub tree: TreeSection,
    pub items: ItemsSection,
    pub skills: SkillsSection,
    pub config: ConfigSection,
    pub notes: String,
    /// What the active config set's options add (PoB's `configTab.modList` and
    /// `enemyModList`), from the config pass run at the end of loading.
    pub config_mods: crate::config_mods::ConfigPass,
    /// Sections kept as they were in the file because nothing here models them yet: `<Calcs>`,
    /// `<Import>`, `<Party>` and `<TreeView>` (GUI state, party members).
    pub kept_sections: Vec<Element>,
}

/// Caps on what one build may hold, far above real builds (PoB itself has none). They keep a
/// crafted file from making the loader do unbounded work; see docs/10-security.md §2.1.
pub mod limits {
    /// Tree specs.
    pub const SPECS: usize = 256;
    /// Items.
    pub const ITEMS: usize = 5_000;
    /// Item sets, skill sets and config sets (each).
    pub const SETS: usize = 256;
    /// Socket groups in one skill set.
    pub const GROUPS: usize = 1_000;
    /// Gems in one socket group.
    pub const GEMS: usize = 64;
    /// Inputs plus placeholders in one config set.
    pub const CONFIG_VALUES: usize = 5_000;
    /// Characters in a gem name looked up by name.
    pub const GEM_NAME: usize = 128;
}

/// Errors with [`BuildError::TooMany`] when `n` is over `max`.
pub(crate) fn cap(n: usize, max: usize, what: &'static str) -> Result<(), BuildError> {
    if n > max { Err(BuildError::TooMany(what)) } else { Ok(()) }
}

/// Checks the [`limits`] before loading anything.
fn check_limits(root: &Element) -> Result<(), BuildError> {
    let count = |e: &Element, name: &str| e.elements().filter(|c| c.name == name).count();
    let mut specs = count(root, "Spec");
    for section in root.elements() {
        match section.name.as_str() {
            "Tree" => specs += count(section, "Spec"),
            "Items" => {
                cap(count(section, "Item"), limits::ITEMS, "items")?;
                cap(count(section, "ItemSet"), limits::SETS, "item sets")?;
                for item in section.elements().filter(|e| e.name == "Item") {
                    for t in texts(item) {
                        pob_items::check_item_text(&t)
                            .map_err(|_| BuildError::TooMany("lines or bytes in an item"))?;
                    }
                }
            }
            "Skills" => {
                cap(count(section, "SkillSet"), limits::SETS, "skill sets")?;
                cap(count(section, "Skill"), limits::GROUPS, "socket groups")?;
                let sets = section.elements().filter(|e| e.name == "SkillSet");
                for set in std::iter::once(section).chain(sets) {
                    cap(count(set, "Skill"), limits::GROUPS, "socket groups")?;
                    for group in set.elements().filter(|e| e.name == "Skill") {
                        cap(group.elements().count(), limits::GEMS, "gems in a group")?;
                        for gem in group.elements() {
                            let len = gem.attr("nameSpec").map_or(0, |n| n.chars().count());
                            cap(len, limits::GEM_NAME, "characters in a gem name")?;
                        }
                    }
                }
            }
            "Config" => {
                cap(count(section, "ConfigSet"), limits::SETS, "config sets")?;
                cap(section.elements().count(), limits::CONFIG_VALUES, "config values")?;
                for set in section.elements().filter(|e| e.name == "ConfigSet") {
                    cap(set.elements().count(), limits::CONFIG_VALUES, "config values")?;
                }
            }
            _ => {}
        }
    }
    cap(specs, limits::SPECS, "tree specs")
}

/// The game version builds target today (PoB's `liveTargetVersion`).
pub const LIVE_TARGET_VERSION: &str = "3_0";
/// The version PoB assumes for files that don't say (`legacyTargetVersion`).
pub const LEGACY_TARGET_VERSION: &str = "2_6";

/// The tree version PoB gives specs that don't name one (`defaultTreeVersion`: the version
/// that introduced several specs per build). Our game data may not include it.
pub const DEFAULT_TREE_VERSION: &str = "3_6";

/// Sections [`Build::kept_sections`] holds.
pub const KEPT_SECTIONS: &[&str] = &["Calcs", "Import", "Party", "TreeView"];

/// The timeless jewel search settings (`<TimelessData>`). Fields a new build leaves unset are
/// `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelessData {
    pub jewel_type_id: Option<f64>,
    pub conqueror_type_id: Option<f64>,
    pub devotion_variant1: f64,
    pub devotion_variant2: f64,
    pub jewel_socket_id: Option<f64>,
    pub fallback_weight_mode_idx: Option<f64>,
    pub socket_filter: Option<bool>,
    pub socket_allocate: Option<bool>,
    pub socket_filter_distance: Option<f64>,
    pub search_list: Option<String>,
    pub search_list_fallback: Option<String>,
}

impl Default for TimelessData {
    /// A new build's settings (PoB's `buildMode:Init`).
    fn default() -> Self {
        TimelessData {
            jewel_type_id: None,
            conqueror_type_id: None,
            devotion_variant1: 1.0,
            devotion_variant2: 1.0,
            jewel_socket_id: None,
            fallback_weight_mode_idx: None,
            socket_filter: None,
            socket_allocate: None,
            socket_filter_distance: None,
            search_list: Some(String::new()),
            search_list_fallback: Some(String::new()),
        }
    }
}

impl TimelessData {
    /// Reads a build file's `<TimelessData>`.
    pub(crate) fn read(e: &crate::xml::Element) -> TimelessData {
        let num = |k: &str| tonumber(e.attr(k));
        TimelessData {
            jewel_type_id: num("jewelTypeId"),
            conqueror_type_id: num("conquerorTypeId"),
            devotion_variant1: num("devotionVariant1").unwrap_or(1.0),
            devotion_variant2: num("devotionVariant2").unwrap_or(1.0),
            jewel_socket_id: num("jewelSocketId"),
            fallback_weight_mode_idx: num("fallbackWeightModeIdx"),
            socket_filter: Some(e.attr("socketFilter") == Some("true")),
            socket_allocate: Some(e.attr("socketAllocate") == Some("true")),
            socket_filter_distance: Some(num("socketFilterDistance").unwrap_or(0.0)),
            search_list: e.attr("searchList").map(String::from),
            search_list_fallback: e.attr("searchListFallback").map(String::from),
        }
    }
}

/// `<Tree>`: the passive tree specs.
#[derive(Debug, Clone, Default)]
pub struct TreeSection {
    /// 1-based index into `specs`.
    pub active_spec: usize,
    pub specs: Vec<Spec>,
}

/// One passive tree spec.
#[derive(Debug, Clone, Default)]
pub struct Spec {
    pub title: Option<String>,
    pub tree_version: String,
    pub spec: PassiveSpec,
    /// Jewel item id in each socket (sockets saved with item 0 are left out, like PoB).
    pub jewels: BTreeMap<u32, u32>,
    /// Tattoos by node id, as the tattoo's name. Unknown tattoos are dropped.
    pub overrides: BTreeMap<u32, String>,
    /// How cluster jewel node ids are numbered; always 2 once loaded.
    pub cluster_hash_format_version: u32,
    /// The spec never chose a bloodline: it had neither a node list nor a tree link, so PoB
    /// leaves `curSecondaryAscendClassId` unset (and saves it as `"nil"`).
    pub secondary_ascend_unset: bool,
}

/// `<Items>`: the items and item sets.
#[derive(Debug, Clone, Default)]
pub struct ItemsSection {
    /// Items by id.
    pub items: BTreeMap<u32, ParsedItem>,
    /// Item ids in file order. A repeated id appears twice, like PoB's `itemOrderList`.
    pub order: Vec<u32>,
    pub item_sets: Vec<ItemSetData>,
    pub active_item_set: u32,
    pub show_stat_differences: bool,
    /// Trade search stat weights. `None` for a new build; a loaded `<Items>` section starts an
    /// empty list (the weights themselves aren't read yet).
    pub trade_search_weights: Option<Vec<String>>,
}

/// The title PoB gives an item set that has none (a new build's set, or a saved set without a
/// `title`).
pub const DEFAULT_ITEM_SET_TITLE: &str = "Default";

/// One item set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemSetData {
    pub id: u32,
    pub title: Option<String>,
    /// `None` only for the set a new build starts with.
    pub use_second_weapon_set: Option<bool>,
    /// Slots by name. Only PoB's known slot names are kept.
    pub slots: BTreeMap<String, SlotData>,
    /// Trade links saved for jewel sockets, by socket node id.
    pub socket_urls: BTreeMap<u32, String>,
}

/// An item set's slot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotData {
    pub item_id: u32,
    /// Flasks and tinctures: switched on.
    pub active: bool,
    pub pb_url: String,
}

/// `<Skills>`: the skill sets and the skills tab options.
#[derive(Debug, Clone)]
pub struct SkillsSection {
    pub sets: Vec<SkillSetData>,
    pub active_skill_set: u32,
    /// `normalMaximum`, `corruptedMaximum`, `awakenedMaximum`, `characterLevel` or `levelOne`.
    pub default_gem_level: String,
    /// `None` until a `<Skills>` section sets it (PoB starts from a user setting).
    pub default_gem_quality: Option<u32>,
    pub sort_gems_by_dps: bool,
    pub sort_gems_by_dps_field: String,
    pub show_support_gem_types: String,
    pub show_legacy_gems: bool,
}

impl Default for SkillsSection {
    /// A new build's skills tab: one empty skill set.
    fn default() -> Self {
        SkillsSection {
            sets: vec![SkillSetData { id: 1, ..SkillSetData::default() }],
            active_skill_set: 1,
            default_gem_level: "normalMaximum".into(),
            default_gem_quality: None,
            sort_gems_by_dps: true,
            sort_gems_by_dps_field: "CombinedDPS".into(),
            show_support_gem_types: "ALL".into(),
            show_legacy_gems: false,
        }
    }
}

/// One skill set.
#[derive(Debug, Clone, Default)]
pub struct SkillSetData {
    pub id: u32,
    pub title: Option<String>,
    pub groups: Vec<Group>,
}

/// A socket group (`<Skill>`).
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub enabled: bool,
    /// `None` when the file doesn't say (PoB then saves `"nil"`).
    pub include_in_full_dps: Option<bool>,
    pub group_count: Option<f64>,
    pub label: Option<String>,
    pub slot: Option<String>,
    /// Where a granted skill comes from, e.g. `Item:3:Bramblejack` or `Tree:55509`.
    pub source: Option<String>,
    pub main_active_skill: usize,
    pub main_active_skill_calcs: usize,
    /// The support an item's "socketed gems are supported by" applies (needs `slot`).
    pub imbued_support: Option<String>,
    pub gems: Vec<Gem>,
}

/// A gem in a socket group, after PoB's gem processing.
#[derive(Debug, Clone, Default)]
pub struct Gem {
    pub name_spec: String,
    pub gem_id: Option<String>,
    pub skill_id: Option<String>,
    pub level: u32,
    pub quality: Option<f64>,
    pub enabled: bool,
    pub enable_global1: bool,
    pub enable_global2: bool,
    pub count: f64,
    /// Skill part, stage, mine and minion choices for the sidebar and the calcs tab.
    pub skill_part: Option<f64>,
    pub skill_part_calcs: Option<f64>,
    pub skill_stage_count: Option<f64>,
    pub skill_stage_count_calcs: Option<f64>,
    pub skill_mine_count: Option<f64>,
    pub skill_mine_count_calcs: Option<f64>,
    pub skill_minion: Option<String>,
    pub skill_minion_calcs: Option<String>,
    pub skill_minion_item_set: Option<f64>,
    pub skill_minion_item_set_calcs: Option<f64>,
    pub skill_minion_skill: Option<f64>,
    pub skill_minion_skill_calcs: Option<f64>,
    /// Why the gem couldn't be matched to game data.
    pub err_msg: Option<String>,
    /// PoB's colour code for the gem's name.
    pub color: String,
    pub req_level: Option<u32>,
    pub req_str: Option<u32>,
    pub req_dex: Option<u32>,
    pub req_int: Option<u32>,
}

impl Gem {
    /// A gem matched to game data, switched on and with nothing else chosen yet.
    pub(crate) fn from_processed(p: ProcessedGem) -> Gem {
        Gem {
            name_spec: p.name_spec,
            gem_id: p.gem_id,
            skill_id: p.skill_id,
            level: p.level,
            enabled: true,
            enable_global1: true,
            count: 1.0,
            err_msg: p.err_msg,
            color: p.color,
            req_level: p.req_level,
            req_str: p.req_str,
            req_dex: p.req_dex,
            req_int: p.req_int,
            ..Gem::default()
        }
    }
}

/// `<Config>`: the config sets.
#[derive(Debug, Clone)]
pub struct ConfigSection {
    pub sets: BTreeMap<u32, ConfigSet>,
    /// Set ids by position, like PoB's `configSetOrderList`. PoB numbers a `<ConfigSet>` by its
    /// position among the section's children, so the positions can have gaps.
    pub order: BTreeMap<usize, u32>,
    pub active_config_set: u32,
}

impl Default for ConfigSection {
    /// A new build's config tab: one set called "Default".
    fn default() -> Self {
        ConfigSection {
            sets: BTreeMap::from([(1, ConfigSet::new("Default"))]),
            order: BTreeMap::from([(1, 1)]),
            active_config_set: 1,
        }
    }
}

/// One config set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigSet {
    /// `None` only for the set a new build starts with.
    pub title: Option<String>,
    /// Option values by option name.
    pub input: BTreeMap<String, ConfigValue>,
    /// Suggested values shown greyed out, by option name.
    pub placeholder: BTreeMap<String, ConfigValue>,
    pub custom_mods: Vec<CustomModBlock>,
}

impl ConfigSet {
    fn new(title: &str) -> ConfigSet {
        ConfigSet { title: Some(title.to_string()), ..ConfigSet::default() }
    }
}

/// A config option value.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigValue {
    Number(f64),
    String(String),
    Bool(bool),
}

/// A block of custom modifier lines in the config tab.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CustomModBlock {
    pub title: String,
    pub enabled: bool,
    pub text: String,
}

impl CustomModBlock {
    /// The group every config set starts with.
    pub fn first(text: &str) -> CustomModBlock {
        CustomModBlock { title: "Default".into(), enabled: true, text: text.into() }
    }
}

/// Item slot names PoB knows (its items tab's slots, without jewel sockets).
pub fn item_slot_names() -> Vec<String> {
    let mut out = Vec::new();
    let base = [
        "Weapon 1",
        "Weapon 2",
        "Helmet",
        "Body Armour",
        "Gloves",
        "Boots",
        "Amulet",
        "Ring 1",
        "Ring 2",
        "Ring 3",
        "Belt",
        "Graft 1",
        "Graft 2",
        "Flask 1",
        "Flask 2",
        "Flask 3",
        "Flask 4",
        "Flask 5",
    ];
    let abyssal = ["Weapon 1", "Weapon 2", "Helmet", "Gloves", "Body Armour", "Boots", "Belt"];
    for name in base {
        out.push(name.to_string());
        if name.starts_with("Weapon") {
            out.push(format!("{name} Swap"));
            out.extend((1..=6).map(|i| format!("{name} Swap Abyssal Socket {i}")));
        }
        if abyssal.contains(&name) {
            out.extend((1..=6).map(|i| format!("{name} Abyssal Socket {i}")));
        }
    }
    out.extend(["Head", "Body", "Arm", "Leg"].map(String::from));
    out
}

/// Lua's `tonumber` on an attribute: decimal (with exponent) or `0x` hex, surrounding white
/// space allowed. `"nil"` and other text give `None`.
fn tonumber(s: Option<&str>) -> Option<f64> {
    let t = s?.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}');
    let (neg, body) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let n = if let Some(hex) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()? as f64
    } else {
        // Rust also accepts "inf" and "nan", which Lua doesn't.
        if !body.bytes().next().is_some_and(|b| b.is_ascii_digit() || b == b'.') {
            return None;
        }
        body.parse::<f64>().ok()?
    };
    Some(if neg { -n } else { n })
}

/// `tonumber` as a non-negative integer (fractions dropped).
fn to_u32(s: Option<&str>) -> Option<u32> {
    tonumber(s).filter(|n| *n >= 0.0).map(|n| n as u32)
}

/// The text pieces of an element as PoB's XML reader keeps them: trimmed, empty ones dropped.
fn texts(e: &Element) -> Vec<String> {
    e.children
        .iter()
        .filter_map(|c| match c {
            Node::Text(t) => {
                let t = t.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}');
                (!t.is_empty()).then(|| t.to_string())
            }
            Node::Element(_) => None,
        })
        .collect()
}

/// Loads a build file like PoB.
pub fn load_build(xml_text: &str, ctx: &LoadContext<'_>) -> Result<Build, BuildError> {
    let root = xml::parse(xml_text)?;
    if root.name != "PathOfBuilding" {
        return Err(BuildError::Missing("PathOfBuilding"));
    }
    let b = root.child("Build").ok_or(BuildError::Missing("Build"))?;
    check_limits(&root)?;
    let mut build = load_build_section(b, ctx);
    build.config = ctx.default_config();
    // Old files have these choices only here; a `<Config>` section replaces them.
    if let Some(set) = build.config.sets.get_mut(&1) {
        for (var, choice) in [
            ("bandit", &build.bandit),
            ("pantheonMajorGod", &build.pantheon_major_god),
            ("pantheonMinorGod", &build.pantheon_minor_god),
        ] {
            set.input.insert(var.into(), ConfigValue::String(choice.clone()));
        }
    }
    // A new build's items tab: an empty item set 1 named "Default".
    build.items = ItemsSection {
        item_sets: vec![ItemSetData {
            id: 1,
            title: Some(DEFAULT_ITEM_SET_TITLE.into()),
            ..ItemSetData::default()
        }],
        active_item_set: 1,
        show_stat_differences: true,
        ..ItemsSection::default()
    };
    let mut trees = Vec::new();
    for section in root.elements() {
        match section.name.as_str() {
            "Items" => build.items = load_items(section, ctx),
            "Skills" => build.skills = load_skills(section, ctx),
            "Config" => build.config = load_config(section, ctx)?,
            "Notes" => build.notes = texts(section).into_iter().next().unwrap_or_default(),
            // A lone `<Spec>` is an old single-spec build.
            "Tree" | "Spec" => trees.push(section),
            name if KEPT_SECTIONS.contains(&name) => build.kept_sections.push(section.clone()),
            _ => {}
        }
    }
    for section in trees {
        build.tree = load_tree(section, &build.items, ctx)?;
    }
    if build.tree.specs.is_empty() {
        build.tree = TreeSection { active_spec: 1, specs: vec![new_spec(&ctx.latest_tree, ctx)] };
    }
    // PoB's config tab builds its mod list when the active set is chosen.
    build.rebuild_config(ctx);
    Ok(build)
}

impl Build {
    /// Works out what the active config set's options add, after loading or after a change to
    /// them. The options may change the set's placeholders and inputs (boss presets), which
    /// are kept.
    pub fn rebuild_config(&mut self, ctx: &LoadContext<'_>) {
        self.rebuild_config_showing(None, ctx);
    }

    /// [`Self::rebuild_config`] with dropdowns that show other inputs than the set's (see
    /// [`crate::config_mods::build_mod_list`]).
    pub fn rebuild_config_showing(
        &mut self,
        shown: Option<&BTreeMap<String, ConfigValue>>,
        ctx: &LoadContext<'_>,
    ) {
        if let Some(set) = self.config.sets.get_mut(&self.config.active_config_set) {
            let pass = crate::config_mods::build_mod_list(set, shown, self.level, ctx);
            set.input = pass.input.clone();
            set.placeholder = pass.placeholder.clone();
            self.config_mods = pass;
        }
    }
}

/// `<Build>`: PoB's `buildMode:Load`.
fn load_build_section(b: &Element, ctx: &LoadContext<'_>) -> Build {
    let attr_or_none = |k: &str| b.attr(k).unwrap_or("None").to_string();
    let main = to_u32(b.attr("mainSkillIndex")).or_else(|| to_u32(b.attr("mainSocketGroup")));
    let mut build = Build {
        target_version: LIVE_TARGET_VERSION.to_string(),
        converted_from: Some(b.attr("targetVersion").unwrap_or(LEGACY_TARGET_VERSION))
            .filter(|v| *v != LIVE_TARGET_VERSION)
            .map(String::from),
        view_mode: b.attr("viewMode").unwrap_or("TREE").to_string(),
        level: to_u32(b.attr("level")).unwrap_or(1),
        level_auto_mode: b.attr("characterLevelAutoMode") == Some("true"),
        bandit: attr_or_none("bandit"),
        pantheon_major_god: attr_or_none("pantheonMajorGod"),
        pantheon_minor_god: attr_or_none("pantheonMinorGod"),
        main_socket_group: main.unwrap_or(1) as usize,
        ..Build::default()
    };
    for child in b.elements() {
        match child.name.as_str() {
            "Spectre" => {
                if let Some(id) = child.attr("id")
                    && (ctx.game.minions.contains_key(id) || ctx.game.spectres.contains_key(id))
                {
                    build.spectres.push(id.to_string());
                }
            }
            "TimelessData" => {
                build.timeless = TimelessData::read(child);
            }
            _ => {}
        }
    }
    build
}

/// A spec with only the class start allocated (PoB's `new("PassiveSpec")`).
fn new_spec(version: &str, ctx: &LoadContext<'_>) -> Spec {
    let spec = ctx.tree(version).map(|t| PassiveSpec::new(&t.graph, 0)).unwrap_or_default();
    Spec {
        tree_version: version.to_string(),
        spec,
        cluster_hash_format_version: 2,
        secondary_ascend_unset: true,
        ..Spec::default()
    }
}

/// `<Tree>` (or an old lone `<Spec>`): PoB's `TreeTab:Load` and `PassiveSpec:Load`, then the
/// cluster jewel subgraphs of `PassiveSpec:PostLoad`.
fn load_tree(
    section: &Element,
    items: &ItemsSection,
    ctx: &LoadContext<'_>,
) -> Result<TreeSection, BuildError> {
    if section.name == "Spec" {
        if !ctx.has_tree(DEFAULT_TREE_VERSION) {
            return Err(BuildError::UnknownTreeVersion(DEFAULT_TREE_VERSION.into()));
        }
        let spec = load_spec(section, DEFAULT_TREE_VERSION, items, ctx)?;
        return Ok(TreeSection { active_spec: 1, specs: vec![spec] });
    }
    let mut specs = Vec::new();
    for node in section.elements().filter(|e| e.name == "Spec") {
        let version = match node.attr("treeVersion") {
            Some(v) if !ctx.has_tree(v) => {
                return Err(BuildError::UnknownTreeVersion(v.to_string()));
            }
            Some(v) => v.to_string(),
            None if ctx.has_tree(DEFAULT_TREE_VERSION) => DEFAULT_TREE_VERSION.into(),
            None => return Err(BuildError::UnknownTreeVersion(DEFAULT_TREE_VERSION.into())),
        };
        specs.push(load_spec(node, &version, items, ctx)?);
    }
    if specs.is_empty() {
        specs.push(new_spec(&ctx.latest_tree, ctx));
    }
    let active = to_u32(section.attr("activeSpec")).unwrap_or(1) as usize;
    Ok(TreeSection { active_spec: active.min(specs.len()), specs })
}

/// What a socketed jewel does to tree allocation (Intuitive Leap and the like).
pub fn radius_jewel(item: &ParsedItem) -> RadiusJewel {
    let jd = item.mods.as_ref().and_then(|m| m.jewel_data.as_ref());
    let truthy = |k: &str| {
        jd.and_then(|j| j.values.get(k)).is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
    };
    RadiusJewel {
        radius: item.jewel_radius_index,
        intuitive_leap_like: truthy("intuitiveLeapLike"),
        keystone_only: truthy("intuitiveLeapKeystoneOnly"),
        impossible_escape_keystones: jd
            .map(|j| j.impossible_escape_keystones.keys().cloned().collect())
            .unwrap_or_default(),
        split_personality: item.title.as_deref() == Some("Split Personality"),
    }
}

/// The tree's view of a timeless jewel item in a socket, if it is one.
pub fn timeless_jewel(socket: u32, item: &ParsedItem) -> Option<pob_tree::timeless::TimelessJewel> {
    let value = item.mods.as_ref()?.jewel_data.as_ref()?.values.get("conqueredBy")?;
    Some(pob_tree::timeless::TimelessJewel {
        socket,
        radius: item.jewel_radius_index,
        by: serde_json::from_value(value.clone()).ok()?,
    })
}

/// The tree's view of a cluster jewel or Putrid Seed (its `jewelData`), if the item is one.
pub fn cluster_jewel_data(item: &ParsedItem) -> Option<ClusterJewelData> {
    let jd = item.mods.as_ref()?.jewel_data.as_ref()?;
    let v = &jd.values;
    if let Some(notables) = &jd.blightcore_notables {
        let names = notables.iter().filter_map(|n| match n {
            pob_mods::ListValue::Str(name) => Some(name.to_string()),
            _ => None,
        });
        let grows = Some(names.collect());
        return Some(ClusterJewelData { grows, valid: true, ..ClusterJewelData::default() });
    }
    if !item.is_cluster_jewel {
        return None;
    }
    let num = |k: &str| v.get(k).and_then(Value::as_f64).map(|n| n as u32);
    let truthy = |k: &str| v.get(k).is_some_and(|x| !x.is_null() && x != &Value::Bool(false));
    Some(ClusterJewelData {
        base: item.base_name.clone().unwrap_or_default(),
        keystone: v.get("clusterJewelKeystone").and_then(Value::as_str).map(String::from),
        notables: jd.cluster_jewel_notables.clone().unwrap_or_default(),
        skill: v.get("clusterJewelSkill").and_then(Value::as_str).map(String::from),
        socket_count: num("clusterJewelSocketCount"),
        socket_count_override: num("clusterJewelSocketCountOverride"),
        node_count: num("clusterJewelNodeCount"),
        nothingness_count: num("clusterJewelNothingnessCount"),
        added_mods: jd.cluster_jewel_added_mods.clone().unwrap_or_default(),
        inc_effect: v.get("clusterJewelIncEffect").and_then(Value::as_f64),
        grows: None,
        valid: truthy("clusterJewelValid"),
    })
}

/// A tattoo's identity in the tattoo data: name, icon and effect image.
pub(crate) fn tattoo_by_name<'g>(ctx: &'g LoadContext<'_>, dn: &str) -> Option<&'g Value> {
    ctx.game.tables.get("tattoo_passives.json")?.get(dn)
}

/// One `<Spec>`: PoB's `PassiveSpec:Load`.
fn load_spec(
    node: &Element,
    version: &str,
    items: &ItemsSection,
    ctx: &LoadContext<'_>,
) -> Result<Spec, BuildError> {
    let mut out = new_spec(version, ctx);
    out.title = node.attr("title").map(String::from);
    let Some(tree) = ctx.tree(version) else {
        return Err(BuildError::UnknownTreeVersion(version.to_string()));
    };
    let graph = &tree.graph;
    let mut url = None;
    for child in node.elements() {
        match child.name.as_str() {
            "URL" => match texts(child).into_iter().next() {
                Some(u) => url = Some(u),
                None => return Err(BuildError::Invalid("'URL' element missing content")),
            },
            "Sockets" => {
                for s in child.elements().filter(|e| e.name == "Socket") {
                    let node_id = to_u32(s.attr("nodeId"))
                        .ok_or(BuildError::Invalid("'Socket' element missing 'nodeId'"))?;
                    let item_id = tonumber(s.attr("itemId"))
                        .ok_or(BuildError::Invalid("'Socket' element missing 'itemId'"))?;
                    // Files saved badly have empty sockets with item 0; PoB skips them.
                    if item_id > 0.0 {
                        out.jewels.insert(node_id, item_id as u32);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(nodes_attr) = node.attr("nodes") {
        let class_id = to_u32(node.attr("classId"))
            .ok_or(BuildError::Invalid("'Spec' element missing 'classId'"))?;
        let ascend_id = to_u32(node.attr("ascendClassId"))
            .ok_or(BuildError::Invalid("'Spec' element missing 'ascendClassId'"))?;
        let secondary = to_u32(node.attr("secondaryAscendClassId")).unwrap_or(0);
        let nodes: Vec<u32> = nodes_attr
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect();
        let mut mastery = BTreeMap::new();
        let me = node.attr("masteryEffects").unwrap_or_default();
        for part in me.split('{').skip(1) {
            let Some((inner, _)) = part.split_once('}') else { continue };
            if let Some((m, e)) = inner.split_once(',')
                && let (Ok(m), Ok(e)) = (m.parse::<u32>(), e.parse::<u32>())
            {
                mastery.insert(m, e);
            }
        }
        for child in node.elements().filter(|e| e.name == "Overrides") {
            for o in child.elements() {
                let node_id = to_u32(o.attr("nodeId"))
                    .ok_or(BuildError::Invalid("'Override' element missing 'nodeId'"))?;
                let dn = o.attr("dn").unwrap_or_default();
                if let Some(name) = find_tattoo(ctx, dn, o) {
                    out.overrides.insert(node_id, name);
                }
            }
        }
        // PoB's `ImportFromNodeList`, with the jewels already socketed so nodes they hold
        // (Intuitive Leap and the like) stay allocated.
        let mut spec = PassiveSpec::new(graph, class_id as u8);
        spec.select_ascend(graph, ascend_id as u8);
        spec.select_secondary_ascend(graph, secondary as u8);
        spec.mastery_effects = mastery.into_iter().filter(|(_, e)| *e < 65536).collect();
        for (socket, item_id) in &out.jewels {
            if let Some(item) = items.items.get(item_id) {
                spec.jewels.insert(*socket, radius_jewel(item));
            }
        }
        for id in nodes {
            match graph.nodes.get(&id) {
                Some(n) => {
                    if n.kind != pob_tree::NodeKind::Mastery
                        || spec.mastery_effects.contains_key(&id)
                    {
                        spec.alloc.insert(id);
                    }
                }
                None => spec.subgraph_nodes.push(id),
            }
        }
        spec.refresh(graph);
        out.spec = spec;
        out.secondary_ascend_unset = false;
    } else if let Some(u) = url {
        if let Ok(spec) = PassiveSpec::decode_url(graph, &u) {
            out.spec = spec;
            out.secondary_ascend_unset = false;
        }
    }
    // Trees without bloodlines never set one (PoB's `SelectSecondaryAscendClass` returns early).
    if !graph.has_bloodlines() {
        out.secondary_ascend_unset = true;
    }
    // `PostLoad`: build the jewels' subgraphs and allocate their saved nodes. Files saved before PoB
    // noted how it numbers those nodes have the old numbers.
    let old_numbers = tonumber(node.attr("clusterHashFormatVersion"))
        .map_or(node.attr("nodes").is_some(), |version| version < 2.0);
    let clusters: BTreeMap<u32, ClusterJewelData> = out
        .jewels
        .iter()
        .filter_map(|(s, id)| Some((*s, cluster_jewel_data(items.items.get(id)?)?)))
        .collect();
    if !clusters.is_empty() && old_numbers {
        let (defs, items) = (&ctx.clusters, &mut out.jewels);
        out.spec.convert_cluster_graphs(graph, &tree.raw, defs, &clusters, items);
    } else if !clusters.is_empty() {
        out.spec.build_cluster_graphs(graph, &tree.raw, &ctx.clusters, &clusters);
    }
    Ok(out)
}

/// The tattoo an `<Override>` names. A renamed tattoo is found by its icon and effect image
/// (the last match wins, as in PoB's loop); an unknown one is dropped.
fn find_tattoo(ctx: &LoadContext<'_>, dn: &str, o: &Element) -> Option<String> {
    if let Some(t) = tattoo_by_name(ctx, dn) {
        return t.get("dn").and_then(Value::as_str).map(String::from);
    }
    let all = ctx.game.tables.get("tattoo_passives.json")?.as_object()?;
    let same = |t: &Value, k: &str| t.get(k).and_then(Value::as_str) == o.attr(k);
    all.values()
        .rev()
        .find(|t| same(t, "activeEffectImage") && same(t, "icon"))
        .and_then(|t| t.get("dn").and_then(Value::as_str).map(String::from))
}

/// `<Items>`: PoB's `ItemsTab:Load`.
fn load_items(section: &Element, ctx: &LoadContext<'_>) -> ItemsSection {
    let slot_names = item_slot_names();
    let mut out = ItemsSection {
        show_stat_differences: true,
        trade_search_weights: Some(Vec::new()),
        ..ItemsSection::default()
    };
    // Old files list slots straight under `<Items>`. They fill the equipped slots, which end
    // up in set 1 only when the file has no item sets.
    let mut legacy_slots: BTreeMap<String, SlotData> = BTreeMap::new();
    for node in section.elements() {
        match node.name.as_str() {
            "Slot" => {
                let name = node.attr("name").unwrap_or_default();
                if slot_names.iter().any(|s| s == name) {
                    let slot = legacy_slots.entry(name.to_string()).or_default();
                    slot.item_id = to_u32(node.attr("itemId")).unwrap_or(0);
                    // Only flasks and tinctures have an on/off switch.
                    if name.starts_with("Flask") {
                        slot.active = node.attr("active") == Some("true");
                    }
                }
            }
            "Item" => {
                if let Some((id, item)) = load_item_element(node, ctx) {
                    out.items.insert(id, item);
                    out.order.push(id);
                }
            }
            "ItemSet" => {
                let mut set = ItemSetData {
                    id: to_u32(node.attr("id")).unwrap_or_else(|| next_free_id(&out.item_sets)),
                    title: Some(node.attr("title").unwrap_or(DEFAULT_ITEM_SET_TITLE).into()),
                    use_second_weapon_set: Some(node.attr("useSecondWeaponSet") == Some("true")),
                    ..ItemSetData::default()
                };
                for child in node.elements() {
                    match child.name.as_str() {
                        "Slot" => {
                            let name = child.attr("name").unwrap_or_default();
                            if slot_names.iter().any(|s| s == name) {
                                set.slots.insert(
                                    name.to_string(),
                                    SlotData {
                                        item_id: to_u32(child.attr("itemId")).unwrap_or(0),
                                        active: child.attr("active") == Some("true"),
                                        pb_url: child.attr("itemPbURL").unwrap_or_default().into(),
                                    },
                                );
                            }
                        }
                        "SocketIdURL" => {
                            if let Some(id) = to_u32(child.attr("nodeId")) {
                                let url = child.attr("itemPbURL").unwrap_or_default();
                                set.socket_urls.insert(id, url.to_string());
                            }
                        }
                        _ => {}
                    }
                }
                // A repeated id replaces the earlier set but keeps both places in the order.
                out.item_sets.retain(|s| s.id != set.id);
                out.item_sets.push(set);
            }
            _ => {}
        }
    }
    if out.item_sets.is_empty() {
        out.item_sets.push(ItemSetData {
            id: 1,
            title: Some(DEFAULT_ITEM_SET_TITLE.into()),
            use_second_weapon_set: Some(section.attr("useSecondWeaponSet") == Some("true")),
            slots: legacy_slots,
            ..ItemSetData::default()
        });
    }
    let active = to_u32(section.attr("activeItemSet")).unwrap_or(1);
    out.active_item_set =
        if out.item_sets.iter().any(|s| s.id == active) { active } else { out.item_sets[0].id };
    out.populate_slots(ctx);
    if let Some(v) = section.attr("showStatDifferences") {
        out.show_stat_differences = v == "true";
    }
    out
}

impl ItemsSection {
    /// Empties the active set's slots whose item is missing or doesn't fit, and the abyssal
    /// sockets their item doesn't have (PoB's `ItemsTab:PopulateSlots`).
    pub(crate) fn populate_slots(&mut self, ctx: &LoadContext<'_>) {
        let items = &self.items;
        let Some(set) = self.item_sets.iter_mut().find(|s| s.id == self.active_item_set) else {
            return;
        };
        // An item's own slot comes before its abyssal sockets in this list.
        for name in &item_slot_names() {
            let equipped = |slot: &str| items.get(&set.slots.get(slot)?.item_id);
            let fits = equipped(name).is_some_and(|i| item_fits_slot(i, name, set, items, ctx));
            let has_socket = match name.split_once(" Abyssal Socket ") {
                Some((parent, number)) => equipped(parent).is_some_and(|i| {
                    number.parse::<u32>().is_ok_and(|n| n <= i.abyssal_socket_count)
                }),
                None => true,
            };
            if !(fits && has_socket)
                && let Some(slot) = set.slots.get_mut(name)
            {
                slot.item_id = 0;
            }
        }
    }
}

/// Weapon types held in one hand (PoB's `weaponTypeInfo[...].oneHand`), plus "None".
const ONE_HANDED: &[&str] = &[
    "None",
    "Claw",
    "Dagger",
    "Wand",
    "One Handed Axe",
    "One Handed Mace",
    "One Handed Sword",
    "Sceptre",
    "Thrusting One Handed Sword",
];

/// PoB's `ItemsTab:IsItemValidForSlot` for item set slots (jewel sockets aside).
pub fn item_fits_slot(
    item: &ParsedItem,
    slot: &str,
    set: &ItemSetData,
    items: &BTreeMap<u32, ParsedItem>,
    ctx: &LoadContext<'_>,
) -> bool {
    let base_of = |i: &ParsedItem| i.base_name.as_deref().and_then(|b| ctx.items.bases.get(b));
    let Some(base) = base_of(item) else { return false };
    let item_type = base.item_type.as_str();
    // PoB's `^([%a ]+) (%d+)$`: "Ring 1" -> "Ring"; other names stay whole.
    let slot_type = match slot.rsplit_once(' ') {
        Some((head, num))
            if !num.is_empty()
                && num.bytes().all(|b| b.is_ascii_digit())
                && head.bytes().all(|b| b.is_ascii_alphabetic() || b == b' ') =>
        {
            head
        }
        _ => slot,
    };
    if item_type == slot_type {
        return true;
    }
    if item_type == "Viscera" {
        // The slot name with its first letter lowered, e.g. "viscera_head".
        let mut tag = String::from("viscera_");
        let mut chars = slot.chars();
        if let Some(first) = chars.next() {
            tag.extend(first.to_lowercase());
            tag.push_str(chars.as_str());
        }
        return base.tags.get(&tag) == Some(&true);
    }
    if item_type == "Tincture" && slot_type == "Flask" {
        return true;
    }
    if item_type == "Jewel"
        && base.sub_type.as_deref() == Some("Abyss")
        && slot.contains("Abyssal Socket")
    {
        return true;
    }
    match slot {
        "Weapon 1" | "Weapon 1 Swap" | "Weapon" => base.weapon.is_some(),
        "Weapon 2" | "Weapon 2 Swap" => {
            let main = if slot == "Weapon 2" { "Weapon 1" } else { "Weapon 1 Swap" };
            let main_id = set.slots.get(main).map_or(0, |s| s.item_id);
            let main_type =
                items.get(&main_id).and_then(base_of).map_or("None", |b| b.item_type.as_str());
            let one_hand = |t: &str| t != "None" && ONE_HANDED.contains(&t);
            if main_type == "None" {
                item_type == "Shield" || one_hand(item_type)
            } else if main_type == "Bow" {
                item_type == "Quiver"
            } else if ONE_HANDED.contains(&main_type) {
                // Wands pair only with wands; other one-handers with anything but wands.
                item_type == "Shield"
                    || (one_hand(item_type) && ((main_type == "Wand") == (item_type == "Wand")))
            } else {
                false
            }
        }
        _ => false,
    }
}

/// The lowest id not used by a set (PoB's `NewItemSet` without an id).
pub(crate) fn next_free_id(sets: &[ItemSetData]) -> u32 {
    (1..).find(|id| !sets.iter().any(|s| s.id == *id)).unwrap_or(1)
}

/// One `<Item>`: its variants, its text and its saved mod rolls (`<ModRange>`). Items whose
/// base type isn't known are dropped, like PoB.
fn load_item_element(node: &Element, ctx: &LoadContext<'_>) -> Option<(u32, ParsedItem)> {
    let id = to_u32(node.attr("id"))?;
    let num = |k: &str| tonumber(node.attr(k));
    let mut preset = ParsedItem { variant: num("variant"), ..ParsedItem::default() };
    let alts: [(&str, &mut Option<bool>, &mut Option<f64>); 5] = [
        ("variantAlt", &mut preset.has_alt_variant, &mut preset.variant_alt),
        ("variantAlt2", &mut preset.has_alt_variant2, &mut preset.variant_alt2),
        ("variantAlt3", &mut preset.has_alt_variant3, &mut preset.variant_alt3),
        ("variantAlt4", &mut preset.has_alt_variant4, &mut preset.variant_alt4),
        ("variantAlt5", &mut preset.has_alt_variant5, &mut preset.variant_alt5),
    ];
    for (key, has, value) in alts {
        if node.attr(key).is_some() {
            *has = Some(true);
            *value = num(key);
        }
    }
    let range_count = node.elements().filter(|e| e.name == "ModRange").count();
    let mut item: Option<ParsedItem> = None;
    let mut ignore_ranges = false;
    for child in &node.children {
        match child {
            Node::Text(t) => {
                let t = t.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}');
                if t.is_empty() {
                    continue;
                }
                let base = item.take().unwrap_or_else(|| preset.clone());
                let parsed = parse_item_onto(base, t, None, false, &ctx.items);
                // PoB saves at most one ModRange per mod line; more than that means the lines
                // changed since, and the text's own `{range:}` tags are used instead.
                let saved = |l: &[pob_items::ModLine]| {
                    if l.first().is_some_and(|m| m.added_from_base == Some(true)) {
                        0
                    } else {
                        l.len()
                    }
                };
                ignore_ranges = range_count
                    > saved(&parsed.enchant_mod_lines)
                        + parsed.scourge_mod_lines.len()
                        + parsed.implicit_mod_lines.len()
                        + parsed.explicit_mod_lines.len()
                        + parsed.crucible_mod_lines.len();
                item = Some(parsed);
            }
            Node::Element(e) if e.name == "ModRange" && !ignore_ranges => {
                let Some(it) = item.as_mut() else { continue };
                apply_mod_range(it, e);
            }
            Node::Element(_) => {}
        }
    }
    let mut item = item.unwrap_or_else(|| parse_item_onto(preset, "", None, false, &ctx.items));
    item.base_name.as_ref().filter(|b| ctx.items.bases.contains_key(*b))?;
    item.id = Some(id);
    item.build_mod_list(&ctx.items);
    Some((id, item))
}

/// Applies a saved `<ModRange id range>` to the mod line it numbers. Ids count through the
/// buff, enchant, scourge, implicit, explicit and crucible lines in turn.
fn apply_mod_range(item: &mut ParsedItem, e: &Element) {
    let mut id = tonumber(e.attr("id")).unwrap_or(0.0);
    let range = tonumber(e.attr("range")).unwrap_or(1.0);
    let lists = [
        &mut item.buff_mod_lines,
        &mut item.enchant_mod_lines,
        &mut item.scourge_mod_lines,
        &mut item.implicit_mod_lines,
        &mut item.explicit_mod_lines,
        &mut item.crucible_mod_lines,
    ];
    for list in lists {
        let saved = if list.first().is_some_and(|m| m.added_from_base == Some(true)) {
            0
        } else {
            list.len()
        };
        if id <= saved as f64 {
            // Lua indexes with the number as is: only a whole id from 1 up names a line.
            if id >= 1.0 && id.fract() == 0.0 {
                let line = &mut list[id as usize - 1];
                // Lines like "value(min-max)" that older versions saved as is keep their roll.
                if line.range_from_value != Some(true) {
                    line.range = Some(RollRange::One(range));
                }
            }
            break;
        }
        id -= saved as f64;
    }
}

/// `<Skills>`: PoB's `SkillsTab:Load`.
fn load_skills(section: &Element, ctx: &LoadContext<'_>) -> SkillsSection {
    let mut out = SkillsSection { sets: Vec::new(), ..SkillsSection::default() };
    let levels =
        ["normalMaximum", "corruptedMaximum", "awakenedMaximum", "characterLevel", "levelOne"];
    if section.attr("matchGemLevelToCharacterLevel") == Some("true") {
        out.default_gem_level = "characterLevel".into();
    } else if let Some(v) = section.attr("defaultGemLevel")
        && tonumber(Some(v)).is_none()
    {
        // An unknown value leaves the dropdown where it was.
        if levels.contains(&v) {
            out.default_gem_level = v.to_string();
        }
    }
    out.default_gem_quality =
        Some(tonumber(section.attr("defaultGemQuality")).unwrap_or(0.0).clamp(0.0, 23.0) as u32);
    if let Some(v) = section.attr("sortGemsByDPS") {
        out.sort_gems_by_dps = v == "true";
    }
    if let Some(v) = section.attr("showLegacyGems") {
        out.show_legacy_gems = v == "true";
    }
    let show = section.attr("showSupportGemTypes").unwrap_or("ALL");
    if ["ALL", "NORMAL", "EXCEPTIONAL"].contains(&show) {
        out.show_support_gem_types = show.to_string();
    }
    let field = section.attr("sortGemsByDPSField").unwrap_or("CombinedDPS");
    if DPS_FIELDS.contains(&field) {
        out.sort_gems_by_dps_field = field.to_string();
    }
    for node in section.elements() {
        match node.name.as_str() {
            // Old files put socket groups straight under `<Skills>`: they go to set 1.
            "Skill" => {
                if out.sets.is_empty() {
                    out.sets.push(SkillSetData { id: 1, ..SkillSetData::default() });
                }
                let group = load_group(node, ctx);
                let set = out.sets.iter_mut().find(|s| s.id == 1);
                if let Some(set) = set {
                    set.groups.push(group);
                }
            }
            "SkillSet" => {
                let id = to_u32(node.attr("id")).unwrap_or_else(|| {
                    (1..).find(|id| !out.sets.iter().any(|s| s.id == *id)).unwrap_or(1)
                });
                let set = SkillSetData {
                    id,
                    title: node.attr("title").map(String::from),
                    groups: node
                        .elements()
                        .filter(|e| e.name == "Skill")
                        .map(|e| load_group(e, ctx))
                        .collect(),
                };
                out.sets.retain(|s| s.id != id);
                out.sets.push(set);
            }
            _ => {}
        }
    }
    if out.sets.is_empty() {
        out.sets.push(SkillSetData { id: 1, ..SkillSetData::default() });
    }
    let active = to_u32(section.attr("activeSkillSet")).unwrap_or(1);
    out.active_skill_set =
        if out.sets.iter().any(|s| s.id == active) { active } else { out.sets[0].id };
    out
}

/// The skills tab's "sort gems by" choices.
const DPS_FIELDS: &[&str] = &[
    "FullDPS",
    "CombinedDPS",
    "TotalDPS",
    "AverageDamage",
    "TotalDot",
    "BleedDPS",
    "IgniteDPS",
    "TotalPoisonDPS",
    "TotalEHP",
];

/// One `<Skill>` (socket group): PoB's `SkillsTab:LoadSkill`, then `ProcessSocketGroup`.
fn load_group(node: &Element, ctx: &LoadContext<'_>) -> Group {
    let data = &ctx.skills;
    let num = |e: &Element, k: &str| tonumber(e.attr(k));
    let mut group = Group {
        enabled: node.attr("active") == Some("true") || node.attr("enabled") == Some("true"),
        include_in_full_dps: node.attr("includeInFullDPS").map(|v| v == "true"),
        group_count: num(node, "groupCount"),
        label: node.attr("label").map(String::from),
        slot: node.attr("slot").map(String::from),
        source: node.attr("source").map(String::from),
        main_active_skill: num(node, "mainActiveSkill").unwrap_or(1.0) as usize,
        main_active_skill_calcs: num(node, "mainActiveSkillCalcs").unwrap_or(1.0) as usize,
        ..Group::default()
    };
    if let (Some(imbued), Some(_)) = (node.attr("imbuedSupport"), node.attr("slot")) {
        let name = escape_ggg_string(imbued);
        group.imbued_support = Some(find_imbued_support(&name, data).unwrap_or(name));
    }
    for child in node.elements() {
        let mut name_spec = sanitise_text(child.attr("nameSpec").unwrap_or_default());
        let mut gem_id = None;
        let mut skill_id = None;
        if let Some(game_id) = child.attr("gemId") {
            let variants = data.gems.iter().filter(|(_, g)| g.game_id == game_id);
            let found = if let Some(variant) = child.attr("variantId") {
                variants.into_iter().find(|(_, g)| g.variant_id == variant)
            } else if let Some(sid) = child.attr("skillId") {
                variants.into_iter().find(|(_, g)| g.granted_effect_id == sid)
            } else {
                None
            };
            if let Some((id, g)) = found {
                gem_id = Some(id.clone());
                skill_id = Some(g.granted_effect_id.clone());
                // PoB reads `gemData.nameSpec`, which gems don't have.
                name_spec = String::new();
            }
        } else if let Some(sid) = child.attr("skillId")
            && let Some(skill) = data.skills.get(sid)
        {
            // PoB's `gemForSkill` lookup by skill table: the last gem that grants it.
            gem_id = data
                .gems
                .iter()
                .rev()
                .find(|(_, g)| g.granted_effect_id == sid)
                .map(|(id, _)| id.clone());
            skill_id = Some(sid.to_string());
            name_spec = skill.name.clone();
        }
        let input = GemInstance::new(
            gem_id.as_deref().unwrap_or_default(),
            skill_id.as_deref().unwrap_or_default(),
            &name_spec,
            to_u32(child.attr("level")).unwrap_or(0),
        );
        let p = process_gem(&input, None, data);
        group.gems.push(Gem {
            quality: num(child, "quality"),
            enabled: child.attr("enabled").is_none_or(|v| v == "true"),
            enable_global1: child.attr("enableGlobal1").is_none_or(|v| v == "true"),
            enable_global2: child.attr("enableGlobal2") == Some("true"),
            count: num(child, "count").unwrap_or(1.0),
            skill_part: num(child, "skillPart"),
            skill_part_calcs: num(child, "skillPartCalcs"),
            skill_stage_count: num(child, "skillStageCount"),
            skill_stage_count_calcs: num(child, "skillStageCountCalcs"),
            skill_mine_count: num(child, "skillMineCount"),
            skill_mine_count_calcs: num(child, "skillMineCountCalcs"),
            skill_minion: child.attr("skillMinion").map(String::from),
            skill_minion_calcs: child.attr("skillMinionCalcs").map(String::from),
            skill_minion_item_set: num(child, "skillMinionItemSet"),
            skill_minion_item_set_calcs: num(child, "skillMinionItemSetCalcs"),
            skill_minion_skill: num(child, "skillMinionSkill"),
            skill_minion_skill_calcs: num(child, "skillMinionSkillCalcs"),
            ..Gem::from_processed(p)
        });
    }
    if let (Some(part), Some(first)) = (num(node, "skillPart"), group.gems.first_mut()) {
        first.skill_part = Some(part);
    }
    group
}

/// PoB's `SkillsTab:FindImbuedSupport`: the name of the support gem with this name (with or
/// without " Support").
pub(crate) fn find_imbued_support(name: &str, data: &SkillData) -> Option<String> {
    find_imbued_support_gem(name, data).map(|g| g.name.clone())
}

/// [`find_imbued_support`]'s gem itself, which the calculation needs.
pub fn find_imbued_support_gem<'d>(
    name: &str,
    data: &'d SkillData,
) -> Option<&'d pob_data::raw::RawGem> {
    let lower = name.to_lowercase();
    let by_base = |want: &str| {
        // PoB's `gemForBaseName`: a gem's name (plus " Support" for supports, except Barrage),
        // and its base type name when that differs. Later gems overwrite earlier ones.
        data.gems
            .iter()
            .rev()
            .find(|(_, g)| {
                let skill = data.skills.get(&g.granted_effect_id);
                let is_support = skill.is_some_and(|s| s.support == Some(true));
                let mut base = g.name.clone();
                if is_support && g.granted_effect_id != "SupportBarrage" {
                    base.push_str(" Support");
                }
                base.to_lowercase() == want
                    || g.base_type_name
                        .as_ref()
                        .is_some_and(|b| *b != base && b.to_lowercase() == want)
            })
            .map(|(_, g)| g)
    };
    let gem = by_base(&format!("{lower} support")).or_else(|| by_base(&lower))?;
    let is_support =
        data.skills.get(&gem.granted_effect_id).is_some_and(|s| s.support == Some(true));
    is_support.then_some(gem)
}

/// `<Config>`: PoB's `ConfigTab:Load`.
fn load_config(section: &Element, ctx: &LoadContext<'_>) -> Result<ConfigSection, BuildError> {
    let mut out = ConfigSection {
        sets: BTreeMap::new(),
        order: BTreeMap::from([(1, 1)]),
        active_config_set: 1,
    };
    // PoB numbers children from 1, counting text pieces too.
    let children: Vec<&Node> = section
        .children
        .iter()
        .filter(|c| match c {
            Node::Text(t) => !t.trim().is_empty(),
            Node::Element(_) => true,
        })
        .collect();
    if children.is_empty() {
        out.sets.insert(1, ctx.new_config_set(Some("Default")));
    }
    for (i, child) in children.iter().enumerate() {
        let Node::Element(node) = child else {
            out.sets.entry(1).or_insert_with(|| ctx.new_config_set(Some("Default")));
            continue;
        };
        if node.name != "ConfigSet" {
            let set = out.sets.entry(1).or_insert_with(|| ctx.new_config_set(Some("Default")));
            if node.name == "CustomModifierBlock" {
                set.custom_mods.push(custom_block(node));
            } else {
                config_value(node, set)?;
            }
            continue;
        }
        let id = to_u32(node.attr("id")).unwrap_or(0);
        let mut set = ctx.new_config_set(Some(node.attr("title").unwrap_or("Default")));
        // `ConfigTab:Load` empties the custom mod list of a `<ConfigSet>` before reading it.
        set.custom_mods.clear();
        for c in node.elements() {
            if c.name == "CustomModifierBlock" {
                set.custom_mods.push(custom_block(c));
            } else {
                config_value(c, &mut set)?;
            }
        }
        out.sets.insert(id, set);
        out.order.insert(i + 1, id);
    }
    // Old builds kept custom mods in a `customMods` input.
    for id in out.order.values() {
        let Some(set) = out.sets.get_mut(id) else { continue };
        let legacy = match set.input.get("customMods") {
            Some(ConfigValue::String(s)) => s.clone(),
            _ => String::new(),
        };
        set.custom_mods = with_old_custom_mods(std::mem::take(&mut set.custom_mods), Some(&legacy));
        set.input.remove("customMods");
    }
    let active = to_u32(section.attr("activeConfigSet")).unwrap_or(1);
    out.active_config_set = if out.sets.contains_key(&active) {
        active
    } else {
        out.order.get(&1).copied().unwrap_or(1)
    };
    Ok(out)
}

/// The groups of custom modifiers a config set ends up with: those it has, or one called "Default"
/// with the text that builds used to keep in the `customMods` input.
pub(crate) fn with_old_custom_mods(
    groups: Vec<CustomModBlock>,
    old: Option<&str>,
) -> Vec<CustomModBlock> {
    let old = old.unwrap_or_default();
    let blank = groups.is_empty() || (groups.len() == 1 && groups[0].text.is_empty());
    if groups.is_empty() || (!old.is_empty() && blank) {
        return vec![CustomModBlock::first(old)];
    }
    groups
}

pub(crate) fn custom_block(node: &Element) -> CustomModBlock {
    CustomModBlock {
        title: node.attr("title").unwrap_or("Default").to_string(),
        enabled: node.attr("enabled").is_none_or(|v| v == "true"),
        text: texts(node).into_iter().next().unwrap_or_default(),
    }
}

/// An `<Input>` or `<Placeholder>`, with PoB's fixes for old values.
fn config_value(node: &Element, set: &mut ConfigSet) -> Result<(), BuildError> {
    let name = || node.attr("name").ok_or(BuildError::Invalid("config value missing name"));
    match node.name.as_str() {
        "Input" => {
            let name = name()?.to_string();
            if let Some(n) = node.attr("number") {
                match tonumber(Some(n)) {
                    Some(n) => set.input.insert(name, ConfigValue::Number(n)),
                    None => set.input.remove(&name),
                };
            } else if let Some(s) = node.attr("string") {
                let v = match name.as_str() {
                    "enemyIsBoss" => title_case(s)
                        .replace("Uber Atziri", "Boss")
                        .replace("Shaper", "Pinnacle")
                        .replace("Sirus", "Pinnacle"),
                    // Up to 3.20: "Uber Atziri Flameblast" became "Atziri Flameblast".
                    "presetBossSkills" => s.strip_prefix("Uber ").unwrap_or(s).to_string(),
                    _ => s.to_string(),
                };
                set.input.insert(name, ConfigValue::String(v));
            } else if let Some(b) = node.attr("boolean") {
                set.input.insert(name, ConfigValue::Bool(b == "true"));
            } else {
                return Err(BuildError::Invalid("'Input' element missing a value"));
            }
        }
        "Placeholder" => {
            let name = name()?.to_string();
            if let Some(n) = node.attr("number") {
                match tonumber(Some(n)) {
                    Some(n) => set.placeholder.insert(name, ConfigValue::Number(n)),
                    None => set.placeholder.remove(&name),
                };
            } else if let Some(s) = node.attr("string") {
                // PoB stores a text placeholder as an input.
                set.input.insert(name, ConfigValue::String(s.to_string()));
            } else {
                return Err(BuildError::Invalid("'Placeholder' element missing number"));
            }
        }
        _ => {}
    }
    Ok(())
}

/// PoB's `s:lower():gsub("(%l)(%w*)", upper first letter)`: each word capitalised.
fn title_case(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut in_word = false;
    for c in lower.chars() {
        let alnum = c.is_ascii_alphanumeric();
        if c.is_ascii_lowercase() && !in_word {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c);
        }
        in_word = alnum && (in_word || c.is_ascii_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lua_tonumber() {
        assert_eq!(tonumber(Some(" 12 ")), Some(12.0));
        assert_eq!(tonumber(Some("0x10")), Some(16.0));
        assert_eq!(tonumber(Some("1e2")), Some(100.0));
        assert_eq!(tonumber(Some("-3.5")), Some(-3.5));
        assert_eq!(tonumber(Some("nil")), None);
        assert_eq!(tonumber(Some("inf")), None);
        assert_eq!(tonumber(None), None);
    }

    #[test]
    fn boss_names() {
        assert_eq!(title_case("uber atziri"), "Uber Atziri");
        assert_eq!(title_case("PINNACLE"), "Pinnacle");
        assert_eq!(title_case("none"), "None");
    }
}
