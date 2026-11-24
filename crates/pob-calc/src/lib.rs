//! The calculation engine: a port of Path of Building's `Calcs*.lua` modules.
//!
//! PoB computes a build in stages, and this crate follows them:
//! 1. Setup (`CalcSetup.lua`, [`setup`]): an environment ([`Env`]) with a player and an enemy,
//!    each with a mod database filled from base values, the config tab, the tree, items and
//!    skills.
//! 2. Skill stats ([`skill_stats`]: a gem's stats at a level, and their mods) and active skills
//!    (`CalcActiveSkill.lua`, [`active_skill`]).
//! 3. Perform (`CalcPerform.lua`, [`perform`]): attributes, conditions, life and mana so far.
//! 4. Defence and offence (`CalcDefence.lua`, `CalcOffence.lua`): not ported yet.
//!
//! Each stage is checked against PoB with a fixture of its own output.

pub mod active_skill;
pub mod env;
pub mod perform;
pub mod setup;
pub mod skill_stats;

pub use env::{Actor, Env};
pub use perform::perform;
pub use setup::init_env;
