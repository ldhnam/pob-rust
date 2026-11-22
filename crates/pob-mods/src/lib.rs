//! Mods (upstream `modLib.createMod` tables), their tags and values, `ModList`/`ModDb` storage,
//! and (from T2.4) the query engine.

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

pub use actor::{Actor, GemLookup, ItemView, get_actor};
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
    AscendancyNode, ConqueredBy, Conqueror, ConquerorId, DataValue, Explode, ItemRequirement,
    JewelFuncRef, KeyedData, LinkedSupport, ListValue, ModPayload, ModValue, PropertyPayload,
    SelfDamage, SkillGrant,
};

/// One modifier.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "ModRepr")]
pub struct Mod {
    pub name: ModName,
    /// `None` where upstream data passes `nil` as the type (quirk Q2).
    pub ty: Option<ModType>,
    pub value: ModValue,
    pub flags: ModFlags,
    pub keyword_flags: KeywordFlags,
    pub source: ModSource,
    pub tags: Vec<Tag>,
    /// Upstream sets `mod.replaced` on a mod put in by `ModDB:ReplaceMod`, and `mod.converted`
    /// on one put in by `ModDB:ConvertMod`; such mods aren't matched by later replaces/converts
    /// in the same store (quirk Q12).
    pub(crate) replaced: bool,
    pub(crate) converted: bool,
}

/// A mod as upstream writes it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModRepr {
    name: ModName,
    #[serde(rename = "type")]
    ty: Option<ModType>,
    value: RawValue,
    #[serde(default)]
    flags: ModFlags,
    #[serde(default)]
    keyword_flags: KeywordFlags,
    source: Option<String>,
    #[serde(default)]
    tags: Vec<Option<Tag>>,
}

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
            // A numeric mod whose value stayed a string (`value = "10"`): Lua converts it in
            // arithmetic, so it's a number (quirk Q11).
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
        // Upstream walks tags with `ipairs`, which stops at the first nil: tags after a hole are
        // never seen (quirk Q10).
        let tags = r.tags.into_iter().map_while(|t| t).collect();
        Ok(Mod {
            name: r.name,
            ty: r.ty,
            value,
            flags: r.flags,
            keyword_flags: r.keyword_flags,
            source: r.source.as_deref().map_or(ModSource::Unset, ModSource::parse),
            tags,
            replaced: false,
            converted: false,
        })
    }
}

/// Serializes in upstream's shape (`name`, `type`, `value`, `flags`, `keywordFlags`, `source`,
/// with tags under `tags`), which [`Mod`]'s `Deserialize` reads back.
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
        m.end()
    }
}
