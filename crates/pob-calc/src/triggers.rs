//! Triggered skills: a port of Path of Building's `calcs.triggers` (`Modules/CalcTriggers.lua`).
//!
//! Before offence, the main skill's trigger is looked up by the skill's id, its name, the name
//! of the support that triggers it (`triggeredBy`) and that name without "Awakened " (PoB's
//! `configTable`). The entry says which skills can set the trigger off (the *source*), which
//! skills share the trigger, and how. Then [`default_handler`] (or Cast while Channelling's or
//! Focus's own handler) works out how often the skill is triggered:
//!
//! - the source with the best rate is found by calculating each candidate as the main skill
//!   ([`crate::skill_cache`], PoB's `findTriggerSkill`);
//! - the rate is adjusted (dual wielding, Unleash seals, projectiles, repeats, Battlemage's Cry
//!   and Infernal Cry uptime, Manaforged Arrows' mana threshold, Doom Blast's source);
//! - the trigger's and the skill's cooldowns, rounded to server ticks, cap it
//!   (`TriggerRateCap`);
//! - hit, crit and trigger chances, and the skills sharing the trigger (a simulation of 1000
//!   source uses, `calcMultiSpellRotationImpact`), give the skill's own rate
//!   (`SkillTriggerRate`), which offence uses as the skill's speed.
//!
//! Skills granted by items are looked up by the item's name too (PoB's
//! `getUniqueItemTriggerName`), and take the item's trigger chance ("25% chance to trigger
//! ...").
//!
//! PoB builds breakdown text along the way; only the outputs are kept here. Its calculator
//! mode (node and item power) also remembers sources rejected for their cost (Kitava's Thirst);
//! that comes with it.

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_data::raw::RawSkill;
use pob_mods::{DataValue, Mod, ModQuery, ModStorage, ModValue, Tag};
use pob_types::{ModFlags, ModName, ModType, SkillDataKey as Key, SkillFlag, SkillType};
use serde_json::{Value, json};

use crate::active_skill::ActiveSkill;
use crate::env::Env;
use crate::skill_cache::{build_active_skill, cached, needs_build, skill_uuid};
use crate::tools::{misc, names};

/// A condition on a skill: which skills set the trigger off, or share it.
type SkillCond = Box<dyn Fn(&Env<'_>, &ActiveSkill<'_>) -> bool>;

/// How a candidate source compares with the best one so far (PoB's `comparer`).
#[derive(Debug, Clone, Copy)]
enum Comparer {
    /// The faster one (`HitSpeed`, else `Speed`).
    Default,
    /// The faster one, among those with this uptime output (exerted by a warcry).
    Uptime(&'static str),
    /// The one with the most totem life (Avenging Flame).
    TotemLife,
}

/// Which handler works the trigger out.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Handler {
    #[default]
    Default,
    /// Cast while Channelling.
    Channelling,
    /// Focus (the helmet enchantment's trigger).
    Focus,
}

/// A skill in the trigger simulation (PoB's `packageSkillDataForSimulation`).
#[derive(Debug, Clone)]
struct SimSkill {
    uuid: String,
    cd: Option<f64>,
    cd_override: Option<f64>,
    adds_cast_time: Option<f64>,
    icdr: f64,
    added_cooldown: f64,
}

/// Where a skill the trigger code points at lives: one of the player's skills (by index in
/// `active_skills`; the main one is read from `Env::main_skill`), or the minion's main skill.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SkillRef {
    Player(usize),
    MinionMain,
}

/// Arcanist Brand's activation, for the skills it triggers.
#[derive(Debug, Clone, Copy)]
struct Brand {
    repeat_frequency: f64,
    freq_inc: f64,
    freq_more: f64,
    attached: f64,
}

/// One entry of PoB's trigger `configTable`, as its function returns it.
#[derive(Default)]
struct TriggerConfig<'a> {
    /// The trigger works on the minion (Summon Holy Relic's Nova).
    minion: bool,
    trigger_name: Option<String>,
    trigger_chance: Option<f64>,
    source: Option<SkillRef>,
    trig_rate: Option<f64>,
    trigger_skill_cond: Option<SkillCond>,
    triggered_skill_cond: Option<SkillCond>,
    triggered_skills: Option<Vec<SimSkill>>,
    comparer: Option<Comparer>,
    trigger_on_use: bool,
    ignore_repeats: bool,
    ignore_source_rate: bool,
    source_weapon: bool,
    allow_triggered: bool,
    overlaps: Option<f64>,
    stages_are_overlaps: Option<usize>,
    custom_trigger_name: Option<String>,
    handler: Handler,
    /// The skill whose level gives the trigger's cooldown instead of the trigger support's
    /// (PoB replaces `triggeredBy.grantedEffect` with the active part of Automation and the
    /// like).
    trigger_effect: Option<&'a RawSkill>,
    brand: Option<Brand>,
    /// A source must cost at least this much of a resource per use (PoB's `minimumCostPerUse`,
    /// Kitava's Thirst): the output name and the minimum.
    minimum_cost: Option<(&'static str, f64)>,
}

/// A number in a skill's data.
fn data_num(skill: &ActiveSkill<'_>, key: Key) -> Option<f64> {
    match skill.skill_data.get(&key) {
        Some(DataValue::Number(n)) => Some(*n),
        Some(DataValue::Bool(true)) => Some(1.0),
        _ => None,
    }
}

/// Lua's truth test of a skill data value.
fn data_true(skill: &ActiveSkill<'_>, key: Key) -> bool {
    !matches!(skill.skill_data.get(&key), None | Some(DataValue::Bool(false)))
}

fn has_type(skill: &ActiveSkill<'_>, ty: SkillType) -> bool {
    skill.skill_types.contains(ty)
}

fn has_flags(skill: &ActiveSkill<'_>, flags: ModFlags) -> bool {
    skill.cfg.flags.intersects(flags)
}

/// A skill's mod list with the player's mods as parent.
fn skill_query<'q>(env: &'q Env<'_>, skill: &'q ActiveSkill<'_>) -> ModQuery<'q> {
    ModQuery::new(&skill.mods).with_parent(&env.player.mod_db)
}

/// PoB's `calcLib.mod(skillModList, skillCfg, name)`.
fn skill_mod(env: &Env<'_>, skill: &ActiveSkill<'_>, name: &str) -> f64 {
    let q = skill_query(env, skill);
    let n = names(&[name]);
    (1.0 + q.sum(ModType::Inc, Some(&skill.cfg), &n) / 100.0) * q.more(Some(&skill.cfg), &n)
}

fn skill_sum(env: &Env<'_>, skill: &ActiveSkill<'_>, ty: ModType, name: &str) -> f64 {
    skill_query(env, skill).sum(ty, Some(&skill.cfg), &names(&[name]))
}

fn skill_override(env: &Env<'_>, skill: &ActiveSkill<'_>, name: &str) -> Option<f64> {
    skill_query(env, skill).override_number(Some(&skill.cfg), &names(&[name]))
}

fn player_flag(env: &Env<'_>, name: &str) -> bool {
    ModQuery::new(&env.player.mod_db).flag(None, &names(&[name]))
}

fn player_sum(env: &Env<'_>, name: &str) -> f64 {
    ModQuery::new(&env.player.mod_db).sum(ModType::Base, None, &names(&[name]))
}

/// PoB's `isTriggered`. (PoB also checks `grantedEffect.triggered`, which no skill sets.)
pub(crate) fn is_triggered(skill: &ActiveSkill<'_>) -> bool {
    data_true(skill, Key::TriggeredByUnique)
        || data_true(skill, Key::Triggered)
        || has_type(skill, SkillType::InbuiltTrigger)
        || has_type(skill, SkillType::Triggered)
        || skill.effects[0].src_triggered
}

/// PoB's `getUniqueItemTriggerName`: the name of the item (or skill) whose trigger a granted
/// skill uses: the skill's `triggerSource`, else a non-support skill an item adds to its
/// supports, else the item name in its group's source (`Item:<id>:<name>, <base>`).
fn unique_trigger_name(skill: &ActiveSkill<'_>) -> Option<String> {
    if let Some(DataValue::Str(s)) = skill.skill_data.get(&Key::TriggerSource) {
        return Some(s.clone());
    }
    let added = skill.support_list.iter().find(|e| e.from_item && e.skill.support != Some(true));
    if let Some(e) = added {
        return Some(e.skill.name.clone());
    }
    let source = skill.group.as_ref()?.source.as_deref()?;
    let found = pob_lua_pattern::str::find(source, ".*:.*:(.*),.*").ok().flatten();
    found.and_then(|(_, _, caps)| caps.into_iter().next())
}

/// The same socket group (PoB compares the group tables; skills without one count as alike).
fn same_group(a: &ActiveSkill<'_>, b: &ActiveSkill<'_>) -> bool {
    a.group.as_ref().map(|g| g.index) == b.group.as_ref().map(|g| g.index)
}

fn group_slot<'s>(skill: &'s ActiveSkill<'_>) -> Option<&'s str> {
    skill.group.as_ref().and_then(|g| g.slot.as_deref())
}

/// PoB's `slotMatch`: the skill is in the main skill's group, or, for skills from items, in
/// the same slot.
fn slot_match(env: &Env<'_>, skill: &ActiveSkill<'_>) -> bool {
    let Some(main) = &env.main_skill else { return false };
    let from_item = |s: &ActiveSkill<'_>| s.effects[0].skill.from_item == Some(true);
    let any_from_item = from_item(main)
        || from_item(skill)
        || main.effects[0].src_from_item
        || skill.effects[0].src_from_item;
    let match1 = any_from_item && skill.group.is_some() && group_slot(skill) == group_slot(main);
    let match2 = !from_item(main) && same_group(skill, main);
    match1 || match2
}

/// The main skill's group's slot is this skill's.
fn same_slot_as_main(env: &Env<'_>, skill: &ActiveSkill<'_>) -> bool {
    env.main_skill.as_ref().is_some_and(|m| group_slot(m) == group_slot(skill))
}

/// Whether `support` can support `skill` (PoB's `calcLib.canGrantedEffectSupportActiveSkill`
/// with the skill's current types).
pub(crate) fn can_support(env: &Env<'_>, support: &RawSkill, skill: &ActiveSkill<'_>) -> bool {
    let w = &env.weapons;
    let view = pob_skills::ActiveSkillView {
        effect: Some(skill.effects[0].skill),
        has_gem: skill.effects[0].has_gem,
        skill_types: skill.skill_types,
        minion_types: skill.minion_types,
        weapon_types: [&w.weapon_data1, &w.weapon_data2]
            .iter()
            .filter_map(|d| d.ty.clone())
            .collect(),
        all_one_hand: w.weapon_data1.counts_as_all_1h || w.weapon_data2.counts_as_all_1h,
        source_from_item: skill.effects[0].src_from_item,
        actor_is_not_player: false,
    };
    pob_skills::can_support(support, support.from_item == Some(true), &view, false)
}

/// PoB's `processAddedCastTime`: with "cast time added to cooldown if triggered", the skill's
/// cast time at its cast speed (rounded to hundredths).
fn added_cast_time(env: &Env<'_>, skill: &ActiveSkill<'_>) -> Option<f64> {
    if !skill_query(env, skill)
        .flag(Some(&skill.cfg), &names(&["SpellCastTimeAddedToCooldownIfTriggered"]))
    {
        return None;
    }
    let base =
        data_num(skill, Key::CastTimeOverride).or(skill.effects[0].skill.cast_time).unwrap_or(1.0);
    let inc = skill_sum(env, skill, ModType::Inc, "Speed");
    let more = skill_query(env, skill).more(Some(&skill.cfg), &names(&["Speed"]));
    let csi = crate::tools::round_dec((1.0 + inc / 100.0) * more, 2);
    Some(base / csi)
}

/// PoB's `packageSkillDataForSimulation`.
fn sim_skill(env: &Env<'_>, skill: &ActiveSkill<'_>) -> SimSkill {
    SimSkill {
        uuid: skill_uuid(skill),
        cd: data_num(skill, Key::Cooldown),
        cd_override: skill_override(env, skill, "CooldownRecovery"),
        adds_cast_time: added_cast_time(env, skill),
        icdr: skill_mod(env, skill, "CooldownRecovery"),
        added_cooldown: skill_sum(env, skill, ModType::Base, "CooldownRecovery"),
    }
}

/// The cooldown at a level of a trigger support or skill (PoB's `levels[level].cooldown`).
fn level_cooldown(skill: &RawSkill, level: u32) -> Option<f64> {
    skill.levels.iter().find(|l| l.level == level).and_then(|l| l.cooldown)
}

/// The cooldown of the support that triggers `skill`, or of the skill that replaces it, at the
/// support's level (which PoB has made one the support has, `validateGemLevel`).
fn trigger_cooldown(skill: &ActiveSkill<'_>, replaced: Option<&RawSkill>) -> Option<f64> {
    let effect = &skill.effects[skill.triggered_by?];
    let level = pob_skills::rules::validate_level(effect.level, effect.skill, None);
    level_cooldown(replaced.unwrap_or(effect.skill), level)
}

/// [`rotation_rate`] for one skill with a cooldown and cooldown recovery, always triggered
/// (Tawhoa's Chosen).
pub(crate) fn lone_skill_rate(
    uuid: &str,
    cooldown: f64,
    icdr: f64,
    source_rate: f64,
    trigger_cd: f64,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let skill = SimSkill {
        uuid: uuid.to_string(),
        cd: Some(cooldown),
        cd_override: None,
        adds_cast_time: None,
        icdr,
        added_cooldown: 0.0,
    };
    rotation_rate(&[skill], source_rate, trigger_cd, 100.0, uuid, tables)
}

/// PoB's `calcMultiSpellRotationImpact`: 1000 uses of the source, each triggering the next skill
/// in the rotation that is off cooldown (cooldowns start on a server tick and end on the next
/// tick after they run out). Each skill's rate, with the trigger chance as a geometric wait;
/// the rate of `main_uuid` is returned.
fn rotation_rate(
    rotation: &[SimSkill],
    source_rate: f64,
    trigger_cd: f64,
    chance: f64,
    main_uuid: &str,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let tick = misc(tables, "ServerTickTime");
    let ceil_b = |x: f64, b: f64| b * (x / b).ceil();
    let floor_b = |x: f64, b: f64| b * (x / b).floor();
    let increment = 1.0 / source_rate;
    let sim_time = increment * 1000.0;
    let count = rotation.len();
    if count == 0 {
        return 0.0;
    }
    let cds: Vec<f64> = rotation
        .iter()
        .map(|s| {
            let own =
                s.cd_override.unwrap_or_else(|| (s.cd.unwrap_or(0.0) + s.added_cooldown) / s.icdr);
            own.max((trigger_cd + s.adds_cast_time.unwrap_or(0.0)) / s.icdr)
        })
        .collect();
    let mut next_trig = vec![0.0_f64; count];
    let mut counts = vec![0.0_f64; count];
    let mut index = 0;
    let mut next = 0.0;
    while next < sim_time {
        let mut current = index;
        loop {
            if next_trig[current] <= next {
                counts[current] += 1.0;
                next_trig[current] = ceil_b(floor_b(next, tick) + cds[current], tick);
                break;
            }
            current = (current + 1) % count;
            if current == index {
                break;
            }
        }
        index = (index + 1) % count;
        next += increment;
    }
    let mut main_rate = 0.0;
    for (s, n) in rotation.iter().zip(&counts) {
        let rate = 1.0 / (sim_time / n + (increment / chance * 100.0) - increment);
        if s.uuid == main_uuid {
            main_rate = rate;
        }
    }
    main_rate
}

/// Whether the triggered skill's rate is its capped source rate (a skill ignoring the tick rate
/// that is the only one on its trigger). PoB checks the "only one" case by comparing a newly
/// made table with the shared skill, which never matches, so only triggers that share with no
/// skill qualify (see docs/upstream-quirks.md, Q63).
fn charge_based(ignores_tick_rate: bool, shares_trigger: bool) -> bool {
    ignores_tick_rate && !shares_trigger
}

/// The trigger's main skill (the player's, or the minion's).
fn actor_main<'e, 'a>(env: &'e Env<'a>, minion: bool) -> Option<&'e ActiveSkill<'a>> {
    if minion { env.minion.as_ref()?.main_skill.as_ref() } else { env.main_skill.as_ref() }
}

fn actor_main_mut<'e, 'a>(env: &'e mut Env<'a>, minion: bool) -> Option<&'e mut ActiveSkill<'a>> {
    if minion { env.minion.as_mut()?.main_skill.as_mut() } else { env.main_skill.as_mut() }
}

fn set_output(env: &mut Env<'_>, minion: bool, key: &str, value: f64) {
    if minion {
        if let Some(m) = env.minion.as_mut() {
            m.actor.set(key, value);
        }
    } else {
        env.player.set(key, value);
    }
}

/// A skill the trigger code points at.
fn skill_at<'e, 'a>(env: &'e Env<'a>, r: SkillRef) -> Option<&'e ActiveSkill<'a>> {
    match r {
        SkillRef::Player(i) if Some(i) == env.main_skill_index => env.main_skill.as_ref(),
        SkillRef::Player(i) => env.active_skills.get(i),
        SkillRef::MinionMain => actor_main(env, true),
    }
}

/// The player's main skill as a [`SkillRef`] (`MinionMain` stands for the minion's).
fn main_ref(env: &Env<'_>, minion: bool) -> SkillRef {
    if minion {
        SkillRef::MinionMain
    } else {
        env.main_skill_index.map_or(SkillRef::Player(usize::MAX), SkillRef::Player)
    }
}

/// Sets a skill data value on the actor's main skill.
fn set_main_data(env: &mut Env<'_>, minion: bool, key: Key, value: DataValue) {
    if let Some(s) = actor_main_mut(env, minion) {
        s.skill_data.insert(key, value);
    }
}

/// PoB's `findTriggerSkill`: the skill at `index`, calculated as the main skill, becomes the
/// source when it beats the current one.
fn find_trigger_skill(
    env: &Env<'_>,
    index: usize,
    best: (Option<SkillRef>, Option<f64>, Option<String>),
    comparer: Comparer,
    minimum_cost: Option<(&str, f64)>,
) -> (Option<SkillRef>, Option<f64>, Option<String>) {
    // PoB's calculator mode (node and item power) also keeps the partial outputs of sources
    // rejected for their cost, to skip them later; the main calculation only checks the cost.
    let skill = &env.active_skills[index];
    let uuid = skill_uuid(skill);
    if needs_build(env, &uuid) {
        build_active_skill(env, &uuid, &[]);
    }
    let Some(entry) = cached(env, &uuid) else { return best };
    let speed = entry.get("HitSpeed").or_else(|| entry.get("Speed"));
    let (source, rate) = (best.0, best.1);
    let beats = match comparer {
        Comparer::Default | Comparer::Uptime(_) => {
            let faster = (source.is_none() && speed.is_some())
                || speed.is_some_and(|s| s > rate.unwrap_or(0.0));
            match comparer {
                // Lua counts 0 as true: any uptime output will do.
                Comparer::Uptime(key) => faster && entry.output.contains_key(key),
                _ => faster,
            }
        }
        Comparer::TotemLife => {
            let life = entry.get("TotemLife");
            (source.is_none() && life.is_some()) || life.is_some_and(|l| l > rate.unwrap_or(0.0))
        }
    };
    let costs_enough = minimum_cost.is_none_or(|(stat, min)| entry.get(stat).unwrap_or(0.0) >= min);
    let usable = costs_enough
        && !skill.flags.contains(SkillFlag::Disable)
        && !skill
            .cfg
            .skill_cond
            .get(&pob_types::Var::new("usedByMirage"))
            .copied()
            .unwrap_or(false)
        && !has_type(skill, SkillType::OtherThingUsesSkill);
    if beats && usable { (Some(SkillRef::Player(index)), speed, Some(uuid)) } else { best }
}

/// PoB's `addTriggerIncMoreMods`: `TriggeredDamage` mods (read with the source's config) become
/// `Damage` mods of the triggered skill.
fn add_trigger_damage_mods(env: &mut Env<'_>, minion: bool, source_cfg: &pob_mods::ModCfg) {
    let new: Vec<Mod> = {
        let Some(main) = actor_main(env, minion) else { return };
        let q = skill_query(env, main);
        let mut out = Vec::new();
        for ty in [ModType::Inc, ModType::More] {
            for row in q.tabulate(Some(ty), Some(source_cfg), &names(&["TriggeredDamage"])) {
                let mut m = row.m.clone();
                m.name = ModName::new("Damage");
                m.ty = Some(ty);
                if let Some(v) = row.m.value.as_number() {
                    m.value = ModValue::Number(v);
                }
                out.push(m);
            }
        }
        out
    };
    if let Some(main) = actor_main_mut(env, minion) {
        main.mods.add_list(new);
    }
}

/// PoB's `calcs.triggers` for the player's main skill.
pub(crate) fn triggers(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    run(env, false, tables);
}

/// PoB's `calcs.triggers` for the minion's main skill.
pub(crate) fn minion_triggers(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    run(env, true, tables);
}

fn run(env: &mut Env<'_>, minion: bool, tables: &BTreeMap<String, Value>) {
    let Some(main) = actor_main(env, minion) else { return };
    if main.flags.contains(SkillFlag::Disable) || env.limited_skills.contains(&skill_uuid(main)) {
        return;
    }
    let skill_id = main.effects[0].skill_id.clone();
    let skill_name = main.effects[0].skill.name.clone();
    let trigger_name = main.triggered_by.map(|i| main.effects[i].skill.name.clone());
    let unique_name = if is_triggered(main) { unique_trigger_name(main) } else { None };
    let src_trigger_chance = main.effects[0].src_trigger_chance;
    let lower_trigger = trigger_name.as_deref().map(str::to_lowercase);
    let awakened =
        lower_trigger.as_deref().map(|t| t.strip_prefix("awakened ").unwrap_or(t).to_string());
    let lower_unique = unique_name.as_deref().map(str::to_lowercase);
    let keys =
        [Some(skill_id), Some(skill_name.to_lowercase()), lower_trigger, awakened, lower_unique];
    let mut config = None;
    for key in keys.into_iter().flatten() {
        config = trigger_config(env, &key, tables);
        if config.is_some() {
            break;
        }
    }
    let Some(mut config) = config else {
        if let Some(main) = actor_main_mut(env, minion) {
            main.skill_data.remove(&Key::Triggered);
        }
        return;
    };
    let minion = minion || config.minion;
    config.trigger_name = config.trigger_name.or(trigger_name).or(Some(skill_name));
    config.trigger_chance = config.trigger_chance.or(src_trigger_chance);
    match config.handler {
        Handler::Default => default_handler(env, minion, config, tables),
        Handler::Channelling => channelling_handler(env, tables),
        Handler::Focus => focus_handler(env, tables),
    }
}

/// PoB's `defaultTriggerHandler` (see the file comment).
fn default_handler(
    env: &mut Env<'_>,
    minion: bool,
    mut c: TriggerConfig<'_>,
    tables: &BTreeMap<String, Value>,
) {
    let tick_rate = misc(tables, "ServerTickRate");
    let trigger_name = c.trigger_name.clone().unwrap_or_default();
    let mut source = c.source;
    let mut trig_rate = c.trig_rate;
    let mut uuid: Option<String> = None;
    let mut triggered_skills = c.triggered_skills.take().unwrap_or_default();
    let main_r = main_ref(env, minion);
    let Some(main) = actor_main(env, minion) else { return };
    let global = main.flags.contains(SkillFlag::GlobalTrigger);
    // Only attacks with the granting weapon set off a weapon's own trigger.
    let weapon_flag = if c.source_weapon {
        group_slot(main)
            .map(|s| s.starts_with("Weapon 2"))
            .map(|off| if off { SkillFlag::Weapon2Attack } else { SkillFlag::Weapon1Attack })
    } else {
        None
    };
    if c.trigger_skill_cond.is_some() || c.triggered_skill_cond.is_some() {
        let comparer = c.comparer.unwrap_or(Comparer::Default);
        for i in 0..env.active_skills.len() {
            let skill = &env.active_skills[i];
            let is_main = SkillRef::Player(i) == main_r;
            if let Some(cond) = &c.trigger_skill_cond
                && cond(env, skill)
                && weapon_flag.is_none_or(|f| skill.flags.contains(f))
                && (!is_triggered(skill) || global || c.allow_triggered)
                && !is_main
            {
                (source, trig_rate, uuid) =
                    find_trigger_skill(env, i, (source, trig_rate, uuid), comparer, c.minimum_cost);
            }
            let skill = &env.active_skills[i];
            if let Some(cond) = &c.triggered_skill_cond
                && cond(env, skill)
            {
                triggered_skills.push(sim_skill(env, skill));
            }
        }
    }
    if triggered_skills.is_empty() && c.triggered_skill_cond.is_some() {
        return;
    }
    if source.is_none() && !(global && c.triggered_skill_cond.is_some()) {
        if let Some(main) = actor_main_mut(env, minion) {
            main.skill_data.remove(&Key::Triggered);
            main.info_message2 = Some("DPS reported assuming Self-Cast".into());
            main.info_message = Some(format!("No {trigger_name} Triggering Skill Found"));
            main.info_trigger = Some(String::new());
        }
        return;
    }
    set_main_data(env, minion, Key::Triggered, DataValue::Bool(true));
    let entry = uuid.as_deref().and_then(|u| cached(env, u));
    // A copy, so the environment can change while the source is read.
    let source_owned = source.and_then(|s| skill_at(env, s)).cloned();
    let source_skill = source_owned.as_ref();
    let by_brand = actor_main(env, minion).is_some_and(|m| data_true(m, Key::TriggeredByBrand));
    let brand = c.brand.filter(|_| by_brand);
    let main = actor_main(env, minion).expect("checked above");

    // Dual wielding halves the rate of a weapon's own trigger, or of a support from an item.
    if let (Some(rate), Some(src)) = (trig_rate, source_skill) {
        let both = c.source_weapon && src.flags.contains(SkillFlag::BothWeaponAttack);
        let item_support = main.triggered_by.is_some_and(|i| {
            main.effects[i].skill.support == Some(true)
                && main.effects[i].skill.from_item == Some(true)
        });
        if env.weapons.weapon_data1.ty.is_some()
            && env.weapons.weapon_data2.ty.is_some()
            && !data_true(src, Key::DoubleHitsWhenDualWielding)
            && (has_type(src, SkillType::Melee) || has_type(src, SkillType::Attack))
            && (both || item_support)
        {
            trig_rate = Some(rate / 2.0);
        }
    }
    let mut ignores_tick = data_true(main, Key::IgnoresTickRate)
        || data_num(main, Key::StoredUses).is_some_and(|u| u > 1.0);
    let mut has_seals = false;
    if let (Some(src), Some(entry)) = (source_skill, &entry) {
        // Unleash: each use releases its seals.
        if skill_query(env, src).flag(None, &names(&["HasSeals"]))
            && has_type(src, SkillType::CanRapidFire)
        {
            let mult = entry
                .main_skill
                .as_ref()
                .and_then(|s| data_num(s, Key::DpsMultiplier))
                .unwrap_or(1.0);
            trig_rate = trig_rate.map(|r| r * mult);
            has_seals = true;
            ignores_tick = true;
        }
        // A skill part where every projectile hits.
        let all_projectiles = src.skill_part_name.as_deref().is_some_and(|p| {
            pob_lua_pattern::str::find(p, "(.*)All(.*)Projectiles(.*)").ok().flatten().is_some()
        });
        if all_projectiles && src.flags.contains(SkillFlag::Projectile) {
            trig_rate = trig_rate.map(|r| r * entry.get("ProjectileCount").unwrap_or(1.0));
        }
    }
    // Repeats are part of the same use.
    if c.ignore_repeats
        && let Some(src) = source_skill
    {
        let repeats = 1.0 + skill_sum(env, src, ModType::Base, "RepeatCount");
        trig_rate = trig_rate.map(|r| r / repeats);
    }
    // Warcry uptime: the exerted attacks within the warcry's duration, every cooldown.
    let exerted = |rate: Option<f64>, prefix: &str, count: &str| -> Option<f64> {
        let entry = entry.as_ref()?;
        let tick_time = misc(tables, "ServerTickTime");
        let ceil = |x: f64| tick_time * (x / tick_time).ceil();
        let exerts = entry.get(count).unwrap_or(0.0);
        let duration = ceil(entry.get(&format!("{prefix}Duration")).unwrap_or(0.0));
        let cast_time = entry.get(&format!("{prefix}CastTime")).unwrap_or(0.0);
        let cooldown = ceil(entry.get(&format!("{prefix}Cooldown")).unwrap_or(0.0));
        let hits = (rate.unwrap_or(0.0) * duration).min(exerts).max(0.0);
        Some(hits / (cast_time + cooldown))
    };
    let src_melee = source_skill.is_some_and(|s| has_type(s, SkillType::Melee));
    if data_true(main, Key::TriggeredByBattleMageCry)
        && src_melee
        && let Some(r) = exerted(trig_rate, "BattleMageCry", "BattleCryExertsCount")
    {
        trig_rate = Some(r);
    }
    if main.effects[0].skill.name == "Combust"
        && src_melee
        && let Some(r) = exerted(trig_rate, "InfernalCry", "InfernalExertsCount")
    {
        trig_rate = Some(r);
    }
    let main_uuid = skill_uuid(main);
    let threshold_pct = data_num(main, Key::ManaForgedArrowsPercentThreshold);
    let manaforged = data_true(main, Key::TriggeredByManaforged);
    let _ = main;
    // Manaforged Arrows: one trigger per so much mana spent by the source.
    if manaforged && trig_rate.is_some_and(|r| r > 0.0) {
        if cached(env, &main_uuid).is_none() {
            build_active_skill(env, &main_uuid, std::slice::from_ref(&main_uuid));
        }
        let triggered_cost =
            cached(env, &main_uuid).and_then(|e| e.get("ManaCostRaw")).unwrap_or(0.0);
        if triggered_cost > 0.0 {
            let threshold = triggered_cost * threshold_pct.unwrap_or(0.0);
            let source_cost = entry.as_ref().and_then(|e| e.get("ManaCostRaw")).unwrap_or(0.0);
            trig_rate = if source_cost > 0.0 {
                trig_rate.map(|r| r / (threshold / source_cost).ceil())
            } else {
                Some(0.0)
            };
        }
    }
    if let Some(main) = actor_main_mut(env, minion) {
        if has_seals {
            main.flags.insert(SkillFlag::HasSeals);
        }
        if ignores_tick {
            main.skill_data.insert(Key::IgnoresTickRate, DataValue::Bool(true));
        }
    }

    // The cooldowns of the trigger and of the triggered skill cap the rate.
    let main = actor_main(env, minion).expect("checked above");
    let icdr = skill_mod(env, main, "CooldownRecovery");
    let added = skill_sum(env, main, ModType::Base, "CooldownRecovery");
    let added = (added != 0.0).then_some(added);
    let cooldown_override = skill_override(env, main, "CooldownRecovery");
    let player_main = env.main_skill.as_ref();
    let mut trigger_cd = if main.triggered_by.is_some() {
        player_main.and_then(|p| trigger_cooldown(p, c.trigger_effect))
    } else {
        None
    };
    if trigger_cd.is_none() {
        trigger_cd = source_skill.and_then(|s| trigger_cooldown(s, None));
    }
    let triggered_cd = data_num(main, Key::Cooldown);
    if let Some(b) = brand {
        // Arcanist Brand's activation isn't changed by cooldown recovery.
        trigger_cd = Some(b.repeat_frequency / b.freq_more / b.freq_inc * icdr);
    }
    let adds_cast_time = player_main.and_then(|p| added_cast_time(env, p));
    if let Some(t) = adds_cast_time {
        set_output(env, minion, "addsCastTime", t);
    }
    let main = actor_main(env, minion).expect("checked above");
    let tick = |x: f64| (x * tick_rate).ceil() / tick_rate;
    let triggered_cd_adj = (triggered_cd.unwrap_or(0.0) + added.unwrap_or(0.0)) / icdr;
    let trigger_cd_adj = (trigger_cd.unwrap_or(0.0) + adds_cast_time.unwrap_or(0.0)) / icdr;
    let triggered_cd_ticked = if data_true(main, Key::IgnoresTickRate) {
        triggered_cd_adj
    } else {
        tick(triggered_cd_adj)
    };
    // Only Arcanist Brand's entry marks its trigger as ignoring the tick rate.
    let trigger_ignores_tick = c.brand.is_some() && main.triggered_by.is_some();
    let trigger_cd_ticked =
        if trigger_ignores_tick { trigger_cd_adj } else { tick(trigger_cd_adj) };
    let action_cd_ticked = match cooldown_override {
        Some(o) => tick(o),
        None => trigger_cd_ticked.max(triggered_cd_ticked),
    };
    let mut rate_cap = if source == Some(main_r) {
        data_num(main, Key::TriggerRateCapOverride).unwrap_or(f64::INFINITY)
    } else {
        f64::INFINITY
    };
    if action_cd_ticked != 0.0 {
        rate_cap = 1.0 / action_cd_ticked;
    }
    set_output(env, minion, "TriggerRateCap", rate_cap);

    // Doom Blast's source.
    let doom_source = match env.config_input.get("doomBlastSource") {
        Some(ConfigValue::String(s)) => Some(s.clone()),
        _ => None,
    };
    if trigger_name == "Doom Blast" {
        match doom_source.as_deref() {
            Some("expiration") => {
                let duration = entry.as_ref().and_then(|e| e.get("Duration")).unwrap_or(0.0);
                let expiration = 1.0 / duration;
                if expiration > trig_rate.unwrap_or(0.0) {
                    let m =
                        Mod::new("UsesCurseOverlaps", ModType::Flag, true).with_source("Config");
                    env.player.mod_db.add_mod(m);
                } else {
                    trig_rate = Some(expiration);
                }
            }
            Some("hexblast") => {
                let mut hexblast = (None, None, None);
                for i in 0..env.active_skills.len() {
                    let skill = &env.active_skills[i];
                    if skill.effects[0].skill.name == "Hexblast"
                        && !is_triggered(skill)
                        && SkillRef::Player(i) != main_r
                    {
                        hexblast = find_trigger_skill(env, i, hexblast, Comparer::Default, None);
                    }
                }
                if let (Some(_), Some(rate)) = (hexblast.0, hexblast.1) {
                    let current = trig_rate.unwrap_or(0.0);
                    trig_rate = Some(1.0 / (1.0 / current + 1.0 / rate));
                }
            }
            _ => {}
        }
    }

    let main = actor_main(env, minion).expect("checked above");
    let mut global = main.flags.contains(SkillFlag::GlobalTrigger);
    let player_is_doom_blast =
        env.main_skill.as_ref().is_some_and(|m| m.effects[0].skill.name == "Doom Blast");
    let effective = if player_is_doom_blast && doom_source.as_deref() == Some("vixen") {
        let vixen_gloves =
            env.gear.items.get("Gloves").is_some_and(|g| {
                g.title.as_deref().is_some_and(|t| t.contains("Vixen's Entrapment"))
            });
        if !vixen_gloves {
            env.player.set_bool("VixenModeNoVixenGlovesWarn", true);
        }
        let m = Mod::new("UsesCurseOverlaps", ModType::Flag, true).with_source("Config");
        env.player.mod_db.add_mod(m);
        let vixen_cd = env
            .skill_data
            .and_then(|d| d.skills.get("SupportUniqueCastCurseOnCurse"))
            .and_then(|s| s.levels.first())
            .and_then(|l| l.cooldown)
            .unwrap_or(0.0)
            / icdr;
        let rate = trig_rate.unwrap_or(0.0);
        let rotation = [SimSkill {
            uuid: main_uuid.clone(),
            cd: None,
            cd_override: None,
            adds_cast_time: None,
            icdr,
            added_cooldown: 0.0,
        }];
        let r = rotation_rate(&rotation, rate, vixen_cd, 100.0, &main_uuid, tables);
        env.player.set_bool("VixensTooMuchCastSpeedWarn", vixen_cd > 1.0 / rate);
        r
    } else if let Some(rate) = trig_rate.filter(|_| !global && !c.ignore_source_rate) {
        rate
    } else {
        global = true;
        if let Some(main) = actor_main_mut(env, minion) {
            main.flags.insert(SkillFlag::GlobalTrigger);
        }
        rate_cap
    };
    set_output(env, minion, "EffectiveSourceRate", effective);

    let main = actor_main(env, minion).expect("checked above");
    let player_skip =
        env.main_skill.as_ref().is_some_and(|m| m.flags.contains(SkillFlag::SkipEffectiveRate));
    let skill_rate = if effective != 0.0 && !player_skip {
        let mut chance = 100.0;
        if let (Some(src), Some(entry)) = (source_skill, &entry)
            && (has_type(src, SkillType::Melee) || has_type(src, SkillType::Attack))
            && !c.trigger_on_use
        {
            let dual = env.weapons.weapon_data1.ty.is_some()
                && env.weapons.weapon_data2.ty.is_some()
                && data_true(src, Key::DoubleHitsWhenDualWielding);
            // Each weapon rolls hits and crits on its own: the chance either succeeds.
            let both_hands = |key: &str| {
                let hand = |h: usize| match entry.hands[h].get(key) {
                    Some(crate::env::OutputValue::Num(n)) => *n,
                    _ => 0.0,
                };
                let (a, b) = (hand(0), hand(1));
                a * b / 100.0 + a * (100.0 - b) / 100.0 + (100.0 - a) * b / 100.0
            };
            let hit = entry.get("HitChance").unwrap_or(0.0);
            if hit != 100.0 {
                chance *= if dual { both_hands("HitChance") } else { hit } / 100.0;
            }
            if data_true(main, Key::TriggerOnCrit) {
                let on_crit = data_num(main, Key::ChanceToTriggerOnCrit).or_else(|| {
                    entry.main_skill.as_ref().and_then(|s| data_num(s, Key::ChanceToTriggerOnCrit))
                });
                c.trigger_chance = c.trigger_chance.or(on_crit);
                let crit = entry.get("CritChance").unwrap_or(0.0);
                if crit != 100.0 {
                    chance *= if dual { both_hands("CritChance") } else { crit } / 100.0;
                }
            }
        }
        if let Some(tc) = c.trigger_chance.filter(|t| *t != 100.0) {
            chance *= tc / 100.0;
        }
        let player_main = env.main_skill.as_ref();
        let stage_count = |part: usize| {
            player_main
                .filter(|m| m.skill_part == Some(part))
                .and_then(|m| m.effects[0].stage_count)
        };
        if charge_based(data_true(main, Key::IgnoresTickRate), c.triggered_skill_cond.is_some()) {
            let overlaps = c.stages_are_overlaps.and_then(stage_count).or(c.overlaps);
            rate_cap.min(effective * overlaps.unwrap_or(1.0))
        } else if global && c.triggered_skill_cond.is_none() {
            effective
        } else {
            let rotation = if c.triggered_skill_cond.is_some() {
                triggered_skills.clone()
            } else {
                vec![sim_skill(env, main)]
            };
            let cd = if by_brand { 0.0 } else { trigger_cd.or(triggered_cd).unwrap_or(0.0) };
            let mut rate = rotation_rate(&rotation, effective, cd, chance, &main_uuid, tables);
            let bots = if minion {
                env.minion.as_ref().is_some_and(|m| {
                    ModQuery::new(&m.actor.mod_db).flag(None, &names(&["HaveTriggerBots"]))
                })
            } else {
                player_flag(env, "HaveTriggerBots")
            };
            if bots && has_type(main, SkillType::Spell) {
                rate *= 2.0;
            }
            let hits = c.stages_are_overlaps.and_then(stage_count).unwrap_or(1.0);
            hits * rate
        }
    } else {
        0.0
    };
    set_output(env, minion, "SkillTriggerRate", skill_rate);
    set_main_data(env, minion, Key::TriggerRate, DataValue::Number(skill_rate));
    set_output(env, minion, "Speed", skill_rate);

    // Trigger damage mods, read with the source's config.
    let source_cfg =
        source_skill.or(actor_main(env, minion)).map(|s| s.cfg.clone()).unwrap_or_default();
    let source_name = source_skill.map(|s| s.effects[0].skill.name.clone());
    let source_uuid = source_skill.map(skill_uuid);
    add_trigger_damage_mods(env, minion, &source_cfg);
    let main = actor_main(env, minion).expect("checked above");
    let triggered_name =
        if minion { "Triggered skill".to_string() } else { main.effects[0].skill.name.clone() };
    let triggered_by_name = main.triggered_by.map(|i| main.effects[i].skill.name.clone());
    let message = match (source, &source_name) {
        (Some(s), Some(name)) if s != main_r => {
            let prefix = c.custom_trigger_name.clone().unwrap_or_else(|| {
                let who = if &trigger_name != name { trigger_name.clone() } else { triggered_name };
                format!("{who}{}", if minion { "'s attack Trigger: " } else { "'s Trigger: " })
            });
            Some(format!("{prefix}{name}"))
        }
        _ => Some(triggered_by_name.unwrap_or_else(|| format!("{trigger_name} Trigger"))),
    };
    let brand_count = brand.map(|b| b.attached);
    if let Some(main) = actor_main_mut(env, minion) {
        if source.is_some_and(|s| s != main_r) {
            if let Some(u) = source_uuid {
                main.skill_data.insert(Key::TriggerSourceUUID, DataValue::Str(u));
            }
        }
        main.info_message = message;
        if let Some(n) = brand_count {
            let s = if n == 1.0 { "" } else { "s" };
            let text = main.info_message.take().unwrap_or_default();
            main.info_message = Some(format!("{text}:{} attached Brand{s}", n as i64));
        }
        main.info_trigger = Some(trigger_name);
    }
}

/// Cast while Channelling's handler (PoB's `CWCHandler`): the channelling skill in the group
/// triggers the linked spells at its trigger interval, shared between them.
fn channelling_handler(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let Some(main) = env.main_skill.as_ref() else { return };
    if main.flags.contains(SkillFlag::Minion) || main.flags.contains(SkillFlag::Disable) {
        return;
    }
    let main_r = main_ref(env, false);
    // The gem's own granted effect (PoB's `triggeredBy.gemData.grantedEffect`): the part of
    // Cast while Channelling that supports the channelling skill.
    let gem_effect = main.triggered_by.and_then(|i| {
        let gem = main.effects[i].gem.as_ref()?;
        let data = env.skill_data?;
        let raw = data.gems.values().find(|g| g.name == gem.name)?;
        data.skills.get(&raw.granted_effect_id)
    });
    let mut source: Option<usize> = None;
    let mut triggered: Vec<SimSkill> = Vec::new();
    for (i, skill) in env.active_skills.iter().enumerate() {
        let matched = slot_match(env, skill);
        if source.is_none() {
            let supported = gem_effect.is_some_and(|g| can_support(env, g, skill));
            if data_num(skill, Key::TriggerTime).is_some()
                && supported
                && SkillRef::Player(i) != main_r
                && matched
                && !is_triggered(skill)
            {
                source = Some(i);
            }
        }
        if data_true(skill, Key::TriggeredWhileChannelling) && matched {
            triggered.push(sim_skill(env, skill));
        }
    }
    let Some(source) = source.filter(|_| !triggered.is_empty()) else {
        if let Some(main) = env.main_skill.as_mut() {
            main.skill_data.remove(&Key::Triggered);
            main.info_message2 = Some("DPS reported assuming Self-Cast".into());
            main.info_message = Some("No Cast While Channeling Triggering Skill Found".into());
            main.info_trigger = Some(String::new());
        }
        return;
    };
    let tick_rate = misc(tables, "ServerTickRate");
    let main = env.main_skill.as_ref().expect("checked above");
    let adds = added_cast_time(env, main);
    if let Some(t) = adds {
        env.player.set("addsCastTime", t);
    }
    let main = env.main_skill.as_ref().expect("checked above");
    let icdr = skill_mod(env, main, "CooldownRecovery");
    let source_skill = &env.active_skills[source];
    let interval = data_num(source_skill, Key::TriggerTime).unwrap_or(0.0);
    let trigger_rate = 1.0 / interval;
    let triggered_cd = data_num(main, Key::Cooldown);
    let cooldown_override = skill_override(env, main, "CooldownRecovery");
    let total = cooldown_override
        .unwrap_or_else(|| triggered_cd.unwrap_or(0.0).max(adds.unwrap_or(0.0)) / icdr);
    let adjusted = (total * tick_rate).ceil() / tick_rate;
    let effective_cd = (adjusted * trigger_rate).ceil() / trigger_rate;
    let main_uuid = skill_uuid(main);
    let mut rate = rotation_rate(&triggered, trigger_rate, 0.0, 100.0, &main_uuid, tables);
    if player_flag(env, "HaveTriggerBots") && has_type(main, SkillType::Spell) {
        rate *= 2.0;
    }
    let source_uuid = skill_uuid(source_skill);
    let source_name = source_skill.effects[0].skill.name.clone();
    env.player.set("TriggerRateCap", (1.0 / effective_cd).min(trigger_rate));
    env.player.set("SkillTriggerRate", rate);
    let own_cfg = env.main_skill.as_ref().map(|m| m.cfg.clone()).unwrap_or_default();
    add_trigger_damage_mods(env, false, &own_cfg);
    env.player.set("ChannelTimeToTrigger", interval);
    if let Some(main) = env.main_skill.as_mut() {
        if cooldown_override.is_some() {
            main.flags.insert(SkillFlag::HasOverride);
        }
        main.skill_data.insert(Key::Triggered, DataValue::Bool(true));
        main.flags.insert(SkillFlag::GlobalTrigger);
        main.skill_data.insert(Key::TriggerRate, DataValue::Number(rate));
        main.skill_data.insert(Key::TriggerSourceUUID, DataValue::Str(source_uuid));
        main.info_message = Some(format!("Cast While Channeling's Trigger: {source_name}"));
    }
}

/// Focus's handler (PoB's `helmetFocusHandler`): the skill is triggered each time Focus is
/// used, as soon as its cooldown allows.
fn focus_handler(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let Some(main) = env.main_skill.as_ref() else { return };
    if main.flags.contains(SkillFlag::Minion)
        || main.flags.contains(SkillFlag::Disable)
        || main.triggered_by.is_none()
    {
        return;
    }
    let tick_rate = misc(tables, "ServerTickRate");
    let trigger_cd = trigger_cooldown(main, None);
    let triggered_cd = data_num(main, Key::Cooldown);
    let icdr_focus = skill_mod(env, main, "FocusCooldownRecovery");
    let icdr = skill_mod(env, main, "CooldownRecovery");
    let focus = env.skill_data.and_then(|d| d.skills.get("Focus"));
    let duration = focus.and_then(|f| f.constant_stats.first()).map_or(0.0, |(_, v)| *v / 1000.0);
    let focus_cd =
        focus.and_then(|f| f.levels.first()).and_then(|l| l.cooldown).unwrap_or(0.0) / icdr_focus;
    let action_cd = triggered_cd.unwrap_or(0.0).max(trigger_cd.unwrap_or(0.0) / icdr);
    let rounded = (action_cd * tick_rate).ceil() / tick_rate;
    let cap = if rounded != 0.0 { 1.0 / rounded } else { f64::INFINITY };
    let rate = 1.0 / (duration + focus_cd);
    env.player.set("TriggerRateCap", cap);
    env.player.set("SkillTriggerRate", rate);
    let own_cfg = main.cfg.clone();
    add_trigger_damage_mods(env, false, &own_cfg);
    if let Some(main) = env.main_skill.as_mut() {
        main.skill_data.insert(Key::Triggered, DataValue::Bool(true));
        main.info_message = Some("Assuming perfect focus Re-Use".into());
        main.info_trigger = Some("Focus".into());
        main.skill_data.insert(Key::TriggerRate, DataValue::Number(rate));
        main.flags.insert(SkillFlag::GlobalTrigger);
    }
}

/// A flag mod for a skill with the given name (`includeTransfigured`).
fn skill_name_flag(name: &str, skill: &str) -> Mod {
    let tag: Tag = serde_json::from_value(
        json!({ "type": "SkillName", "skillName": skill, "includeTransfigured": true }),
    )
    .expect("a valid tag");
    Mod::new(name, ModType::Flag, true).with_tag(tag)
}

/// A mod scaled by a multiplier.
fn multiplier_tag(var: &str) -> Tag {
    serde_json::from_value(json!({ "type": "Multiplier", "var": var })).expect("a valid tag")
}

/// The trigger config for a key (PoB's `configTable[key](env)`): `None` when there is no such
/// entry, or the entry returns nothing. Entries can change the main skill as they go.
fn trigger_config<'a>(
    env: &mut Env<'a>,
    key: &str,
    tables: &BTreeMap<String, Value>,
) -> Option<TriggerConfig<'a>> {
    let melee_or_attack: fn(&Env<'_>, &ActiveSkill<'_>) -> bool =
        |_, s| has_type(s, SkillType::Melee) || has_type(s, SkillType::Attack);
    let damage_or_attack: fn(&Env<'_>, &ActiveSkill<'_>) -> bool =
        |_, s| has_type(s, SkillType::Damage) || has_type(s, SkillType::Attack);
    let cond =
        |f: fn(&Env<'_>, &ActiveSkill<'_>) -> bool| -> Option<SkillCond> { Some(Box::new(f)) };
    let main_name =
        env.main_skill.as_ref().map(|m| m.effects[0].skill.name.clone()).unwrap_or_default();
    let set_flag = |env: &mut Env<'_>, flag: SkillFlag| {
        if let Some(m) = env.main_skill.as_mut() {
            m.flags.insert(flag);
        }
    };
    let set_data = |env: &mut Env<'_>, k: Key, v: DataValue| {
        if let Some(m) = env.main_skill.as_mut() {
            m.skill_data.insert(k, v);
        }
    };
    let self_source = |env: &Env<'_>| Some(main_ref(env, false));
    // The active part of a skill whose support part triggers (its level's cooldown applies).
    let active_part = |env: &Env<'a>, name: &str| -> Option<&'a RawSkill> {
        env.active_skills
            .iter()
            .find(|s| s.effects[0].skill.name == name)
            .map(|s| s.effects[0].skill)
    };
    let no_source_message = |env: &mut Env<'_>, message: &str| {
        if let Some(m) = env.main_skill.as_mut() {
            m.info_message2 = Some("DPS reported assuming Self-Cast".into());
            m.info_message = Some(message.into());
        }
    };
    let c = match key {
        "law of the wilds" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| {
                !has_type(s, SkillType::SummonsTotem)
                    && (has_type(s, SkillType::Melee) || has_type(s, SkillType::Attack))
                    && has_flags(s, ModFlags::Claw)
            }),
            ..TriggerConfig::default()
        },
        "the rippling thoughts" | "the surging thoughts" => {
            if main_name != "Storm Cascade" {
                return None;
            }
            TriggerConfig {
                trigger_on_use: key == "the surging thoughts",
                trigger_skill_cond: cond(melee_or_attack),
                ..TriggerConfig::default()
            }
        }
        "the hidden blade" => {
            set_flag(env, SkillFlag::GlobalTrigger);
            set_data(env, Key::TriggerRateCapOverride, DataValue::Number(2.0));
            if player_flag(env, "Condition:Phasing") {
                TriggerConfig { source: self_source(env), ..TriggerConfig::default() }
            } else {
                if let Some(m) = env.main_skill.as_mut() {
                    m.flags.insert(SkillFlag::Disable);
                    m.disable_reason = Some("This skill is requires you to be phasing".into());
                }
                return None;
            }
        }
        "replica eternity shroud" | "shroud of the lightless" | "tempest shield" => {
            set_flag(env, SkillFlag::GlobalTrigger);
            TriggerConfig { source: self_source(env), ..TriggerConfig::default() }
        }
        "limbsplit" | "the cauteriser" => TriggerConfig {
            trigger_name: Some("Gore Shockwave".into()),
            trigger_skill_cond: cond(melee_or_attack),
            ..TriggerConfig::default()
        },
        "duskblight" => TriggerConfig {
            trigger_name: Some("Stalking Pustule".into()),
            trigger_skill_cond: cond(damage_or_attack),
            ..TriggerConfig::default()
        },
        "lioneye's paws" | "replica lioneye's paws" => {
            set_data(env, Key::Cooldown, DataValue::Number(1.0));
            TriggerConfig {
                trigger_on_use: true,
                trigger_skill_cond: cond(|_, s| {
                    has_type(s, SkillType::Attack) && has_flags(s, ModFlags::Bow)
                }),
                ..TriggerConfig::default()
            }
        }
        "moonbender's wing" => {
            set_data(env, Key::Cooldown, DataValue::Number(1.0));
            TriggerConfig {
                trigger_name: Some("Lightning Warp".into()),
                trigger_skill_cond: cond(melee_or_attack),
                ..TriggerConfig::default()
            }
        }
        "ngamahu's flame" | "starcaller" => TriggerConfig {
            trigger_name: Some(
                if key == "starcaller" { "Starfall" } else { "Molten Burst" }.into(),
            ),
            trigger_skill_cond: cond(melee_or_attack),
            ..TriggerConfig::default()
        },
        "cameria's avarice" | "uul-netol's embrace" => TriggerConfig {
            trigger_name: Some(
                if key == "cameria's avarice" { "Icicle Burst" } else { "Bone Nova" }.into(),
            ),
            trigger_skill_cond: cond(damage_or_attack),
            ..TriggerConfig::default()
        },
        "rigwald's crest" | "jorrhast's blacksteel" | "ashcaller" => {
            set_data(env, Key::SourceRateIsFinal, DataValue::Bool(true));
            TriggerConfig { trigger_skill_cond: cond(damage_or_attack), ..TriggerConfig::default() }
        }
        "arakaali's fang" | "sporeguard" | "mark of the elder" | "mark of the shaper" => {
            TriggerConfig { trigger_skill_cond: cond(damage_or_attack), ..TriggerConfig::default() }
        }
        "poet's pen" | "asenath's chant" => {
            let weapon = if key == "poet's pen" { ModFlags::Wand } else { ModFlags::Bow };
            TriggerConfig {
                trigger_on_use: true,
                trigger_skill_cond: Some(Box::new(move |_, s| {
                    (has_type(s, SkillType::Damage) || has_type(s, SkillType::Attack))
                        && has_flags(s, weapon)
                })),
                triggered_skill_cond: cond(|env, s| {
                    data_true(s, Key::TriggeredByUnique)
                        && same_slot_as_main(env, s)
                        && has_type(s, SkillType::Spell)
                }),
                ..TriggerConfig::default()
            }
        }
        "maloney's mechanism" => {
            // The name of the item in the main skill's slot; the Replica triggers on spells.
            let slot = env.main_skill.as_ref().and_then(|m| m.cfg.slot_name.clone());
            let source = slot.and_then(|s| env.gear.items.get(&s)).map(|i| i.mod_source())?;
            let found = pob_lua_pattern::str::find(&source, ".*:.*:(.*),.*").ok().flatten();
            let name = found.and_then(|(_, _, caps)| caps.into_iter().next())?;
            let replica = pob_lua_pattern::str::find(&name, "Replica.").ok().flatten().is_some();
            TriggerConfig {
                trigger_on_use: true,
                trigger_name: Some(name),
                trigger_skill_cond: Some(Box::new(move |_, s| {
                    let attack =
                        has_type(s, SkillType::Attack) && has_flags(s, ModFlags::Bow) && !replica;
                    let spell = has_type(s, SkillType::Spell) && replica;
                    attack || spell
                })),
                triggered_skill_cond: cond(|env, s| {
                    data_true(s, Key::TriggeredByUnique)
                        && same_slot_as_main(env, s)
                        && has_type(s, SkillType::RangedAttack)
                }),
                ..TriggerConfig::default()
            }
        }
        "vixen's entrapment" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Hex)),
            ..TriggerConfig::default()
        },
        "flames of judgement" | "storm of judgement" => {
            set_data(env, Key::SourceRateIsFinal, DataValue::Bool(true));
            TriggerConfig {
                trigger_name: Some(main_name.clone()),
                trigger_skill_cond: cond(|_, s| s.effects[0].skill.name == "Queen's Demand"),
                triggered_skill_cond: cond(|env, s| {
                    data_true(s, Key::TriggeredByUnique) && same_slot_as_main(env, s)
                }),
                ..TriggerConfig::default()
            }
        }
        "trigger craft" => {
            // The crafted "Trigger a Socketed Spell when you Use a Skill": the fastest damaging
            // skill not from an item sets it off.
            if !env.main_skill.as_ref().is_some_and(|m| data_true(m, Key::TriggeredByCraft)) {
                return None;
            }
            let main_r = main_ref(env, false);
            let mut best = (None, None, None);
            let mut triggered = Vec::new();
            for i in 0..env.active_skills.len() {
                let s = &env.active_skills[i];
                let candidate = (has_type(s, SkillType::Damage)
                    || has_type(s, SkillType::Attack)
                    || has_type(s, SkillType::Spell))
                    && !s.flags.contains(SkillFlag::Aura)
                    && SkillRef::Player(i) != main_r
                    && !data_true(s, Key::TriggeredByCraft)
                    && s.effects[0].skill.from_item != Some(true)
                    && !is_triggered(s);
                if candidate {
                    best = find_trigger_skill(env, i, best, Comparer::Default, None);
                    // A totem, golem, banner or ballista skill gives its cast rate instead
                    // (whichever source is kept, as in PoB).
                    let s = &env.active_skills[i];
                    let placed = [
                        SkillFlag::Totem,
                        SkillFlag::Golem,
                        SkillFlag::Banner,
                        SkillFlag::Ballista,
                    ];
                    if placed.into_iter().any(|f| s.flags.contains(f))
                        && let Some(cast) = s.effects[0].skill.cast_time
                    {
                        let effect = &s.effects[0];
                        let cd = level_cooldown(effect.skill, effect.level).unwrap_or(0.0);
                        best.1 = Some(1.0 / (cast + cd));
                    }
                }
                let s = &env.active_skills[i];
                if data_true(s, Key::TriggeredByCraft) && same_slot_as_main(env, s) {
                    triggered.push(sim_skill(env, s));
                }
            }
            TriggerConfig {
                source: best.0,
                trig_rate: best.1,
                triggered_skills: Some(triggered),
                ..TriggerConfig::default()
            }
        }
        "kitava's thirst" | "foulborn kitava's thirst" => {
            // Triggered when a skill's upfront cost is at least the item's amount.
            let (name, chance, stat, minimum) = if key == "kitava's thirst" {
                ("Kitava's Thirst", "KitavaTriggerChance", "ManaCost", "KitavaRequiredManaCost")
            } else {
                (
                    "Foulborn Kitava's Thirst",
                    "FoulbornKitavaTriggerChance",
                    "LifeCost",
                    "FoulbornKitavaRequiredLifeCost",
                )
            };
            TriggerConfig {
                trigger_chance: Some(player_sum(env, chance)),
                trigger_name: Some(name.into()),
                ignore_repeats: true,
                minimum_cost: Some((stat, player_sum(env, minimum))),
                trigger_skill_cond: cond(|_, _| true),
                ..TriggerConfig::default()
            }
        }
        "mjolner" => TriggerConfig {
            trigger_skill_cond: cond(|env, s| {
                (has_type(s, SkillType::Damage) || has_type(s, SkillType::Attack))
                    && has_flags(s, ModFlags::Mace | ModFlags::Weapon1H)
                    && !slot_match(env, s)
            }),
            triggered_skill_cond: cond(|env, s| {
                data_true(s, Key::TriggeredByMjolner) && slot_match(env, s)
            }),
            ..TriggerConfig::default()
        },
        "wing of the wyvern" => TriggerConfig {
            trigger_skill_cond: cond(|env, s| {
                (has_type(s, SkillType::Damage) || has_type(s, SkillType::Attack))
                    && has_flags(s, ModFlags::Bow)
                    && !slot_match(env, s)
            }),
            triggered_skill_cond: cond(|env, s| {
                data_true(s, Key::TriggeredByUnique) && slot_match(env, s)
            }),
            ..TriggerConfig::default()
        },
        "cospri's malice" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| {
                has_type(s, SkillType::Melee) && has_flags(s, ModFlags::Sword | ModFlags::Weapon1H)
            }),
            triggered_skill_cond: cond(|env, s| {
                data_true(s, Key::TriggeredByCospris) && same_slot_as_main(env, s)
            }),
            ..TriggerConfig::default()
        },
        "temporal mirage" => TriggerConfig {
            trigger_on_use: true,
            trigger_skill_cond: cond(|_, s| {
                has_type(s, SkillType::Movement) && has_type(s, SkillType::Attack)
            }),
            triggered_skill_cond: cond(|_, s| data_true(s, Key::TriggeredByTemporalMirage)),
            ..TriggerConfig::default()
        },
        "the covetous dark" => TriggerConfig {
            ignore_repeats: true,
            trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Melee)),
            triggered_skill_cond: cond(|_, s| data_true(s, Key::TriggeredByCovetousDark)),
            ..TriggerConfig::default()
        },
        "seven teachings" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| {
                has_type(s, SkillType::Melee)
                    && s.cfg.flags.contains(ModFlags::Unarmed | ModFlags::Melee)
            }),
            triggered_skill_cond: cond(|env, s| {
                data_true(s, Key::TriggeredBySevenTeachings) && slot_match(env, s)
            }),
            ..TriggerConfig::default()
        },
        "squirming terror" | "cast on melee kill" => {
            if !player_flag(env, "Condition:KilledRecently") {
                let what = if key == "squirming terror" {
                    "Squirming Terror"
                } else {
                    "Cast on Melee Kill"
                };
                no_source_message(env, &format!("{what} requires recent kills"));
                return None;
            }
            let squirming = key == "squirming terror";
            TriggerConfig {
                trigger_skill_cond: Some(Box::new(move |env, s| {
                    has_type(s, SkillType::Attack)
                        && has_type(s, SkillType::Melee)
                        && (squirming || slot_match(env, s))
                })),
                triggered_skill_cond: Some(Box::new(move |env, s| {
                    let flag = if squirming {
                        Key::TriggeredBySquirmingTerror
                    } else {
                        Key::TriggeredByMeleeKill
                    };
                    data_true(s, flag) && slot_match(env, s)
                })),
                ..TriggerConfig::default()
            }
        }
        "kinetic flux" | "cast on critical strike" => {
            let flag = if key == "kinetic flux" {
                Key::TriggeredByKineticFlux
            } else {
                Key::TriggeredByCoc
            };
            TriggerConfig {
                trigger_skill_cond: cond(|env, s| {
                    has_type(s, SkillType::Attack) && slot_match(env, s)
                }),
                triggered_skill_cond: Some(Box::new(move |env, s| {
                    data_true(s, flag) && slot_match(env, s)
                })),
                ..TriggerConfig::default()
            }
        }
        "nova" => {
            let minion_main = env.minion.as_ref().and_then(|m| m.main_skill.as_ref())?;
            let sim = SimSkill {
                uuid: skill_uuid(minion_main),
                cd: data_num(minion_main, Key::Cooldown),
                cd_override: None,
                adds_cast_time: None,
                icdr: 1.0,
                added_cooldown: 0.0,
            };
            TriggerConfig {
                minion: true,
                trigger_name: Some("Summon Holy Relic".into()),
                triggered_skills: Some(vec![sim]),
                trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Attack)),
                ..TriggerConfig::default()
            }
        }
        "cast when damage taken" => {
            let main = env.main_skill.as_ref()?;
            let threshold = data_num(main, Key::TriggeredByDamageTaken)?;
            let q = skill_query(env, main);
            let n = names(&["CWDTThreshold"]);
            let modv = (1.0 + q.sum(ModType::Inc, None, &n) / 100.0) * q.more(None, &n);
            env.player.set("CWDTThreshold", threshold * modv);
            set_flag(env, SkillFlag::GlobalTrigger);
            TriggerConfig { source: self_source(env), ..TriggerConfig::default() }
        }
        "cast when stunned" | "cast on ward break" => {
            set_flag(env, SkillFlag::GlobalTrigger);
            let k = if key == "cast when stunned" {
                Key::ChanceToTriggerOnStun
            } else {
                Key::ChanceToTriggerOnWardBreak
            };
            let chance = env.main_skill.as_ref().and_then(|m| data_num(m, k));
            TriggerConfig {
                trigger_chance: chance,
                source: self_source(env),
                ..TriggerConfig::default()
            }
        }
        "spellslinger" => {
            if main_name == "Spellslinger" {
                set_flag(env, SkillFlag::SkipEffectiveRate);
            }
            set_data(env, Key::SourceRateIsFinal, DataValue::Bool(true));
            TriggerConfig {
                trigger_name: Some("Spellslinger".into()),
                trigger_on_use: true,
                trigger_skill_cond: cond(|_, s| {
                    has_type(s, SkillType::Attack)
                        && has_type(s, SkillType::Projectile)
                        && has_flags(s, ModFlags::Wand)
                        && !data_true(s, Key::TriggeredBySpellSlinger)
                }),
                ..TriggerConfig::default()
            }
        }
        "call to arms" | "automation" | "autoexertion" => {
            let active = match key {
                "call to arms" => "Call to Arms",
                "automation" => "Automation",
                _ => "Autoexertion",
            };
            let mut trigger_effect = None;
            if main_name == active {
                set_flag(env, SkillFlag::GlobalTrigger);
                set_flag(env, SkillFlag::SkipEffectiveRate);
            } else {
                // The cooldown comes from the active part.
                trigger_effect = active_part(env, active);
            }
            if key != "automation" {
                set_data(env, Key::SourceRateIsFinal, DataValue::Bool(true));
                set_data(env, Key::IgnoresTickRate, DataValue::Bool(true));
            }
            TriggerConfig {
                trigger_on_use: true,
                source: self_source(env),
                trigger_effect,
                ..TriggerConfig::default()
            }
        }
        "seize the flesh" => TriggerConfig {
            trigger_skill_cond: cond(|env, s| has_type(s, SkillType::Warcry) && slot_match(env, s)),
            ..TriggerConfig::default()
        },
        "fissure" => TriggerConfig {
            trigger_on_use: true,
            trigger_skill_cond: cond(|env, s| has_type(s, SkillType::Slam) && slot_match(env, s)),
            ..TriggerConfig::default()
        },
        "mark on hit" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Attack)),
            ..TriggerConfig::default()
        },
        "hextouch" => {
            set_data(env, Key::SourceRateIsFinal, DataValue::Bool(true));
            TriggerConfig {
                trigger_skill_cond: cond(|env, s| {
                    has_type(s, SkillType::Attack) && slot_match(env, s)
                }),
                ..TriggerConfig::default()
            }
        }
        "oskarm" => {
            set_data(env, Key::SourceRateIsFinal, DataValue::Bool(true));
            TriggerConfig {
                trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Attack)),
                ..TriggerConfig::default()
            }
        }
        "shattershard" => {
            set_flag(env, SkillFlag::GlobalTrigger);
            let main = env.main_skill.as_ref()?;
            let uuid = skill_uuid(main);
            if needs_build(env, &uuid) {
                build_active_skill(env, &uuid, std::slice::from_ref(&uuid));
            }
            let duration = cached(env, &uuid).and_then(|e| e.get("Duration")).unwrap_or(0.0);
            set_data(env, Key::TriggerRateCapOverride, DataValue::Number(1.0 / duration));
            TriggerConfig { source: self_source(env), ..TriggerConfig::default() }
        }
        "battlemage's cry" => {
            if main_name == "Battlemage's Cry" {
                return None;
            }
            TriggerConfig {
                trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Melee)),
                comparer: Some(Comparer::Uptime("BattlemageUpTimeRatio")),
                triggered_skill_cond: cond(|env, s| {
                    data_true(s, Key::TriggeredByBattleMageCry) && slot_match(env, s)
                }),
                ..TriggerConfig::default()
            }
        }
        "arcanist brand" => {
            if main_name == "Arcanist Brand" {
                return None;
            }
            set_data(env, Key::SourceRateIsFinal, DataValue::Bool(true));
            let index = env
                .active_skills
                .iter()
                .position(|s| s.effects[0].skill.name == "Arcanist Brand")?;
            let brand = &env.active_skills[index];
            let q = skill_query(env, brand);
            let inc = (100.0
                + q.sum(
                    ModType::Inc,
                    Some(&brand.cfg),
                    &names(&["Speed", "BrandActivationFrequency"]),
                ))
                / 100.0;
            let more = q.more(Some(&brand.cfg), &names(&["BrandActivationFrequency"]));
            let b = Brand {
                repeat_frequency: data_num(brand, Key::RepeatFrequency).unwrap_or(0.0),
                freq_inc: inc,
                freq_more: more,
                attached: data_num(brand, Key::AttachedBrandCount).unwrap_or(0.0),
            };
            TriggerConfig {
                trig_rate: Some(b.repeat_frequency * inc * more * b.attached),
                source: Some(SkillRef::Player(index)),
                triggered_skill_cond: cond(|env, s| {
                    data_true(s, Key::TriggeredByBrand) && slot_match(env, s)
                }),
                brand: Some(b),
                ..TriggerConfig::default()
            }
        }
        "cast on death" => {
            set_flag(env, SkillFlag::GlobalTrigger);
            set_data(env, Key::Triggered, DataValue::Bool(true));
            if let Some(m) = env.main_skill.as_mut() {
                m.info_message = Some(format!("{} Triggered on Death", m.effects[0].skill.name));
            }
            return None;
        }
        "combust" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Melee)),
            comparer: Some(Comparer::Uptime("InfernalUpTimeRatio")),
            ..TriggerConfig::default()
        },
        "prismatic burst" => TriggerConfig {
            trigger_skill_cond: cond(|env, s| has_type(s, SkillType::Attack) && slot_match(env, s)),
            ..TriggerConfig::default()
        },
        "voidstorm" => TriggerConfig {
            trigger_on_use: true,
            trigger_skill_cond: cond(|env, s| {
                has_type(s, SkillType::Attack) && has_type(s, SkillType::Rain) && slot_match(env, s)
            }),
            ..TriggerConfig::default()
        },
        "shockwave" | "void shockwave" | "falling crystal" => TriggerConfig {
            trigger_skill_cond: cond(|env, s| has_type(s, SkillType::Melee) && slot_match(env, s)),
            ..TriggerConfig::default()
        },
        "call the pyre" => {
            if !ModQuery::new(&env.enemy.mod_db).flag(None, &names(&["Condition:Ignited"])) {
                if let Some(m) = env.main_skill.as_mut() {
                    m.info_message = Some("Call the Pyre requires Ignited enemies".into());
                }
                return None;
            }
            TriggerConfig {
                trigger_chance: Some(50.0),
                trigger_skill_cond: cond(|env, s| {
                    has_type(s, SkillType::Melee) && slot_match(env, s)
                }),
                ..TriggerConfig::default()
            }
        }
        "manaforged arrows" => TriggerConfig {
            trigger_on_use: true,
            trigger_name: Some("Manaforged Arrows".into()),
            trigger_skill_cond: cond(|_, s| {
                has_type(s, SkillType::Attack) && has_flags(s, ModFlags::Bow)
            }),
            ..TriggerConfig::default()
        },
        "doom blast" => {
            let replacement = matches!(
                env.config_input.get("doomBlastSource"),
                Some(ConfigValue::String(s)) if s == "replacement"
            );
            if replacement {
                let m = Mod::new("UsesCurseOverlaps", ModType::Flag, true).with_source("Config");
                env.player.mod_db.add_mod(m);
            }
            set_data(env, Key::IgnoresTickRate, DataValue::Bool(true));
            let q = ModQuery::new(&env.player.mod_db);
            let overlap_names = names(&["Multiplier:CurseOverlaps"]);
            let any = !q.tabulate(Some(ModType::Base), None, &overlap_names).is_empty();
            let overlaps = any.then(|| q.sum(ModType::Base, None, &overlap_names).max(1.0));
            TriggerConfig {
                overlaps,
                custom_trigger_name: Some("Doom Blast triggering Hex: ".into()),
                trigger_skill_cond: cond(|env, s| {
                    has_type(s, SkillType::Hex) && slot_match(env, s)
                }),
                ..TriggerConfig::default()
            }
        }
        "cast while channelling" => {
            TriggerConfig { handler: Handler::Channelling, ..TriggerConfig::default() }
        }
        "focus" => TriggerConfig { handler: Handler::Focus, ..TriggerConfig::default() },
        "snipe" => return snipe(env),
        "avenging flame" => TriggerConfig {
            trigger_skill_cond: cond(|env, s| {
                s.flags.contains(SkillFlag::Totem) && slot_match(env, s)
            }),
            comparer: Some(Comparer::TotemLife),
            ignore_source_rate: true,
            ..TriggerConfig::default()
        },
        "intuitive link" => {
            if main_name == "Intuitive Link" {
                return None;
            }
            let index = env
                .active_skills
                .iter()
                .position(|s| s.effects[0].skill.name == "Intuitive Link")?;
            let link_uuid = skill_uuid(&env.active_skills[index]);
            TriggerConfig {
                triggered_skill_cond: Some(Box::new(move |env, s| {
                    has_type(s, SkillType::Spell)
                        && slot_match(env, s)
                        && skill_uuid(s) != link_uuid
                })),
                trig_rate: Some(player_sum(env, "IntuitiveLinkSourceRate")),
                source: Some(SkillRef::Player(index)),
                ..TriggerConfig::default()
            }
        }
        "svalinn cast on block" | "festering resentment cast on block" => {
            set_flag(env, SkillFlag::GlobalTrigger);
            TriggerConfig {
                source: self_source(env),
                triggered_skill_cond: cond(|env, s| {
                    slot_match(env, s)
                        && s.triggered_by.is_some_and(|i| can_support(env, s.effects[i].skill, s))
                }),
                ..TriggerConfig::default()
            }
        }
        "hex on trap" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Trapped)),
            triggered_skill_cond: cond(|env, s| {
                data_true(s, Key::TriggeredByTrapTrigger) && slot_match(env, s)
            }),
            ..TriggerConfig::default()
        },
        "supporttriggerfirespellonhit" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Melee)),
            triggered_skill_cond: cond(|env, s| {
                data_true(s, Key::TriggeredBySettlersEnchantTrigger) && slot_match(env, s)
            }),
            ..TriggerConfig::default()
        },
        "ghostly artillery" => TriggerConfig {
            source_weapon: true,
            trigger_on_use: true,
            ignore_repeats: true,
            trigger_skill_cond: cond(|_, s| has_type(s, SkillType::Attack)),
            ..TriggerConfig::default()
        },
        "replica gifts from above" => TriggerConfig {
            trigger_skill_cond: cond(|_, s| {
                !has_type(s, SkillType::SummonsTotem) && has_type(s, SkillType::Attack)
            }),
            ..TriggerConfig::default()
        },
        "BloodShrineUniqueTriggeredExplodingToad" => {
            // The granted skill's chance plus the Blood Shrine's (PoB adds to a missing chance,
            // which would fail there; 0 here).
            let own = env.main_skill.as_ref().and_then(|m| m.effects[0].src_trigger_chance);
            let chance =
                own.unwrap_or(0.0) + player_sum(env, "BloodShrineExplodingToadTriggerChance");
            TriggerConfig {
                trigger_chance: Some(chance.min(100.0)),
                trigger_skill_cond: cond(damage_or_attack),
                ..TriggerConfig::default()
            }
        }
        "bursting toad" => {
            let interval = env
                .active_skills
                .iter()
                .filter_map(|s| data_num(s, Key::HextoadTriggerInterval))
                .fold(f64::INFINITY, f64::min);
            if interval == f64::INFINITY {
                return None;
            }
            set_flag(env, SkillFlag::GlobalTrigger);
            set_data(env, Key::TriggerRateCapOverride, DataValue::Number(1.0 / interval));
            TriggerConfig { source: self_source(env), ..TriggerConfig::default() }
        }
        "TriggeredMoltenStrike" => {
            TriggerConfig { trigger_skill_cond: cond(melee_or_attack), ..TriggerConfig::default() }
        }
        "FieryImpactHeistMaceImplicit" => TriggerConfig {
            source_weapon: true,
            trigger_skill_cond: cond(melee_or_attack),
            ..TriggerConfig::default()
        },
        _ => return None,
    };
    let _ = tables;
    Some(c)
}

/// Snipe's entry: on its own it deals damage per stage channelled; with skills it triggers it
/// deals none and they get the stages' damage instead.
fn snipe<'a>(env: &mut Env<'a>) -> Option<TriggerConfig<'a>> {
    let q = ModQuery::new(&env.player.mod_db);
    let mut stages = q.sum(ModType::Base, None, &names(&["Multiplier:SnipeStage"])).min(q.sum(
        ModType::Base,
        None,
        &names(&["Multiplier:SnipeStagesMax"]),
    ));
    let main = env.main_skill.as_ref()?;
    let hit_multi = skill_sum(env, main, ModType::Base, "snipeHitMulti");
    let ailment_multi = skill_sum(env, main, ModType::Base, "snipeAilmentMulti");
    let main_slot = group_slot(main).map(str::to_string);
    let triggered: Vec<usize> = env
        .active_skills
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            data_true(s, Key::TriggeredBySnipe)
                && s.group.is_some()
                && group_slot(s).map(str::to_string) == main_slot
        })
        .map(|(i, _)| i)
        .collect();
    let stage_mods = |stages: f64| {
        let tag = multiplier_tag("SnipeStages");
        vec![
            Mod::new("Multiplier:SnipeStages", ModType::Base, stages).with_source("Snipe"),
            Mod::new("Damage", ModType::More, ailment_multi)
                .with_source("Snipe")
                .with_flags(ModFlags::Ailment)
                .with_tag(tag.clone()),
            Mod::new("Damage", ModType::More, hit_multi)
                .with_source("Snipe")
                .with_flags(ModFlags::Hit)
                .with_tag(tag),
        ]
    };
    if main.effects[0].skill.name == "Snipe" {
        if env.limited_skills.contains(&skill_uuid(main)) {
            // Snipe used by another skill gets no damage from stages.
            stages = 0.0;
        } else if let Some(m) = env.main_skill.as_mut() {
            // The first stage takes half the time of the others.
            m.skill_data.insert(Key::HitTimeMultiplier, DataValue::Number(stages.max(1.0) - 0.5));
        }
        let mods = if triggered.is_empty() {
            // PoB adds the hit mod before the ailment mod here.
            let mut v = stage_mods(stages);
            v.swap(1, 2);
            v
        } else {
            ["DealNoLightning", "DealNoCold", "DealNoFire", "DealNoChaos", "DealNoPhysical"]
                .iter()
                .map(|n| skill_name_flag(n, "Snipe"))
                .collect()
        };
        if let Some(m) = env.main_skill.as_mut() {
            m.mods.add_list(mods);
        }
        return None;
    }
    let main_index = env.main_skill_index;
    let position = triggered.iter().position(|i| Some(*i) == main_index).map(|p| p as f64 + 1.0);
    if !position.is_some_and(|p| p <= stages) {
        if let Some(m) = env.main_skill.as_mut() {
            m.skill_data.remove(&Key::Triggered);
            m.info_message2 = Some("DPS reported assuming Self-Cast".into());
            m.info_message = Some("Not enough Snipe stages to trigger this skill".into());
            m.info_trigger = Some(String::new());
        }
        return None;
    }
    if let Some(m) = env.main_skill.as_mut() {
        m.mods.add_list(stage_mods(stages));
    }
    let mut source = None;
    let mut rate: Option<f64> = None;
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        if skill.effects[0].skill.name != "Snipe"
            || skill.group.is_none()
            || group_slot(skill).map(str::to_string) != main_slot
        {
            continue;
        }
        env.active_skills[i]
            .skill_data
            .insert(Key::HitTimeMultiplier, DataValue::Number(stages - 0.5));
        let skill = &env.active_skills[i];
        let uuid = skill_uuid(skill);
        if needs_build(env, &uuid) {
            build_active_skill(env, &uuid, &[]);
        }
        let entry = cached(env, &uuid);
        let speed = entry.as_ref().and_then(|e| e.get("HitSpeed"));
        let usable = !skill.flags.contains(SkillFlag::Disable)
            && !skill
                .cfg
                .skill_cond
                .get(&pob_types::Var::new("usedByMirage"))
                .copied()
                .unwrap_or(false)
            && !has_type(skill, SkillType::OtherThingUsesSkill);
        let better =
            (source.is_none() && speed.is_some()) || speed.is_some_and(|s| s > rate.unwrap_or(0.0));
        if usable && better {
            rate = speed;
            if let Some(t) = entry.as_ref().and_then(|e| e.get("HitTime")) {
                env.player.set("ChannelTimeToTrigger", t);
            }
            source = Some(SkillRef::Player(i));
        }
    }
    Some(TriggerConfig { trig_rate: rate, source, ..TriggerConfig::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Q63: a skill ignoring the tick rate on a trigger shared by skills (even by itself
    /// alone) goes through the simulation, not the capped source rate.
    #[test]
    fn shared_triggers_never_take_the_charge_path() {
        assert!(charge_based(true, false));
        assert!(!charge_based(true, true));
        assert!(!charge_based(false, false));
    }

    /// The simulation of one skill without cooldowns triggers on every source use.
    #[test]
    fn rotation_without_cooldowns_keeps_the_source_rate() {
        let tables: BTreeMap<String, Value> =
            [("data_misc.json".to_string(), json!({ "ServerTickTime": 0.033 }))].into();
        let skill = SimSkill {
            uuid: "A".into(),
            cd: None,
            cd_override: None,
            adds_cast_time: None,
            icdr: 1.0,
            added_cooldown: 0.0,
        };
        let rate = rotation_rate(&[skill], 2.0, 0.0, 100.0, "A", &tables);
        assert!((rate - 2.0).abs() < 1e-9, "{rate}");
    }
}
