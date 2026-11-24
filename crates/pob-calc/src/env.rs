//! The calculation environment (PoB's `env`): the player and the enemy, and how the build is
//! being calculated.

use pob_mods::ModDb;

/// A player, enemy or minion (PoB's `actor`): its mod database and level.
#[derive(Debug, Clone, Default)]
pub struct Actor {
    pub mod_db: ModDb,
    pub level: u32,
}

/// Everything one calculation of a build works on.
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub player: Actor,
    pub enemy: Actor,
    /// The enemy's level: the config tab's, else the character's (capped).
    pub enemy_level: f64,
    /// What the calculation assumes (PoB's buff mode; `EFFECTIVE` turns all three on):
    /// buffs are up, the player is in combat, and effects on the enemy apply.
    pub mode_buffs: bool,
    pub mode_combat: bool,
    pub mode_effective: bool,
}
