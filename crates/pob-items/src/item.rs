//! Item text parsing: a port of Path of Building's `Item:ParseRaw`.
//!
//! An item is stored as text, either the way PoB writes it (`Rarity: RARE`, name, base, then
//! spec lines like `Quality: 20` and mod lines) or the way the game copies it to the clipboard.
//! [`parse_item`] reads that text into an [`ParsedItem`]: name and base, rarity, quality, sockets,
//! requirements, influences, variants, and every mod line with its tags, roll range and the mods
//! the mod parser makes from it.
//!
//! Applying mods to the item's own stats (PoB's `BuildModList`) is not part of this module.
//!
//! [`ItemData`] holds the game data the parser looks things up in (item bases, affix tables,
//! cluster jewels, ...). Build it once with [`ItemData::from_game_data`] and reuse it.
//!
//! The parser keeps PoB's structure on purpose: one loop over the text lines with the same
//! branches in the same order, and the same Lua patterns. Comments name the PoB behaviour each
//! part reproduces.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pob_data::GameData;
use pob_data::raw::{RawAffix, RawItemBase};
use pob_mods::Mod;
use serde::Serialize;

use crate::crucible::CrucibleMod;
use crate::enchant::Enchantments;
use crate::implicit::Vestigial;
use crate::range::{ModScalability, Range};

/// PoB's `main.defaultItemAffixQuality`: the roll used when an item doesn't say.
pub const DEFAULT_AFFIX_QUALITY: f64 = 0.5;

/// An affix (mod an item can roll) as the parser needs it.
#[derive(Debug, Clone, Default)]
pub struct AffixInfo {
    /// Affix name shown on items, e.g. "of the Brute".
    pub affix: String,
    /// `Prefix`, `Suffix`, ...
    pub affix_type: Option<String>,
    /// The item level it needs.
    pub level: f64,
    /// Mod text lines with roll ranges.
    pub lines: Vec<String>,
    pub stat_order: Vec<f64>,
    pub mod_tags: Vec<String>,
    /// An item has at most one affix of a group.
    pub group: String,
    /// Tags the item gets from this affix, which other affixes' spawn weights can use.
    pub tags: Vec<String>,
    /// Spawn weights: `weight_val[i]` applies to items with tag `weight_key[i]` (first match).
    pub weight_key: Vec<String>,
    pub weight_val: Vec<f64>,
    pub weight_multiplier_key: Vec<String>,
    pub weight_multiplier_val: Vec<f64>,
}

impl AffixInfo {
    fn from_raw(a: &RawAffix) -> AffixInfo {
        AffixInfo {
            affix: a.affix.clone(),
            affix_type: a.affix_type.clone(),
            level: f64::from(a.level),
            lines: a.lines.clone(),
            stat_order: a.stat_order.clone(),
            mod_tags: a.mod_tags.clone(),
            group: a.group.clone(),
            tags: a.tags.clone(),
            weight_key: a.weight_key.clone(),
            weight_val: a.weight_val.clone(),
            weight_multiplier_key: a.weight_multiplier_key.clone(),
            weight_multiplier_val: a.weight_multiplier_val.clone(),
        }
    }

    /// Reads one entry of an exported affix table written as JSON.
    pub(crate) fn from_json(a: &serde_json::Value) -> AffixInfo {
        let strings = |k: &str| -> Vec<String> {
            a[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        };
        let numbers = |k: &str| -> Vec<f64> {
            a[k].as_array().into_iter().flatten().filter_map(serde_json::Value::as_f64).collect()
        };
        AffixInfo {
            affix: a["affix"].as_str().unwrap_or_default().to_string(),
            affix_type: a["type"].as_str().map(String::from),
            level: a["level"].as_f64().unwrap_or(0.0),
            lines: strings("lines"),
            stat_order: numbers("statOrder"),
            mod_tags: strings("modTags"),
            group: a["group"].as_str().unwrap_or_default().to_string(),
            tags: strings("tags"),
            weight_key: strings("weightKey"),
            weight_val: numbers("weightVal"),
            weight_multiplier_key: strings("weightMultiplierKey"),
            weight_multiplier_val: numbers("weightMultiplierVal"),
        }
    }
}

/// A unique crafted like a rare item (PoB's `data.rareLikeUniques`).
#[derive(Debug, Clone, Default)]
pub struct RareLikeUnique {
    pub prefix_limit: f64,
    pub suffix_limit: f64,
    pub ignore_mod_type: bool,
    /// It can have several affixes of one group.
    pub allow_duplicate_groups: bool,
    /// When the allowed affixes are one of PoB's `data.itemMods` tables, its name.
    pub affix_table: Option<String>,
    /// Otherwise the allowed affixes, by mod id.
    pub affixes: HashMap<String, AffixInfo>,
    /// The tags of each base whose mods it may roll (`None`: the item's own base).
    pub valid_base_tags: Option<Vec<BTreeSet<String>>>,
    /// The sources of "Add modifier..." it takes (`None`: it has no such button).
    pub added_sources: Option<BTreeSet<String>>,
}

/// An essence and the mod it gives each item type.
#[derive(Debug, Clone, Default)]
pub struct Essence {
    pub name: String,
    pub kind: f64,
    pub tier: f64,
    /// Item type → mod id.
    pub mods: BTreeMap<String, String>,
}

/// A cluster jewel base's limits (PoB's `data.clusterJewels.jewels[base]`).
#[derive(Debug, Clone, Default)]
pub struct ClusterJewelInfo {
    /// "Small", "Medium" or "Large".
    pub size: String,
    /// What the small passives can grant, by id.
    pub skills: BTreeMap<String, ClusterSkillInfo>,
    pub min_nodes: f64,
    pub max_nodes: f64,
}

/// A bonus of a cluster jewel's small passives.
#[derive(Debug, Clone, Default)]
pub struct ClusterSkillInfo {
    pub name: String,
    /// The tag its affixes roll with.
    pub tag: String,
    /// The lines of its enchantment.
    pub enchant: Vec<String>,
}

/// The game data item parsing reads.
#[derive(Debug, Clone, Default)]
pub struct ItemData {
    pub bases: BTreeMap<String, RawItemBase>,
    /// PoB's `data.itemMods` tables by name (`Item`, `Flask`, `Jewel`, `JewelAbyss`, ...),
    /// each keyed by mod id.
    pub item_mods: HashMap<String, HashMap<String, AffixInfo>>,
    /// By title in lower case.
    pub rare_like_uniques: HashMap<String, RareLikeUnique>,
    /// Unique title → (original mod id → Foulborn mod id).
    pub foulborn_map: HashMap<String, BTreeMap<String, String>>,
    pub cluster_jewels: HashMap<String, ClusterJewelInfo>,
    /// The crafting bench's mods, each with the item types it is for.
    pub master_mods: Vec<(AffixInfo, BTreeSet<String>)>,
    pub essences: Vec<Essence>,
    /// Enchantments by item type; every weapon type is "Weapon" and every flask "UtilityFlask".
    pub enchantments: BTreeMap<String, Enchantments>,
    /// Mods for crucible trees, by id.
    pub crucible: Vec<CrucibleMod>,
    pub vestigial: Vestigial,
    /// Mods that only drop: mod id → the item types that can have it.
    pub delve_drops: BTreeMap<String, Vec<String>>,
    pub incursion_drops: BTreeMap<String, Vec<String>>,
    pub scalability: ModScalability,
    /// Unique titles whose crucible trees also roll caster (or minion) weapon mods.
    pub caster_crucible_uniques: BTreeSet<String>,
    pub minion_crucible_uniques: BTreeSet<String>,
}

/// PoB's `data.itemMods` tables: name → the affix file(s) they're made of. `Item` combines
/// several; when two files have the same mod id, the later one wins, as in PoB.
const ITEM_MOD_TABLES: &[(&str, &[&str])] = &[
    ("Explicit", &["explicit"]),
    ("ItemExclusive", &["item_exclusive"]),
    ("Corrupted", &["corrupted"]),
    ("Delve", &["delve"]),
    ("Synthesis", &["synthesis"]),
    ("Scourge", &["scourge"]),
    ("Eldritch", &["eldritch"]),
    ("Flask", &["flask"]),
    ("Tincture", &["tincture"]),
    ("Graft", &["graft"]),
    ("Jewel", &["jewel"]),
    ("JewelAbyss", &["jewel_abyss"]),
    ("JewelCluster", &["jewel_cluster"]),
    ("JewelCharm", &["jewel_charm"]),
    ("Foulborn", &["foulborn"]),
    ("Mercenary", &["mercenary"]),
    // Not in PoB's `data.itemMods`, but the same kind of table.
    ("Veiled", &["veiled"]),
    ("Necropolis", &["necropolis"]),
    ("Beastcraft", &["beastcraft"]),
    (
        "Item",
        &[
            "explicit",
            "item_exclusive",
            "corrupted",
            "delve",
            "synthesis",
            "scourge",
            "eldritch",
            "mercenary",
        ],
    ),
];

fn cluster_skill(s: &serde_json::Value) -> ClusterSkillInfo {
    let text = |key: &str| s[key].as_str().unwrap_or_default().to_string();
    let lines = s["enchant"].as_array().into_iter().flatten();
    ClusterSkillInfo {
        name: text("name"),
        tag: text("tag"),
        enchant: lines.filter_map(|l| l.as_str().map(String::from)).collect(),
    }
}

impl ItemData {
    /// Collects what item parsing needs from the loaded game data.
    pub fn from_game_data(data: &GameData) -> ItemData {
        let mut item_mods = HashMap::new();
        for (name, files) in ITEM_MOD_TABLES {
            let mut table = HashMap::new();
            for file in *files {
                for (id, a) in data.affixes.get(*file).into_iter().flatten() {
                    table.insert(id.clone(), AffixInfo::from_raw(a));
                }
            }
            item_mods.insert((*name).to_string(), table);
        }
        let json = |file: &str| data.tables.get(file).cloned().unwrap_or_default();
        let mut rare_like_uniques = HashMap::new();
        for (title, r) in json("rare_like_uniques.json").as_object().into_iter().flatten() {
            let affixes = r["affixes"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, a)| (id.clone(), AffixInfo::from_json(a)))
                .collect();
            let valid_base_tags = r["validBaseTags"].as_array().map(|bases| {
                bases
                    .iter()
                    .map(|tags| {
                        let tags = tags.as_array().into_iter().flatten();
                        tags.filter_map(|t| t.as_str().map(String::from)).collect()
                    })
                    .collect()
            });
            rare_like_uniques.insert(
                title.clone(),
                RareLikeUnique {
                    prefix_limit: r["prefixLimit"].as_f64().unwrap_or(0.0),
                    suffix_limit: r["suffixLimit"].as_f64().unwrap_or(0.0),
                    ignore_mod_type: r["ignoreModType"].as_bool().unwrap_or(false),
                    allow_duplicate_groups: r["allowDuplicateGroups"].as_bool().unwrap_or(false),
                    affix_table: r["affixTable"].as_str().map(String::from),
                    affixes,
                    valid_base_tags,
                    added_sources: r["supportsCustomModifiers"].as_object().map(|sources| {
                        let on = sources.iter().filter(|(_, on)| on.as_bool() == Some(true));
                        on.map(|(id, _)| id.clone()).collect()
                    }),
                },
            );
        }
        let essences = (json("essences.json").as_object().into_iter().flatten())
            .map(|(_, e)| Essence {
                name: e["name"].as_str().unwrap_or_default().to_string(),
                kind: e["type"].as_f64().unwrap_or(0.0),
                tier: e["tier"].as_f64().unwrap_or(0.0),
                mods: (e["mods"].as_object().into_iter().flatten())
                    .filter_map(|(ty, id)| Some((ty.clone(), id.as_str()?.to_string())))
                    .collect(),
            })
            .collect();
        let drops = |file: &str| -> BTreeMap<String, Vec<String>> {
            let table = json(file);
            let mods = table.as_object().into_iter().flatten();
            mods.map(|(id, entry)| {
                let types = entry["categories"].as_array().into_iter().flatten();
                (id.clone(), types.filter_map(|t| t.as_str().map(String::from)).collect())
            })
            .collect()
        };
        let master_mods = (data.master_mods.iter())
            .map(|m| {
                let types = m.types.iter().filter(|(_, on)| **on).map(|(ty, _)| ty.clone());
                (AffixInfo::from_raw(m), types.collect())
            })
            .collect();
        let mut foulborn_map = HashMap::new();
        for (title, m) in json("foulborn_map.json").as_object().into_iter().flatten() {
            let pairs = m
                .as_object()
                .into_iter()
                .flatten()
                .map(|(a, b)| (a.clone(), b.as_str().unwrap_or_default().to_string()))
                .collect();
            foulborn_map.insert(title.clone(), pairs);
        }
        let mut cluster_jewels = HashMap::new();
        let clusters = json("cluster_jewels.json");
        for (base, j) in clusters["jewels"].as_object().into_iter().flatten() {
            cluster_jewels.insert(
                base.clone(),
                ClusterJewelInfo {
                    size: j["size"].as_str().unwrap_or_default().to_string(),
                    skills: j["skills"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(id, s)| (id.clone(), cluster_skill(s)))
                        .collect(),
                    min_nodes: j["minNodes"].as_f64().unwrap_or(0.0),
                    max_nodes: j["maxNodes"].as_f64().unwrap_or(0.0),
                },
            );
        }
        let scalability =
            ModScalability::from_json(&json("mod_scalability.json")).unwrap_or_default();
        let crucible = json("crucible_tag_uniques.json");
        let titles = |k: &str| -> BTreeSet<String> {
            crucible[k].as_object().into_iter().flatten().map(|(t, _)| t.clone()).collect()
        };
        ItemData {
            bases: data.bases.clone(),
            item_mods,
            rare_like_uniques,
            foulborn_map,
            cluster_jewels,
            master_mods,
            essences,
            enchantments: crate::enchant::from_json(&json("enchantments.json")),
            crucible: crate::crucible::from_json(&json("crucible.json")),
            vestigial: crate::implicit::from_json(&json("vestigial.json")),
            delve_drops: drops("delve_drop_only.json"),
            incursion_drops: drops("incursion_drop_only.json"),
            scalability,
            caster_crucible_uniques: titles("caster"),
            minion_crucible_uniques: titles("minion"),
        }
    }
}

/// A roll position: one value, or one per number (for mods whose numbers roll separately).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum RollRange {
    One(f64),
    Each(Vec<f64>),
}

impl RollRange {
    /// As the [`Range`] that [`apply_range`] takes.
    pub fn to_range(&self) -> Range {
        match self {
            RollRange::One(r) => Range::All(*r),
            RollRange::Each(rs) => Range::Each(rs.clone()),
        }
    }
}

/// The line flags PoB knows (its `lineFlags`): `{crafted}`, `(implicit)` and the like.
pub const LINE_FLAGS: &[&str] = &[
    "crafted",
    "crucible",
    "custom",
    "disabled",
    "eater",
    "enchant",
    "exarch",
    "fractured",
    "implicit",
    "scourge",
    "synthesis",
    "mutated",
    "unscalable",
    "prefix",
    "suffix",
    "unveiled",
    "vestigial",
];

/// One mod line of an item.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModLine {
    /// The text, with tags removed. It may still hold roll ranges like `(10-20)`.
    pub line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<RollRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range_from_value: Option<bool>,
    /// Multiplier from catalysts and magnitude effects.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_scalar: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_value_scalar: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mod_group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrupted_range: Option<f64>,
    /// Text the mod parser couldn't read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<String>,
    /// Stat order, for sorting lines like the game.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
    /// For Foulborn uniques: this line's mod id, and the id it changes into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mod_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_mod_id: Option<String>,
    /// An enchant PoB added from the base, not from the item text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_from_base: Option<bool>,
    /// Set line flags ([`LINE_FLAGS`]), each written as `flag: true`. `flatten` puts the map's
    /// entries next to the other fields instead of under their own key.
    #[serde(flatten)]
    pub flags: BTreeMap<String, bool>,
    pub mod_tags: Vec<String>,
    /// Variants (1-based) this line belongs to; `None` means all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_list: Option<BTreeSet<usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_list: Option<BTreeSet<usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_group_list: Option<BTreeSet<usize>>,
    /// The mods this line parses to (empty if it didn't parse).
    #[serde(skip)]
    pub mods: Vec<Mod>,
    /// Whether the mod parser recognised the line at all (PoB's `modList` being set).
    #[serde(skip)]
    pub parsed: bool,
}

impl ModLine {
    /// Whether a line flag is set.
    pub fn has(&self, flag: &str) -> bool {
        self.flags.get(flag).copied().unwrap_or(false)
    }

    pub(crate) fn set(&mut self, flag: &str) {
        self.flags.insert(flag.to_string(), true);
    }
}

/// A rolled affix of a crafted item (`Prefix: {range:0.5}ModId`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Affix {
    pub mod_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<RollRange>,
    pub fractured: bool,
}

/// Prefixes or suffixes, with an optional limit on how many the item can have.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AffixList {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    pub list: Vec<Affix>,
}

/// An "N% increased <tags> modifier magnitudes" effect on the item.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModMagnitude {
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub any_tags: Option<Vec<String>>,
    pub quality: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiplier: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mod_type: Option<String>,
}

/// A socket: colour letter and link group.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Socket {
    pub color: String,
    pub group: u32,
}

/// Attribute and level requirements.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Requirements {
    pub str: f64,
    pub dex: f64,
    pub int: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
}

/// A base line of the item text, with the variants it applies to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BaseLine {
    pub variant_list: Option<BTreeSet<usize>>,
    pub version_list: Option<BTreeSet<usize>>,
    pub variant_group_list: Option<BTreeSet<usize>>,
}

/// Writes only the base line names, sorted (PoB's fixture lists the keys of its table).
fn base_line_names<S: serde::Serializer>(
    lines: &[(String, BaseLine)],
    s: S,
) -> Result<S::Ok, S::Error> {
    let names: BTreeSet<&String> = lines.iter().map(|(n, _)| n).collect();
    s.collect_seq(names)
}

/// A parsed item: PoB's item object after `ParseRaw`.
///
/// Fields mirror PoB's names (`serde` writes them in PoB's spelling, which the tests compare).
/// `Option<bool>` fields are ones PoB only sets when true; plain `bool` ones it always sets.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedItem {
    #[serde(skip)]
    pub raw: String,
    /// The item's id in its build (PoB's `item.id`), used in its mods' source.
    #[serde(skip)]
    pub id: Option<u32>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_name: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub item_type: Option<String>,
    /// `NORMAL`, `MAGIC`, `RARE`, `UNIQUE`, `RELIC` (or another PoB colour name).
    pub rarity: String,
    pub name_prefix: String,
    pub name_suffix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_level: Option<f64>,
    #[serde(rename = "uniqueID", skip_serializing_if = "Option::is_none")]
    pub unique_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub league: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class_restriction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corrupted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirrored: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fractured: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synthesised: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub veiled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crafted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scourge: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crucible: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implicit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foil_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jewel_radius_label: Option<String>,
    /// PoB's 1-based radius number. For a "Variable" radius PoB reads it from the jewel's mods
    /// later (in `BuildModList`), so it stays `None` here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jewel_radius_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_alt_variant: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_alt_variant2: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_alt_variant3: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_alt_variant4: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_alt_variant5: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_alt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_alt2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_alt3: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_alt4: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_alt5: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_version: Option<f64>,
    pub uses_variant_groups: bool,
    pub allow_duplicate_variants: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub talisman_tier: Option<f64>,
    /// Catalyst number (1-based index into PoB's catalyst list).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalyst: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalyst_quality: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_strands: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intangibility: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreleased: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implicits_cannot_be_changed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_be_anointed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_have_two_enchants: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_have_three_enchants: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_have_four_enchants: Option<bool>,
    #[serde(
        rename = "HasElderShaperAndAllConquerorInfluences",
        skip_serializing_if = "Option::is_none"
    )]
    pub has_elder_shaper_and_all_conqueror_influences: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_have_eldritch_influence: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_have_only_support_skills_crucible_tree: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_have_shield_crucible_tree: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_have_two_handed_sword_crucible_tree: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restrict_tag: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_caster: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_attack: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restrict_damage_type: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_cold_damage: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_fire_damage: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_lightning_damage: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_chaos_damage: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_physical_damage: Option<bool>,
    pub affix_limit: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cluster_jewel_skill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cluster_jewel_node_count: Option<f64>,
    /// Weapon or armour stat lines from a game copy (recomputed by PoB, so ignored).
    #[serde(rename = "hidden_specs", skip_serializing_if = "Option::is_none")]
    pub hidden_specs: Option<bool>,
    pub foulborn: bool,
    pub vestigial: bool,
    pub advanced_copy: bool,
    pub is_unique: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corruptible: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_be_influenced: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_socket_color: Option<String>,
    pub abyssal_socket_count: u32,
    /// Influence keys (`shaper`, `elder`, `adjudicator`, ...), in PoB's order.
    pub influences: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_list: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version_list: Option<Vec<String>>,
    /// Variant group → variant → versions it's eligible for (0 = any version).
    pub variant_groups: BTreeMap<usize, BTreeMap<usize, BTreeSet<usize>>>,
    pub variant_group_selections: BTreeMap<usize, usize>,
    pub requirements: Requirements,
    pub sockets: Vec<Socket>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upgrade_paths: Option<Vec<String>>,
    pub prefixes: AffixList,
    pub suffixes: AffixList,
    /// Base lines by base name, in the order they appear in the text. (PoB keeps them in a
    /// table, and `BuildRaw` writes them in Lua's table order; see docs/upstream-quirks.md, Q20.)
    #[serde(serialize_with = "base_line_names")]
    pub base_lines: Vec<(String, BaseLine)>,
    /// Defence values and their roll percentiles as a game copy or PoB writes them
    /// (`Armour`, `Evasion`, `EnergyShield`, `Ward`, `ArmourBasePercentile`, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub armour_data: Option<BTreeMap<String, f64>>,
    /// Whether the base is a cluster jewel (PoB writes the cluster specs only then).
    #[serde(skip)]
    pub is_cluster_jewel: bool,
    /// A "Variable" radius: the radius number comes from the jewel's mods, read by
    /// [`ParsedItem::build_mod_list`].
    #[serde(skip)]
    pub defer_radius: bool,
    /// What [`ParsedItem::build_mod_list`] computed (PoB's mod lists and item data).
    #[serde(skip)]
    pub mods: Option<crate::modlist::ItemMods>,
    pub mod_magnitude_mods: Vec<ModMagnitude>,
    pub enchant_mod_lines: Vec<ModLine>,
    pub scourge_mod_lines: Vec<ModLine>,
    pub implicit_mod_lines: Vec<ModLine>,
    pub explicit_mod_lines: Vec<ModLine>,
    pub crucible_mod_lines: Vec<ModLine>,
    pub class_requirement_mod_lines: Vec<ModLine>,
    pub buff_mod_lines: Vec<ModLine>,
}

impl ParsedItem {
    /// PoB's `CheckModLineVariant` for a line's variant lists: whether the line applies to the
    /// selected variant (or variant groups and version).
    pub fn check_variant(
        &self,
        variant_list: &Option<BTreeSet<usize>>,
        version_list: &Option<BTreeSet<usize>>,
        group_list: &Option<BTreeSet<usize>>,
    ) -> bool {
        let it = self;
        if it.uses_variant_groups {
            if let Some(versions) = version_list {
                let selected = it.selected_version.map(|v| v as usize);
                if !selected.is_some_and(|v| versions.contains(&v)) {
                    return false;
                }
            }
            if let Some(groups) = group_list {
                let Some(variants) = variant_list else { return false };
                return groups.iter().any(|g| {
                    it.variant_group_selections.get(g).is_some_and(|v| variants.contains(v))
                });
            }
            return variant_list.is_none();
        }
        // The main variant, or any alternate variant the item has (e.g. Watcher's Eye-like
        // uniques with two or more variant choices).
        let Some(vs) = variant_list else { return true };
        let has = |v: Option<f64>| v.is_some_and(|v| vs.contains(&(v as usize)));
        has(it.variant)
            || (it.has_alt_variant == Some(true) && has(it.variant_alt))
            || (it.has_alt_variant2 == Some(true) && has(it.variant_alt2))
            || (it.has_alt_variant3 == Some(true) && has(it.variant_alt3))
            || (it.has_alt_variant4 == Some(true) && has(it.variant_alt4))
            || (it.has_alt_variant5 == Some(true) && has(it.variant_alt5))
    }

    pub fn check_line(&self, ml: &ModLine) -> bool {
        self.check_variant(&ml.variant_list, &ml.version_list, &ml.variant_group_list)
    }

    /// PoB's `GetModLineVariantCount`.
    pub fn line_variant_count(&self, ml: &ModLine) -> u32 {
        let it = self;
        let Some(variants) = ml.variant_list.as_ref().filter(|_| it.allow_duplicate_variants)
        else {
            return u32::from(self.check_line(ml));
        };
        let has = |v: Option<f64>| v.is_some_and(|v| variants.contains(&(v as usize)));
        let mut count = u32::from(has(it.variant));
        let alts = [
            (it.has_alt_variant, it.variant_alt),
            (it.has_alt_variant2, it.variant_alt2),
            (it.has_alt_variant3, it.variant_alt3),
            (it.has_alt_variant4, it.variant_alt4),
            (it.has_alt_variant5, it.variant_alt5),
        ];
        for (on, v) in alts {
            if on == Some(true) && has(v) {
                count += 1;
            }
        }
        count
    }
}
