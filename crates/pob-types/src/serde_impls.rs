//! `serde` support, compiled only with the `serde` feature.
//!
//! The encodings match how Path of Building writes these values in its Lua tables and JSON
//! exports: interned keys and mod types as strings, skill types as their numeric id, and flag
//! sets as their numeric bits. Two small macros generate the repeated impls.

use serde::de::{self, Deserialize, Deserializer};
use serde::{Serialize, Serializer};

use crate::{KeywordFlags, ModFlags, ModName, ModType, SKILL_TYPE_COUNT, SkillType, StatKey, Var};

/// Serializes an interned key type as its string.
///
/// `'de` is the lifetime of the input being parsed. Reading into `Cow<str>` borrows the
/// string when the input allows it and only copies when it must.
macro_rules! string_key {
    ($t:ty) => {
        impl Serialize for $t {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = std::borrow::Cow::<'de, str>::deserialize(d)?;
                Ok(<$t>::new(&s))
            }
        }
    };
}
string_key!(ModName);
string_key!(StatKey);
string_key!(Var);

impl Serialize for ModType {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for ModType {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<'de, str>::deserialize(d)?;
        ModType::from_name(&s).ok_or_else(|| de::Error::custom(format!("unknown mod type {s:?}")))
    }
}

impl Serialize for SkillType {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for SkillType {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let id = u8::deserialize(d)?;
        SkillType::from_id(id).ok_or_else(|| {
            de::Error::custom(format!("skill type id {id} is outside 1..={SKILL_TYPE_COUNT}"))
        })
    }
}

/// Serializes a flag set as its raw number.
macro_rules! bits {
    ($t:ty) => {
        impl Serialize for $t {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_u64(self.bits())
            }
        }
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                // Keep unknown bits: PoB ORs raw numbers together, so any bit may appear.
                Ok(<$t>::from_bits_retain(u64::deserialize(d)?))
            }
        }
    };
}
bits!(ModFlags);
bits!(KeywordFlags);
