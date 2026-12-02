//! The calculation environment (PoB's `env`): the player and the enemy, and how the build is
//! being calculated.

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_mods::{ActorRef, ModDb, ModQuery};
use pob_types::StatKey;

use crate::active_skill::{ActiveSkill, SkillActor};

/// One value of an output table: PoB's outputs are numbers, booleans, and a few strings (an
/// unmet requirement in red, "Cannot fork").
#[derive(Debug, Clone, PartialEq)]
pub enum OutputValue {
    Num(f64),
    Bool(bool),
    Str(String),
}

/// An actor's calculated stats by name (PoB's `actor.output`).
pub type Output = BTreeMap<String, OutputValue>;

/// A player, enemy or minion (PoB's `actor`): its mod database, level and calculated stats.
#[derive(Debug, Clone, Default)]
pub struct Actor {
    pub mod_db: ModDb,
    pub level: u32,
    pub output: Output,
    /// Each hand's results for attacks (PoB's `output.MainHand` and `output.OffHand`), merged
    /// into `output` afterwards.
    pub hands: [Output; 2],
    /// Melee physical damage from Strength (PoB's `actor.strDmgBonus`).
    pub str_dmg_bonus: f64,
}

impl Actor {
    /// A number in the output table (0 if unset).
    pub fn out(&self, name: &str) -> f64 {
        match self.output.get(name) {
            Some(OutputValue::Num(n)) => *n,
            Some(OutputValue::Bool(b)) => f64::from(u8::from(*b)),
            Some(OutputValue::Str(_)) | None => 0.0,
        }
    }

    /// A number in the output table, or `None` when unset (PoB's `output[name]` being nil).
    pub fn get(&self, name: &str) -> Option<f64> {
        match self.output.get(name) {
            Some(OutputValue::Num(n)) => Some(*n),
            _ => None,
        }
    }

    /// Whether an output is set and not `false`: Lua's truth test, where 0 counts as true.
    pub fn truthy(&self, name: &str) -> bool {
        !matches!(self.output.get(name), None | Some(OutputValue::Bool(false)))
    }

    pub fn set(&mut self, name: &str, value: f64) {
        self.output.insert(name.to_string(), OutputValue::Num(value));
    }

    pub fn set_bool(&mut self, name: &str, value: bool) {
        self.output.insert(name.to_string(), OutputValue::Bool(value));
    }

    pub fn set_str(&mut self, name: &str, value: &str) {
        self.output.insert(name.to_string(), OutputValue::Str(value.to_string()));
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
    /// The active config set's placeholders: the values shown when an input is empty (PoB's
    /// `env.configPlaceholder`, e.g. the default enemy damage).
    pub config_placeholder: BTreeMap<String, ConfigValue>,
    /// The main skill (PoB's `env.player.mainSkill`). It is a copy of its entry in
    /// `active_skills`; the calculation works on this one.
    pub main_skill: Option<ActiveSkill<'a>>,
    /// Every active skill from the socket groups in use, with their mod lists (PoB's
    /// `env.player.activeSkillList`). Default Attack when no group gives a main skill.
    pub active_skills: Vec<ActiveSkill<'a>>,
    /// The main skill's index in `active_skills`.
    pub main_skill_index: Option<usize>,
    /// The gems' attribute requirements, each with the index in `active_skills` of the gem's
    /// skill, whose requirement multiplier applies (PoB's `env.requirementsTableGems`).
    pub gem_requirements: Vec<(crate::items::Requirement, Option<usize>)>,
    /// The tree's keystones by name, with their mods (PoB's `tree.keystoneMap`).
    pub keystones: BTreeMap<String, Vec<pob_mods::Mod>>,
    /// Keystones whose mods have been merged (PoB's `env.keystonesAdded`).
    pub keystones_added: std::collections::BTreeSet<String>,
    /// The equipped items (PoB's `env.player.itemList`, flasks, tinctures, requirements). Its
    /// mod database has been merged into the player's.
    pub gear: crate::items::ItemSetup,
}

/// An actor as mod queries see it (PoB's `modDB.actor`): its mod database, and its enemy for
/// tags that look at the enemy (`ActorCondition`, `Multiplier` with `actor = "enemy"`).
pub struct CalcActor<'e> {
    pub db: &'e ModDb,
    /// The actor's outputs, for tags that read a stat (`PerStat`, `StatThreshold`).
    pub output: Option<&'e Output>,
    pub enemy: Option<Box<CalcActor<'e>>>,
}

impl<'e> CalcActor<'e> {
    /// An actor from its mod database only (no outputs yet), linked to its enemy's database.
    pub fn player(db: &'e ModDb, enemy_db: &'e ModDb) -> CalcActor<'e> {
        let enemy = CalcActor { db: enemy_db, output: None, enemy: None };
        CalcActor { db, output: None, enemy: Some(Box::new(enemy)) }
    }

    /// An actor with its outputs, linked to its enemy.
    pub fn of(actor: &'e Actor, enemy: &'e Actor) -> CalcActor<'e> {
        let enemy = CalcActor { db: &enemy.mod_db, output: Some(&enemy.output), enemy: None };
        CalcActor { db: &actor.mod_db, output: Some(&actor.output), enemy: Some(Box::new(enemy)) }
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

    fn output(&self, stat: StatKey) -> Option<f64> {
        // PoB reads `actor.output[stat]` as a number; booleans and strings don't occur there.
        match self.output?.get(stat.as_str())? {
            OutputValue::Num(n) => Some(*n),
            OutputValue::Bool(_) | OutputValue::Str(_) => None,
        }
    }
}
