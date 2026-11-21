//! Raw data types: one-to-one with the exported JSON files (and upstream's Lua data files).

mod affixes;
mod gems;
mod items;
mod mods;
mod monsters;
mod skills;
mod stat_descriptions;
mod tables;

pub use affixes::{AFFIX_FILES, RawAffix, parse_affix_list, parse_affixes};
pub use gems::{RawGem, parse_gems};
pub use items::{
    RawArmourProps, RawFlaskProps, RawItemBase, RawRequirements, RawTinctureProps, RawUniques,
    RawWeaponProps, parse_bases, parse_uniques,
};
pub use mods::{RawFlags, RawMod, RawModGroup, RawModOrGroup, RawStatMapEntry};
pub use monsters::{RawMonster, parse_monsters};
pub use skills::{RawSkill, RawSkillLevel, SKILL_FILES, parse_skill_stat_map, parse_skills};
pub use stat_descriptions::{
    RawLimitBound, RawStatDescriptor, RawStatScope, RawStatSpecial, RawStatVariant,
    parse_stat_scope,
};
pub use tables::{JSON_TABLES, parse_table};

#[cfg(feature = "fs")]
pub use affixes::{load_affixes, load_master_mods};
#[cfg(feature = "fs")]
pub use gems::load_gems;
#[cfg(feature = "fs")]
pub use items::{load_bases, load_uniques};
#[cfg(feature = "fs")]
pub use monsters::load_monsters;
#[cfg(feature = "fs")]
pub use skills::{load_skill_stat_map, load_skills};
#[cfg(feature = "fs")]
pub use stat_descriptions::load_stat_descriptions;
#[cfg(feature = "fs")]
pub use tables::load_table;
