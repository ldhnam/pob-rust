//! The calculation environment (PoB's `env`): the player and the enemy, and how the build is
//! being calculated.

use pob_mods::{ActorRef, ModDb, ModQuery};
use pob_types::StatKey;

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

/// An actor as mod queries see it (PoB's `modDB.actor`): its mod database, and its enemy for
/// tags that look at the enemy (`ActorCondition`, `Multiplier` with `actor = "enemy"`).
pub struct CalcActor<'e> {
    pub db: &'e ModDb,
    pub enemy: Option<Box<CalcActor<'e>>>,
}

impl<'e> CalcActor<'e> {
    /// The player, linked to the enemy.
    pub fn player(db: &'e ModDb, enemy_db: &'e ModDb) -> CalcActor<'e> {
        CalcActor { db, enemy: Some(Box::new(CalcActor { db: enemy_db, enemy: None })) }
    }
}

impl pob_mods::Actor for CalcActor<'_> {
    fn mod_query(&self) -> ModQuery<'_> {
        ModQuery::new(self.db).with_actor(self)
    }

    fn link(&self, which: ActorRef) -> Option<&dyn pob_mods::Actor> {
        match which {
            ActorRef::Enemy => self.enemy.as_deref().map(|e| e as &dyn pob_mods::Actor),
            _ => None,
        }
    }

    fn output(&self, _stat: StatKey) -> Option<f64> {
        None
    }
}
