//! Offence: a port of PoB's `calcs.offence` (`CalcOffence.lua`), the damage, speed and hit
//! calculations for the main skill.
//!
//! PoB's function is about 6,000 lines, so it is ported in its own order, part by part. Ported
//! so far:
//! - the setup: skill data from `SkillData` mods, stat bonuses (Iron Grip, Iron Will,
//!   Transfiguration), and the mods that turn one stat into another (spell damage to attacks,
//!   claw mods to unarmed, light radius to accuracy, ...);
//! - repeats (Echoes), seals, random physical conversion and Momentum;
//! - skill type stats: chains, projectiles, melee weapon range, totems, area of effect, auras,
//!   reservation, curses, warcries, traps, mines, cooldowns and corpses;
//! - durations and uptime, costs, corpse and enemy explosions;
//! - the damage passes (one per attacking hand, or one for the skill) and how often each hits:
//!   accuracy, hit chance against evasion and block, speed, hit time; then the hands merged;
//! - in [`damage`] (`offence/damage.rs`): each pass's warcry and exert effects, crits, hit
//!   damage per type, leech per hit, gain on hit, average damage and DPS;
//! - in [`ailments`] (`offence/ailments.rs`): leech rates, then each pass's ailments (bleed,
//!   poison, ignite, non-damaging ailments), knockback, stun and impale;
//! - in [`finish`] (`offence/finish.rs`): Decay, burning ground, the skill's damage over time,
//!   per-second costs, self hits and the combined DPS;
//! - in [`skill_funcs`] (`offence/skill_funcs.rs`): the skills' own Lua functions from PoB's
//!   skill data (`initialFunc`, `preDamageFunc`, ...), run at the points PoB runs them.
//!
//! Not ported yet, marked with a TODO where it belongs: mods that need equipped items (Energy
//! Blade, Battlemage, Spellblade) or minions, warcries and Pacts from other skills.
//!
//! The mirages' damage (Mirage Archer, Sacred Wisps), calculated before offence by
//! [`crate::mirages`], is added to the combined DPS at the end.

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_data::raw::RawSkillLevel;
use pob_mods::{
    DataValue, ListValue, Mod, ModCfg, ModDb, ModList, ModQuery, ModStorage, ModValue, TabulateRow,
    Tag,
};
use pob_types::{
    KeywordFlags, ModFlags, ModName, ModType, SkillDataKey as Key, SkillFlag, SkillType, StatKey,
    Var,
};
use serde_json::Value;

use crate::active_skill::ActiveSkill;
use crate::env::{CalcActor, Env};
use crate::tools::{Q, converted_tags, misc, names, replace_mod, round_symmetric};

// The damage passes live in `offence/damage.rs`, the ailments in `offence/ailments.rs` and the
// rest in `offence/finish.rs`; as child modules they can use this file's private helpers.
mod ailments;
mod damage;
mod finish;
pub mod skill_funcs;

use skill_funcs::SkillFunc;

/// PoB's `dmgTypeList`, in conversion order.
const DAMAGE_TYPES: [&str; 5] = ["Physical", "Lightning", "Cold", "Fire", "Chaos"];

/// Queries on a skill's mod list, with the player's mod database as its parent (PoB's
/// `skillModList`, whose parent is `actor.modDB`).
struct SkillQ<'e> {
    list: &'e ModList,
    parent: &'e ModDb,
    actor: CalcActor<'e>,
}

impl<'e> SkillQ<'e> {
    fn new(env: &'e Env<'_>, list: &'e ModList) -> SkillQ<'e> {
        // A mirage's copy keeps its own actor's mods as parent (see `crate::mirages`).
        let parent = env.skill_actor_db.as_deref().unwrap_or(&env.player.mod_db);
        SkillQ { list, parent, actor: CalcActor::for_env(env) }
    }

    fn q(&self) -> ModQuery<'_> {
        ModQuery::new(self.list).with_parent(self.parent).with_actor(&self.actor)
    }

    fn sum(&self, ty: ModType, cfg: Option<&ModCfg>, list: &[&str]) -> f64 {
        self.q().sum(ty, cfg, &names(list))
    }

    fn more(&self, cfg: Option<&ModCfg>, list: &[&str]) -> f64 {
        self.q().more(cfg, &names(list))
    }

    fn flag(&self, cfg: Option<&ModCfg>, name: &str) -> bool {
        self.q().flag(cfg, &names(&[name]))
    }

    fn override_number(&self, cfg: Option<&ModCfg>, name: &str) -> Option<f64> {
        self.q().override_number(cfg, &names(&[name]))
    }

    fn max(&self, cfg: Option<&ModCfg>, name: &str) -> Option<f64> {
        self.q().max(cfg, &names(&[name]))
    }

    /// PoB's `calcLib.mod(skillModList, cfg, ...)`.
    fn modv(&self, cfg: Option<&ModCfg>, list: &[&str]) -> f64 {
        (1.0 + self.sum(ModType::Inc, cfg, list) / 100.0) * self.more(cfg, list)
    }

    /// PoB's `calcLib.val(skillModList, name, cfg)`.
    fn val(&self, name: &str, cfg: Option<&ModCfg>) -> f64 {
        let base = self.sum(ModType::Base, cfg, &[name]);
        if base == 0.0 { 0.0 } else { base * self.modv(cfg, &[name]) }
    }

    fn tabulate(&self, ty: ModType, cfg: Option<&ModCfg>, name: &str) -> Vec<TabulateRow<'_>> {
        self.q().tabulate(Some(ty), cfg, &names(&[name]))
    }
}

/// `skillModList:Flag(nil, name)`, for code outside offence.
pub(crate) fn skill_flag(env: &Env<'_>, skill: &ActiveSkill<'_>, name: &str) -> bool {
    SkillQ::new(env, &skill.mods).flag(None, name)
}

/// `calcLib.mod(skillModList, nil, name)`, for code outside offence.
pub(crate) fn skill_modv(env: &Env<'_>, skill: &ActiveSkill<'_>, name: &str) -> f64 {
    SkillQ::new(env, &skill.mods).modv(None, &[name])
}

/// `skillModList:Sum("BASE", nil, name)`, for code outside offence.
pub(crate) fn skill_base_sum(env: &Env<'_>, skill: &ActiveSkill<'_>, name: &str) -> f64 {
    SkillQ::new(env, &skill.mods).sum(ModType::Base, None, &[name])
}

/// A skill data value as a number (PoB's `skillData[key]`, when it holds a number).
fn data_num(data: &BTreeMap<Key, DataValue>, key: Key) -> Option<f64> {
    match data.get(&key) {
        Some(DataValue::Number(n)) => Some(*n),
        _ => None,
    }
}

/// [`data_num`] for a key built from text (PoB's `skillData[damageType.."Min"]`).
fn data_num_named(data: &BTreeMap<Key, DataValue>, name: &str) -> Option<f64> {
    data_num(data, Key::from_name(name)?)
}

/// Whether a skill data value is set and not `false` (Lua's truth test).
fn data_true(data: &BTreeMap<Key, DataValue>, key: Key) -> bool {
    !matches!(data.get(&key), None | Some(DataValue::Bool(false)))
}

/// A config tab string (PoB's `env.configInput[name]`).
fn config_str<'a>(env: &'a Env<'_>, name: &str) -> Option<&'a str> {
    match env.config_input.get(name) {
        Some(ConfigValue::String(s)) => Some(s),
        _ => None,
    }
}

/// PoB's `calcAreaMod`: increased and more area as one multiplier, rounded like the game.
pub(crate) fn area_mod(inc_area: f64, more_area: f64) -> f64 {
    let base_percent = round_symmetric(inc_area * 100.0);
    let final_percent = round_symmetric(more_area.max(0.0) * 100.0);
    let mut percent = base_percent * final_percent / 100.0;
    percent = if percent >= 0.0 { percent.floor() } else { percent.ceil() };
    percent.max(0.0) / 100.0
}

/// PoB's `calcRadius`: a radius from its base, the area multiplier and final radius mods.
pub(crate) fn radius(base: f64, area_mod: f64, radius_mod: f64) -> f64 {
    let mut percent = (100.0 * area_mod.sqrt()).floor();
    // Final radius modifiers apply after area of effect has been turned into radius.
    percent = (percent * radius_mod).floor();
    (base * percent / 100.0).floor()
}

/// PoB's `calcMoltenStrikeTertiaryRadius`: the landing distance of Molten Strike's balls, past
/// a dead zone that mods don't change.
fn molten_strike_tertiary_radius(base: f64, deadzone: f64, area_mod: f64, speed_mod: f64) -> f64 {
    let max_ignoring_speed =
        (base * base * area_mod - deadzone * deadzone * (area_mod - 1.0)).sqrt();
    ((max_ignoring_speed - deadzone) * speed_mod + deadzone).floor()
}

/// PoB's `calcs.calcTotemLife`: a totem's life (from the ally life table at the totem's level,
/// times its totem type's multiplier, times its life modifier) and that modifier.
fn totem_life(
    q: &SkillQ<'_>,
    skill: &ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) -> (f64, f64) {
    let life_mod = q.modv(Some(&skill.cfg), &["TotemLife"]);
    let level = data_num(&skill.skill_data, Key::TotemLevel).unwrap_or(1.0) as usize;
    let ally_life = tables["misc.json"]["monsterAllyLifeTable"][level.saturating_sub(1)]
        .as_f64()
        .unwrap_or(0.0);
    // PoB's `activeSkill.skillTotemId`: the skill's own, else one by gem colour.
    let granted = skill.effects[0].skill;
    let totem_id = granted
        .skill_totem_id
        .unwrap_or(match granted.color {
            Some(2) => 2,
            Some(3) => 3,
            _ => 1,
        })
        .to_string();
    let mult = tables["misc.json"]["totemLifeMult"][totem_id.as_str()].as_f64().unwrap_or(0.0);
    (crate::tools::round((ally_life * mult).floor() * life_mod), life_mod)
}

/// PoB's `calcLib.val(activeSkill.skillModList, name)` (no config) for one of the player's
/// skills.
pub(crate) fn skill_val(env: &Env<'_>, skill: &ActiveSkill<'_>, name: &str) -> f64 {
    SkillQ::new(env, &skill.mods).val(name, None)
}

/// [`totem_life`] for any of the player's skills (for totems that take damage first).
pub(crate) fn skill_totem_life(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    totem_life(&SkillQ::new(env, &skill.mods), skill, tables).0
}

/// [`skill_cooldown`] for any of the player's skills (General's Cry's, for its mirages).
pub(crate) fn skill_cooldown_of(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    skill_cooldown(&SkillQ::new(env, &skill.mods), &skill.cfg, &skill.skill_data, tables)
}

/// PoB's `calcSkillCooldown`: the cooldown, rounded up to server ticks unless the skill stores
/// several uses.
fn skill_cooldown(
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    data: &BTreeMap<Key, DataValue>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let base = data_num(data, Key::Cooldown).unwrap_or(0.0);
    let added = q.sum(ModType::Base, Some(cfg), &["CooldownRecovery"]);
    let cooldown = q
        .override_number(Some(cfg), "CooldownRecovery")
        .unwrap_or_else(|| (base + added) / q.modv(Some(cfg), &["CooldownRecovery"]).max(0.0));
    let stored = |key: Key| data_num(data, key).is_some_and(|n| n > 1.0);
    if stored(Key::StoredUses)
        || stored(Key::VaalStoredUses)
        || q.sum(ModType::Base, Some(cfg), &["AdditionalCooldownUses"]) > 0.0
    {
        cooldown
    } else {
        let tick = misc(tables, "ServerTickRate");
        (cooldown * tick).ceil() / tick
    }
}

/// PoB's `calcSkillDuration`: the skill's duration, shortened by the enemy's faster debuff
/// expiry for debuffs.
fn skill_duration(
    env: &Env<'_>,
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    data: &BTreeMap<Key, DataValue>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let mut list = vec!["Duration", "PrimaryDuration"];
    if data_true(data, Key::MineDurationAppliesToSkill) {
        list.push("MineDuration");
    }
    let duration_mod = q.modv(Some(cfg), &list).max(0.0);
    let base = data_num(data, Key::Duration).unwrap_or(0.0)
        + q.sum(ModType::Base, Some(cfg), &["Duration", "PrimaryDuration"]);
    let mut duration = base * duration_mod;
    if data_true(data, Key::Debuff) && env.mode_effective {
        let enemy = Q::enemy(env);
        let expire = (1.0
            + enemy.q().sum(ModType::Inc, Some(cfg), &names(&["BuffExpireFaster"])) / 100.0)
            * enemy.q().more(Some(cfg), &names(&["BuffExpireFaster"]));
        duration /= expire.max(misc(tables, "BuffExpirationSlowCap"));
    }
    duration
}

/// [`skill_duration`] for a skill, for code outside offence (warcry uptime in perform).
pub(crate) fn skill_duration_of(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let q = SkillQ::new(env, &skill.mods);
    skill_duration(env, &q, &skill.cfg, &skill.skill_data, tables)
}

/// The config for one weapon's attacks (PoB's `weapon1Cfg`/`weapon2Cfg`): the skill's config
/// with the weapon's flags, and the `MainHandAttack`/`OffHandAttack` condition.
pub(crate) fn weapon_cfg(skill: &ActiveSkill<'_>, main_hand: bool) -> Option<ModCfg> {
    let flags = if main_hand { skill.weapon1_flags } else { skill.weapon2_flags };
    let attack = if main_hand { SkillFlag::Weapon1Attack } else { SkillFlag::Weapon2Attack };
    if !skill.flags.contains(attack) {
        return None;
    }
    let mut cfg = skill.cfg.clone();
    // Not `cfg.flags`: that has the main hand's weapon type, which the off hand may not share.
    cfg.flags = skill.mod_flags | flags.unwrap_or(ModFlags::empty());
    let cond = if main_hand { "MainHandAttack" } else { "OffHandAttack" };
    cfg.skill_cond.insert(Var::new(cond), true);
    Some(cfg)
}

/// Lets a hand's config see the hand's accuracy (PoB's `weapon1Cfg.skillStats =
/// output.MainHand`), for mods like "per 200 Accuracy Rating". Accuracy is the only stat that
/// mods read and that only the hands have; the others are in the player's output.
pub(crate) fn add_hand_accuracy(cfg: &mut ModCfg, hand: &crate::env::Output) {
    if let Some(crate::env::OutputValue::Num(n)) = hand.get("Accuracy") {
        cfg.skill_stats.insert(StatKey::new("Accuracy"), *n);
    }
}

/// A mod for `name`, copying another mod's source and tags (PoB's
/// `NewMod(name, type, value, mod.source, flags, keywordFlags, unpack(mod))`).
fn copy_mod(
    from: &Mod,
    name: &str,
    ty: ModType,
    value: f64,
    flags: ModFlags,
    kw: KeywordFlags,
) -> Mod {
    let mut m = Mod::new(ModName::new(name), ty, value).with_flags(flags).with_keyword_flags(kw);
    m.source = from.source.clone();
    m.tags = from.tags.clone();
    m
}

/// The raw value of a tabulated mod (PoB's `value.mod.value`).
fn raw_value(row: &TabulateRow<'_>) -> f64 {
    row.m.value.as_number().unwrap_or(0.0)
}

/// PoB's `calcs.offence` for the main skill, as far as it is ported (see the file comment).
pub fn offence(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    // The skill is taken out of the environment while it is worked on, so the player's mods can
    // be read while the skill's change.
    let Some(mut skill) = env.main_skill.take() else { return };
    offence_for(env, &mut skill, tables);
    env.main_skill = Some(skill);
}

fn offence_for(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    if data_true(&skill.skill_data, Key::ShowAverage) {
        skill.flags.insert(SkillFlag::ShowAverage);
    } else {
        skill.flags.insert(SkillFlag::NotAverage);
    }
    if skill.flags.contains(SkillFlag::Disable) {
        env.player.set("CombinedDPS", 0.0);
        return;
    }
    skill_funcs::run(SkillFunc::Initial, env, skill, PassTarget::Main, tables);
    let triggered = data_true(&skill.skill_data, Key::Triggered);
    skill.cfg.skill_cond.insert(Var::new("SkillIsTriggered"), triggered);
    if triggered {
        skill.flags.insert(SkillFlag::Triggered);
    }
    let focused = data_true(&skill.skill_data, Key::ChanceToTriggerOnFocus);
    skill.cfg.skill_cond.insert(Var::new("SkillIsFocused"), focused);
    if focused {
        skill.flags.insert(SkillFlag::Focused);
    }

    update_skill_data(env, skill);
    stat_bonuses(env, skill, tables);
    mod_conversions(env, skill);
    repeats(env, skill);
    weapon_damage_to_spells(env, skill);
    seals(env, skill);
    random_physical(env, skill);
    momentum(env, skill);
    skill_funcs::run(SkillFunc::PreSkillType, env, skill, PassTarget::Main, tables);
    skill_type_stats(env, skill, tables);
    durations(env, skill, tables);
    uptime(env, skill);
    costs(env, skill, tables);
    after_costs(env, skill);
    skill_funcs::run(SkillFunc::PreDamage, env, skill, PassTarget::Main, tables);
    if skill.skill_types.contains(SkillType::Brand) {
        // The note above the sidebar's stats.
        let label = if data_true(&skill.skill_data, Key::CountsAttachedBrandsInDamage) {
            "Average Damage"
        } else {
            "DPS"
        };
        let count = env.player.out("AttachedBrandCount");
        let plural = if count == 1.0 { "" } else { "s" };
        // Lua's `%d` drops the fraction.
        skill.info_message =
            Some(format!("{label} for {} attached Brand{plural}", count.trunc() as i64));
    }
    explosions(env, skill, tables);
    hit_rate(env, skill, tables);
    let info = damage::damage(env, skill, tables);
    if env.mode == crate::env::CalcMode::Calcs {
        // The Calcs tab's summary of the skill's damage.
        let (value, what) = if data_true(&skill.skill_data, Key::ShowAverage) {
            (env.player.out("AverageDamage"), "average damage")
        } else {
            (env.player.out("TotalDPS"), "DPS")
        };
        let number = crate::sidebar::format_num_sep(&format!("{value:.1}"), &Default::default());
        env.player.set_str("DisplayDamage", &format!("{number} {what}"));
    }
    ailments::ailments(env, skill, &info, tables);
    finish::finish(env, skill, &info, tables);
}

/// Rounds a duration up to whole server ticks.
fn ceil_to_tick(seconds: f64, tables: &BTreeMap<String, Value>) -> f64 {
    let tick = misc(tables, "ServerTickRate");
    (seconds * tick).ceil() / tick
}

/// Skill durations (primary, secondary, tertiary, aura, reserve, soul gain prevention), totem
/// duration and impale duration, rounded up to server ticks.
fn durations(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    let mut out: Vec<(&str, f64)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let data = &skill.skill_data;
        let debuff_mult = if env.mode_effective {
            let enemy = Q::enemy(env);
            let faster = (1.0
                + enemy.q().sum(ModType::Inc, cfg, &names(&["BuffExpireFaster"])) / 100.0)
                * enemy.q().more(cfg, &names(&["BuffExpireFaster"]));
            1.0 / faster.max(misc(tables, "BuffExpirationSlowCap"))
        } else {
            1.0
        };
        let mine = data_true(data, Key::MineDurationAppliesToSkill);
        let with_mine = |list: &[&'static str]| {
            let mut l = list.to_vec();
            if mine {
                l.push("MineDuration");
            }
            l
        };
        let duration_mod = q.modv(cfg, &with_mine(&["Duration", "PrimaryDuration"])).max(0.0);
        out.push(("DurationMod", duration_mod));
        let base = data_num(data, Key::Duration).unwrap_or(0.0)
            + q.sum(ModType::Base, cfg, &["Duration", "PrimaryDuration"]);
        // A summoned minion can be permanent (`<type>PermanentDuration`): then no duration.
        let permanent = skill
            .minion
            .as_ref()
            .is_some_and(|m| q.flag(cfg, &format!("{}PermanentDuration", m.ty)));
        if base > 0.0 && !permanent {
            let mut d = base * duration_mod;
            if data_true(data, Key::Debuff) {
                d *= debuff_mult;
            }
            out.push(("Duration", ceil_to_tick(d, tables)));
        }
        for (key, name, debuff, output) in [
            (
                Key::DurationSecondary,
                "SecondaryDuration",
                Key::DebuffSecondary,
                "DurationSecondary",
            ),
            (Key::DurationTertiary, "TertiaryDuration", Key::DebuffTertiary, "DurationTertiary"),
        ] {
            let base =
                data_num(data, key).unwrap_or(0.0) + q.sum(ModType::Base, cfg, &["Duration", name]);
            if base > 0.0 {
                let m = q.modv(cfg, &with_mine(&["Duration", name])).max(0.0);
                let mut d = base * m;
                if data_true(data, debuff) {
                    d *= debuff_mult;
                }
                out.push((output, ceil_to_tick(d, tables)));
            }
        }
        for (key, output) in
            [(Key::AuraDuration, "AuraDuration"), (Key::ReserveDuration, "ReserveDuration")]
        {
            let base = data_num(data, key).unwrap_or(0.0);
            if base > 0.0 {
                let m = q.modv(cfg, &["Duration"]).max(0.0);
                out.push((output, ceil_to_tick(base * m, tables)));
            }
        }
        let base = data_num(data, Key::SoulPreventionDuration).unwrap_or(0.0);
        if base > 0.0 {
            let mut list = vec!["SoulGainPreventionDuration"];
            if data_true(data, Key::SkillEffectAppliesToSoulGainPrevention) {
                list.push("Duration");
            }
            if mine {
                list.push("MineDuration");
            }
            let m = q.modv(cfg, &list).max(0.0);
            let tick = misc(tables, "ServerTickRate");
            out.push(("SoulGainPreventionDuration", (base * m * tick).ceil().max(1.0) / tick));
        }
        let totem_mod = q.modv(cfg, &["TotemDuration"]).max(0.0);
        let totem_base = q.sum(ModType::Base, cfg, &["TotemDuration"]);
        out.push(("TotemDurationMod", totem_mod));
        out.push(("TotemDuration", ceil_to_tick(totem_base * totem_mod, tables)));
        let impale_mod = q.modv(cfg, &["ImpaleDuration"]).max(0.0);
        let impale_base =
            tables["misc.json"]["characterConstants"]["impaled_debuff_base_duration_ms"]
                .as_f64()
                .unwrap_or(0.0)
                / 1000.0;
        let tick = misc(tables, "ServerTickRate");
        out.push(("ImpaleDurationMod", impale_mod));
        out.push(("ImpaleDuration", (impale_base * impale_mod * tick * debuff_mult).ceil() / tick));
    }
    for (name, value) in out {
        env.player.set(name, value);
    }
}

/// The share of time a skill with a cooldown keeps its effect up.
fn uptime(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    // Vaal skills are left out: PoB doesn't model soul gain.
    if skill.skill_types.contains(SkillType::Vaal) {
        return;
    }
    let no_recovery_in_duration =
        SkillQ::new(env, &skill.mods).flag(Some(&skill.cfg), "NoCooldownRecoveryInDuration");
    uptimes(env, no_recovery_in_duration);
}

/// Each duration's uptime against the cooldown.
fn uptimes(env: &mut Env<'_>, no_recovery_in_duration: bool) {
    let cooldown = env.player.get("Cooldown").unwrap_or(0.0);
    // PoB lists `reserveDuration` (lower case), which no output is called, so the reserve
    // duration never gets an uptime (see docs/upstream-quirks.md, Q41).
    for name in
        ["Duration", "DurationSecondary", "DurationTertiary", "AuraDuration", "reserveDuration"]
    {
        let duration = env.player.get(name).unwrap_or(0.0);
        if duration != 0.0 && cooldown != 0.0 {
            let uptime = if no_recovery_in_duration {
                duration / (cooldown + duration)
            } else {
                duration / cooldown
            };
            env.player.set(&format!("{name}Uptime"), uptime.min(1.0) * 100.0);
        }
    }
}

/// One cost of a skill while it is worked out (PoB's `costs[resource]`).
#[derive(Debug, Clone)]
struct Cost {
    /// The resource paying it: `Mana`, `Life`, `ES`, `Soul` or `Rage`.
    ty: &'static str,
    /// Paid on use (not per second).
    upfront: bool,
    percent: bool,
    /// Generic cost mods (`Cost`, cost efficiency on souls) don't apply.
    unaffected: bool,
    base_cost: f64,
    /// Only mana tracks the unrounded cost (PoB's `baseCostRaw`).
    base_cost_raw: Option<f64>,
    total_cost: f64,
    base_cost_no_mult: f64,
    final_base_cost: f64,
}

/// PoB's cost order.
const COST_ORDER: [&str; 13] = [
    "Mana",
    "Life",
    "ES",
    "Soul",
    "Rage",
    "ManaPercent",
    "LifePercent",
    "ManaPerMinute",
    "LifePerMinute",
    "ManaPercentPerMinute",
    "LifePercentPerMinute",
    "ESPerMinute",
    "ESPercentPerMinute",
];

fn new_cost(resource: &str) -> Cost {
    let ty = if resource.starts_with("Mana") {
        "Mana"
    } else if resource.starts_with("Life") {
        "Life"
    } else if resource.starts_with("ES") {
        "ES"
    } else if resource == "Soul" {
        "Soul"
    } else {
        "Rage"
    };
    Cost {
        ty,
        upfront: !resource.ends_with("PerMinute"),
        percent: resource.contains("Percent"),
        unaffected: resource == "Soul",
        base_cost: 0.0,
        base_cost_raw: (resource == "Mana").then_some(0.0),
        total_cost: 0.0,
        base_cost_no_mult: 0.0,
        final_base_cost: 0.0,
    }
}

/// The skill's costs per resource: base cost from the gem level, support multipliers, flat and
/// increased costs, cost conversions (Blood Magic, Petrified Blood, Whispers of Infinity,
/// Hateforge) and cost efficiency.
fn costs(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut bools: Vec<(String, bool)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        if q.flag(cfg, "HasNoCost") {
            return;
        }
        let sum = |list: &[&str]| q.sum(ModType::Base, cfg, list);
        let flag = |name: &str| q.flag(cfg, name);
        let mut mult = crate::tools::floor_dec(q.more(cfg, &["SupportManaMultiplier"]), 4);
        let additional_life = sum(&["ManaCostAsLifeCost"]) / 100.0;
        let additional_es = sum(&["ManaCostAsEnergyShieldCost"]) / 100.0;
        let hybrid_life = sum(&["HybridManaAndLifeCost_Life"]) / 100.0;
        let level = granted_effect_level(skill);
        let divisor = |resource: &str| {
            tables["costs.json"]
                .as_array()
                .and_then(|list| list.iter().find(|c| c["Resource"] == resource))
                .and_then(|c| c["Divisor"].as_f64())
        };
        let mut costs: BTreeMap<&str, Cost> =
            COST_ORDER.iter().map(|r| (*r, new_cost(r))).collect();
        let mana = env.player.out("Mana");
        for resource in COST_ORDER {
            let skill_cost = q
                .override_number(cfg, &format!("Base{resource}CostOverride"))
                .or_else(|| level.and_then(|l| l.cost.get(resource).copied()));
            // PoB divides by `data.costs[resource].Divisor`; every resource with a level cost has one.
            let mut base_cost = crate::tools::round_dec(
                skill_cost.map_or(0.0, |c| c / divisor(resource).unwrap_or(1.0)),
                2,
            );
            let base_no_mult = sum(&[&format!("{resource}CostNoMult")]);
            let mut divine_blessing = 0.0;
            let val = costs[resource].clone();
            let mut total_cost = val.total_cost;
            if val.upfront {
                base_cost += sum(&[&format!("{resource}CostBase")]);
                total_cost = sum(&[&format!("{resource}Cost"), "Cost"]);
                if resource == "Mana"
                    && skill.skill_types.contains(SkillType::ReservationBecomesCost)
                    && !val.percent
                    && !flag("CostESInsteadOfManaOrLife")
                    && !flag("CostLifeInsteadOfMana")
                {
                    // Divine Blessing and totem auras: the reservation becomes a cost.
                    let flat = data_num(&skill.skill_data, Key::ManaReservationFlat)
                        .or(level.and_then(|l| l.mana_reservation_flat))
                        .unwrap_or(0.0);
                    base_cost += flat;
                    let percent = data_num(&skill.skill_data, Key::ManaReservationPercent)
                        .or(level.and_then(|l| l.mana_reservation_percent))
                        .unwrap_or(0.0);
                    base_cost += (mana * percent / 100.0).floor();
                    let exact = mana * percent / 100.0 * mult;
                    divine_blessing = crate::tools::round(exact) - exact.floor();
                }
            }
            let c = costs.get_mut(resource).unwrap();
            c.total_cost = total_cost;
            c.base_cost += base_cost;
            c.base_cost_no_mult += base_no_mult;
            c.final_base_cost =
                (c.base_cost * mult).floor() + c.base_cost_no_mult + divine_blessing;
            if c.base_cost_raw.is_some() {
                c.base_cost_raw = Some(c.base_cost * mult + c.base_cost_no_mult + divine_blessing);
            }
            let ty = c.ty;
            let upfront = c.upfront;
            match ty {
                "Life" => {
                    let mana_type = resource.replace("Life", "Mana");
                    let mana_cost = costs[mana_type.as_str()].clone();
                    if flag("CostLifeInsteadOfMana") {
                        // Blood Magic and Lifetap: the mana cost is paid with life.
                        let mut moved_total = 0.0;
                        if upfront {
                            moved_total = sum(&[&format!("{mana_type}Cost")]);
                        }
                        let c = costs.get_mut(resource).unwrap();
                        c.total_cost += moved_total.max(0.0);
                        c.base_cost += mana_cost.base_cost;
                        c.base_cost_no_mult += mana_cost.base_cost_no_mult;
                        c.final_base_cost += mana_cost.final_base_cost;
                        let m = costs.get_mut(mana_type.as_str()).unwrap();
                        m.total_cost -= moved_total;
                        m.base_cost = 0.0;
                        // PoB sets it even for a cost that had none.
                        m.base_cost_raw = Some(0.0);
                        m.final_base_cost = 0.0;
                        m.base_cost_no_mult = 0.0;
                    } else if (additional_life > 0.0 || hybrid_life > 0.0)
                        && !flag("CostESInsteadOfManaOrLife")
                    {
                        let converted = crate::tools::round(
                            mana_cost.final_base_cost * (hybrid_life + additional_life),
                        );
                        let flat = if upfront && hybrid_life > 0.0 {
                            // Only positive flat mana cost converts, rounded on its own.
                            crate::tools::round(
                                sum(&[&format!("{mana_type}Cost")]).max(0.0) * hybrid_life,
                            )
                        } else {
                            0.0
                        };
                        let c = costs.get_mut(resource).unwrap();
                        c.base_cost = mana_cost.base_cost;
                        c.final_base_cost += converted;
                        c.total_cost += flat;
                    }
                }
                "ES" => {
                    let mana_type = resource.replace("ES", "Mana");
                    let life_type = resource.replace("ES", "Life");
                    let mana_cost = costs[mana_type.as_str()].clone();
                    let life_cost = costs[life_type.as_str()].clone();
                    if flag("CostESInsteadOfManaOrLife") {
                        // Whispers of Infinity: mana and life costs are paid with energy shield.
                        let (mut mana_total, mut life_total) = (0.0, 0.0);
                        if upfront {
                            mana_total = sum(&[&format!("{mana_type}Cost")]);
                            life_total = sum(&[&format!("{life_type}Cost")]);
                        }
                        let c = costs.get_mut(resource).unwrap();
                        c.total_cost += mana_total.max(0.0) + life_total.max(0.0);
                        c.base_cost += mana_cost.base_cost + life_cost.base_cost;
                        c.base_cost_no_mult +=
                            mana_cost.base_cost_no_mult + life_cost.base_cost_no_mult;
                        c.final_base_cost += mana_cost.final_base_cost + life_cost.final_base_cost;
                        for (other, moved) in
                            [(mana_type.as_str(), mana_total), (life_type.as_str(), life_total)]
                        {
                            let o = costs.get_mut(other).unwrap();
                            o.total_cost -= moved;
                            o.base_cost = 0.0;
                            o.base_cost_raw = Some(0.0);
                            o.final_base_cost = 0.0;
                            o.base_cost_no_mult = 0.0;
                        }
                    } else if additional_es > 0.0 {
                        let converted =
                            crate::tools::round(mana_cost.final_base_cost * additional_es);
                        let c = costs.get_mut(resource).unwrap();
                        c.base_cost = mana_cost.base_cost;
                        c.final_base_cost += converted;
                    }
                }
                "Rage" if flag("CostRageInsteadOfSouls") => {
                    // Hateforge: the soul cost is paid with rage, without support multipliers.
                    let soul = costs["Soul"].clone();
                    let c = costs.get_mut(resource).unwrap();
                    c.base_cost = soul.base_cost;
                    c.base_cost_no_mult += soul.base_cost_no_mult;
                    c.final_base_cost = soul.base_cost;
                    mult = 1.0;
                    let s = costs.get_mut("Soul").unwrap();
                    s.base_cost = 0.0;
                    s.base_cost_no_mult = 0.0;
                    s.final_base_cost = 0.0;
                }
                _ => {}
            }
        }
        for resource in COST_ORDER {
            let val = &costs[resource];
            let name = if val.upfront {
                resource.to_string()
            } else {
                resource.replace("Minute", "Second")
            };
            let has_cost = val.base_cost > 0.0
                || val.total_cost > 0.0
                || val.base_cost_no_mult > 0.0
                || val.final_base_cost > 0.0;
            bools.push((format!("{name}HasCost"), has_cost));
            let ty = val.ty;
            let efficiency = q.modv(cfg, &[&format!("{ty}CostEfficiency"), "CostEfficiency"]);
            let more_type = q.more(cfg, &[&format!("{ty}Cost")]);
            let (cost, raw) = if !val.unaffected {
                let more_cost = q.more(cfg, &["Cost"]);
                let inc = q.sum(ModType::Inc, cfg, &[&format!("{ty}Cost"), "Cost"]);
                let mut raw = val.base_cost_raw.map(|r| {
                    ((1.0 + inc / 100.0) * r * more_type * more_cost / efficiency).max(0.0).max(0.0)
                        + val.total_cost
                });
                raw = raw.map(|r| r.max(0.0));
                // Rounded towards the cheaper side at each step, like the game.
                let step = |c: f64, m: f64| {
                    if m < 1.0 { (m * c).ceil().max(0.0) } else { (m * c).floor().max(0.0) }
                };
                let mut c = val.final_base_cost;
                c = if inc < 0.0 {
                    ((1.0 + inc / 100.0) * c).ceil().max(0.0)
                } else {
                    ((1.0 + inc / 100.0) * c).floor().max(0.0)
                };
                c = step(c, more_type);
                c = step(c, more_cost);
                c = (c / efficiency).max(0.0);
                if val.upfront && !val.percent {
                    // The game stores upfront costs as whole numbers after efficiency.
                    c = crate::tools::round(c);
                }
                c = (c + val.total_cost).max(0.0);
                if ty == "Mana" && hybrid_life > 0.0 {
                    c = ((1.0 - hybrid_life) * c).floor().max(0.0);
                    raw = raw.map(|r| ((1.0 - hybrid_life) * r).max(0.0));
                }
                (c, raw)
            } else {
                let inc = q.sum(ModType::Inc, cfg, &[&format!("{ty}Cost")]);
                let mut c = (val.base_cost + val.base_cost_no_mult).floor();
                c = ((1.0 + inc / 100.0) * c).max(0.0);
                c = (more_type * c).max(0.0);
                c = (c / efficiency).max(0.0);
                if val.upfront && !val.percent {
                    c = crate::tools::round(c);
                }
                c = (c + val.total_cost).max(0.0);
                let raw = val.base_cost_raw.map(|r| {
                    ((1.0 + inc / 100.0) * (r + val.base_cost_no_mult) * more_type / efficiency)
                        .max(0.0)
                        + val.total_cost
                });
                (c, raw.map(|r| r.max(0.0)))
            };
            out.push((format!("{name}Cost"), cost));
            if let Some(raw) = raw {
                out.push((format!("{name}CostRaw"), raw));
            }
        }
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
    for (name, value) in bools {
        env.player.set_bool(&name, value);
    }
}

/// The mana that can pay for costs, Sacrificial Zeal's added damage, and Sacrifice Support.
fn after_costs(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    // TODO: trigger-source probes stop here when the cost can't be paid (`env.triggerSourceCost`).
    let es = if Q::player(env).flag("EnergyShieldProtectsMana") {
        env.player.out("EnergyShield")
    } else {
        0.0
    };
    let pool = env.player.get("ManaUnreserved").unwrap_or(0.0) + es;
    env.player.set("ManaCostPayablePool", pool);
    let mut new: Vec<Mod> = Vec::new();
    let zeal = SkillQ::new(env, &skill.mods).flag(None, "Condition:SacrificialZeal");
    if zeal
        && env.player.truthy("ManaHasCost")
        && matches!(env.player.output.get("ManaHasCost"), Some(crate::env::OutputValue::Bool(true)))
    {
        let added = (env.player.out("ManaCost") * 0.25).floor();
        for name in ["PhysicalMin", "PhysicalMax"] {
            new.push(
                Mod::new(ModName::new(name), ModType::Base, added)
                    .with_source("Sacrificial Zeal")
                    .with_flags(ModFlags::Spell),
            );
        }
    }
    if let Some(percent) = data_num(&skill.skill_data, Key::SacrificeLifePercent) {
        let life = if skill.flags.contains(SkillFlag::Totem) {
            env.player.out("TotemLife")
        } else {
            env.player.out("LifeUnreserved")
        };
        let as_chaos = data_num(&skill.skill_data, Key::SacrificeLifeAsChaos).unwrap_or(0.0);
        let added = (life * percent / 100.0 * (as_chaos / 100.0)).floor();
        for name in ["ChaosMin", "ChaosMax"] {
            new.push(
                Mod::new(ModName::new(name), ModType::Base, added).with_source("Sacrifice Support"),
            );
        }
    }
    skill.mods.add_list(new);
}

/// The life of the monster a skill explodes (PoB's `monsterLife`): the corpse's life, else a
/// monster of the enemy's level.
fn monster_life(env: &Env<'_>, skill: &ActiveSkill<'_>, tables: &BTreeMap<String, Value>) -> f64 {
    let level = env.enemy_level as usize;
    data_num(&skill.skill_data, Key::CorpseLife).unwrap_or_else(|| {
        tables["misc.json"]["monsterLifeTable"][level.saturating_sub(1)].as_f64().unwrap_or(100.0)
    })
}

/// Corpse and enemy explosions: their damage from the monster's life.
fn explosions(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    // TODO: brands' info message needs the attached brand count from `perform` (T6.4).
    let data = &skill.skill_data;
    let monster_life = monster_life(env, skill, tables);
    let mut set: Vec<(String, f64)> = Vec::new();
    if data_true(data, Key::ExplodeCorpse) {
        let damage = match data.get(&Key::CorpseExplosionDamageType) {
            Some(DataValue::Str(s)) => s.clone(),
            _ => "Fire".to_string(),
        };
        let mult = data_num(data, Key::CorpseExplosionLifeMultiplier)
            .or_else(|| data_num(data, Key::SelfFireExplosionLifeMultiplier))
            .unwrap_or(0.0);
        set.push((format!("{damage}BonusMin"), monster_life * mult));
        set.push((format!("{damage}BonusMax"), monster_life * mult));
    }
    if skill.flags.contains(SkillFlag::MonsterExplode) {
        for damage in DAMAGE_TYPES {
            let percent =
                data_num_named(data, &format!("{damage}EffectiveExplodePercentage")).unwrap_or(0.0);
            let base = percent * monster_life / 100.0;
            set.push((format!("{damage}Min"), base));
            set.push((format!("{damage}Max"), base));
        }
    }
    for (name, value) in set {
        if let Some(key) = Key::from_name(&name) {
            skill.skill_data.insert(key, DataValue::Number(value));
        }
    }
}

/// Where a damage pass writes its results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PassTarget {
    /// Spells and other non-attacks write straight into the output table.
    Main,
    /// Attacks write per hand (`output.MainHand`, `output.OffHand`).
    Hand(usize),
}

/// One damage pass (PoB's `passList` entry): the weapon or skill data it uses, its config, and
/// where its results go.
struct Pass {
    label: &'static str,
    source: BTreeMap<String, f64>,
    cfg: ModCfg,
    target: PassTarget,
}

/// The damage passes: one per attacking hand for attacks, one for anything else.
fn damage_passes(env: &Env<'_>, skill: &ActiveSkill<'_>) -> Vec<Pass> {
    let numbers = |data: &BTreeMap<Key, DataValue>| -> BTreeMap<String, f64> {
        data.iter()
            .filter_map(|(k, v)| match v {
                DataValue::Number(n) => Some((k.name().to_string(), *n)),
                _ => None,
            })
            .collect()
    };
    if !skill.flags.contains(SkillFlag::Attack) {
        return vec![Pass {
            label: "Skill",
            source: numbers(&skill.skill_data),
            cfg: skill.cfg.clone(),
            target: PassTarget::Main,
        }];
    }
    let q = SkillQ::new(env, &skill.mods);
    let crit_override = q.override_number(Some(&skill.cfg), "WeaponBaseCritChance");
    let data = &skill.skill_data;
    let mut passes = Vec::new();
    for (index, weapon, main_hand) in
        [(0, &env.weapons.weapon_data1, true), (1, &env.weapons.weapon_data2, false)]
    {
        let Some(mut cfg) = weapon_cfg(skill, main_hand) else { continue };
        add_hand_accuracy(&mut cfg, &env.player.hands[index]);
        let mut source = weapon.values.clone();
        if let Some(crit) = crit_override
            && weapon.ty.as_deref().is_some_and(|t| t != "None")
        {
            source.insert("CritChance".into(), crit);
        }
        if !main_hand {
            if let Some(crit) = data_num(data, Key::CritChance) {
                source.insert("CritChance".into(), crit);
            }
            for element in ["Physical", "Fire", "Cold"] {
                let (min, max) =
                    (format!("setOffHand{element}Min"), format!("setOffHand{element}Max"));
                if let (Some(lo), Some(hi)) =
                    (data_num_named(data, &min), data_num_named(data, &max))
                {
                    source.insert(format!("{element}Min"), lo);
                    source.insert(format!("{element}Max"), hi);
                }
            }
            if let Some(time) = data_num(data, Key::AttackTime) {
                source.insert("AttackRate".into(), 1000.0 / time);
            }
        }
        passes.push(Pass {
            label: if main_hand { "Main Hand" } else { "Off Hand" },
            source,
            cfg,
            target: PassTarget::Hand(index),
        });
    }
    passes
}

/// How often the skill hits: accuracy and hit chance against the enemy (evasion and block),
/// attack or cast speed, and hit time, per pass; then the hands merged for attacks.
fn hit_rate(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    let is_attack = skill.flags.contains(SkillFlag::Attack);
    // PoB sets this from the merged keystones; a missing keystone leaves it unset (nil).
    if is_attack && env.keystones_added.contains("Precise Technique") {
        env.player.set_bool("PreciseTechnique", true);
    }
    let passes = damage_passes(env, skill);
    let tick = misc(tables, "ServerTickRate");
    let mut stored_accuracy: Option<(f64, f64)> = None;
    for mut pass in passes {
        let mut out: Vec<(&str, f64)> = Vec::new();
        let mut new: Vec<Mod> = Vec::new();
        let condition: Option<(String, bool)>;
        let mut not_average = false;
        let mut data_average_off = false;
        let mut spell_block = false;
        {
            let q = SkillQ::new(env, &skill.mods);
            let enemy = Q::enemy(env);
            let cfg = Some(&pass.cfg);
            let data = &skill.skill_data;
            let global = |name: &str| env.player.get(name);
            // The values this pass has set so far. A pass's output is the hand's table for
            // attacks, and the output table itself for anything else.
            let mut own: BTreeMap<String, f64> = BTreeMap::new();
            let set = |own: &mut BTreeMap<String, f64>,
                       out: &mut Vec<(&'static str, f64)>,
                       k: &'static str,
                       v: f64| {
                own.insert(k.to_string(), v);
                out.push((k, v));
            };
            let pass_value = |own: &BTreeMap<String, f64>, k: &str| {
                own.get(k).copied().or_else(|| match pass.target {
                    PassTarget::Main => global(k),
                    PassTarget::Hand(i) => match env.player.hands[i].get(k) {
                        Some(crate::env::OutputValue::Num(n)) => Some(*n),
                        _ => None,
                    },
                })
            };
            if let Some(hits) = data_num(data, Key::AverageBurstHits) {
                set(&mut own, &mut out, "AverageBurstHits", hits);
            } else if let Some(r) = pass_value(&own, "Repeats").filter(|r| *r > 1.0) {
                set(&mut own, &mut out, "AverageBurstHits", r);
            }
            // Accuracy and the chance to hit.
            let base = q.sum(ModType::Base, cfg, &["Accuracy"]);
            let base_vs = q.sum(ModType::Base, cfg, &["Accuracy", "AccuracyVsEnemy"]);
            let inc = q.sum(ModType::Inc, cfg, &["Accuracy"]);
            let inc_vs = q.sum(ModType::Inc, cfg, &["Accuracy", "AccuracyVsEnemy"]);
            // PoB calls `More("MORE", cfg, ...)`, so the string "MORE" is the config and the
            // real config is ignored (see docs/upstream-quirks.md, Q42).
            let empty = ModCfg::default();
            let more = q.more(Some(&empty), &["Accuracy"]);
            let more_vs = q.more(Some(&empty), &["Accuracy", "AccuracyVsEnemy"]);
            let mut accuracy = (base * (1.0 + inc / 100.0) * more).floor().max(0.0);
            let mut accuracy_vs = (base_vs * (1.0 + inc_vs / 100.0) * more_vs).floor().max(0.0);
            let off_hand_is_main = q.flag(None, "Condition:OffHandAccuracyIsMainHandAccuracy");
            if off_hand_is_main && pass.label == "Main Hand" {
                stored_accuracy = Some((accuracy, accuracy_vs));
            } else if off_hand_is_main
                && pass.label == "Off Hand"
                && let Some((a, b)) = stored_accuracy
            {
                accuracy = a;
                accuracy_vs = b;
            }
            set(&mut own, &mut out, "Accuracy", accuracy);
            // From here on this hand's mods can depend on its accuracy.
            if matches!(pass.target, PassTarget::Hand(_)) {
                pass.cfg.skill_stats.insert(StatKey::new("Accuracy"), accuracy);
            }
            let cfg = Some(&pass.cfg);
            let cannot_be_evaded = !is_attack
                || q.flag(cfg, "CannotBeEvaded")
                || data_true(data, Key::CannotBeEvaded)
                || (env.mode_effective && enemy.flag("CannotEvade"));
            let accuracy_hit = if cannot_be_evaded {
                100.0
            } else {
                let evasion = crate::tools::round(enemy.val("Evasion")).max(0.0);
                crate::defence::hit_chance(evasion, accuracy_vs) * q.modv(cfg, &["HitChance"])
            };
            set(&mut own, &mut out, "AccuracyHitChance", accuracy_hit);
            let mut block =
                (enemy.q().sum(ModType::Base, cfg, &names(&["BlockChance"])).min(100.0)
                    - q.sum(ModType::Base, cfg, &["reduceEnemyBlock"]))
                .max(0.0);
            if enemy.flag("CannotBlockAttacks") && is_attack {
                block = 0.0;
            }
            set(&mut own, &mut out, "enemyBlockChance", block);
            let hit_chance = accuracy_hit * (1.0 - block / 100.0);
            set(&mut own, &mut out, "HitChance", hit_chance);
            if block > 0.0 && !is_attack {
                spell_block = true;
            }
            // Precise Technique's condition, per pass.
            let cond = format!("{}AccRatingHigherThanMaxLife", pass.label.replace(' ', ""));
            condition = Some((cond, accuracy > env.player.out("Life")));

            // Attack or cast speed.
            let granted = skill.effects[0].skill;
            let cast_time = granted.cast_time;
            let triggered = data_true(data, Key::Triggered);
            let cooldown_global = global("TrapCooldown").or_else(|| global("Cooldown"));
            if cast_time == Some(0.0) && !data.contains_key(&Key::CastTimeOverride) && !triggered {
                set(&mut own, &mut out, "Time", 0.0);
                set(&mut own, &mut out, "Speed", 0.0);
            } else if let Some(time) = data_num(data, Key::TimeOverride) {
                let time = match cooldown_global {
                    Some(c) => time.max(c),
                    None => time,
                };
                set(&mut own, &mut out, "Time", time);
                set(&mut own, &mut out, "Speed", 1.0 / time);
            } else if data_true(data, Key::FixedCastTime) {
                let time = cast_time.unwrap_or(0.0);
                set(&mut own, &mut out, "Time", time);
                set(&mut own, &mut out, "Speed", 1.0 / time);
            } else if let (Some(trigger_time), true) = (data_num(data, Key::TriggerTime), triggered)
            {
                let linked = q.sum(ModType::Base, cfg, &["ActiveSkillsLinkedToTrigger"]);
                let recovery = 1.0 + q.sum(ModType::Inc, cfg, &["CooldownRecovery"]) / 100.0;
                let time = if linked > 0.0 {
                    trigger_time / recovery * linked
                } else {
                    trigger_time / recovery
                };
                set(&mut own, &mut out, "Time", time);
                set(&mut own, &mut out, "TriggerTime", time);
                set(&mut own, &mut out, "Speed", 1.0 / time);
            } else if let (Some(rate), true) = (data_num(data, Key::TriggerRate), triggered) {
                set(&mut own, &mut out, "Time", 1.0 / rate);
                set(&mut own, &mut out, "TriggerTime", 1.0 / rate);
                set(&mut own, &mut out, "Speed", rate);
                // PoB turns the skill data off here, but not the flags set earlier.
                data_average_off = true;
            } else {
                let mut source = pass.source.clone();
                let base_time = if is_attack {
                    if let (Some(mult), Some(rate)) = (
                        data_num(data, Key::AttackSpeedMultiplier),
                        source.get("AttackRate").copied(),
                    ) {
                        source.insert("AttackRate".into(), rate * (1.0 + mult / 100.0));
                    }
                    let rate = source.get("AttackRate").copied().unwrap_or(1.0);
                    if data_true(data, Key::CastTimeOverridesAttackTime) {
                        cast_time.unwrap_or(0.0)
                            / (1.0 + source.get("AttackSpeedInc").copied().unwrap_or(0.0) / 100.0)
                    } else {
                        let skill_time = q.modv(Some(&skill.cfg), &["SkillAttackTime"]);
                        let base = 1.0 / rate + q.sum(ModType::Base, cfg, &["Speed"]);
                        if skill_time > 0.0 { base * skill_time } else { base }
                    }
                } else {
                    data_num(data, Key::CastTimeOverride).or(cast_time).unwrap_or(1.0)
                };
                let more = q.more(cfg, &["Speed"]);
                let repeats = global("Repeats").unwrap_or(1.0);
                if pass.target != PassTarget::Main {
                    set(&mut own, &mut out, "Repeats", repeats);
                }
                if q.flag(None, "HasTrauma") {
                    let trauma = sustainable_trauma(
                        &q,
                        skill,
                        &pass.cfg,
                        base_time,
                        more,
                        repeats,
                        hit_chance,
                        env.player.out("ActionSpeedMod"),
                        tick,
                    );
                    let trauma = if skill.flags.contains(SkillFlag::BothWeaponAttack) {
                        trauma / 2.0
                    } else {
                        trauma
                    };
                    new.push(
                        Mod::new(
                            ModName::new("Multiplier:SustainableTraumaStacks"),
                            ModType::Base,
                            trauma,
                        )
                        .with_source("Maximum Sustainable Trauma Stacks"),
                    );
                }
                // The stacks from the trauma mod just made count here; it is added below, so
                // its value is folded in by hand.
                let pending: f64 = new
                    .iter()
                    .filter(|m| m.name.as_str() == "Multiplier:SustainableTraumaStacks")
                    .filter_map(|m| m.value.as_number())
                    .sum();
                if q.sum(ModType::Base, Some(&skill.cfg), &["Multiplier:TraumaStacks"]) == 0.0 {
                    let sustainable = q.sum(
                        ModType::Base,
                        Some(&skill.cfg),
                        &["Multiplier:SustainableTraumaStacks"],
                    ) + pending;
                    new.push(
                        Mod::new(
                            ModName::new("Multiplier:TraumaStacks"),
                            ModType::Base,
                            sustainable,
                        )
                        .with_source("Maximum Sustainable Trauma Stacks"),
                    );
                }
                let inc = q.sum(ModType::Inc, cfg, &["Speed"]);
                let mut speed = if skill.flags.contains(SkillFlag::Warcry) {
                    1.0 / env.player.out("WarcryCastTime")
                } else {
                    1.0 / (base_time / crate::tools::round_dec((1.0 + inc / 100.0) * more, 2)
                        + q.sum(ModType::Base, cfg, &["TotalAttackTime"])
                        + q.sum(ModType::Base, cfg, &["TotalCastTime"]))
                };
                if skill.flags.contains(SkillFlag::SelfCast) {
                    speed *= env.player.out("ActionSpeedMod");
                }
                set(&mut own, &mut out, "CastRate", speed);
                if skill.flags.contains(SkillFlag::Totem) {
                    let totem_action =
                        1.0 + Q::player(env).sum(ModType::Inc, &["TotemActionSpeed"]) / 100.0;
                    set(&mut own, &mut out, "TotemActionSpeed", totem_action);
                    speed *= totem_action;
                    set(&mut own, &mut out, "CastRate", speed);
                    if data_true(data, Key::TotemFireOnce) {
                        let hit_time = 1.0 / speed + env.player.out("TotemPlacementTime");
                        set(&mut own, &mut out, "HitTime", hit_time);
                        set(&mut own, &mut out, "HitSpeed", 1.0 / hit_time);
                    }
                }
                let mut pass_cooldown = pass_value(&own, "Cooldown");
                if let Some(c) = global("Cooldown") {
                    set(&mut own, &mut out, "Cooldown", c);
                    pass_cooldown = Some(c);
                    speed = speed.min(1.0 / c * repeats);
                }
                if pass_cooldown.is_some() && skill.flags.contains(SkillFlag::SelfCast) {
                    not_average = true;
                }
                if !skill.skill_types.contains(SkillType::Channel) {
                    speed = speed.min(tick * repeats);
                }
                set(&mut own, &mut out, "Speed", speed);
                set(&mut own, &mut out, "Time", if speed == 0.0 { 0.0 } else { 1.0 / speed });
            }
            let on_death = data_true(data, Key::TriggeredOnDeath);
            if let (Some(hit_time), false) = (data_num(data, Key::HitTimeOverride), on_death) {
                set(&mut own, &mut out, "HitTime", hit_time);
                set(&mut own, &mut out, "HitSpeed", 1.0 / hit_time);
                if skill.skill_types.contains(SkillType::Brand)
                    && !q.flag(None, "UnlimitedBrandDuration")
                {
                    let ticks = (global("Duration").unwrap_or(0.0) / hit_time).floor();
                    set(&mut own, &mut out, "BrandTicks", ticks);
                }
            } else if let (Some(mult), Some(time), false) =
                (data_num(data, Key::HitTimeMultiplier), pass_value(&own, "Time"), on_death)
            {
                let hit_time = time * mult;
                set(&mut own, &mut out, "HitTime", hit_time);
                let cooldown = pass_value(&own, "Cooldown");
                let hit_speed = match cooldown {
                    Some(c) if triggered => 1.0 / hit_time.max(c),
                    Some(c) => 1.0 / (hit_time + c),
                    None => 1.0 / hit_time,
                };
                set(&mut own, &mut out, "HitSpeed", hit_speed);
            }
        }
        skill.mods.add_list(new);
        if let Some((name, value)) = condition {
            skill.mods.conditions.insert(Var::new(&name), value);
        }
        if not_average {
            skill.flags.insert(SkillFlag::NotAverage);
            skill.flags.remove(SkillFlag::ShowAverage);
        }
        if not_average || data_average_off {
            skill.skill_data.insert(Key::ShowAverage, DataValue::Bool(false));
        }
        if spell_block {
            env.player.set_bool("enemyHasSpellBlock", true);
        }
        for (name, value) in out {
            match pass.target {
                PassTarget::Main => env.player.set(name, value),
                PassTarget::Hand(i) => {
                    env.player.hands[i]
                        .insert(name.to_string(), crate::env::OutputValue::Num(value));
                }
            }
        }
    }
    after_hit_rate(env, skill, tables);
}

/// PoB's sustainable trauma stacks: the trauma kept up by attacking, where each stack also adds
/// attack speed, capped by attacking once per server tick.
#[allow(clippy::too_many_arguments, reason = "mirrors PoB's local variables")]
fn sustainable_trauma(
    q: &SkillQ<'_>,
    skill: &ActiveSkill<'_>,
    cfg: &ModCfg,
    base_time: f64,
    more: f64,
    repeats: f64,
    hit_chance: f64,
    action_speed: f64,
    tick: f64,
) -> f64 {
    let skill_cfg = Some(&skill.cfg);
    let rate_cap = tick * repeats;
    let duration =
        q.sum(ModType::Base, Some(cfg), &["TraumaDuration"]) * q.modv(skill_cfg, &["Duration"]);
    let per_attack = 1.0 + q.sum(ModType::Base, Some(cfg), &["ExtraTrauma"]).min(100.0) / 100.0;
    let speed_per_trauma = q.sum(ModType::Inc, skill_cfg, &["SpeedPerTrauma"]);
    // Leave out the attack speed the config's trauma stacks already add.
    let config_trauma = q.sum(ModType::Base, skill_cfg, &["Multiplier:TraumaStacks"]);
    let inc = q.sum(ModType::Inc, Some(cfg), &["Speed"]) - speed_per_trauma * config_trauma;
    let speed_before_inc = 1.0 / base_time * action_speed * more;
    let cap = (rate_cap - speed_before_inc * (1.0 + inc / 100.0)) / speed_before_inc * 100.0;
    let rate_before_inc = per_attack * (hit_chance / 100.0) * speed_before_inc / repeats;
    let trauma = rate_before_inc * (1.0 + inc / 100.0)
        / (1.0 / duration - rate_before_inc * speed_per_trauma / 100.0);
    if trauma < 0.0 || speed_per_trauma * trauma > cap {
        // Past the attack rate cap: trauma at one attack per tick.
        per_attack * (hit_chance / 100.0) * rate_cap / repeats * duration
    } else {
        trauma
    }
}

/// After the passes: the DPS multiplier, trauma outputs, buff counts, and for attacks the two
/// hands merged into the output table.
fn after_hit_rate(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) {
    let (dps_more, dps_inc, only_final, snipe, has_trauma, sustainable, trauma_stacks, voltaxic) = {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        (
            q.more(cfg, &["DPS"]),
            q.sum(ModType::Inc, cfg, &["DPS"]),
            q.flag(None, "OnlyFinalRepeat"),
            q.flag(None, "TriggeredBySnipe"),
            q.flag(None, "HasTrauma"),
            q.sum(ModType::Base, cfg, &["Multiplier:SustainableTraumaStacks"]),
            // PoB reads these with an undefined `cfg` there, so no config.
            q.sum(ModType::Base, None, &["Multiplier:TraumaStacks"]),
            q.sum(ModType::Base, None, &["Multiplier:VoltaxicWaitingStages"]),
        )
    };
    let mut dps_mult = data_num(&skill.skill_data, Key::DpsMultiplier).unwrap_or(1.0)
        * (1.0 + dps_inc / 100.0)
        * dps_more;
    // A brand's DPS counts every attached brand, unless its damage already does.
    if skill.skill_types.contains(SkillType::Brand)
        && !data_true(&skill.skill_data, Key::CountsAttachedBrandsInDamage)
        && let Some(count) = env.player.get("AttachedBrandCount")
    {
        dps_mult *= count;
        let shown = env.player.get("SkillDPSMultiplier").unwrap_or(1.0) * count;
        env.player.set("SkillDPSMultiplier", shown);
    }
    if config_str(env, "repeatMode") == Some("FINAL") || only_final {
        dps_mult /= env.player.get("Repeats").unwrap_or(1.0);
    }
    skill.skill_data.insert(Key::DpsMultiplier, DataValue::Number(dps_mult));
    if snipe {
        skill.flags.insert(SkillFlag::ChannelRelease);
    }
    // PoB's `HasTrauma and Sum(...)`: `Flag` gives nil, not false, so it stays unset without
    // trauma.
    if has_trauma {
        env.player.set("SustainableTrauma", sustainable);
    }
    // Mantra of Flames counts trauma and Voltaxic waiting stages as buffs.
    let buffs = env.player.mod_db.multipliers.entry(Var::new("BuffOnSelf")).or_insert(0.0);
    *buffs += trauma_stacks + voltaxic;

    if !skill.flags.contains(SkillFlag::Attack) {
        return;
    }
    let hand = |env: &Env<'_>, i: usize, k: &str| match env.player.hands[i].get(k) {
        Some(crate::env::OutputValue::Num(n)) => Some(*n),
        _ => None,
    };
    combine_stat(env, skill, "AccuracyHitChance", Combine::Average);
    combine_stat(env, skill, "HitChance", Combine::Average);
    combine_stat(env, skill, "Speed", Combine::HarmonicMean);
    combine_stat(env, skill, "HitSpeed", Combine::Or);
    combine_stat(env, skill, "HitTime", Combine::Or);
    let speed = env.player.out("Speed");
    env.player.set("Time", if speed == 0.0 { 0.0 } else { 1.0 / speed });
    if env.player.out("Time") > 1.0 {
        env.player.mod_db.add_mod(Mod::new(
            ModName::new("Condition:OneSecondAttackTime"),
            ModType::Flag,
            ModValue::Bool(true),
        ));
    }
    let use_off_hand = SkillQ::new(env, &skill.mods).flag(None, "UseOffhandAttackSpeed");
    if use_off_hand && !skill.flags.contains(SkillFlag::ForceMainHand) {
        let (s, t) = (hand(env, 1, "Speed"), hand(env, 1, "Time"));
        if let Some(s) = s {
            env.player.set("Speed", s);
        }
        if let Some(t) = t {
            env.player.set("Time", t);
        }
    }
    let data = &skill.skill_data;
    let on_death = data_true(data, Key::TriggeredOnDeath);
    if let (Some(hit_time), false) = (data_num(data, Key::HitTimeOverride), on_death) {
        env.player.set("HitTime", hit_time);
        env.player.set("HitSpeed", 1.0 / hit_time);
    } else if let (Some(mult), Some(time), false) =
        (data_num(data, Key::HitTimeMultiplier), env.player.get("Time"), on_death)
    {
        let hit_time = time * mult;
        env.player.set("HitTime", hit_time);
        let hit_speed = match env.player.get("Cooldown") {
            Some(c) if data_true(data, Key::Triggered) => 1.0 / hit_time.max(c),
            Some(c) => 1.0 / (hit_time + c),
            None => (1.0 / hit_time).min(misc(tables, "ServerTickRate")),
        };
        env.player.set("HitSpeed", hit_speed);
    }
}

/// How [`combine_stat`] merges a stat from the two hands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combine {
    /// The main hand's value, else the off hand's.
    Or,
    Average,
    HarmonicMean,
    /// The sum, halved unless the skill hits with both weapons at once.
    Dps,
    /// Weighted by each hand's chance (the named stat) times its hit chance.
    Chance(&'static str),
    /// Ailment DPS: the stronger hand's value as far as its stacks fill the maximum, the
    /// weaker hand's for the rest.
    ChanceAilment(&'static str),
}

/// PoB's `combineStat`: merges a per-hand stat into the output table. Skills that attack with
/// one weapon only take that weapon's value.
fn combine_stat(env: &mut Env<'_>, skill: &ActiveSkill<'_>, stat: &str, mode: Combine) {
    let hand = |i: usize| match env.player.hands[i].get(stat) {
        Some(crate::env::OutputValue::Num(n)) => Some(*n),
        _ => None,
    };
    let (main, off) = (hand(0), hand(1));
    let (m, o) = (main.unwrap_or(0.0), off.unwrap_or(0.0));
    let double_hits = data_true(&skill.skill_data, Key::DoubleHitsWhenDualWielding);
    // Each hand's chance of the named stat times its hit chance.
    let chances = |chance: &str| {
        let get = |i: usize, k: &str| match env.player.hands[i].get(k) {
            Some(crate::env::OutputValue::Num(n)) => *n,
            _ => 0.0,
        };
        (get(0, chance) * get(0, "HitChance"), get(1, chance) * get(1, "HitChance"))
    };
    let value = if mode == Combine::Or || !skill.flags.contains(SkillFlag::BothWeaponAttack) {
        main.or(off)
    } else {
        match mode {
            Combine::Average => Some((m + o) / 2.0),
            Combine::HarmonicMean if m == 0.0 || o == 0.0 => Some(0.0),
            Combine::HarmonicMean => Some(2.0 / (1.0 / m + 1.0 / o)),
            Combine::Chance(_) | Combine::ChanceAilment(_) if main.is_none() || off.is_none() => {
                main.or(off)
            }
            Combine::Chance(chance) => {
                let (main_chance, off_chance) = chances(chance);
                Some(if double_hits {
                    m * main_chance / 10000.0 + o * off_chance / 10000.0
                } else {
                    let total = main_chance + off_chance;
                    m * main_chance / total + o * off_chance / total
                })
            }
            Combine::ChanceAilment(_) => {
                let stacks = format!("{}Stacks", stat.replace("DPS", ""));
                let global = |k: &str| env.player.get(k).unwrap_or(1.0);
                let max_stacks = (global(&stacks) / global(&format!("{stacks}Max"))).min(1.0);
                Some(m.max(o) * max_stacks + m.min(o) * (1.0 - max_stacks))
            }
            Combine::Dps if double_hits => Some(m + o),
            _ => Some((m + o) / 2.0),
        }
    };
    match value {
        Some(v) => env.player.set(stat, v),
        None => {
            env.player.output.remove(stat);
        }
    }
}

/// PoB's `grantedEffectLevel`: the skill's data at its level, moved to a level the skill has
/// (`validateGemLevel`).
fn granted_effect_level<'a>(skill: &ActiveSkill<'a>) -> Option<&'a RawSkillLevel> {
    let effect = &skill.effects[0];
    let level = pob_skills::rules::validate_level(effect.level, effect.skill, None);
    effect.skill.levels.iter().find(|l| l.level == level)
}

/// `SkillData` mods set skill data values (or raise them, with `merge = "MAX"`).
fn update_skill_data(env: &Env<'_>, skill: &mut ActiveSkill<'_>) {
    let values: Vec<(Key, Option<DataValue>, bool)> = {
        let q = SkillQ::new(env, &skill.mods);
        q.q()
            .list(Some(&skill.cfg), &names(&["SkillData"]))
            .into_iter()
            .filter_map(|v| match v {
                ModValue::List(l) => match *l {
                    ListValue::Data(d) => {
                        let key = Key::from_name(&d.key)?;
                        Some((key, d.value, d.merge.as_deref() == Some("MAX")))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };
    for (key, value, merge_max) in values {
        if merge_max {
            let new = match value {
                Some(DataValue::Number(n)) => n,
                _ => 0.0,
            };
            let old = data_num(&skill.skill_data, key).unwrap_or(0.0);
            skill.skill_data.insert(key, DataValue::Number(new.max(old)));
        } else {
            match value {
                Some(v) => skill.skill_data.insert(key, v),
                None => skill.skill_data.remove(&key),
            };
        }
    }
}

/// Stat bonuses that depend on the skill (Iron Grip, Iron Will, Transfiguration, Nightblade), and
/// the trap and mine limits.
fn stat_bonuses(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    let mut new: Vec<Mod> = Vec::new();
    let (trap_limit, mine_limit) = {
        let q = SkillQ::new(env, &skill.mods);
        let str_bonus = env.player.str_dmg_bonus;
        let strength = |name: &str, flags: ModFlags| {
            Mod::new(ModName::new(name), ModType::Inc, str_bonus)
                .with_source("Strength")
                .with_flags(flags)
        };
        if q.flag(None, "IronGrip") {
            new.push(strength("PhysicalDamage", ModFlags::Attack | ModFlags::Projectile));
        }
        if q.flag(None, "IronWill") {
            new.push(strength("Damage", ModFlags::Spell));
        }
        let transfiguration = misc(tables, "Transfiguration");
        for (flag, from, source, flags) in [
            ("TransfigurationOfBody", "Life", "Transfiguration of Body", ModFlags::Attack),
            ("TransfigurationOfMind", "Mana", "Transfiguration of Mind", ModFlags::empty()),
            ("TransfigurationOfSoul", "EnergyShield", "Transfiguration of Soul", ModFlags::Spell),
        ] {
            if q.flag(None, flag) {
                let value = (q.sum(ModType::Inc, None, &[from]) * transfiguration).floor();
                new.push(
                    Mod::new(ModName::new("Damage"), ModType::Inc, value)
                        .with_source(source)
                        .with_flags(flags),
                );
            }
        }
        if Q::player(env).flag("Elusive") && q.flag(None, "SupportedByNightblade") {
            let effect = env.player.get("ElusiveEffectMod").unwrap_or(0.0) / 100.0;
            let multi = q.sum(ModType::Base, None, &["NightbladeElusiveCritMultiplier"]);
            new.push(
                Mod::new(ModName::new("CritMultiplier"), ModType::Base, (multi * effect).floor())
                    .with_source("Nightblade"),
            );
        }
        (
            q.sum(ModType::Base, Some(&skill.cfg), &["ActiveTrapLimit"]),
            q.sum(ModType::Base, Some(&skill.cfg), &["ActiveMineLimit"]),
        )
    };
    skill.mods.add_list(new);
    env.player.set("ActiveTrapLimit", trap_limit);
    env.player.set("ActiveMineLimit", mine_limit);
    // Flask scaling, from the item mod database (unset without a life flask).
    for name in ["LifeFlaskRecovery", "LifeFlaskCharges"] {
        if let Some(v) = env.gear.db.multipliers.get(&Var::new(name)).copied() {
            env.player.set(name, v);
        }
    }
    energy_blade_weapons(env, skill);
    battlemage_and_spellblade(env, skill);
}

/// Energy Blade: the blades in the weapon slots take their damage and attack speed from the
/// buff's mods, starting again from their base each time.
fn energy_blade_weapons(env: &mut Env<'_>, skill: &ActiveSkill<'_>) {
    if env.player.mod_db.conditions.get(&Var::new("AffectedByEnergyBlade")) != Some(&true) {
        return;
    }
    let Some(ctx) = env.source.as_ref().map(|s| s.ctx) else { return };
    let mut hands = [env.weapons.weapon_data1.clone(), env.weapons.weapon_data2.clone()];
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let calc_mod =
            |name: &str| (1.0 + q.sum(ModType::Inc, cfg, &[name]) / 100.0) * q.more(cfg, &[name]);
        let damage_mod = calc_mod("EnergyBladeDamage");
        let speed_mod = calc_mod("EnergyBladeAttackSpeed");
        for (weapon, slot) in hands.iter_mut().zip(["Weapon 1", "Weapon 2"]) {
            if !holds_weapon(env, slot) {
                continue;
            }
            // Only a weapon named like its base (the blades are) has base values to start from.
            let base = weapon.name.as_ref().and_then(|n| ctx.items.bases.get(n));
            let Some(base) = base.and_then(|b| b.weapon.as_ref()) else { continue };
            let mut set = |key: String, value: f64| weapon.values.insert(key, value);
            set("CritChance".into(), base.crit_chance_base.unwrap_or(0.0));
            set("AttackRate".into(), base.attack_rate_base.unwrap_or(0.0) * speed_mod);
            set("Range".into(), base.range.unwrap_or(0.0));
            for damage in DAMAGE_TYPES {
                for (part, physical) in [("Min", base.physical_min), ("Max", base.physical_max)] {
                    let own = physical.filter(|_| damage == "Physical").unwrap_or(0.0);
                    let added = q.sum(ModType::Base, cfg, &[&format!("EnergyBlade{part}{damage}")]);
                    set(format!("{damage}{part}"), own + (added * damage_mod).floor());
                }
            }
        }
    }
    [env.weapons.weapon_data1, env.weapons.weapon_data2] = hands;
}

/// Whether a weapon slot holds an item with weapon stats. (An empty main hand has the unarmed
/// attack's stats, so the weapon data alone doesn't tell.)
fn holds_weapon(env: &Env<'_>, slot: &str) -> bool {
    let item = env.gear.items.get(slot);
    item.and_then(|i| i.mods.as_ref()).is_some_and(|m| !m.weapon_data.is_empty())
}

/// Battlemage and Spellblade: part of the weapons' damage added to spells.
fn battlemage_and_spellblade(env: &Env<'_>, skill: &mut ActiveSkill<'_>) {
    if !holds_weapon(env, "Weapon 1") {
        return;
    }
    let mut new: Vec<Mod> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let (main, off) = (&env.weapons.weapon_data1, &env.weapons.weapon_data2);
        let mut add = |weapon: &crate::active_skill::WeaponData, multiplier: f64, source: &str| {
            for damage in DAMAGE_TYPES {
                for part in ["Min", "Max"] {
                    let name = format!("{damage}{part}");
                    let own = weapon.values.get(&name).copied().unwrap_or(0.0);
                    new.push(
                        Mod::new(ModName::new(&name), ModType::Base, (own * multiplier).floor())
                            .with_source(source)
                            .with_flags(ModFlags::Spell),
                    );
                }
            }
        };
        if q.flag(None, "Battlemage") {
            let percent = q.max(cfg, "MainHandWeaponDamageAppliesToSpells").unwrap_or(100.0);
            add(main, percent / 100.0, "Battlemage");
        }
        let info = |w: &crate::active_skill::WeaponData| {
            w.ty.as_deref().and_then(crate::active_skill::weapon_type_info)
        };
        // Spellblade needs a one-handed melee weapon; with two weapons each gives 60%.
        if let Some(percent) = q.max(cfg, "OneHandWeaponDamageAppliesToSpells")
            && matches!(info(main), Some((true, true, _)))
        {
            let dual = info(off).is_some();
            let multiplier = percent / 100.0 * if dual { 0.6 } else { 1.0 };
            add(main, multiplier, "Spellblade Main Hand");
            if dual {
                add(off, multiplier, "Spellblade Off Hand");
            }
        }
    }
    skill.mods.add_list(new);
}

/// Mods that turn one stat into another, from uniques, notables and supports.
fn mod_conversions(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let mut new: Vec<Mod> = Vec::new();
    // Mods for the main skill's minion (Law of the Wilds).
    let mut for_minion: Vec<Mod> = Vec::new();
    // Strength's melee bonus, zeroed when spell damage applies to attacks (no double dipping).
    let mut zero_strength = false;
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = &skill.cfg;
        let improved = |name: &str| q.max(Some(cfg), name).unwrap_or(100.0) / 100.0;
        let has = |flags: ModFlags, flag: ModFlags| flags.intersects(flag);

        // Minion damage and speed that also apply to the player.
        let minion_mods = |name: &str| -> Vec<Mod> {
            q.q()
                .list(Some(cfg), &names(&["MinionModifier"]))
                .into_iter()
                .filter_map(|v| match v {
                    ModValue::List(l) => match *l {
                        ListValue::Mod(p)
                            if p.inner.name.as_str() == name
                                && p.inner.ty == Some(ModType::Inc) =>
                        {
                            Some(*p.inner)
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        if q.flag(None, "MinionDamageAppliesToPlayer")
            || q.flag(Some(cfg), "MinionDamageAppliesToPlayer")
        {
            let m = improved("ImprovedMinionDamageAppliesToPlayer");
            for inner in minion_mods("Damage") {
                let v = inner.value.as_number().unwrap_or(0.0) * m;
                let mut out =
                    copy_mod(&inner, "Damage", ModType::Inc, v, inner.flags, inner.keyword_flags);
                out.tags = converted_tags(&inner.tags, m, true);
                new.push(out);
            }
        }
        for (flag, improved_name, speed_flag) in [
            (
                "MinionAttackSpeedAppliesToPlayer",
                "ImprovedMinionAttackSpeedAppliesToPlayer",
                ModFlags::Attack,
            ),
            (
                "MinionCastSpeedAppliesToPlayer",
                "ImprovedMinionCastSpeedAppliesToPlayer",
                ModFlags::Cast,
            ),
        ] {
            if q.flag(None, flag) {
                let m = improved(improved_name);
                for inner in minion_mods("Speed") {
                    if inner.flags.is_empty() || has(inner.flags, speed_flag) {
                        let v = inner.value.as_number().unwrap_or(0.0) * m;
                        let mut out = copy_mod(
                            &inner,
                            "Speed",
                            ModType::Inc,
                            v,
                            speed_flag,
                            inner.keyword_flags,
                        );
                        out.tags = converted_tags(&inner.tags, m, true);
                        new.push(out);
                    }
                }
            }
        }
        if q.flag(None, "EvasionAppliesToSpellDamage") {
            // The Unblinking Eye.
            for row in q.tabulate(ModType::Inc, Some(&ModCfg::default()), "Evasion") {
                let ty = row.m.ty.unwrap_or(ModType::Inc);
                new.push(copy_mod(
                    row.m,
                    "Damage",
                    ty,
                    raw_value(&row),
                    ModFlags::Spell,
                    row.m.keyword_flags,
                ));
            }
        }
        if q.flag(None, "SpellDamageAppliesToAttacks")
            || q.flag(Some(cfg), "SpellDamageAppliesToAttacks")
        {
            // Crown of Eyes, Kinetic Bolt, Wandslinger.
            let m = improved("ImprovedSpellDamageAppliesToAttacks");
            let spell_cfg = ModCfg { flags: ModFlags::Spell, ..ModCfg::default() };
            for row in q.tabulate(ModType::Inc, Some(&spell_cfg), "Damage") {
                if has(row.m.flags, ModFlags::Spell) {
                    let flags = (row.m.flags - ModFlags::Spell) | ModFlags::Attack;
                    let mut out = copy_mod(
                        row.m,
                        "Damage",
                        ModType::Inc,
                        raw_value(&row) * m,
                        flags,
                        row.m.keyword_flags,
                    );
                    out.tags = converted_tags(&row.m.tags, m, false);
                    new.push(out);
                    if matches!(&row.m.source, pob_mods::ModSource::Other(s) if s == "Strength") {
                        zero_strength = true;
                    }
                }
            }
        }
        if q.flag(None, "CastSpeedAppliesToAttacks") {
            let m = improved("ImprovedCastSpeedAppliesToAttacks");
            let cast_cfg = ModCfg { flags: ModFlags::Cast, ..ModCfg::default() };
            for row in q.tabulate(ModType::Inc, Some(&cast_cfg), "Speed") {
                if has(row.m.flags, ModFlags::Cast) {
                    let flags = (row.m.flags - ModFlags::Cast) | ModFlags::Attack;
                    let mut out = copy_mod(
                        row.m,
                        "Speed",
                        ModType::Inc,
                        raw_value(&row) * m,
                        flags,
                        row.m.keyword_flags,
                    );
                    out.tags = converted_tags(&row.m.tags, m, false);
                    new.push(out);
                }
            }
        }
        if q.flag(None, "ProjectileSpeedAppliesToBowDamage") {
            for row in q.tabulate(ModType::Inc, Some(&ModCfg::default()), "ProjectileSpeed") {
                let ty = row.m.ty.unwrap_or(ModType::Inc);
                let flags = ModFlags::Bow | ModFlags::Hit;
                new.push(copy_mod(
                    row.m,
                    "Damage",
                    ty,
                    raw_value(&row),
                    flags,
                    row.m.keyword_flags,
                ));
            }
        }
        // Rigwald's Curse: claw mods apply to unarmed attacks.
        let claw_rows = |name: &str, ty: ModType, cfg_flags: ModFlags, kw: KeywordFlags| {
            let cfg = ModCfg { flags: cfg_flags, keyword_flags: kw, ..ModCfg::default() };
            q.tabulate(ty, Some(&cfg), name)
        };
        if q.flag(None, "ClawDamageAppliesToUnarmed") {
            for row in
                claw_rows("Damage", ModType::Inc, ModFlags::Claw | ModFlags::Hit, KeywordFlags::Hit)
            {
                if has(row.m.flags, ModFlags::Claw) {
                    let flags =
                        (row.m.flags - ModFlags::Claw) | ModFlags::Unarmed | ModFlags::Melee;
                    let ty = row.m.ty.unwrap_or(ModType::Inc);
                    new.push(copy_mod(
                        row.m,
                        "Damage",
                        ty,
                        raw_value(&row),
                        flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        if q.flag(None, "ClawAttackSpeedAppliesToUnarmed") {
            let cfg_flags = ModFlags::Claw | ModFlags::Attack | ModFlags::Hit;
            for row in claw_rows("Speed", ModType::Inc, cfg_flags, KeywordFlags::empty()) {
                if has(row.m.flags, ModFlags::Claw) && has(row.m.flags, ModFlags::Attack) {
                    let flags = (row.m.flags - ModFlags::Claw) | ModFlags::Unarmed;
                    let ty = row.m.ty.unwrap_or(ModType::Inc);
                    new.push(copy_mod(
                        row.m,
                        "Speed",
                        ty,
                        raw_value(&row),
                        flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        if q.flag(None, "ClawCritChanceAppliesToUnarmed") {
            let cfg_flags = ModFlags::Claw | ModFlags::Hit;
            for row in claw_rows("CritChance", ModType::Inc, cfg_flags, KeywordFlags::empty()) {
                if has(row.m.flags, ModFlags::Claw) {
                    let flags = (row.m.flags - ModFlags::Claw) | ModFlags::Unarmed;
                    let ty = row.m.ty.unwrap_or(ModType::Inc);
                    new.push(copy_mod(
                        row.m,
                        "CritChance",
                        ty,
                        raw_value(&row),
                        flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        // Law of the Wilds: claw crit chance and multiplier also go to the minion, as plain mods
        // without flags or tags.
        for (flag, name, ty) in [
            ("ClawCritChanceAppliesToMinions", "CritChance", ModType::Inc),
            ("ClawCritMultiplierAppliesToMinions", "CritMultiplier", ModType::Base),
        ] {
            if !q.flag(None, flag) {
                continue;
            }
            let cfg_flags = ModFlags::Claw | ModFlags::Hit;
            for row in claw_rows(name, ty, cfg_flags, KeywordFlags::empty()) {
                if has(row.m.flags, ModFlags::Claw) {
                    let mut m =
                        Mod::new(ModName::new(name), row.m.ty.unwrap_or(ty), raw_value(&row));
                    m.source = row.m.source.clone();
                    for_minion.push(m);
                }
            }
        }

        // Crit chance and penetration from resistances and suppression: the first flag's source.
        let p = &env.player;
        for (flag, name, ty, value) in [
            (
                "CritChanceIncreasedByUncappedLightningRes",
                "CritChance",
                ModType::Inc,
                p.out("LightningResistTotal"),
            ),
            (
                "CritChanceIncreasedByLightningRes",
                "CritChance",
                ModType::Inc,
                p.out("LightningResist"),
            ),
            (
                "CritChanceIncreasedByOvercappedLightningRes",
                "CritChance",
                ModType::Inc,
                p.out("LightningResistOverCap"),
            ),
            (
                "CritChanceIncreasedBySpellSuppressChance",
                "CritChance",
                ModType::Inc,
                p.out("SpellSuppressionChance"),
            ),
            (
                "FirePenIncreasedByUncappedFireRes",
                "FirePenetration",
                ModType::Base,
                p.out("FireResistOverCap"),
            ),
        ] {
            if q.flag(None, flag) {
                let player = Q::player(env);
                let rows = player.q().tabulate(Some(ModType::Flag), None, &names(&[flag]));
                if let Some(row) = rows.first() {
                    let mut m = Mod::new(ModName::new(name), ty, value);
                    m.source = row.m.source.clone();
                    new.push(m);
                }
            }
        }
        // Corona Solaris and Wreath of Phrecia: light radius to accuracy, area and damage.
        for (flag, name, halve) in [
            ("LightRadiusAppliesToAccuracy", "Accuracy", false),
            ("LightRadiusAppliesToAreaOfEffect", "AreaOfEffect", true),
            ("LightRadiusAppliesToDamage", "Damage", false),
        ] {
            if q.flag(None, flag) {
                for row in q.tabulate(ModType::Inc, Some(&ModCfg::default()), "LightRadius") {
                    let v = if halve { (raw_value(&row) / 2.0).floor() } else { raw_value(&row) };
                    new.push(copy_mod(
                        row.m,
                        name,
                        ModType::Inc,
                        v,
                        row.m.flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        if q.flag(None, "CastSpeedAppliesToTrapThrowingSpeed") {
            // Slavedriver's Hand.
            let cast_cfg = ModCfg { flags: ModFlags::Cast, ..ModCfg::default() };
            for row in q.tabulate(ModType::Inc, Some(&cast_cfg), "Speed") {
                if row.m.flags.is_empty() || has(row.m.flags, ModFlags::Cast) {
                    // PoB's `band(flags, bnot(Cast), bnot(Attack))` clears both bits.
                    let flags = row.m.flags - ModFlags::Cast - ModFlags::Attack;
                    new.push(copy_mod(
                        row.m,
                        "TrapThrowingSpeed",
                        ModType::Inc,
                        raw_value(&row),
                        flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        if data_true(&skill.skill_data, Key::ArrowSpeedAppliesToAreaOfEffect) {
            // Galvanic Arrow.
            let bow_cfg = ModCfg { flags: ModFlags::Bow, ..ModCfg::default() };
            for row in q.tabulate(ModType::Inc, Some(&bow_cfg), "ProjectileSpeed") {
                new.push(copy_mod(
                    row.m,
                    "AreaOfEffect",
                    ModType::Inc,
                    raw_value(&row),
                    row.m.flags,
                    row.m.keyword_flags,
                ));
            }
        }
    }
    skill.mods.add_list(new);
    if let Some(minion) = env.minion.as_mut() {
        minion.actor.mod_db.add_list(for_minion);
    }
    if zero_strength {
        for flags in [ModFlags::Melee, ModFlags::Attack | ModFlags::Projectile] {
            let m = Mod::new(ModName::new("PhysicalDamage"), ModType::Inc, 0.0)
                .with_source("Strength")
                .with_flags(flags);
            if let Some(m) = skill.mods.replace_mod_internal(m) {
                skill.mods.add_mod(m);
            }
        }
    }
    let sequential = {
        let q = SkillQ::new(env, &skill.mods);
        q.flag(None, "SequentialProjectiles")
            && !q.flag(None, "OneShotProj")
            && !q.flag(None, "NoAdditionalProjectiles")
            && !q.flag(None, "SingleProjectile")
            && !q.flag(None, "TriggeredBySnipe")
    };
    if sequential {
        // A DPS multiplier from the projectile count.
        let count = SkillQ::new(env, &skill.mods).sum(
            ModType::Base,
            Some(&skill.cfg),
            &["ProjectileCount"],
        );
        skill.skill_data.insert(Key::DpsMultiplier, DataValue::Number(count));
    }
}

/// Repeats (Spell Echo, Multistrike and similar), and the damage and area mods that depend on
/// how many times the skill repeats.
fn repeats(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let excluded = [
        SkillType::Instant,
        SkillType::Channel,
        SkillType::Triggered,
        SkillType::Retaliation,
        SkillType::NonRepeatable,
    ];
    let can_repeat = {
        let q = SkillQ::new(env, &skill.mods);
        !excluded.iter().any(|t| skill.skill_types.contains(*t))
            && !q.flag(None, "CannotRepeat")
            && (skill.skill_types.contains(SkillType::Attack)
                || skill.skill_types.contains(SkillType::Spell))
    };
    let count = if can_repeat {
        SkillQ::new(env, &skill.mods).sum(ModType::Base, Some(&skill.cfg), &["RepeatCount"])
    } else {
        0.0
    };
    let repeats = 1.0 + count;
    env.player.set("Repeats", repeats);
    if repeats <= 1.0 {
        return;
    }
    env.player.set("RepeatCount", repeats);
    let mode = config_str(env, "repeatMode");
    if mode == Some("NONE") {
        return;
    }
    let average = mode == Some("AVERAGE");
    let mut new: Vec<Mod> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let copy = |row: &TabulateRow<'_>, name: &str, ty: ModType, v: f64| {
            copy_mod(row.m, name, ty, v, row.m.flags, row.m.keyword_flags)
        };
        for row in q.tabulate(ModType::Inc, cfg, "RepeatFinalAreaOfEffect") {
            let v = if average { raw_value(&row) / repeats } else { raw_value(&row) };
            new.push(copy(&row, "AreaOfEffect", ModType::Inc, v));
        }
        for row in q.tabulate(ModType::Inc, cfg, "RepeatPerRepeatAreaOfEffect") {
            let mut v = raw_value(&row) * (repeats - 1.0);
            if average {
                v /= 2.0;
            }
            new.push(copy(&row, "AreaOfEffect", ModType::Inc, v));
        }
        for row in q.tabulate(ModType::Base, cfg, "RepeatFinalDoubleDamageChance") {
            let v = if average { raw_value(&row) / repeats } else { raw_value(&row) };
            new.push(copy(&row, "DoubleDamageChance", ModType::Base, v));
        }
        let mut final_more_total = 1.0;
        let mut more_total = 0.0;
        let only_final = q.flag(None, "OnlyFinalRepeat");
        for row in q.tabulate(ModType::More, cfg, "RepeatFinalDamage") {
            let raw = raw_value(&row);
            final_more_total *= 1.0 + raw / 100.0;
            more_total += raw;
            let v = if average && !only_final { raw / repeats } else { raw };
            new.push(copy(&row, "Damage", ModType::More, v));
        }
        for row in q.tabulate(ModType::More, cfg, "RepeatPerRepeatDamage") {
            let raw = raw_value(&row);
            let mut v = raw * (repeats - 1.0);
            if average {
                v = if final_more_total != 1.0 {
                    // The average of each repeat's damage, with the other repeat multipliers.
                    ((100.0 + raw * (repeats - 2.0) / 2.0) * (repeats - 1.0)
                        + (100.0 + raw * (repeats - 1.0)) * final_more_total)
                        / (repeats + more_total / 100.0)
                        - 100.0
                } else {
                    v / 2.0
                };
            }
            new.push(copy(&row, "Damage", ModType::More, v));
        }
        let mut last: Option<Mod> = None;
        // PoB reuses this name for the total of the "more" values.
        let final_more_total = more_total;
        for (count, word) in [(2.0, "One"), (3.0, "Two"), (4.0, "Three")] {
            if count > repeats {
                break;
            }
            let name = format!("Repeat{word}Damage");
            if average {
                for row in q.tabulate(ModType::More, cfg, &name) {
                    more_total += raw_value(&row);
                    last = Some(row.m.clone());
                }
            } else if count == repeats {
                for row in q.tabulate(ModType::More, cfg, &name) {
                    new.push(copy(&row, "Damage", ModType::More, raw_value(&row)));
                }
            }
        }
        if average && let Some(last) = last {
            let v =
                (more_total / repeats + 100.0) / (1.0 + final_more_total / repeats / 100.0) - 100.0;
            new.push(copy_mod(&last, "Damage", ModType::More, v, last.flags, last.keyword_flags));
        }
        if q.flag(None, "FinalRepeatSumsDamage") {
            for row in q.tabulate(ModType::Flag, cfg, "FinalRepeatSumsDamage") {
                let v =
                    (100.0 * repeats + final_more_total) / (1.0 + final_more_total / 100.0) - 100.0;
                new.push(copy(&row, "Damage", ModType::More, v));
            }
        }
        if skill.flags.contains(SkillFlag::Trap) || skill.flags.contains(SkillFlag::Mine) {
            new.push(
                Mod::new(ModName::new("DPS"), ModType::More, (repeats - 1.0) * 100.0)
                    .with_source("Repeat Count"),
            );
        }
    }
    skill.mods.add_list(new);
}

/// Weapon damage that applies to spells (Runegraft of the Spellbound, Spellslinger, Blade
/// Blast of Dagger Detonation).
fn weapon_damage_to_spells(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let w1 = &env.weapons.weapon_data1;
    let w2 = &env.weapons.weapon_data2;
    let value =
        |w: &crate::active_skill::WeaponData, key: &str| w.values.get(key).copied().unwrap_or(0.0);
    let spell_mod = |name: String, v: f64, source: &str| {
        Mod::new(ModName::new(&name), ModType::Base, v.floor())
            .with_source(source)
            .with_flags(ModFlags::Spell)
    };
    let mut new: Vec<Mod> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        if q.flag(None, "WeaponPhysAppliesToSpells") {
            let percent =
                q.sum(ModType::Base, Some(&skill.cfg), &["WeaponPhysAppliesToSpellsPercent"]);
            let mult = percent / 100.0;
            let source = "Runegraft of the Spellbound";
            new.push(spell_mod("PhysicalMin".into(), value(w1, "PhysicalMin") * mult, source));
            new.push(spell_mod("PhysicalMax".into(), value(w1, "PhysicalMax") * mult, source));
        }
    }
    if let Some(percent) = data_num(&skill.skill_data, Key::GainPercentBaseWandDamageToSpells) {
        let mult = percent / 100.0;
        let is_wand = |w: &crate::active_skill::WeaponData| w.ty.as_deref() == Some("Wand");
        for damage in DAMAGE_TYPES {
            for part in ["Min", "Max"] {
                let key = format!("{damage}{part}");
                let base = match (is_wand(w1), is_wand(w2)) {
                    (true, true) => Some((value(w1, &key) + value(w2, &key)) / 2.0),
                    (true, false) => Some(value(w1, &key)),
                    (false, true) => Some(value(w2, &key)),
                    (false, false) => None,
                };
                if let Some(base) = base {
                    new.push(spell_mod(key, base * mult, "Spellslinger"));
                }
            }
        }
    }
    if let Some(percent) = data_num(&skill.skill_data, Key::GainPercentBaseDaggerDamageToSpells) {
        // A weapon that counts as a dagger (Varunastra) counts too.
        let is_dagger = |w: &crate::active_skill::WeaponData| {
            w.added_using.get("Dagger") == Some(&true) || w.ty.as_deref() == Some("Dagger")
        };
        let (dagger1, dagger2) = (is_dagger(w1), is_dagger(w2));
        let mult = percent / 100.0 * if dagger1 && dagger2 { 0.5 } else { 1.0 };
        for damage in DAMAGE_TYPES {
            for part in ["Min", "Max"] {
                let key = format!("{damage}{part}");
                let base = if dagger1 { value(w1, &key) } else { 0.0 }
                    + if dagger2 { value(w2, &key) } else { 0.0 };
                new.push(spell_mod(key, base * mult, "Blade Blast of Dagger Detonation"));
            }
        }
    }
    skill.mods.add_list(new);
}

/// Seals (Unleash): the seal cooldown and count, and the damage multiplier from releasing them.
fn seals(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let active = {
        let q = SkillQ::new(env, &skill.mods);
        q.flag(None, "HasSeals")
            && skill.skill_types.contains(SkillType::CanRapidFire)
            && !q.flag(None, "NoRepeatBonuses")
    };
    if !active {
        return;
    }
    let cast_time = skill.effects[0].skill.cast_time.unwrap_or(1.0);
    let action_speed = env.player.out("ActionSpeedMod");
    let mut new: Vec<Mod> = Vec::new();
    let mut outputs: Vec<(&str, f64)> = Vec::new();
    let mut data: Vec<(Key, f64)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let cooldown =
            q.sum(ModType::Base, cfg, &["SealGainFrequency"]) / q.modv(cfg, &["SealGainFrequency"]);
        let max = q.sum(ModType::Base, cfg, &["SealCount"]);
        let time_max = cooldown * max;
        outputs.push(("SealCooldown", cooldown));
        outputs.push(("SealMax", max));
        outputs.push(("AverageBurstHits", max));
        outputs.push(("TimeMaxSeals", time_max));
        if !data_true(&skill.skill_data, Key::HitTimeOverride) {
            let speed = 1.0 / cast_time * 1.1 * q.modv(cfg, &["Speed"]) * action_speed;
            let penalty = q.modv(cfg, &["SealRepeatPenalty"]);
            if q.flag(None, "UseMaxUnleash") {
                for row in q.tabulate(ModType::Inc, Some(&ModCfg::default()), "MaxSealCrit") {
                    new.push(copy_mod(
                        row.m,
                        "CritChance",
                        ModType::Inc,
                        raw_value(&row),
                        row.m.flags,
                        row.m.keyword_flags,
                    ));
                }
                for row in q.tabulate(ModType::More, Some(&ModCfg::default()), "MaxSealDamage") {
                    new.push(copy_mod(
                        row.m,
                        "Damage",
                        ModType::More,
                        raw_value(&row) * max,
                        row.m.flags,
                        row.m.keyword_flags,
                    ));
                }
                data.push((Key::DpsMultiplier, 1.0 + max * penalty));
                data.push((Key::HitTimeOverride, time_max.max(speed)));
            } else {
                data.push((Key::DpsMultiplier, 1.0 + 1.0 / cooldown / speed * penalty));
            }
        }
    }
    skill.mods.add_list(new);
    for (name, value) in outputs {
        env.player.set(name, value);
    }
    for (key, value) in data {
        skill.skill_data.insert(key, DataValue::Number(value));
    }
}

/// Physical damage gained or converted as a random element, by the config tab's choice.
fn random_physical(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let mode = config_str(env, "physMode").unwrap_or("AVERAGE").to_string();
    let cfgs: Vec<ModCfg> =
        [Some(skill.cfg.clone()), weapon_cfg(skill, true), weapon_cfg(skill, false)]
            .into_iter()
            .flatten()
            .collect();
    let mut new: Vec<Mod> = Vec::new();
    let mut random = false;
    {
        let q = SkillQ::new(env, &skill.mods);
        // Each mod once, even when several configs see it (PoB keys by the mod table).
        let mut seen: Vec<*const Mod> = Vec::new();
        for cfg in &cfgs {
            let total = q.sum(
                ModType::Base,
                Some(cfg),
                &[
                    "PhysicalDamageGainAsRandom",
                    "PhysicalDamageConvertToRandom",
                    "PhysicalDamageGainAsColdOrLightning",
                ],
            );
            if total <= 0.0 {
                continue;
            }
            random = true;
            for (name, prefix, split) in [
                ("PhysicalDamageGainAsRandom", "PhysicalDamageGainAs", 3.0),
                ("PhysicalDamageConvertToRandom", "PhysicalDamageConvertTo", 3.0),
                ("PhysicalDamageGainAsColdOrLightning", "PhysicalDamageGainAs", 2.0),
            ] {
                for row in q.tabulate(ModType::Base, Some(cfg), name) {
                    let ptr: *const Mod = row.m;
                    if seen.contains(&ptr) {
                        continue;
                    }
                    seen.push(ptr);
                    let raw = raw_value(&row);
                    let targets: Vec<(&str, f64)> = if split == 3.0 {
                        match mode.as_str() {
                            "AVERAGE" => vec![
                                ("Fire", raw / 3.0),
                                ("Cold", raw / 3.0),
                                ("Lightning", raw / 3.0),
                            ],
                            "FIRE" => vec![("Fire", raw)],
                            "COLD" => vec![("Cold", raw)],
                            "LIGHTNING" => vec![("Lightning", raw)],
                            _ => vec![],
                        }
                    } else {
                        match mode.as_str() {
                            "AVERAGE" | "FIRE" => {
                                vec![("Cold", raw / 2.0), ("Lightning", raw / 2.0)]
                            }
                            "COLD" => vec![("Cold", raw)],
                            "LIGHTNING" => vec![("Lightning", raw)],
                            _ => vec![],
                        }
                    };
                    for (element, v) in targets {
                        let target = format!("{prefix}{element}");
                        new.push(copy_mod(
                            row.m,
                            &target,
                            ModType::Base,
                            v,
                            row.m.flags,
                            row.m.keyword_flags,
                        ));
                    }
                }
            }
        }
    }
    if random {
        skill.flags.insert(SkillFlag::RandomPhys);
    }
    skill.mods.add_list(new);
}

/// Momentum: the stacks multiplier on the player, capped at the maximum.
fn momentum(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let (supported, max, extra) = {
        let q = SkillQ::new(env, &skill.mods);
        (
            q.flag(None, "SupportedByMomentum"),
            q.sum(ModType::Base, Some(&skill.cfg), &["MomentumStacksMax"]),
            q.sum(ModType::Base, Some(&skill.cfg), &["MomentumStacksExtra"]),
        )
    };
    if !supported {
        return;
    }
    let name = "Multiplier:MomentumStacks";
    let (has, current) = {
        let q = Q::player(env);
        (q.q().has_mod(ModType::Base, None, &names(&[name])), q.sum(ModType::Base, &[name]))
    };
    let combat: Tag =
        serde_json::from_value(serde_json::json!({ "type": "Condition", "var": "Combat" }))
            .expect("a valid tag");
    let stacks = |v: f64| Mod::new(ModName::new(name), ModType::Base, v).with_source("Config");
    if max > 0.0 {
        if !has {
            let v = ((max + extra) / 2.0).min(max);
            env.player.mod_db.add_mod(stacks(v).with_tag(combat));
        } else if current > max {
            replace_mod(&mut env.player, stacks(max).with_tag(combat));
        }
    } else if has {
        replace_mod(&mut env.player, stacks(0.0));
    }
}

/// Skill type stats: minions, chains, projectiles, melee range, totems, area, aura, reservation,
/// curse and warcry effect, traps, mines, cooldowns and corpses.
fn skill_type_stats(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) {
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut new: Vec<Mod> = Vec::new();
    let mut set_flags: Vec<SkillFlag> = Vec::new();
    let mut data: Vec<(Key, DataValue)> = Vec::new();
    // Outputs PoB sets to text ("Cannot fork"); the sidebar shows them.
    let mut strings: Vec<(&str, &str)> = Vec::new();
    let mut weapon_ranges = (None, None);
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let f = |n: SkillFlag| skill.flags.contains(n);
        let t = |n: SkillType| skill.skill_types.contains(n);
        let sum = |list: &[&str]| q.sum(ModType::Base, cfg, list);
        let enemy = Q::enemy(env);

        // A skill that summons minions: how many it may have out, and how many a cast summons.
        if let Some(minion) = &skill.minion {
            let limit = env.monsters.and_then(|m| m.get(&minion.ty)).and_then(|d| d.limit.clone());
            if let Some(limit) = limit {
                // PoB reads the override from the player's mods (`env.modDB`).
                let player_db = ModQuery::new(&env.player.mod_db);
                let count = player_db
                    .override_number(None, &names(&[limit.as_str()]))
                    .unwrap_or_else(|| q.val(&limit, cfg) * q.more(cfg, &["ActiveMinionLimit"]));
                out.push(("ActiveMinionLimit".into(), count.floor()));
            }
            let per_cast = q.val("MinionPerCastCount", cfg).floor();
            out.push((
                "SummonedMinionsPerCast".into(),
                if per_cast == 0.0 { 1.0 } else { per_cast },
            ));
        }
        if f(SkillFlag::Chaining)
            && !(q.flag(cfg, "CannotChain") || q.flag(cfg, "NoAdditionalChains"))
        {
            let mut max = if f(SkillFlag::Projectile) {
                sum(&["ChainCountMax"])
            } else {
                sum(&["ChainCountMax", "BeamChainCountMax"])
            };
            if q.flag(cfg, "AdditionalProjectilesAddChainsInstead") {
                let projectiles = if q.flag(cfg, "SingleProjectile") {
                    0.0
                } else {
                    ((sum(&["ProjectileCount"]) - 1.0) * q.more(cfg, &["ProjectileCount"])).floor()
                };
                max += projectiles;
            }
            max *= q.more(cfg, &["ChainCountMax"]);
            let chain = max.min(sum(&["ChainCount"]));
            // PoB writes the text "Cannot chain" there for skills that can't chain; the output
            // tables here only hold numbers and booleans, so that case is left out.
            out.extend([
                ("ChainMax".into(), max),
                ("ChainMaxString".into(), max),
                ("Chain".into(), chain),
                ("ChainRemaining".into(), (max - chain).max(0.0)),
            ]);
        }
        if f(SkillFlag::Projectile) {
            if q.flag(None, "PointBlank") {
                new.push(distance_ramp_mod(
                    30.0,
                    "Point Blank",
                    &[(10.0, 1.0), (35.0, 0.0), (120.0, -1.0)],
                ));
            }
            if q.flag(None, "FarShot") {
                new.push(distance_ramp_mod(
                    100.0,
                    "Far Shot",
                    &[(10.0, -0.2), (25.0, 0.0), (70.0, 0.6)],
                ));
            }
            let count = if q.flag(cfg, "NoAdditionalProjectiles") || q.flag(cfg, "SingleProjectile")
            {
                1.0
            } else {
                let min = sum(&["ProjectileCountMinimum"]);
                let max = q.override_number(cfg, "ProjectileCountMaximum").unwrap_or(f64::INFINITY);
                let proj = (sum(&["ProjectileCount"]) * q.more(cfg, &["ProjectileCount"])).floor();
                proj.min(max).max(min)
            };
            out.push(("ProjectileCount".into(), count));
            if q.flag(cfg, "AdditionalProjectilesAddBouncesInstead") {
                let base = if q.flag(cfg, "SingleProjectile") {
                    0.0
                } else {
                    sum(&["ProjectileCount"]) + sum(&["BounceCount"]) - 1.0
                };
                out.push((
                    "BounceCount".into(),
                    (base * q.more(cfg, &["ProjectileCount"])).floor(),
                ));
            }
            let split_base = sum(&["SplitCount"])
                + enemy.q().sum(ModType::Base, cfg, &names(&["SelfSplitCount"]));
            if q.flag(cfg, "CannotSplit") || t(SkillType::ProjectileNumber) {
                // PoB sets this in a breakdown block, which runs when breakdowns are built.
                if env.build_breakdown && split_base > 0.0 {
                    strings.push(("SplitCountString", "Cannot split"));
                }
            } else {
                let mut split = split_base;
                if q.flag(cfg, "AdditionalProjectilesAddSplitsInstead") {
                    split += if q.flag(cfg, "SingleProjectile") {
                        0.0
                    } else {
                        ((sum(&["ProjectileCount"]) - 1.0) * q.more(cfg, &["ProjectileCount"]))
                            .floor()
                    };
                }
                if q.flag(cfg, "AdditionalChainsAddSplitsInstead") {
                    split += sum(&["ChainCountMax"]);
                }
                out.push(("SplitCount".into(), split));
                out.push(("SplitCountString".into(), split));
            }
            if q.flag(cfg, "CannotFork") {
                strings.push(("ForkCountString", "Cannot fork"));
            } else if q.flag(cfg, "ForkOnce") {
                set_flags.push(SkillFlag::Forking);
                let cap = if q.flag(cfg, "ForkTwice") { 2.0 } else { 1.0 };
                let max = sum(&["ForkCountMax"]).min(cap);
                let forked = max.min(sum(&["ForkedCount"]));
                out.extend([
                    ("ForkCountMax".into(), max),
                    ("ForkedCount".into(), forked),
                    ("ForkCountString".into(), max),
                    ("ForkRemaining".into(), (max - forked).max(0.0)),
                ]);
            } else {
                strings.push(("ForkCountString", "0"));
            }
            if q.flag(cfg, "CannotPierce") {
                out.push(("PierceCount".into(), 0.0));
                strings.push(("PierceCountString", "Cannot pierce"));
            } else {
                let all = q.flag(cfg, "PierceAllTargets") || enemy.flag("AlwaysPierceSelf");
                let pierce = if all { 100.0 } else { sum(&["PierceCount"]) };
                if all {
                    strings.push(("PierceCountString", "All targets"));
                } else {
                    out.push(("PierceCountString".into(), pierce));
                }
                if pierce > 0.0 {
                    set_flags.push(SkillFlag::Piercing);
                }
                out.push(("PierceCount".into(), pierce));
                out.push(("PiercedCount".into(), pierce.min(sum(&["PiercedCount"]))));
            }
            out.push(("ProjectileSpeedMod".into(), q.modv(cfg, &["ProjectileSpeed"])));
        }
        if f(SkillFlag::Melee) {
            let unarmed_range = 6.0 + sum(&["UnarmedRange"]) + 10.0 * sum(&["UnarmedRangeMetre"]);
            let weapon_range = |w: &crate::active_skill::WeaponData, main_hand: bool| match w
                .values
                .get("range")
            {
                Some(r) => {
                    let wcfg = weapon_cfg(skill, main_hand);
                    r + q.sum(ModType::Base, wcfg.as_ref(), &["MeleeWeaponRange"])
                        + 10.0 * q.sum(ModType::Base, wcfg.as_ref(), &["MeleeWeaponRangeMetre"])
                }
                None => unarmed_range,
            };
            if f(SkillFlag::Weapon1Attack) {
                weapon_ranges.0 = Some(weapon_range(&env.weapons.weapon_data1, true));
            }
            if f(SkillFlag::Weapon2Attack) {
                weapon_ranges.1 = Some(weapon_range(&env.weapons.weapon_data2, false));
            }
            if t(SkillType::MeleeSingleTarget) {
                let mut range: f64 = 100.0;
                if let Some(r) = weapon_ranges.0 {
                    range = range.min(r);
                }
                if let Some(r) = weapon_ranges.1 {
                    range = range.min(r);
                }
                out.extend([
                    ("WeaponRange".into(), range + 2.0),
                    ("WeaponRangeMetre".into(), (range + 2.0) / 10.0),
                    ("StrikeTargets".into(), 1.0 + sum(&["AdditionalStrikeTarget"])),
                ]);
            }
        }
        if f(SkillFlag::Totem) {
            out.push((
                "ActiveTotemLimit".into(),
                sum(&["ActiveTotemLimit", "ActiveBallistaLimit"]),
            ));
        }
        let data_ref = &skill.skill_data;
        if f(SkillFlag::Area)
            || data_ref.contains_key(&Key::Radius)
            || (f(SkillFlag::Mine) && t(SkillType::Aura))
        {
            area_of_effect(&q, skill, weapon_ranges, &mut out, &mut set_flags, &mut data);
        }
        if t(SkillType::Aura) {
            let mut list = vec!["AuraEffect"];
            if !(data_true(data_ref, Key::AuraCannotAffectSelf) || t(SkillType::AuraAffectsEnemies))
            {
                list.push("SkillAuraEffectOnSelf");
            }
            out.push(("AuraEffectMod".into(), q.modv(cfg, &list)));
        }
        if t(SkillType::HasReservation) && !t(SkillType::ReservationBecomesCost) {
            for pool in ["Life", "Mana"] {
                let multiplier = q.modv(cfg, &["SupportManaMultiplier"]);
                let reserved = q.modv(cfg, &[&format!("{pool}Reserved"), "Reserved"]);
                let value = if multiplier > 0.0 && reserved > 0.0 {
                    let efficiency = q.modv(
                        cfg,
                        &[&format!("{pool}ReservationEfficiency"), "ReservationEfficiency"],
                    );
                    reserved * crate::tools::floor_dec(multiplier, 4) / efficiency.max(0.0)
                } else {
                    0.0
                };
                out.push((format!("{pool}ReservedMod"), value));
            }
        }
        if t(SkillType::Hex) || t(SkillType::Mark) {
            out.push(("CurseEffectMod".into(), q.modv(cfg, &["CurseEffect"])));
        }
        if t(SkillType::Warcry) {
            let duration = skill_duration(env, &q, &skill.cfg, data_ref, tables);
            let cooldown = q.override_number(cfg, "CooldownRecovery").unwrap_or_else(|| {
                (data_num(data_ref, Key::Cooldown).unwrap_or(0.0) + sum(&["CooldownRecovery"]))
                    / q.modv(cfg, &["CooldownRecovery"])
            });
            let uptime = if Q::player(env).flag("Condition:WarcryMaxHit") {
                1.0
            } else {
                (duration / cooldown).min(1.0)
            };
            out.push((
                "WarcryEffectMod".into(),
                q.modv(cfg, &["WarcryEffect", "BuffEffect"]) * uptime,
            ));
        }
        if t(SkillType::Link) {
            out.push(("LinkEffectMod".into(), q.modv(cfg, &["LinkEffect", "BuffEffect"])));
        }
        if t(SkillType::Buff) && t(SkillType::Herald) {
            out.push((
                "HeraldBuffEffectMod".into(),
                q.modv(cfg, &["BuffEffect", "BuffEffectOnSelf"]),
            ));
        }
        let has_cooldown =
            data_ref.contains_key(&Key::TrapCooldown) || data_ref.contains_key(&Key::Cooldown);
        if (f(SkillFlag::Trap) || f(SkillFlag::Mine)) && !has_cooldown {
            set_flags.push(SkillFlag::NotAverage);
            data.push((Key::ShowAverage, DataValue::Bool(false)));
        }
        let tick = misc(tables, "ServerTickRate");
        let action_speed = env.player.out("ActionSpeedMod");
        let mut trap_throw_count = None;
        if f(SkillFlag::Trap) {
            let mut base_speed = 1.0 / sum(&["TrapThrowingTime"]);
            let time_mod = q.modv(cfg, &["SkillTrapThrowingTime"]);
            if time_mod > 0.0 {
                base_speed *= 1.0 / time_mod;
            }
            let mut speed = base_speed * q.modv(cfg, &["TrapThrowingSpeed"]) * action_speed;
            let mut count = q.val("TrapThrowCount", cfg);
            if has_cooldown {
                count = 1.0;
            }
            let count = Q::player(env).override_number("TrapThrowCount").unwrap_or(count);
            trap_throw_count = Some(count);
            speed = speed.min(tick);
            let time = 1.0 / speed;
            out.extend([
                ("TrapThrowingSpeed".into(), speed),
                ("TrapThrowCount".into(), count),
                ("TrapThrowingTime".into(), time),
            ]);
            data.push((Key::TimeOverride, DataValue::Number(time / count)));
            let base_cooldown =
                data_num(data_ref, Key::TrapCooldown).or_else(|| data_num(data_ref, Key::Cooldown));
            if base_cooldown.is_some() || sum(&["CooldownRecovery"]) != 0.0 {
                let cooldown = match base_cooldown {
                    Some(base) => {
                        let c = q
                            .override_number(cfg, "CooldownRecovery")
                            .unwrap_or_else(|| base / q.modv(cfg, &["CooldownRecovery"]));
                        (c * tick).ceil() / tick
                    }
                    None => skill_cooldown(&q, &skill.cfg, data_ref, tables),
                };
                out.push(("TrapCooldown".into(), cooldown));
            }
            let (inc, more) = (
                1.0 + q.sum(ModType::Inc, cfg, &["TrapTriggerAreaOfEffect"]) / 100.0,
                q.more(cfg, &["TrapTriggerAreaOfEffect"]),
            );
            let trigger = radius(misc(tables, "TrapTriggerRadiusBase"), area_mod(inc, more), 1.0);
            out.push(("TrapTriggerRadius".into(), trigger));
            out.push(("TrapTriggerRadiusMetre".into(), trigger / 10.0));
        } else if data_ref.contains_key(&Key::Cooldown) || sum(&["CooldownRecovery"]) != 0.0 {
            out.push(("Cooldown".into(), skill_cooldown(&q, &skill.cfg, data_ref, tables)));
        }
        if let Some(uses) = data_num(data_ref, Key::StoredUses) {
            out.push((
                "StoredUses".into(),
                uses + sum(&["AdditionalCooldownUses", "AdditionalUses"]),
            ));
        }
        if f(SkillFlag::Mine) {
            let mut base_speed = 1.0 / sum(&["MineLayingTime"]);
            let time_mod = q.modv(cfg, &["SkillMineThrowingTime"]);
            if time_mod > 0.0 {
                base_speed *= 1.0 / time_mod;
            }
            let mut speed = base_speed * q.modv(cfg, &["MineLayingSpeed"]) * action_speed;
            let mut count = q.val("MineThrowCount", cfg);
            if has_cooldown {
                count = 1.0;
            }
            let count = Q::player(env).override_number("MineThrowCount").unwrap_or(count);
            if count >= 1.0 {
                // Each additional mine thrown takes 10% more time.
                speed /= 1.0 + (count - 1.0) * 0.1;
            }
            speed = speed.min(tick);
            let time = 1.0 / speed;
            out.extend([
                ("MineLayingSpeed".into(), speed),
                ("MineThrowCount".into(), count),
                ("MineLayingTime".into(), time),
            ]);
            let time_override = match trap_throw_count {
                Some(traps) => time / count / traps,
                None => time / count,
            };
            data.push((Key::TimeOverride, DataValue::Number(time_override)));
            let (inc, more) = (
                1.0 + q.sum(ModType::Inc, cfg, &["MineDetonationAreaOfEffect"]) / 100.0,
                q.more(cfg, &["MineDetonationAreaOfEffect"]),
            );
            let detonation =
                radius(misc(tables, "MineDetonationRadiusBase"), area_mod(inc, more), 1.0);
            out.push(("MineDetonationRadius".into(), detonation));
            out.push(("MineDetonationRadiusMetre".into(), detonation / 10.0));
            if t(SkillType::Aura) {
                let area =
                    out.iter().rev().find(|(k, _)| k == "AreaOfEffectMod").map_or(0.0, |(_, v)| *v);
                let aura_radius = radius(misc(tables, "MineAuraRadiusBase"), area, 1.0);
                out.push(("MineAuraRadius".into(), aura_radius));
                out.push(("MineAuraRadiusMetre".into(), aura_radius / 10.0));
            }
        }
        if f(SkillFlag::Totem) {
            let placement = if f(SkillFlag::Ballista) {
                sum(&["BallistaPlacementTime"])
            } else {
                sum(&["TotemPlacementTime"])
            };
            let speed = 1.0 / placement * q.modv(cfg, &["TotemPlacementSpeed"]) * action_speed;
            let limit =
                out.iter().rev().find(|(k, _)| k == "ActiveTotemLimit").map_or(0.0, |(_, v)| *v);
            let summoned = Q::player(env).override_number("TotemsSummoned").unwrap_or(limit);
            let (life, life_mod) = totem_life(&q, skill, tables);
            out.extend([
                ("TotemPlacementSpeed".into(), speed),
                ("TotemPlacementTime".into(), 1.0 / speed),
                ("TotemsSummoned".into(), summoned),
                ("TotemLife".into(), life),
                ("TotemLifeMod".into(), life_mod),
                ("TotemEnergyShield".into(), sum(&["TotemEnergyShield"])),
                ("TotemBlockChance".into(), sum(&["TotemBlockChance"])),
                ("TotemArmour".into(), sum(&["TotemArmour"])),
            ]);
        }
        if t(SkillType::Brand) {
            let range =
                misc(tables, "BrandAttachmentRangeBase") * q.modv(cfg, &["BrandAttachmentRange"]);
            out.push(("BrandAttachmentRange".into(), range));
            out.push(("BrandAttachmentRangeMetre".into(), range / 10.0));
            out.push(("ActiveBrandLimit".into(), sum(&["ActiveBrandLimit"])));
            // Perform counts the attached brands into the skill data.
            if let Some(count) = data_num(&skill.skill_data, Key::AttachedBrandCount) {
                out.push(("AttachedBrandCount".into(), count));
            }
        }
        if f(SkillFlag::Warcry) {
            let base_speed = 1.0 / sum(&["WarcryCastTime"]);
            let mut speed = base_speed * q.modv(cfg, &["WarcrySpeed"]) * action_speed;
            speed = speed.min(tick);
            let mut time = 1.0 / speed;
            if q.flag(cfg, "InstantWarcry") || data_true(data_ref, Key::TriggeredByAutoexertion) {
                time = 0.0;
            }
            out.push(("WarcryCastTime".into(), time));
        }
        if f(SkillFlag::Corpse) {
            let level = sum(&["CorpseLevel"]);
            let misc_tables = &tables["misc.json"];
            let life_table = misc_tables["monsterLifeTable"]
                [(level.max(1.0) as usize).saturating_sub(1)]
            .as_f64()
            .unwrap_or(0.0);
            let variety = match data_ref.get(&Key::CorpseMonsterVariety) {
                Some(DataValue::Str(s)) => {
                    misc_tables["monsterVarietyLifeMult"][s.as_str()].as_f64().unwrap_or(1.0)
                }
                _ => 1.0,
            };
            let map = misc_tables["mapLevelLifeMult"]
                [(env.enemy_level as usize).to_string().as_str()]
            .as_f64()
            .unwrap_or(1.0);
            let base = life_table * variety * map;
            let inc = 1.0 + q.sum(ModType::Inc, cfg, &["CorpseLife"]) / 100.0;
            out.extend([
                ("CorpseLevel".into(), level),
                ("BaseCorpseLife".into(), base),
                ("CorpseLifeInc".into(), inc),
                ("CorpseLife".into(), base * inc),
            ]);
        }
    }
    skill.mods.add_list(new);
    env.weapons.weapon_range1 = weapon_ranges.0;
    env.weapons.weapon_range2 = weapon_ranges.1;
    for flag in set_flags {
        skill.flags.insert(flag);
        if flag == SkillFlag::NotAverage {
            skill.flags.remove(SkillFlag::ShowAverage);
        }
    }
    for (key, value) in data {
        skill.skill_data.insert(key, value);
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
    for (name, value) in strings {
        env.player.set_str(name, value);
    }
}

/// A damage mod for attack projectiles that ramps with distance (Point Blank, Far Shot).
fn distance_ramp_mod(value: f64, source: &str, ramp: &[(f64, f64)]) -> Mod {
    let tag: Tag = serde_json::from_value(serde_json::json!({
        "type": "DistanceRamp",
        "ramp": ramp.iter().map(|(d, m)| [*d, *m]).collect::<Vec<_>>(),
    }))
    .expect("a valid tag");
    Mod::new(ModName::new("Damage"), ModType::More, value)
        .with_source(source)
        .with_flags(ModFlags::Attack | ModFlags::Projectile)
        .with_tag(tag)
}

/// PoB's `calcAreaOfEffect`: the area multiplier and the skill's radii.
fn area_of_effect(
    q: &SkillQ<'_>,
    skill: &ActiveSkill<'_>,
    weapon_ranges: (Option<f64>, Option<f64>),
    out: &mut Vec<(String, f64)>,
    set_flags: &mut Vec<SkillFlag>,
    data: &mut Vec<(Key, DataValue)>,
) {
    let cfg = Some(&skill.cfg);
    let mods = |list: &[&str]| (1.0 + q.sum(ModType::Inc, cfg, list) / 100.0, q.more(cfg, list));
    let (inc, more) = mods(&["AreaOfEffect", "AreaOfEffectPrimary"]);
    let area = area_mod(inc, more);
    out.push(("AreaOfEffectMod".into(), area));
    let radius_mod = q.modv(cfg, &["AreaOfEffectRadius"]);
    let skill_data = &skill.skill_data;
    let mut base_radius = data_num(skill_data, Key::Radius);
    if data_true(skill_data, Key::RadiusIsWeaponRange) {
        let mut range: f64 = 0.0;
        if skill.flags.contains(SkillFlag::Weapon1Attack) {
            range = range.max(weapon_ranges.0.unwrap_or(0.0));
        }
        if skill.flags.contains(SkillFlag::Weapon2Attack) {
            range = range.max(weapon_ranges.1.unwrap_or(0.0));
        }
        base_radius = Some(range + 2.0);
        data.push((Key::Radius, DataValue::Number(range + 2.0)));
    }
    let Some(base) = base_radius else { return };
    set_flags.push(SkillFlag::Area);
    let extra = data_num(skill_data, Key::RadiusExtra).unwrap_or(0.0);
    let primary =
        radius(base + extra + q.sum(ModType::Base, cfg, &["AreaOfEffect"]), area, radius_mod);
    out.push(("AreaOfEffectRadius".into(), primary));
    out.push(("AreaOfEffectRadiusMetres".into(), primary / 10.0));
    if let Some(secondary) = data_num(skill_data, Key::RadiusSecondary) {
        let (inc, more) = mods(&["AreaOfEffect", "AreaOfEffectSecondary"]);
        let area2 = area_mod(inc, more);
        let r = radius(secondary + extra, area2, radius_mod);
        out.push(("AreaOfEffectModSecondary".into(), area2));
        out.push(("AreaOfEffectRadiusSecondary".into(), r));
        out.push(("AreaOfEffectRadiusSecondaryMetres".into(), r / 10.0));
    }
    if let Some(tertiary) = data_num(skill_data, Key::RadiusTertiary) {
        let (inc, more) = mods(&["AreaOfEffect", "AreaOfEffectTertiary"]);
        let area3 = area_mod(inc, more);
        out.push(("AreaOfEffectModTertiary".into(), area3));
        let base3 = tertiary + extra;
        let r = if data_true(skill_data, Key::ProjectileSpeedAppliesToMSAreaOfEffect) {
            let (inc, more) = mods(&["ProjectileSpeed"]);
            let speed = crate::tools::round_dec(crate::tools::round_dec(inc * more, 10), 2);
            out.push(("SpeedModTertiary".into(), speed));
            let deadzone = data_num(skill_data, Key::RadiusSecondary).unwrap_or(0.0);
            molten_strike_tertiary_radius(base3, deadzone, area3, speed)
        } else if let Some(margin) = data_num(skill_data, Key::RadiusTertiaryBaseMargin) {
            // Explosive Trap's smaller explosions: the base radius varies by up to `margin`%.
            let width = margin * 2.0 + 1.0;
            let occurrences =
                skill_funcs::tertiary_radius_occurrences(base3, margin, area3, radius_mod);
            let total: f64 = occurrences.iter().map(|(r, n)| *r as f64 * n).sum();
            total / width
        } else {
            radius(base3, area3, radius_mod)
        };
        out.push(("AreaOfEffectRadiusTertiary".into(), r));
        out.push(("AreaOfEffectRadiusTertiaryMetres".into(), r / 10.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_and_radius_like_pob() {
        // 50% increased area: radius × sqrt(1.5) = 1.224 → 122%.
        assert_eq!(area_mod(1.5, 1.0), 1.5);
        assert_eq!(radius(20.0, 1.5, 1.0), 24.0);
        // Reduced area below zero is clamped.
        assert_eq!(area_mod(-0.5, 1.0), 0.0);
    }

    /// PoB's uptime loop names `reserveDuration` instead of `ReserveDuration`, so the reserve
    /// duration gets no uptime (see docs/upstream-quirks.md, Q41).
    #[test]
    fn reserve_duration_has_no_uptime() {
        let mut env = Env::default();
        env.player.set("Cooldown", 4.0);
        env.player.set("Duration", 2.0);
        env.player.set("ReserveDuration", 2.0);
        uptimes(&mut env, false);
        assert_eq!(env.player.get("DurationUptime"), Some(50.0));
        assert_eq!(env.player.get("ReserveDurationUptime"), None);
    }
}
