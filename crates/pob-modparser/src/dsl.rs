//! A small DSL mirroring upstream's mod-building calls, used by the helpers and by ported or
//! transpiled ModParser function entries:
//!
//! - [`create_mod`]: `modLib.createMod(name, type, value, ...)` with Lua's positional varargs;
//! - [`md`] / [`flag`]: `mod(name, type, value)` / `flag(name)` with builder methods;
//! - [`tag!`](crate::tag): a tag from a Lua-style table literal (`tag!({ "type": "Condition", "var": "LowLife" })`);
//! - [`mods!`](crate::mods): a list of mods.

use pob_mods::{ListValue, Mod, ModSource, ModValue, Tag};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType};
use serde_json::Value;

/// One extra argument of `mod(...)`.
#[derive(Debug, Clone)]
pub enum Arg {
    /// A string: the source, when first.
    Str(String),
    /// A number: flags or keyword flags, by position.
    Num(u64),
    /// A tag.
    Tag(Tag),
    /// `nil`.
    Nil,
}

impl From<Tag> for Arg {
    fn from(t: Tag) -> Arg {
        Arg::Tag(t)
    }
}

/// `modLib.createMod(name, type, value, ...)`: argument 1 is the source if it's a string,
/// argument 2 the flags and argument 3 the keyword flags if they're numbers (each checked at its
/// own position), and the tags start after the last one recognised. Tags are read like `ipairs`:
/// up to the first `nil` (or non-table) argument.
pub fn create_mod(name: &str, ty: ModType, value: ModValue, args: &[Arg]) -> Mod {
    let mut m = Mod::new(ModName::new(name), ty, value);
    let mut tag_start = 0;
    if let Some(Arg::Str(s)) = args.first() {
        m.source = ModSource::parse(s);
        tag_start = 1;
    }
    if let Some(Arg::Num(f)) = args.get(1) {
        m.flags = ModFlags::from_bits_retain(*f);
        tag_start = 2;
    }
    if let Some(Arg::Num(k)) = args.get(2) {
        m.keyword_flags = KeywordFlags::from_bits_retain(*k);
        tag_start = 3;
    }
    for a in args.iter().skip(tag_start) {
        match a {
            Arg::Tag(t) => m.tags.push(t.clone()),
            _ => break,
        }
    }
    m
}

/// `mod(name, type, value)`; add flags, keyword flags, a source or tags with the builder methods.
pub fn md(name: &str, ty: &str, value: impl Into<ModValue>) -> Mod {
    let ty = ModType::from_name(ty).unwrap_or_else(|| panic!("unknown mod type {ty:?}"));
    Mod::new(ModName::new(name), ty, value.into())
}

/// `flag(name)`: `mod(name, "FLAG", true)`.
pub fn flag(name: &str) -> Mod {
    Mod::new(ModName::new(name), ModType::Flag, ModValue::Bool(true))
}

/// A LIST mod value from a Lua-style table (nested mods may keep positional tags).
pub fn list_value(mut v: Value) -> ModValue {
    crate::tables::normalize_lua_mods(&mut v);
    let lv: ListValue =
        serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("LIST value {v}: {e}"));
    ModValue::List(Box::new(lv))
}

/// Builder methods for [`Mod`].
pub trait ModBuild {
    fn flags(self, f: u64) -> Mod;
    fn kw(self, k: u64) -> Mod;
    fn source(self, s: &str) -> Mod;
    fn tag(self, t: Tag) -> Mod;
}

impl ModBuild for Mod {
    fn flags(mut self, f: u64) -> Mod {
        self.flags = ModFlags::from_bits_retain(f);
        self
    }
    fn kw(mut self, k: u64) -> Mod {
        self.keyword_flags = KeywordFlags::from_bits_retain(k);
        self
    }
    fn source(mut self, s: &str) -> Mod {
        self.source = ModSource::parse(s);
        self
    }
    fn tag(mut self, t: Tag) -> Mod {
        self.tags.push(t);
        self
    }
}

/// A tag from a Lua-style table literal: `tag!({ "type": "Condition", "var": "LowLife" })`.
#[macro_export]
macro_rules! tag {
    ($($json:tt)+) => {
        serde_json::from_value::<pob_mods::Tag>(serde_json::json!($($json)+)).expect("valid tag")
    };
}

/// A list of mods: `mods![md("Life", "BASE", 10.0), flag("X")]`.
#[macro_export]
macro_rules! mods {
    ($($m:expr),* $(,)?) => { vec![$($m),*] };
}
