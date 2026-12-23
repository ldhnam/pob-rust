//! The calculation engine: a port of Path of Building's `Calcs*.lua` modules.
//!
//! PoB computes a build in stages, and this crate follows them:
//! 1. Setup (`CalcSetup.lua`, [`setup`]): an environment ([`Env`]) with a player and an enemy,
//!    each with a mod database filled from base values, the config tab, the tree, items and
//!    skills.
//! 2. Skills: the active skills from the socket groups with their supports ([`skills`]), skill
//!    stats ([`skill_stats`]: a gem's stats at a level, and their mods) and each active skill's
//!    mod list (`CalcActiveSkill.lua`, [`active_skill`]).
//! 3. Perform (`CalcPerform.lua`, [`perform`]): attributes, conditions, life, mana, reservation
//!    and charges so far; it ends by running the defence stage.
//! 4. Defence (`CalcDefence.lua`, [`defence`]): resistances, block, armour, evasion, energy
//!    shield, regeneration and avoidance; then the damage estimates ([`estimates`]: damage
//!    taken, pools, hits to die, effective health, maximum hit).
//! 5. Offence (`CalcOffence.lua`, [`offence`]): the skill setup and skill type stats (area,
//!    projectiles, melee range, totems, traps, mines, cooldowns), durations, costs, hit chance
//!    and speed, the damage passes (crits, hit damage, leech per hit, DPS), leech rates,
//!    ailments, skill damage over time, self hits and the combined DPS.
//! 6. Output (`Calcs.lua` `calcs.buildOutput`, [`output`]): full DPS and the passive tree's
//!    values, after `perform`.
//!
//! Each stage is checked against PoB with a fixture of its own output.

pub mod active_skill;
mod actor_misc;
mod buffs;
pub mod build_compare;
pub mod calc_sections;
pub mod compare;
pub mod config_view;
pub mod defence;
pub mod env;
pub mod estimates;
mod flask_stats;
mod flasks;
pub mod full_dps;
pub mod gem_sort;
pub mod item_choice;
pub mod item_sort;
pub mod items;
pub mod minion;
mod mirages;
pub mod offence;
pub mod output;
pub mod party;
pub mod party_export;
pub mod perform;
mod pools;
pub mod power;
pub mod setup;
pub mod sidebar;
pub mod skill_cache;
pub mod skill_stats;
pub mod skills;
pub mod timeless_search;
mod tools;
pub mod tree;
mod triggers;

pub use env::CalcMode;
pub use env::{Actor, Env};
pub use output::{build_output, calculate, calculate_mode, output_json};
pub use perform::perform;
pub use setup::init_env;
