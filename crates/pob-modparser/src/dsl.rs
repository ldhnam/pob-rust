//! A small DSL (a set of short helper functions and macros) that mirrors the way Path of
//! Building's Lua code builds mods, so hand-ported code reads like the original. The Rust
//! helpers in [`crate::helpers`] and the tests use it; the transpiled functions use
//! [`crate::lua_rt`] instead.
//!
//! - [`create_mod`]: `modLib.createMod(name, type, value, ...)` with Lua's positional varargs;
//! - [`md`] / [`flag`]: `mod(name, type, value)` / `flag(name)`, plus [`ModBuild`] methods;
//! - [`tag!`](crate::tag): a tag from a Lua-style table literal, e.g.
//!   `tag!({ "type": "Condition", "var": "LowLife" })`;
//! - [`mods!`](crate::mods): a list of mods.

use pob_mods::{ListValue, Mod, ModSource, ModValue, Tag};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType};
use serde_json::Value;

/// One extra argument of `mod(...)`, after name, type and value. Lua lets these be any type,
/// so the enum says which one was passed.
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

// `From` lets callers write `tag.into()` where an `Arg` is expected.
impl From<Tag> for Arg {
    fn from(t: Tag) -> Arg {
        Arg::Tag(t)
    }
}

/// `modLib.createMod(name, type, value, ...)`.
///
/// Of the extra arguments, the first is the source if it's a string, the second the flags and
/// the third the keyword flags if they're numbers (each checked at its own position). Tags
/// start after the last one recognised and are read like `ipairs`: up to the first `nil` (or
/// non-tag) argument.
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

/// `mod(name, type, value)`. Add flags, keyword flags, a source or tags with the [`ModBuild`]
/// methods.
///
/// `impl Into<ModValue>` accepts anything convertible to a mod value (a number, a bool, ...).
/// Panics on an unknown type name, since that is a bug in the calling code.
pub fn md(name: &str, ty: &str, value: impl Into<ModValue>) -> Mod {
    let ty = ModType::from_name(ty).unwrap_or_else(|| panic!("unknown mod type {ty:?}"));
    Mod::new(ModName::new(name), ty, value.into())
}

/// `flag(name)`: `mod(name, "FLAG", true)`.
pub fn flag(name: &str) -> Mod {
    Mod::new(ModName::new(name), ModType::Flag, ModValue::Bool(true))
}

/// A LIST mod value from a Lua-style table given as JSON (nested mods may keep their tags at
/// positions 1, 2, ... as in Lua; they are moved into `tags` first).
pub fn list_value(mut v: Value) -> ModValue {
    crate::tables::normalize_lua_mods(&mut v);
    let lv: ListValue =
        serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("LIST value {v}: {e}"));
    ModValue::List(Box::new(lv))
}

/// Builder methods for [`Mod`], e.g. `md("Life", "INC", 10.0).flags(1).tag(t)`.
///
/// A trait is needed because `Mod` is defined in another crate, and Rust only allows adding
/// methods to a foreign type through a local trait.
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
///
/// `macro_rules!` matches any tokens (`tt` = token tree) and hands them to `serde_json::json!`,
/// then deserializes the JSON as a [`pob_mods::Tag`]. `#[macro_export]` makes the macro usable
/// from other crates as `pob_modparser::tag!`.
#[macro_export]
macro_rules! tag {
    ($($json:tt)+) => {
        serde_json::from_value::<pob_mods::Tag>(serde_json::json!($($json)+)).expect("valid tag")
    };
}

/// A list of mods: `mods![md("Life", "BASE", 10.0), flag("X")]`. It expands to `vec![...]`;
/// `$(,)?` allows a trailing comma.
#[macro_export]
macro_rules! mods {
    ($($m:expr),* $(,)?) => { vec![$($m),*] };
}
