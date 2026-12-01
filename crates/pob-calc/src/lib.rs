//! The calculation engine: a port of Path of Building's `Calcs*.lua` modules.
//!
//! PoB computes a build in stages, and this crate follows them:
//! 1. Setup (`CalcSetup.lua`, [`setup`]): an environment ([`Env`]) with a player and an enemy,
//!    each with a mod database filled from base values, the config tab, the tree, items and
//!    skills.
//! 2. Skill stats ([`skill_stats`]: a gem's stats at a level, and their mods) and active skills
//!    (`CalcActiveSkill.lua`, [`active_skill`]).
//! 3. Perform (`CalcPerform.lua`, [`perform`]): attributes, conditions, life, mana, reservation
//!    and charges so far; it ends by running the defence stage.
//! 4. Defence (`CalcDefence.lua`, [`defence`]): resistances, block, armour, evasion, energy
//!    shield, regeneration and avoidance; then the damage estimates ([`estimates`]: damage
//!    taken, pools, hits to die, effective health, maximum hit).
//! 5. Offence (`CalcOffence.lua`, [`offence`]): the skill setup and skill type stats (area,
//!    projectiles, melee range, totems, traps, mines, cooldowns), durations, costs, hit chance
//!    and speed, then the damage passes (crits, hit damage, leech per hit, DPS), leech rates
//!    and ailments so far.
//!
//! Each stage is checked against PoB with a fixture of its own output.

pub mod active_skill;
pub mod defence;
pub mod env;
pub mod estimates;
pub mod offence;
pub mod perform;
mod pools;
pub mod setup;
pub mod skill_stats;
mod tools;

pub use env::{Actor, Env};
pub use perform::perform;
pub use setup::init_env;
