//! Mods, the stores that hold them, and the engine that queries them.
//!
//! A *mod* (modifier) is one effect, like "+10 to Strength". [`Mod`] holds its name, type,
//! value, flags and *tags* (conditions such as "while on Low Life"). [`ModList`] and [`ModDb`]
//! store mods, [`ModQuery`] sums them up (`sum`, `more`, `flag`, ...), and `EvalMod` (in
//! `eval.rs`) applies each mod's tags first. This is a port of Path of Building's Lua classes
//! `ModStore`, `ModList` and `ModDB`.

mod actor;
mod eval;
mod generated;
mod lua;
pub mod precision;
mod query;
mod source;
mod store;
mod tag;
mod value;

use pob_types::{KeywordFlags, ModFlags, ModName, ModType};
use serde::Deserialize;

pub use actor::{Actor, GemLookup, ItemView, get_actor, install_gem_lookup};
pub use eval::gem_is_type;
pub use lua::ActorRef;
pub use query::{Combined, GlobalLimits, ModQuery, ModRead, TabulateRow};
pub use source::ModSource;
pub use store::{
    GemInfo, ModCfg, ModDb, ModList, ModStorage, ModStorageDyn, convert_mod_chain,
    match_keyword_flags, replace_mod_chain,
};
pub use tag::{Sockets, SocketsName, Tag};
pub use value::{
    AscendancyNode, ConqueredBy, Conqueror, ConquerorId, DataValue, Explode, ExtraJewelFuncRef,
    ItemRequirement, JewelFuncRef, KeyedData, LinkedSupport, ListValue, ModPayload, ModValue,
    ParserEntry, PropertyPayload, SelfDamage, SkillGrant,
};

/// One modifier, e.g. "+10 to Strength" is name `Strength`, type `BASE`, value 10.
///
/// `#[serde(try_from = "ModRepr")]` makes serde read a `ModRepr` first and then convert it
/// with the `TryFrom` impl below, which can reject bad data.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "ModRepr")]
pub struct Mod {
    pub name: ModName,
    /// `None` where PoB's data passes `nil` as the type (see docs/upstream-quirks.md, Q2).
    pub ty: Option<ModType>,
    pub value: ModValue,
    pub flags: ModFlags,
    pub keyword_flags: KeywordFlags,
    pub source: ModSource,
    pub tags: Vec<Tag>,
    /// Set on a mod added by a replace (`replaced`) or a convert (`converted`). Later replaces
    /// and converts in the same store skip such mods, as in PoB (see docs/upstream-quirks.md,
    /// Q12). `pub(crate)` keeps these visible inside this crate only.
    pub(crate) replaced: bool,
    pub(crate) converted: bool,
    /// The equipment slot an item mod came from (`"Weapon 1"`, `"Ring 2"`, ...), set when PoB
    /// builds an item's per-slot mod list (`sourceSlot`).
    pub source_slot: Option<String>,
}

/// A mod in the shape PoB writes it (field names like `keywordFlags`), before checking.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModRepr {
    name: ModName,
    #[serde(rename = "type")]
    ty: Option<ModType>,
    value: RawValue,
    #[serde(default)]
    flags: RawFlags,
    #[serde(default)]
    keyword_flags: KeywordFlags,
    source: Option<String>,
    #[serde(default)]
    tags: Vec<Option<Tag>>,
    source_slot: Option<String>,
}

/// A mod's `flags` as written: normally a bitmask, but a few PoB mods pass a tag table there by
/// mistake (see docs/upstream-quirks.md, Q1).
#[derive(Deserialize)]
#[serde(untagged)]
enum RawFlags {
    Bits(ModFlags),
    Misplaced(serde::de::IgnoredAny),
}

impl Default for RawFlags {
    fn default() -> Self {
        RawFlags::Bits(ModFlags::empty())
    }
}

/// A mod's raw value. `#[serde(untagged)]` tries each variant in order until one fits.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawValue {
    Bool(bool),
    Number(f64),
    List(ListValue),
}

impl TryFrom<ModRepr> for Mod {
    type Error = String;

    fn try_from(r: ModRepr) -> Result<Mod, String> {
        let value = match (r.ty, r.value) {
            (_, RawValue::Bool(b)) => ModValue::Bool(b),
            (_, RawValue::Number(n)) => ModValue::Number(n),
            (Some(ModType::List), RawValue::List(l)) => ModValue::List(Box::new(l)),
            // A numeric mod whose value stayed a string (`value = "10"`). Lua converts such
            // strings in arithmetic, so we read it as a number (see docs/upstream-quirks.md, Q11).
            (_, RawValue::List(l)) => match l {
                ListValue::Str(s) => ModValue::Number(
                    lua::parse_number(&s)
                        .ok_or_else(|| format!("{}: non-numeric value {s:?}", r.name))?,
                ),
                other => {
                    return Err(format!(
                        "{}: a table value on a {} mod: {other:?}",
                        r.name,
                        r.ty.map_or("nil", ModType::name)
                    ));
                }
            },
        };
        // PoB walks tags with Lua's `ipairs`, which stops at the first nil, so tags after a
        // hole are never seen. `map_while` does the same (see docs/upstream-quirks.md, Q10).
        let tags = r.tags.into_iter().map_while(|t| t).collect();
        Ok(Mod {
            name: r.name,
            ty: r.ty,
            value,
            // PoB would fail on a misplaced tag table as soon as the mod is queried
            // (`band(flags, table)`); every bit set makes it match no query instead.
            flags: match r.flags {
                RawFlags::Bits(f) => f,
                RawFlags::Misplaced(_) => ModFlags::all(),
            },
            keyword_flags: r.keyword_flags,
            source: r.source.as_deref().map_or(ModSource::Unset, ModSource::parse),
            tags,
            replaced: false,
            converted: false,
            source_slot: r.source_slot,
        })
    }
}

/// Writes a mod in PoB's shape (`name`, `type`, `value`, `flags`, `keywordFlags`, `source`,
/// `tags`), which [`Mod`]'s `Deserialize` reads back.
impl serde::Serialize for Mod {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(None)?;
        m.serialize_entry("name", &self.name)?;
        if let Some(ty) = self.ty {
            m.serialize_entry("type", &ty)?;
        }
        m.serialize_entry("value", &self.value)?;
        m.serialize_entry("flags", &self.flags)?;
        m.serialize_entry("keywordFlags", &self.keyword_flags)?;
        if self.source != ModSource::Unset {
            m.serialize_entry("source", &self.source.to_string())?;
        }
        if !self.tags.is_empty() {
            m.serialize_entry("tags", &self.tags)?;
        }
        if let Some(slot) = &self.source_slot {
            m.serialize_entry("sourceSlot", slot)?;
        }
        m.end()
    }
}
