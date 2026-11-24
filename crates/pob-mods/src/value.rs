//! Mod values: numbers, booleans, and the typed payloads of `LIST` mods.
//!
//! [`ModValue`] is what a mod holds. Most mods hold a number; `LIST` mods hold a
//! [`ListValue`], and each of its variants has its own struct here (a granted skill, a nested
//! mod, keyed data, ...). The structs use serde attributes to read and write Path of
//! Building's field names: `rename_all = "camelCase"` maps `skill_id` to `skillId`,
//! `deny_unknown_fields` rejects fields we don't know, and `skip_serializing_if` leaves out
//! empty fields when writing.

use serde::{Deserialize, Serialize};

use crate::Mod;

/// A mod's value.
#[derive(Debug, Clone, PartialEq)]
pub enum ModValue {
    Number(f64),
    Bool(bool),
    List(Box<ListValue>),
}

impl ModValue {
    /// The number, if this is a number.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            ModValue::Number(n) => Some(*n),
            _ => None,
        }
    }
}

/// The payload of a `LIST` mod.
///
/// PoB uses free-form Lua tables here. These variants are the shapes found in its ModCache
/// (checked by the `modcache_types` test), so a new shape fails loudly. `#[serde(untagged)]`
/// picks the first variant whose fields fit, so the order of variants matters.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ListValue {
    /// A name: `Keystone`, `ClusterJewelNotable`, `AddToClusterJewelNode`.
    Str(String),
    /// A mod applied to something else: `MinionModifier`, `EnemyModifier`, `ExtraSkillMod`,
    /// `ExtraAura`, `ExtraAuraEffect`, `ExtraLinkEffect`, `GrantReservedManaAsAura`.
    Mod(ModPayload),
    /// A mod applied to a socket or group: `SocketProperty`, `GroupProperty`.
    Property(PropertyPayload),
    /// A granted or supported skill: `ExtraSkill`, `ExtraSupport`, `ExtraCurse`,
    /// `ExtraMinionSkill`.
    Skill(SkillGrant),
    /// A keyed value: `GemProperty`, `SkillData`, `JewelData`, `WeaponData`, `ArmourData`,
    /// `ImpossibleEscapeKeystones`.
    Data(KeyedData),
    /// `GrantedAscendancyNode`.
    AscendancyNode(AscendancyNode),
    /// `ExplodeMod`.
    Explode(Explode),
    /// `*SelfDamage` (Scold's Bridle, Eye of Innocence, ...).
    SelfDamage(SelfDamage),
    /// `LinkedSupport`.
    LinkedSupport(LinkedSupport),
    /// `JewelFunc`: a radius jewel function. PoB stores a Lua closure; we store which mod
    /// parser entry made it and the line's captures (`pob_modparser::jewel_func` runs it).
    JewelFunc(JewelFuncRef),
    /// `ExtraJewelFunc`: a radius effect that a passive gives to the jewels socketed near it
    /// (e.g. "Non-Unique Jewels cause ... in a Large Radius to ..."). Like `JewelFunc`, PoB
    /// stores a Lua closure; we store the entry that made it (`pob_modparser::extra_jewel_func`
    /// rebuilds it).
    ExtraJewelFunc(ExtraJewelFuncRef),
}

/// A mod to apply to something else (minions, enemies, a skill, ...).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModPayload {
    /// The nested mod. `Box` is needed because a `Mod` can contain this struct again.
    #[serde(rename = "mod")]
    pub inner: Box<Mod>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_allies: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_allies: bool,
    /// `MinionModifier` only: the minion type the mod is for (e.g. a Herald of Agony crawler).
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub minion_type: Option<String>,
}

/// A mod to apply to a socket or gem group.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyPayload {
    pub value: Box<Mod>,
}

/// A skill granted or supported by an item or passive.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillGrant {
    /// Missing when the skill is picked at random (e.g. "Curse ... with a random Hex").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub triggered: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_supports: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger_chance: Option<f64>,
    /// A stat value PoB writes into the table when the grant comes from a skill's stat map
    /// (`mergeLevelMod` sets `value` on any table value without a nested mod).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub applies_to_granted_skills: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apply_to_player: bool,
    /// Needs a number of items of a kind (e.g. "if 5 Crusader Items are Equipped").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_requirement: Option<ItemRequirement>,
    /// The granting item, lower case (e.g. `"queen's demand"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// A requirement on how many items of a kind are equipped.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ItemRequirement {
    pub count: u32,
    /// The multiplier variable that counts the items (e.g. `"CrusaderItem"`).
    pub multiplier: pob_types::Var,
}

/// A value stored under a key, e.g. a `SkillData` entry.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyedData {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<DataValue>,
    /// How to combine with an existing value (`SkillData`), e.g. `"MAX"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge: Option<String>,
    /// Which field scaling changes. Only `"value"` has an effect for keyed data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_of_scaled_mod: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyword_list: Option<Vec<String>>,
}

/// A keyed value's value.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum DataValue {
    Bool(bool),
    Number(f64),
    Str(String),
    /// `JewelData` `conqueredBy` (timeless jewels).
    ConqueredBy(ConqueredBy),
}

/// Which conqueror a timeless jewel belongs to, and its seed `id`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConqueredBy {
    pub id: u32,
    pub conqueror: Conqueror,
}

/// A timeless jewel conqueror: its id and its kind (e.g. `"vaal"`).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Conqueror {
    pub id: ConquerorId,
    #[serde(rename = "type")]
    pub kind: String,
}

/// An ascendancy notable granted by an item, by name.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AscendancyNode {
    pub name: String,
    pub side: String,
}

/// An "enemies explode on death" effect. `key_of_scaled_mod` names the field (`"amount"` or
/// `"chance"`) that scaling changes.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Explode {
    pub amount: f64,
    pub chance: f64,
    pub key_of_scaled_mod: String,
    #[serde(rename = "type")]
    pub kind: String,
}

/// Damage an item deals to its wearer.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelfDamage {
    pub damage_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_damage: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dmg_mult: Option<f64>,
}

/// Supports gems in another slot, named by `target_slot_name`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkedSupport {
    pub target_slot_name: String,
}

/// A conqueror id: a number for the original conquerors, a string like `"2_v2"` for later ones.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ConquerorId {
    Number(u32),
    Str(String),
}

impl Serialize for ModValue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            // JSON has no infinity, so infinite values are written as "inf" / "-inf", the
            // same as the exporter. `Mod`'s deserializer reads them back.
            ModValue::Number(n) if n.is_infinite() => {
                s.serialize_str(if *n > 0.0 { "inf" } else { "-inf" })
            }
            ModValue::Number(n) => s.serialize_f64(*n),
            ModValue::Bool(b) => s.serialize_bool(*b),
            ModValue::List(l) => l.serialize(s),
        }
    }
}

/// An `ExtraJewelFunc` value: the radius it applies in, and how to rebuild its function.
///
/// PoB's JSON shows only `radius` and `type` (functions aren't written out), so `entry` is
/// skipped by serde and compares as part of `PartialEq` only.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtraJewelFuncRef {
    /// `Small`, `Medium`, `Large`, ...
    pub radius: String,
    /// Always `Other` in PoB's data.
    #[serde(rename = "type")]
    pub kind: String,
    /// The mod parser entry that made the function, filled in by the parser.
    #[serde(skip)]
    pub entry: Option<ParserEntry>,
}

/// A mod parser table entry and the captures it was called with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParserEntry {
    /// The pattern table, e.g. `specialModList`.
    pub table: String,
    /// The entry's pattern.
    pub pattern: String,
    /// The line's captures (`None` where a capture didn't match).
    pub caps: Vec<Option<String>>,
}

/// Which radius jewel function a `JewelFunc` mod holds.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JewelFuncRef {
    /// `Other`, `Self`, `SelfUnalloc` or `Threshold`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The key in PoB's `jewelFuncList` table (lower case).
    pub key: String,
    /// The line's captures for pattern entries (`None` for exact-line entries).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caps: Option<Vec<String>>,
}
