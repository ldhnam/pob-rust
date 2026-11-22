//! [`ModType`]: how a mod's value combines with others.
//!
//! A *mod* (modifier) is one effect, like "+10 to Strength". In Path of Building each mod has a
//! `type` string such as `"BASE"` or `"MORE"`. This enum holds those strings as Rust variants,
//! with [`ModType::name`] and [`ModType::from_name`] to convert back and forth.

/// How a mod's value combines with other mods of the same name.
///
/// These are PoB's numeric mod types plus `FLAG` and `LIST`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ModType {
    /// `"BASE"`: added together.
    Base,
    /// `"INC"`: increased/reduced, summed then applied once.
    Inc,
    /// `"MORE"`: more/less, multiplied.
    More,
    /// `"FLAG"`: a boolean.
    Flag,
    /// `"OVERRIDE"`: replaces the value.
    Override,
    /// `"LIST"`: a payload collected by `List` queries.
    List,
    /// `"MAX"`: the highest value wins.
    Max,
    /// `"MIN"`: the lowest value wins.
    Min,
    /// `"CHANCE"`: a chance, summed (e.g. `HitsInvertFireResChance`).
    Chance,
    /// `"DUMMY"`: carries a tag for display only (e.g. "Select enemy Hindered in Configuration").
    Dummy,
    /// `"Flag"` (mixed case): PoB uses it only for `CanNotUseItem`, queried with
    /// `Tabulate("Flag", ...)`. It is a different type from `"FLAG"`: Lua compares the strings.
    NumericFlag,
}

impl ModType {
    /// Every mod type.
    pub const ALL: [ModType; 11] = [
        ModType::Base,
        ModType::Inc,
        ModType::More,
        ModType::Flag,
        ModType::Override,
        ModType::List,
        ModType::Max,
        ModType::Min,
        ModType::Chance,
        ModType::Dummy,
        ModType::NumericFlag,
    ];

    /// The string PoB uses for this type, e.g. `"BASE"`.
    pub fn name(self) -> &'static str {
        match self {
            ModType::Base => "BASE",
            ModType::Inc => "INC",
            ModType::More => "MORE",
            ModType::Flag => "FLAG",
            ModType::Override => "OVERRIDE",
            ModType::List => "LIST",
            ModType::Max => "MAX",
            ModType::Min => "MIN",
            ModType::Chance => "CHANCE",
            ModType::Dummy => "DUMMY",
            ModType::NumericFlag => "Flag",
        }
    }

    /// Parses a PoB mod type string. Case matters, as it does in Lua.
    pub fn from_name(s: &str) -> Option<ModType> {
        ModType::ALL.into_iter().find(|t| t.name() == s)
    }
}

impl std::fmt::Display for ModType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}
