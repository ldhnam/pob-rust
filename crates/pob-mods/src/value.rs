//! Mod values: numbers, booleans, and the typed payloads of `LIST` mods.

use serde::{Deserialize, Serialize};

use crate::Mod;

/// A mod's value (upstream `mod.value`).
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

/// The payload of a `LIST` mod. Upstream uses free-form Lua tables; these are the shapes in its
/// ModCache (audited by the `modcache_types` test), so new shapes fail loudly.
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
    /// `JewelFunc`: a radius jewel function. Upstream stores a Lua closure; we store which
    /// ModParser entry made it and the line's captures (`pob_modparser::jewel_func` runs it).
    JewelFunc(JewelFuncRef),
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModPayload {
    #[serde(rename = "mod")]
    pub inner: Box<Mod>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_allies: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_allies: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyPayload {
    pub value: Box<Mod>,
}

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

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ItemRequirement {
    pub count: u32,
    /// The multiplier variable that counts the items (e.g. `"CrusaderItem"`).
    pub multiplier: pob_types::Var,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyedData {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<DataValue>,
    /// How to combine with an existing value (`SkillData`), e.g. `"MAX"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConqueredBy {
    pub id: u32,
    pub conqueror: Conqueror,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Conqueror {
    pub id: ConquerorId,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AscendancyNode {
    pub name: String,
    pub side: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Explode {
    pub amount: f64,
    pub chance: f64,
    pub key_of_scaled_mod: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelfDamage {
    pub damage_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_damage: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dmg_mult: Option<f64>,
}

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
            // JSON has no infinity; the exporter writes `math.huge` as "inf" (read back by Mod).
            ModValue::Number(n) if n.is_infinite() => {
                s.serialize_str(if *n > 0.0 { "inf" } else { "-inf" })
            }
            ModValue::Number(n) => s.serialize_f64(*n),
            ModValue::Bool(b) => s.serialize_bool(*b),
            ModValue::List(l) => l.serialize(s),
        }
    }
}

/// Which radius jewel function a `JewelFunc` mod holds.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JewelFuncRef {
    /// `Other`, `Self`, `SelfUnalloc` or `Threshold`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The `jewelFuncList` key (lower case).
    pub key: String,
    /// The line's captures for pattern entries (`None` for exact-line entries).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caps: Option<Vec<String>>,
}
