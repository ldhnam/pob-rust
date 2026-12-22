//! The skill cache: Path of Building's `GlobalCache.cachedData`, `cacheSkillUUID`, `cacheData`
//! and `calcs.buildActiveSkill` (`Modules/Common.lua`, `Modules/Calcs.lua`).
//!
//! Some parts of a calculation need another skill's numbers: a trigger's source skill's attack
//! rate, the most stages a skill sustains, whether every skill's cost fits the build's pools.
//! PoB gets them by calculating that skill as the main skill in a fresh environment (without
//! breakdowns or damage estimates), and keeps the result by skill (`cacheData` at the end of
//! every `perform`). Each mode has its own cache, emptied when the build changes; here one
//! calculation and the calculations it starts share one cache.
//!
//! A skill calculated for another one can need others in turn. PoB stops loops with
//! `env.limitedSkills`: skills listed there skip the parts that would calculate them again.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use pob_build::model::{Build, LoadContext};

use crate::active_skill::ActiveSkill;
use crate::env::{Env, Output, OutputValue};

/// The build and load context a calculation was set up from.
#[derive(Clone, Copy)]
pub struct CalcSource<'a> {
    pub build: &'a Build,
    pub ctx: &'a LoadContext<'a>,
}

// `Debug` by hand: the load context doesn't implement it, and printing a whole build is noise.
impl std::fmt::Debug for CalcSource<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CalcSource")
    }
}

/// One cached calculation of a skill as the main skill (PoB's `cacheData` entry): the
/// player's outputs (each hand's too) and the main skill as the calculation left it.
#[derive(Debug, Clone)]
pub struct CachedSkill<'a> {
    pub output: Output,
    pub hands: [Output; 2],
    pub main_skill: Option<ActiveSkill<'a>>,
}

impl CachedSkill<'_> {
    /// A number output, or `None` where PoB's would be nil.
    pub fn get(&self, name: &str) -> Option<f64> {
        match self.output.get(name) {
            Some(OutputValue::Num(n)) => Some(*n),
            _ => None,
        }
    }
}

/// The cache shared by a calculation and the ones it starts. `Rc` shares one value between
/// owners; `RefCell` lets them change it through those shared references, checked at run time.
pub type SharedCache<'a> = Rc<RefCell<BTreeMap<String, Rc<CachedSkill<'a>>>>>;

/// PoB's `cacheSkillUUID`: the skill's name without spaces, its group's slot in capitals
/// without spaces (`NO_SLOT` without one), the gem's place in its group and the group's place
/// in the list, each counted from 1.
pub fn skill_uuid(skill: &ActiveSkill<'_>) -> String {
    let name: String = skill.effects[0].skill.name.split_whitespace().collect();
    let group = skill.group.as_ref();
    let slot = group
        .and_then(|g| g.slot.as_ref())
        .map_or_else(|| "NO_SLOT".to_string(), |s| s.to_uppercase().split_whitespace().collect());
    let gem = group.and_then(|g| g.gem_index).unwrap_or(1);
    let index = group.and_then(|g| g.index).map_or(1, |i| i + 1);
    format!("{name}_{slot}_{gem}_{index}")
}

/// PoB's `cacheData`: keeps this calculation's results under its main skill.
pub(crate) fn cache_data(env: &Env<'_>) {
    let Some(skill) = &env.main_skill else { return };
    // The skill keeps its actor's mods (PoB's entry keeps the whole environment), for a
    // mirage that copies it.
    let mut skill = skill.clone();
    if skill.actor_db.is_none() {
        skill.actor_db = Some(Rc::new(env.player.mod_db.clone()));
    }
    let entry = CachedSkill {
        output: env.player.output.clone(),
        hands: env.player.hands.clone(),
        main_skill: Some(skill.clone()),
    };
    env.skill_cache.borrow_mut().insert(skill_uuid(&skill), Rc::new(entry));
}

/// The cached calculation of a skill, if there is one.
pub(crate) fn cached<'a>(env: &Env<'a>, uuid: &str) -> Option<Rc<CachedSkill<'a>>> {
    env.skill_cache.borrow().get(uuid).cloned()
}

/// The main calculation's cache, to hand to a side calculation that `env` starts.
pub(crate) fn main_cache<'a>(env: &Env<'a>) -> SharedCache<'a> {
    Rc::clone(env.main_cache.as_ref().unwrap_or(&env.skill_cache))
}

/// The main calculation's entry of a skill, for the few reads that name PoB's `MAIN` cache: in
/// a comparison, what the build gives without the change.
pub(crate) fn main_cached<'a>(env: &Env<'a>, uuid: &str) -> Option<Rc<CachedSkill<'a>>> {
    match &env.main_cache {
        Some(cache) => cache.borrow().get(uuid).cloned(),
        None => cached(env, uuid),
    }
}

/// Whether a read of `uuid` calculates the skill first: when it isn't cached, and always in the
/// `CALCULATOR` mode (PoB's `not cachedData[uuid] or env.mode == "CALCULATOR"`).
pub(crate) fn needs_build(env: &Env<'_>, uuid: &str) -> bool {
    env.mode == crate::env::CalcMode::Calculator || cached(env, uuid).is_none()
}

/// PoB's `calcs.buildActiveSkill`: calculates the skill `uuid` names as the main skill in a
/// fresh environment of the same build and mode, without breakdowns or damage estimates. The
/// result goes into the cache. `limited` adds skills to the ones that mustn't be calculated
/// again inside.
pub(crate) fn build_active_skill(env: &Env<'_>, uuid: &str, limited: &[String]) {
    let Some(source) = env.source else { return };
    let mut fresh =
        crate::setup::init_env_override(source.build, source.ctx, env.mode, &env.calc_override);
    fresh.build_breakdown = false;
    fresh.skip_ehp = true;
    fresh.skill_cache = Rc::clone(&env.skill_cache);
    fresh.calculator_cache = Rc::clone(&env.calculator_cache);
    fresh.main_cache.clone_from(&env.main_cache);
    fresh.limited_skills.extend(env.limited_skills.iter().cloned());
    fresh.limited_skills.extend(limited.iter().cloned());
    let Some(index) = fresh.active_skills.iter().position(|s| skill_uuid(s) == uuid) else {
        return;
    };
    fresh.main_skill_index = Some(index);
    fresh.main_skill = Some(fresh.active_skills[index].clone());
    crate::perform::perform(&mut fresh, &source.ctx.game.tables);
}

/// PoB's `getCachedOutputValue`: outputs of `skill` calculated as the main skill (calculated
/// now if not cached, with the skill limited inside).
pub(crate) fn cached_output_values(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    keys: &[&str],
) -> Vec<Option<f64>> {
    let uuid = skill_uuid(skill);
    if needs_build(env, &uuid) {
        build_active_skill(env, &uuid, std::slice::from_ref(&uuid));
    }
    let entry = cached(env, &uuid);
    keys.iter().map(|k| entry.as_ref().and_then(|e| e.get(k))).collect()
}
