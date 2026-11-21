//! Raw data types: one-to-one with the exported JSON files (and upstream's Lua data files).

mod gems;
mod mods;
mod skills;

pub use gems::{RawGem, parse_gems};
pub use mods::{RawFlags, RawMod, RawModGroup, RawModOrGroup, RawStatMapEntry};
pub use skills::{RawSkill, RawSkillLevel, SKILL_FILES, parse_skill_stat_map, parse_skills};

#[cfg(feature = "fs")]
pub use gems::load_gems;
#[cfg(feature = "fs")]
pub use skills::{load_skill_stat_map, load_skills};
