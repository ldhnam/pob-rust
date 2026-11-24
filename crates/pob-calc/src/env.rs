//! The calculation environment (PoB's `env`): the player and the enemy, and how the build is
//! being calculated.

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_mods::{ActorRef, ModDb, ModQuery};
use pob_types::StatKey;

use crate::active_skill::{ActiveSkill, SkillActor};

/// One value of an output table: PoB's outputs are numbers or booleans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutputValue {
    Num(f64),
    Bool(bool),
}

/// An actor's calculated stats by name (PoB's `actor.output`).
pub type Output = BTreeMap<String, OutputValue>;

/// A player, enemy or minion (PoB's `actor`): its mod database, level and calculated stats.
#[derive(Debug, Clone, Default)]
pub struct Actor {
    pub mod_db: ModDb,
    pub level: u32,
    pub output: Output,
    /// Melee physical damage from Strength (PoB's `actor.strDmgBonus`).
    pub str_dmg_bonus: f64,
}

impl Actor {
    /// A number in the output table (0 if unset).
    pub fn out(&self, name: &str) -> f64 {
        match self.output.get(name) {
            Some(OutputValue::Num(n)) => *n,
            Some(OutputValue::Bool(b)) => f64::from(u8::from(*b)),
            None => 0.0,
        }
    }

    pub fn set(&mut self, name: &str, value: f64) {
        self.output.insert(name.to_string(), OutputValue::Num(value));
    }

    pub fn set_bool(&mut self, name: &str, value: bool) {
        self.output.insert(name.to_string(), OutputValue::Bool(value));
    }

    /// Sets a condition in the actor's mod database (PoB's `modDB.conditions[name]`).
    pub fn cond(&mut self, name: &str, value: bool) {
        self.mod_db.conditions.insert(name.into(), value);
    }
}

/// Everything one calculation of a build works on. `'a` is the game data's lifetime: skills
/// borrow their data from it.
#[derive(Debug, Clone, Default)]
pub struct Env<'a> {
    pub player: Actor,
    pub enemy: Actor,
    /// The enemy's level: the config tab's, else the character's (capped).
    pub enemy_level: f64,
    /// What the calculation assumes (PoB's buff mode; `EFFECTIVE` turns all three on):
    /// buffs are up, the player is in combat, and effects on the enemy apply.
    pub mode_buffs: bool,
    pub mode_combat: bool,
    pub mode_effective: bool,
    /// The character class (index into the tree's classes).
    pub class_id: u8,
    /// The class's base Strength, Dexterity and Intelligence (Omniscience keeps these).
    pub class_base: [f64; 3],
    /// The player's weapons and equipped weapon types.
    pub weapons: SkillActor,
    /// The active config set's inputs (PoB's `env.configInput`).
    pub config_input: BTreeMap<String, ConfigValue>,
    /// The main skill (PoB's `env.player.mainSkill`).
    pub main_skill: Option<ActiveSkill<'a>>,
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
