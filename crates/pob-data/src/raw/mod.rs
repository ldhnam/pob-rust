//! Raw data types: one-to-one with the exported JSON files (and upstream's Lua data files).

mod gems;
mod items;
mod mods;
mod skills;

pub use gems::{RawGem, parse_gems};
pub use items::{
    RawArmourProps, RawFlaskProps, RawItemBase, RawRequirements, RawTinctureProps, RawUniques,
    RawWeaponProps, parse_bases, parse_uniques,
};
pub use mods::{RawFlags, RawMod, RawModGroup, RawModOrGroup, RawStatMapEntry};
pub use skills::{RawSkill, RawSkillLevel, SKILL_FILES, parse_skill_stat_map, parse_skills};

#[cfg(feature = "fs")]
pub use gems::load_gems;
#[cfg(feature = "fs")]
pub use items::{load_bases, load_uniques};
#[cfg(feature = "fs")]
pub use skills::{load_skill_stat_map, load_skills};
