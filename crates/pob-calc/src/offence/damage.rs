//! The damage passes of PoB's `calcs.offence` (`CalcOffence.lua`, from "Calculate damage" to
//! the hands merged after the loop): for each pass, warcry and exert effects, crits, base and
//! hit damage per type, and damage per hit and per second.
//!
//! This is a child module of [`super`] (`offence.rs`), so it can use that file's private
//! helpers (`SkillQ`, `data_num`, ...).

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
// `ModStorage` is the trait that gives `ModList` its `add_list` method.
use pob_mods::{
    DataValue, ListValue, Mod, ModCfg, ModStorage, ModStorageDyn, ModValue, convert_mod_chain,
};
use pob_types::{ModFlags, ModName, ModType, SkillDataKey as Key, SkillFlag, SkillType, Var};
use serde_json::Value;

use super::skill_funcs::{self, SkillFunc};
use super::{
    ActiveSkill, DAMAGE_TYPES, Pass, PassTarget, SkillQ, area_of_effect, config_str, data_num,
    data_true, skill_cooldown, skill_duration,
};
use crate::env::{Env, OutputValue};
use crate::tools::{Q, floor_dec, misc, names, round, round_dec};

/// A pass's own value (PoB's `output[k]` inside the pass loop): the hand's table for attacks,
/// the output table for anything else.
pub(super) fn pget(env: &Env<'_>, target: PassTarget, k: &str) -> Option<f64> {
    let table = match target {
        PassTarget::Main => &env.player.output,
        PassTarget::Hand(i) => &env.player.hands[i],
    };
    match table.get(k) {
        Some(OutputValue::Num(n)) => Some(*n),
        _ => None,
    }
}

/// Sets a pass's own value.
pub(super) fn pset(env: &mut Env<'_>, target: PassTarget, k: &str, v: f64) {
    match target {
        PassTarget::Main => env.player.set(k, v),
        PassTarget::Hand(i) => {
            env.player.hands[i].insert(k.to_string(), OutputValue::Num(v));
        }
    }
}

/// What the damage passes work out that later parts of offence use too.
pub(super) struct DamageInfo {
    /// Whether the skill can deal each type in [`DAMAGE_TYPES`] (PoB's `canDeal`).
    pub(super) can_deal: [bool; 5],
    /// PoB's `quantityMultiplier`, at least 1.
    pub(super) quantity: f64,
}

/// The damage passes, part by part (see the file comment).
pub(super) fn damage(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) -> DamageInfo {
    // PoB works out which types can be dealt and the conversion tables before the hit rate;
    // nothing in between changes them.
    let (can_deal, quantity) = {
        let q = SkillQ::new(env, &skill.mods);
        let scfg = Some(&skill.cfg);
        let can_deal = DAMAGE_TYPES
            .map(|t| !q.q().flag(scfg, &names(&[&format!("DealNo{t}"), "DealNoDamage"])));
        (can_deal, q.sum(ModType::Base, scfg, &["QuantityMultiplier"]).max(1.0))
    };
    if quantity > 1.0 {
        env.player.set("QuantityMultiplier", quantity);
    }
    for mut pass in super::damage_passes(env, skill) {
        let conversion = conversion_table(&SkillQ::new(env, &skill.mods), &pass.cfg);
        warcries_and_exerts(env, skill, &pass, tables);
        ruthless_and_fist_of_war(env, skill, &pass);
        skill_funcs::run(SkillFunc::ExplosiveArrow, env, skill, pass.target, tables);
        crit_chance(env, skill, &pass);
        crit_multiplier(env, skill, &pass);
        let hit_rate = scaled_damage(env, skill, &pass);
        skill_funcs::run(SkillFunc::PostCrit, env, skill, pass.target, tables);
        added_damage_redirection(env, skill, &pass);
        base_damage(env, skill, &pass);
        let totals = hit_damage(env, skill, &mut pass, &conversion, can_deal, tables);
        after_hit_damage(env, skill, &pass, &totals, hit_rate, quantity, tables);
        pvp(env, skill, &pass, &totals, tables);
        if pass.target == PassTarget::Main {
            // In PoB the pass config of a non-attack is the skill's own config, so the critical
            // strike condition the hit loop left in it stays.
            skill.cfg.skill_cond = pass.cfg.skill_cond.clone();
        }
        // TODO: attacks keep it in the weapon configs, which aren't kept between parts yet.
    }
    if skill.flags.contains(SkillFlag::Attack) {
        merge_hands(env, skill);
    }
    // A summoning skill's summon speed, which some of its minion's skills use as their rate.
    if skill.minion.is_some() {
        let per_cast = env.player.out("SummonedMinionsPerCast");
        let speed = env.player.get("HitSpeed").unwrap_or_else(|| env.player.out("Speed"));
        let dps_multiplier = data_num(&skill.skill_data, Key::DpsMultiplier).unwrap_or(1.0);
        skill
            .skill_data
            .insert(Key::SummonSpeed, DataValue::Number(per_cast * speed * dps_multiplier));
    }
    DamageInfo { can_deal, quantity }
}

/// A warcry's cast time (PoB's `calcWarcryCastTime`).
fn warcry_cast_time(
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    data: &BTreeMap<Key, DataValue>,
    action_speed: f64,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let base_speed = 1.0 / q.sum(ModType::Base, Some(cfg), &["WarcryCastTime"]);
    let speed = (base_speed * q.modv(Some(cfg), &["WarcrySpeed"]) * action_speed)
        .min(misc(tables, "ServerTickRate"));
    if q.flag(Some(cfg), "InstantWarcry") || data_true(data, Key::TriggeredByAutoexertion) {
        0.0
    } else {
        1.0 / speed
    }
}

/// A warcry that exerts attacks, with the output names PoB uses for it.
struct ExertingCry {
    name: &'static str,
    /// Prefix of `<prefix>Duration`, `<prefix>Cooldown`, `<prefix>CastTime` and
    /// `<prefix>Calculated`.
    prefix: &'static str,
    /// Prefix of `<prefix>UpTimeRatio`.
    uptime: &'static str,
    /// The mod that counts the cry's exerts, and the output it goes to.
    exerts: &'static str,
    exerts_out: &'static str,
    /// The main skill type the cry needs at all, if any.
    required: Option<SkillType>,
    /// The main skill type the cry needs for its uptime, if any (Infernal and Battlemage's Cry
    /// set their duration and cooldown for any skill).
    uptime_required: Option<SkillType>,
}

/// The exerting warcries, in PoB's order.
const EXERTING_CRIES: [ExertingCry; 6] = [
    ExertingCry {
        name: "Ancestral Cry",
        prefix: "AncestralCry",
        uptime: "Ancestral",
        exerts: "NumAncestralExerts",
        exerts_out: "AncestralExertsCount",
        required: Some(SkillType::MeleeSingleTarget),
        uptime_required: None,
    },
    ExertingCry {
        name: "Infernal Cry",
        prefix: "InfernalCry",
        uptime: "Infernal",
        exerts: "NumInfernalExerts",
        exerts_out: "InfernalExertsCount",
        required: None,
        uptime_required: Some(SkillType::Melee),
    },
    ExertingCry {
        name: "Intimidating Cry",
        prefix: "IntimidatingCry",
        uptime: "Intimidating",
        exerts: "NumIntimidatingExerts",
        exerts_out: "IntimidatingExertsCount",
        required: Some(SkillType::Melee),
        uptime_required: None,
    },
    ExertingCry {
        name: "Rallying Cry",
        prefix: "RallyingCry",
        uptime: "Rallying",
        exerts: "NumRallyingExerts",
        exerts_out: "RallyingExertsCount",
        required: Some(SkillType::Melee),
        uptime_required: None,
    },
    ExertingCry {
        name: "Seismic Cry",
        prefix: "SeismicCry",
        uptime: "Seismic",
        exerts: "NumSeismicExerts",
        exerts_out: "SeismicExertsCount",
        required: Some(SkillType::Slam),
        uptime_required: None,
    },
    ExertingCry {
        name: "Battlemage's Cry",
        prefix: "BattleMageCry",
        uptime: "Battlemage",
        exerts: "NumBattlemageExerts",
        exerts_out: "BattleCryExertsCount",
        required: None,
        uptime_required: Some(SkillType::Melee),
    },
];

/// Warcry, exert and Pact effects for one pass.
///
/// PoB looks through all of the actor's active skills for warcries and Pacts. Only the main
/// skill is built so far, so it is the only one looked at.
// TODO: every active skill, once skills come from socket groups.
fn warcries_and_exerts(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    pass: &Pass,
    tables: &BTreeMap<String, Value>,
) {
    for (k, v) in [
        ("OffensiveWarcryEffect", 1.0),
        ("MaxOffensiveWarcryEffect", 1.0),
        ("TheoreticalOffensiveWarcryEffect", 1.0),
        ("TheoreticalMaxOffensiveWarcryEffect", 1.0),
        ("RallyingHitEffect", 1.0),
        ("AilmentWarcryEffect", 1.0),
        ("GlobalWarcryUptimeRatio", 0.0),
    ] {
        env.player.set(k, v);
    }
    if !env.mode_buffs {
        return;
    }
    let t = |n: SkillType| skill.skill_types.contains(n);
    let never_exerted = [
        SkillType::NeverExertable,
        SkillType::Triggered,
        SkillType::Channel,
        SkillType::OtherThingUsesSkill,
        SkillType::Retaliation,
        SkillType::SummonsTotem,
    ];
    let exertable = !never_exerted.into_iter().any(t);
    let pact_target = t(SkillType::Spell) && !t(SkillType::Brand);
    if exertable {
        exerting_cries(env, skill, &pass.cfg, tables);
        exerted_attack_damage(env, skill, &pass.cfg);
    }
    if pact_target {
        pacts(env, skill, tables);
    }
}

/// The exerting warcries: their duration, cooldown, uptime and damage effects.
fn exerting_cries(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    cfg: &ModCfg,
    tables: &BTreeMap<String, Value>,
) {
    let name = skill.effects[0].skill.name.clone();
    let action_speed = crate::defence::action_speed_mod(&env.player, &env.enemy, tables);
    for cry in &EXERTING_CRIES {
        let types = &skill.skill_types;
        if name != cry.name
            || cry.required.is_some_and(|r| !types.contains(r))
            || env.player.truthy(&format!("{}Calculated", cry.prefix))
            || skill.flags.contains(SkillFlag::Disable)
        {
            continue;
        }
        let mut out: Vec<(String, f64)> = Vec::new();
        let mut new: Vec<Mod> = Vec::new();
        {
            let q = SkillQ::new(env, &skill.mods);
            let player = Q::player(env);
            let scfg = &skill.cfg;
            let data = &skill.skill_data;
            let duration = skill_duration(env, &q, scfg, data, tables);
            let cooldown = skill_cooldown(&q, scfg, data, tables);
            let cast_time = warcry_cast_time(&q, scfg, data, action_speed, tables);
            out.push((format!("{}Duration", cry.prefix), duration));
            out.push((format!("{}Cooldown", cry.prefix), cooldown));
            out.push((format!("{}CastTime", cry.prefix), cast_time));
            if cry.uptime_required.is_none_or(|r| types.contains(r)) {
                let exerts = player.sum(ModType::Base, &[cry.exerts]);
                let speed = env.player.out("Speed");
                let base_ratio = ((exerts / speed) / (cooldown + cast_time)).min(1.0) * 100.0;
                let stored = data_num(data, Key::StoredUses).unwrap_or(0.0)
                    + q.sum(ModType::Base, Some(scfg), &["AdditionalCooldownUses"]);
                let ratio = (base_ratio * stored).min(100.0);
                out.push((cry.exerts_out.into(), exerts));
                out.push((format!("{}UpTimeRatio", cry.uptime), ratio));
                let global = env.player.out("GlobalWarcryUptimeRatio") + ratio;
                out.push(("GlobalWarcryUptimeRatio".into(), global));
                cry_effects(env, &q, cry.name, cfg, ratio, &mut out, &mut new);
            }
        }
        if matches!(cry.name, "Intimidating Cry" | "Rallying Cry" | "Seismic Cry") {
            env.player.set_bool("CreateWarcryOffensiveCalcSection", true);
        }
        for (k, v) in out {
            env.player.set(&k, v);
        }
        env.player.set_bool(&format!("{}Calculated", cry.prefix), true);
        if !new.is_empty() {
            // Seismic Cry's area bonus.
            skill.mods.add_list(new);
            recalculate_area(env, skill);
        }
    }
    let max_hit = SkillQ::new(env, &skill.mods).flag(None, "Condition:WarcryMaxHit");
    let ailment = if max_hit {
        skill.skill_data.insert(Key::ShowAverage, DataValue::Bool(true));
        skill.flags.insert(SkillFlag::ShowAverage);
        skill.flags.remove(SkillFlag::NotAverage);
        env.player.out("MaxOffensiveWarcryEffect")
    } else {
        env.player.out("OffensiveWarcryEffect")
    };
    env.player.set("AilmentWarcryEffect", ailment);
    // PoB assumes the player doesn't time their warcries: exerted attacks are up as long as the
    // longest warcry uptime.
    let mut uptime = env.player.get("ExertedAttackUptimeRatio").unwrap_or(0.0);
    for cry in &EXERTING_CRIES {
        let ratio = env.player.get(&format!("{}UpTimeRatio", cry.uptime));
        uptime = uptime.max(ratio.unwrap_or(0.0));
    }
    env.player.set("ExertedAttackUptimeRatio", uptime);
}

/// The damage effects of Intimidating and Rallying Cry, and Seismic Cry's area.
fn cry_effects(
    env: &Env<'_>,
    q: &SkillQ<'_>,
    name: &str,
    cfg: &ModCfg,
    ratio: f64,
    out: &mut Vec<(String, f64)>,
    new: &mut Vec<Mod>,
) {
    let player = Q::player(env);
    let p = &env.player;
    let mut push = |k: &str, v: f64| out.push((k.into(), v));
    let theoretical = p.out("TheoreticalOffensiveWarcryEffect");
    let theoretical_max = p.out("TheoreticalMaxOffensiveWarcryEffect");
    match name {
        "Intimidating Cry" => {
            let exerted =
                player.q().sum(ModType::Base, Some(cfg), &names(&["ExertDoubleDamageChance"]));
            let enemy = if env.mode_effective {
                let enemy = Q::enemy(env);
                enemy.q().sum(ModType::Base, Some(cfg), &names(&["SelfDoubleDamageChance"]))
            } else {
                0.0
            };
            let own = q.sum(ModType::Base, Some(cfg), &["DoubleDamageChance"]);
            let chance = (own + enemy + exerted).min(100.0);
            let avg = 2.0 * (1.0 - chance / 100.0);
            let (hit, max) = (1.0 + avg * ratio / 100.0, 1.0 + avg);
            push("IntimidatingAvgDmg", avg);
            push("IntimidatingHitEffect", hit);
            push("IntimidatingMaxHitEffect", max);
            push("TheoreticalOffensiveWarcryEffect", theoretical * hit);
            push("TheoreticalMaxOffensiveWarcryEffect", theoretical_max * max);
        }
        "Rallying Cry" => {
            let allies =
                player.q().sum(ModType::Base, Some(cfg), &names(&["Multiplier:NearbyAlly"]));
            let per_ally = player.sum(ModType::Base, &["RallyingExertMoreDamagePerAlly"]) / 100.0;
            let avg = allies.min(5.0) * per_ally;
            let (hit, max) = (1.0 + avg * ratio / 100.0, 1.0 + avg);
            push("RallyingAvgDmg", avg);
            push("RallyingHitEffect", hit);
            push("RallyingMaxHitEffect", max);
            push("OffensiveWarcryEffect", p.out("OffensiveWarcryEffect") * hit);
            push("MaxOffensiveWarcryEffect", p.out("MaxOffensiveWarcryEffect") * max);
            push("TheoreticalOffensiveWarcryEffect", theoretical * hit);
            push("TheoreticalMaxOffensiveWarcryEffect", theoretical_max * max);
        }
        "Seismic Cry" => {
            let more_aoe = player.sum(ModType::Base, &["SeismicMoreAoE"]);
            let (value, source) = if q.flag(None, "Condition:WarcryMaxHit") {
                (more_aoe, "Max Seismic Exert AoE")
            } else {
                ((more_aoe / 100.0 * ratio).floor(), "Avg Seismic Exert AoE")
            };
            let m = Mod::new(ModName::new("AreaOfEffect"), ModType::More, value);
            new.push(m.with_source(source));
        }
        _ => {}
    }
}

/// PoB's `calcAreaOfEffect` again, after a mod changed the area (Seismic Cry, Fist of War).
fn recalculate_area(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut set_flags: Vec<SkillFlag> = Vec::new();
    let mut data: Vec<(Key, DataValue)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let ranges = (env.weapons.weapon_range1, env.weapons.weapon_range2);
        area_of_effect(&q, skill, ranges, &mut out, &mut set_flags, &mut data);
    }
    skill.flags.extend(set_flags);
    for (k, v) in data {
        skill.skill_data.insert(k, v);
    }
    for (k, v) in out {
        env.player.set(&k, v);
    }
}

/// Damage from exerted attacks, scaled by the exerted uptime (in full in max hit mode).
fn exerted_attack_damage(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, cfg: &ModCfg) {
    let uptime = env.player.out("ExertedAttackUptimeRatio");
    if uptime <= 0.0 || env.player.truthy("ExertedAttackUptimeRatioCalculated") {
        return;
    }
    let global_uptime = env.player.out("GlobalWarcryUptimeRatio");
    let exerting = Q::player(env).sum(ModType::Base, &["Multiplier:ExertingWarcryCount"]);
    let new = {
        let q = SkillQ::new(env, &skill.mods);
        let c = Some(cfg);
        let inc = q.sum(ModType::Inc, c, &["ExertIncrease"]);
        let more = q.sum(ModType::More, c, &["ExertIncrease"]);
        let more_damage = q.sum(ModType::More, c, &["ExertAttackIncrease"]);
        let overexertion = q.sum(ModType::More, c, &["OverexertionExertAverageIncrease"]);
        let echoes = q.sum(ModType::More, c, &["EchoesExertAverageIncrease"]);
        let damage = |ty: ModType, v: f64, source: &str, flags: ModFlags| {
            Mod::new(ModName::new("Damage"), ty, v).with_source(source).with_flags(flags)
        };
        let none = ModFlags::empty();
        // The scale for the exert mods, the scale for Autoexertion and Echoes of Creation, and
        // the mod sources.
        let (scale, global, sources) = if q.flag(None, "Condition:WarcryMaxHit") {
            let sources = [
                "Exerted Attacks",
                "Exerted Attack Damage",
                "Max Autoexertion Support",
                "Max Echoes of Creation",
            ];
            (1.0, exerting, sources)
        } else {
            let sources = [
                "Uptime Scaled Exerted Attacks",
                "Uptime Scaled Exerted Attack Damage",
                "Uptime Scaled Autoexertion Support",
                "Uptime Scaled Echoes of Creation",
            ];
            (uptime / 100.0, global_uptime / 100.0, sources)
        };
        vec![
            damage(ModType::Inc, inc * scale, sources[0], none),
            damage(ModType::More, more * scale, sources[0], none),
            damage(ModType::More, more_damage * scale, sources[1], ModFlags::Attack),
            damage(ModType::More, overexertion * global, sources[2], none),
            damage(ModType::More, echoes * global, sources[3], none),
        ]
    };
    skill.mods.add_list(new);
    let avg = {
        let q = SkillQ::new(env, &skill.mods);
        let scfg = Some(&skill.cfg);
        let averages = [
            "ExertAttackIncrease",
            "OverexertionExertAverageIncrease",
            "EchoesExertAverageIncrease",
        ];
        q.modv(scfg, &["ExertIncrease"]) * q.modv(scfg, &averages)
    };
    let p = &mut env.player;
    p.set("ExertedAttackAvgDmg", avg);
    p.set("ExertedAttackHitEffect", avg * uptime / 100.0);
    p.set("ExertedAttackMaxHitEffect", avg);
    p.set_bool("ExertedAttackUptimeRatioCalculated", true);
}

/// Pacts (Beidat, Ghorr, K'Tash, Lycia): the spells they empower get damage and coverage,
/// scaled by the Pact's uptime.
fn pacts(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    let pact_name = skill.effects[0].skill.name.clone();
    let Some(key) = pact_name.strip_prefix("Pact of ") else { return };
    let key = if key == "K'Tash" { "Ktash" } else { key };
    let t = |n: SkillType| skill.skill_types.contains(n);
    let f = |n: SkillFlag| skill.flags.contains(n);
    let vaal = t(SkillType::Vaal);
    let applies = match key {
        "Beidat" => {
            !vaal
                && !t(SkillType::Channel)
                && (f(SkillFlag::Projectile)
                    || t(SkillType::Cascadable)
                    || (f(SkillFlag::Chaining) && !f(SkillFlag::Projectile)))
        }
        "Ghorr" => !vaal && t(SkillType::DamageOverTime),
        "Ktash" => vaal && (t(SkillType::Damage) || t(SkillType::DamageOverTime)),
        "Lycia" => !vaal && t(SkillType::Channel) && f(SkillFlag::SelfCast),
        _ => false,
    };
    let calculated = format!("PactOf{key}Calculated");
    if !applies || env.player.truthy(&calculated) || f(SkillFlag::Disable) {
        return;
    }
    let tick = misc(tables, "ServerTickRate");
    let action_speed = crate::defence::action_speed_mod(&env.player, &env.enemy, tables);
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut new: Vec<Mod> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let scfg = Some(&skill.cfg);
        let data = &skill.skill_data;
        let p = &env.player;
        let cooldown = skill_cooldown(&q, &skill.cfg, data, tables);
        let base_cast_time = skill.effects[0].skill.cast_time.unwrap_or(0.0);
        let cast_rate = 1.0 / base_cast_time * q.modv(scfg, &["Speed"]) * action_speed;
        let cast_time = 1.0 / cast_rate.min(tick);
        let sum = |name: &str| q.sum(ModType::Base, scfg, &[name]);
        let count = sum(&format!("{key}EmpoweredSpells"));
        let stored = data_num(data, Key::StoredUses).unwrap_or(0.0) + sum("AdditionalCooldownUses");
        // Repeats keep the empowerment of the first cast without using another.
        let use_rate = p.out("Speed") / p.out("Repeats");
        let uptime = if use_rate == 0.0 {
            100.0
        } else {
            ((count / use_rate) / (cooldown + cast_time)).min(1.0) * 100.0
        };
        let uptime = (uptime * stored).min(100.0);
        let effect = if q.flag(None, "Condition:PactMaxHit") { 100.0 } else { uptime };
        let mult = effect / 100.0;
        out.push((format!("PactOf{key}Cooldown"), cooldown));
        out.push((format!("PactOf{key}CastTime"), cast_time));
        out.push((format!("{key}EmpoweredCount"), count));
        out.push((format!("{key}UpTimeRatio"), uptime));
        let list = q.q().list(scfg, &names(&[&format!("{key}PactDamage")]));
        if let Some(ModValue::List(l)) = list.into_iter().next()
            && let ListValue::Mod(payload) = *l
        {
            let m = *payload.inner;
            let value = m.value.as_number().unwrap_or(0.0) * mult;
            let mut copy = Mod::new(m.name, m.ty.unwrap_or(ModType::Base), value)
                .with_flags(m.flags)
                .with_keyword_flags(m.keyword_flags)
                .with_source(&format!("Uptime Scaled {pact_name}"));
            copy.tags = m.tags;
            new.push(copy);
        }
        match key {
            "Beidat" => {
                // Coverage bonuses use the same uptime as the damage bonus.
                if f(SkillFlag::Projectile)
                    && !q.flag(scfg, "NoAdditionalProjectiles")
                    && !q.flag(scfg, "SingleProjectile")
                {
                    let extra = sum("BeidatAdditionalProjectiles") * mult;
                    out.push(("BeidatAdditionalProjectiles".into(), extra));
                    out.push(("ProjectileCount".into(), p.out("ProjectileCount") + extra));
                }
                if f(SkillFlag::Chaining)
                    && !f(SkillFlag::Projectile)
                    && !q.flag(scfg, "CannotChain")
                    && !q.flag(scfg, "NoAdditionalChains")
                {
                    let extra =
                        sum("BeidatAdditionalBeamChains") * mult * q.more(scfg, &["ChainCountMax"]);
                    let max = p.out("ChainMax") + extra;
                    out.push(("BeidatAdditionalBeamChains".into(), extra));
                    out.push(("ChainMax".into(), max));
                    out.push(("ChainMaxString".into(), max));
                    out.push(("ChainRemaining".into(), (max - p.out("Chain")).max(0.0)));
                }
                if t(SkillType::Cascadable) {
                    let extra = sum("BeidatAdditionalCascades") * mult;
                    out.push(("BeidatAdditionalCascades".into(), extra));
                }
            }
            "Ktash" => {
                out.push(("KtashSoulRefundChance".into(), sum("KtashPactSoulRefundChance") * mult));
                if let Some(duration) = p.get("SoulGainPreventionDuration") {
                    let m = 1.0 + sum("KtashPactSoulGainPrevention") * mult / 100.0;
                    let ticks = (duration * m * tick).ceil().max(1.0);
                    out.push(("SoulGainPreventionDuration".into(), ticks / tick));
                }
            }
            _ => {}
        }
    }
    env.player.set_bool("CreatePactOffensiveCalcSection", true);
    for (k, v) in out {
        env.player.set(&k, v);
    }
    env.player.set_bool(&calculated, true);
    skill.mods.add_list(new);
}

/// Ruthless (every few hits deal more damage) and Fist of War (more damage on some slams).
fn ruthless_and_fist_of_war(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass) {
    let target = pass.target;
    for k in ["RuthlessBlowHitEffect", "RuthlessBlowAilmentEffect", "FistOfWarDamageEffect"] {
        pset(env, target, k, 1.0);
    }
    if !env.mode_combat {
        return;
    }
    let mode = config_str(env, "ruthlessSupportMode").unwrap_or("AVERAGE");
    let mut out: Vec<(&str, f64)> = Vec::new();
    let mut global: Vec<(&str, f64)> = Vec::new();
    let mut new: Vec<Mod> = Vec::new();
    let mut dps_divisor = None;
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&pass.cfg);
        let data = &skill.skill_data;
        let max_count = q.sum(ModType::Base, cfg, &["RuthlessBlowMaxCount"]);
        out.push(("RuthlessBlowMaxCount", max_count));
        let by_mirage = skill.cfg.skill_cond.get(&Var::new("usedByMirage")).copied() == Some(true);
        let chance = if max_count > 0.0
            && (!by_mirage || data_num(data, Key::MirageUses).unwrap_or(0.0) > max_count)
        {
            if mode == "MAX" {
                dps_divisor = Some(max_count);
                100.0
            } else {
                // PoB only has the AVERAGE and MAX modes.
                round(100.0 / max_count)
            }
        } else {
            0.0
        };
        let hit_mult = 1.0 + q.sum(ModType::Base, cfg, &["RuthlessBlowHitMultiplier"]) / 100.0;
        let ailment_mult =
            1.0 + q.sum(ModType::Base, cfg, &["RuthlessBlowAilmentMultiplier"]) / 100.0;
        let effect = |mult: f64| 1.0 - chance / 100.0 + chance / 100.0 * mult;
        out.push(("RuthlessBlowChance", chance));
        out.push(("RuthlessBlowHitMultiplier", hit_mult));
        out.push(("RuthlessBlowAilmentMultiplier", ailment_mult));
        out.push(("RuthlessBlowHitEffect", effect(hit_mult)));
        out.push(("RuthlessBlowAilmentEffect", effect(ailment_mult)));
        let cooldown = q.sum(ModType::Base, cfg, &["FistOfWarCooldown"]);
        global.push(("FistOfWarCooldown", cooldown));
        let t = |n: SkillType| skill.skill_types.contains(n);
        if cooldown != 0.0
            && t(SkillType::Slam)
            && !t(SkillType::Vaal)
            && !t(SkillType::OtherThingUsesSkill)
        {
            let mult = q.sum(ModType::Base, None, &["FistOfWarDamageMultiplier"]) / 100.0;
            let uptime = ((1.0 / env.player.out("Speed")) / cooldown).min(1.0) * 100.0;
            let avg_effect = 1.0 + mult * (uptime / 100.0);
            let max_effect = 1.0 + mult;
            global.extend([
                ("FistOfWarDamageMultiplier", mult),
                ("FistOfWarUptimeRatio", uptime),
                ("AvgFistOfWarDamage", mult),
                ("AvgFistOfWarDamageEffect", avg_effect),
                ("MaxFistOfWarDamageEffect", max_effect),
            ]);
            let inc_aoe = q.sum(ModType::Base, None, &["FistOfWarIncAoE"]);
            let (effect, value, source) = if q.flag(None, "Condition:WarcryMaxHit") {
                (max_effect, inc_aoe, "Max Fist of War Boosted AoE")
            } else {
                (avg_effect, (inc_aoe / 100.0 * uptime).floor(), "Avg Fist Of War Boosted AoE")
            };
            out.push(("FistOfWarDamageEffect", effect));
            let m = Mod::new(ModName::new("AreaOfEffect"), ModType::Inc, value);
            new.push(m.with_source(source));
            let p = &env.player;
            let theoretical = p.out("TheoreticalOffensiveWarcryEffect") * avg_effect;
            let theoretical_max = p.out("TheoreticalMaxOffensiveWarcryEffect") * max_effect;
            global.push(("TheoreticalOffensiveWarcryEffect", theoretical));
            global.push(("TheoreticalMaxOffensiveWarcryEffect", theoretical_max));
        }
    }
    if let Some(d) = dps_divisor {
        let m = data_num(&skill.skill_data, Key::DpsMultiplier).unwrap_or(1.0) / d;
        skill.skill_data.insert(Key::DpsMultiplier, DataValue::Number(m));
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
    for (k, v) in global {
        env.player.set(k, v);
    }
    if !new.is_empty() {
        skill.mods.add_list(new);
        recalculate_area(env, skill);
    }
}

/// Whether the damage type at `i` in [`DAMAGE_TYPES`] is elemental.
pub(super) fn is_elemental(i: usize) -> bool {
    matches!(DAMAGE_TYPES[i], "Lightning" | "Cold" | "Fire")
}

/// `SkillQ::sum` over owned names.
pub(super) fn sum_of(q: &SkillQ<'_>, ty: ModType, cfg: Option<&ModCfg>, list: &[String]) -> f64 {
    let list: Vec<&str> = list.iter().map(String::as_str).collect();
    q.sum(ty, cfg, &list)
}

/// A config tab value that is set and not `false` (Lua's truth test on `env.configInput[k]`).
pub(super) fn config_true(env: &Env<'_>, name: &str) -> bool {
    !matches!(env.config_input.get(name), None | Some(ConfigValue::Bool(false)))
}

/// One damage type's row of PoB's conversion table.
#[derive(Debug, Clone, Copy)]
pub(super) struct Conversion {
    /// The share of this type's damage that each later type gets, converted plus gained.
    pub(super) to: [f64; 5],
    /// The share this type keeps.
    pub(super) mult: f64,
}

/// PoB's `buildConversionTable`: how much of each damage type converts to, or is gained as,
/// each later type. Skill conversions come first; other conversions scale down to fit in
/// what is left of 100%.
pub(super) fn conversion_table(q: &SkillQ<'_>, cfg: &ModCfg) -> [Conversion; 5] {
    let mut table = [Conversion { to: [0.0; 5], mult: 1.0 }; 5];
    let c = Some(cfg);
    for i in 0..4 {
        let ty = DAMAGE_TYPES[i];
        let (mut global, mut skill, mut add) = ([0.0; 5], [0.0; 5], [0.0; 5]);
        let (mut global_total, mut skill_total) = (0.0, 0.0);
        // Every type before Chaos counts as non-chaos here.
        let with_groups = |other: &str, verb: &str| {
            let mut list = vec![format!("{ty}Damage{verb}{other}")];
            if is_elemental(i) {
                list.push(format!("ElementalDamage{verb}{other}"));
            }
            list.push(format!("NonChaosDamage{verb}{other}"));
            list
        };
        for j in i + 1..5 {
            let other = DAMAGE_TYPES[j];
            global[j] = sum_of(q, ModType::Base, c, &with_groups(other, "ConvertTo")).max(0.0);
            global_total += global[j];
            let skill_name = format!("Skill{ty}DamageConvertTo{other}");
            skill[j] = q.sum(ModType::Base, c, &[&skill_name]).max(0.0);
            skill_total += skill[j];
            add[j] = sum_of(q, ModType::Base, c, &with_groups(other, "GainAs")).max(0.0);
        }
        if skill_total > 100.0 {
            // Skill conversions over 100% scale down, and other conversions are dropped.
            let factor = 100.0 / skill_total;
            for j in i + 1..5 {
                skill[j] *= factor;
                global[j] = 0.0;
            }
        } else if global_total + skill_total > 100.0 {
            let factor = (100.0 - skill_total) / global_total;
            for g in global.iter_mut().skip(i + 1) {
                *g *= factor;
            }
        }
        let mut converted = 0.0;
        for j in i + 1..5 {
            // The game keeps each scaled conversion as a whole percent.
            let conversion = round(global[j] + skill[j]);
            table[i].to[j] = (conversion + add[j]) / 100.0;
            converted += conversion;
        }
        table[i].mult = 1.0 - (converted / 100.0).min(1.0);
    }
    table
}

/// Bit flags for damage types (PoB's `dmgTypeFlags`), to pick the damage mods that apply to
/// damage that started as one type and was converted through others.
pub(super) const TYPE_FLAGS: [u8; 5] = [0x01, 0x02, 0x04, 0x08, 0x10];
const ELEMENTAL_FLAGS: u8 = 0x0E;

/// The damage mod names for a set of type flags (PoB's `damageStatsForTypes`).
fn damage_stats_for_types(flags: u8) -> Vec<String> {
    let mut list = vec!["Damage".to_string()];
    // PoB's order: Physical, Lightning, Cold, Fire, Elemental, Chaos.
    for (i, ty) in DAMAGE_TYPES.iter().enumerate().take(4) {
        if flags & TYPE_FLAGS[i] != 0 {
            list.push(format!("{ty}Damage"));
        }
    }
    if flags & ELEMENTAL_FLAGS != 0 {
        list.push("ElementalDamage".into());
    }
    if flags & TYPE_FLAGS[4] != 0 {
        list.push("ChaosDamage".into());
    }
    list
}

/// PoB's `calcDamage`: one type's min and max hit damage, with what earlier types convert into
/// it. Converted paths stay fractional until they reach their final type, which is rounded.
pub(super) fn calc_damage(
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    base: &[(f64, f64); 5],
    conversion: &[Conversion; 5],
    i: usize,
    type_flags: u8,
    converted: bool,
) -> (f64, f64) {
    let type_flags = type_flags | TYPE_FLAGS[i];
    let (mut add_min, mut add_max) = (0.0, 0.0);
    // Damage only converts from types earlier in the sequence.
    for other in 0..i {
        let mult = conversion[other].to[i];
        if mult > 0.0 {
            let (min, max) = calc_damage(q, cfg, base, conversion, other, type_flags, true);
            add_min += min * mult;
            add_max += max * mult;
        }
    }
    let (base_min, base_max) = base[i];
    if base_min == 0.0 && base_max == 0.0 {
        // No base damage of this type, so its mods don't matter.
        return if converted { (add_min, add_max) } else { (round(add_min), round(add_max)) };
    }
    let c = Some(cfg);
    let ty = DAMAGE_TYPES[i];
    let stats = damage_stats_for_types(type_flags);
    let stats: Vec<&str> = stats.iter().map(String::as_str).collect();
    let inc = 1.0 + q.sum(ModType::Inc, c, &stats) / 100.0;
    let more = q.more(c, &stats);
    let generic_more_min = q.more(c, &["MinDamage"]);
    let generic_more_max = q.more(c, &["MaxDamage"]);
    let (min_name, max_name) = (format!("Min{ty}Damage"), format!("Max{ty}Damage"));
    let more_min = q.more(c, &[&min_name]);
    let more_max = q.more(c, &[&max_name]);
    let inc_min = 1.0 + q.sum(ModType::Inc, c, &[&min_name]) / 100.0;
    let inc_max = 1.0 + q.sum(ModType::Inc, c, &[&max_name]) / 100.0;
    let min = ((base_min * inc * more) * generic_more_min + add_min) * more_min * inc_min;
    let max = ((base_max * inc * more) * generic_more_max + add_max) * more_max * inc_max;
    if converted { (min, max) } else { (round(min), round(max)) }
}

/// Crit chance for one pass: base chance from the weapon or skill, increased and more, capped,
/// then luck, Bifurcate, guaranteed crits every few uses and the chance to hit.
fn crit_chance(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass) {
    let target = pass.target;
    let mut out: Vec<(&str, f64)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let scfg = Some(&skill.cfg);
        let effective = env.mode_effective;
        let no_crits = [
            ("PreEffectiveCritChance", 0.0),
            ("CritChance", 0.0),
            ("CritMultiplier", 0.0),
            ("BonusCritDotMultiplier", 0.0),
            ("CritEffect", 1.0),
        ];
        if q.flag(cfg, "NeverCrit") {
            out.extend(no_crits);
        } else if q.flag(cfg, "SpellSkillsCannotDealCriticalStrikesExceptOnFinalRepeat") {
            let repeats = pget(env, target, "Repeats").unwrap_or(1.0);
            if repeats == 1.0 {
                out.extend(no_crits);
            } else if q.flag(cfg, "SpellSkillsAlwaysDealCriticalStrikesOnFinalRepeat") {
                let chance = match config_str(env, "repeatMode") {
                    Some("None") => 0.0,
                    Some("AVERAGE") => 100.0 / repeats,
                    _ => 100.0,
                };
                out.push(("PreEffectiveCritChance", chance));
                out.push(("CritChance", chance));
            }
        } else {
            let parent_weapon_crit =
                env.parent_weapon1.as_ref().and_then(|w| w.values.get("CritChance").copied());
            let mut crit_override = q.override_number(cfg, "CritChance");
            // Destructive Link: a minion's crit chance is its parent's main hand's, a player's
            // the party member's (0 without one: the party has no weapon).
            if q.flag(cfg, "MainHandCritIsEqualToParent")
                && let Some(parent) = &env.parent
            {
                let hand = match parent.hands[0].get("CritChance") {
                    Some(OutputValue::Num(n)) => Some(*n),
                    _ => None,
                };
                crit_override = hand.or(parent_weapon_crit);
            } else if q.flag(cfg, "MainHandCritIsEqualToPartyMember")
                && let Some(party) = env.player.party.as_deref()
            {
                crit_override = Some(party.out_in("MainHand", "CritChance").unwrap_or(0.0));
            }
            let mut base_crit =
                crit_override.or_else(|| pass.source.get("CritChance").copied()).unwrap_or(0.0);
            if q.flag(cfg, "BaseCritFromMainHand") {
                let main = env.weapons.weapon_data1.values.get("CritChance");
                base_crit = main.copied().unwrap_or(0.0);
            } else if q.flag(cfg, "AttackCritIsEqualToParentMainHand") {
                base_crit = parent_weapon_crit.unwrap_or(base_crit);
            }
            if crit_override == Some(100.0) {
                out.push(("PreEffectiveCritChance", 100.0));
                out.push(("PreBifurcateCritChance", 100.0));
                out.push(("CritChance", 100.0));
            } else {
                let (mut base, mut inc, mut more) = (0.0, 0.0, 1.0);
                if crit_override.is_none() {
                    base = q.sum(ModType::Base, cfg, &["CritChance"]);
                    inc = q.sum(ModType::Inc, cfg, &["CritChance"]);
                    more = q.more(cfg, &["CritChance"]);
                    if effective {
                        base += enemy.sum(ModType::Base, &["SelfCritChance"]);
                        inc += enemy.sum(ModType::Inc, &["SelfCritChance"]);
                        more *= enemy.more("SelfCritChance");
                    }
                }
                // The game rolls crits as a whole number of hundredths of a percent.
                let mut chance =
                    round((base_crit + base) * (1.0 + inc / 100.0) * more * 100.0) / 100.0;
                let cap = q
                    .override_number(None, "CritChanceCap")
                    .unwrap_or_else(|| q.sum(ModType::Base, cfg, &["CritChanceCap"]));
                chance = chance.min(cap);
                if base_crit + base > 0.0 {
                    chance = chance.max(0.0);
                }
                out.push(("PreEffectiveCritChance", chance));
                let mut rolls: f64 = 0.0;
                if effective && q.flag(cfg, "CritChanceLucky") {
                    rolls += 1.0;
                }
                if q.flag(scfg, "ExtremeLuck") {
                    rolls *= 2.0;
                }
                if rolls != 0.0 {
                    let p = chance / 100.0;
                    chance = if Q::player(env).flag("Unexciting") {
                        // Unexciting rolls three times and keeps the median.
                        (3.0 * p.powi(2) - 2.0 * p.powi(3)) * 100.0
                    } else {
                        (1.0 - (1.0 - p).powf(rolls + 1.0)) * 100.0
                    };
                }
                out.push(("PreBifurcateCritChance", chance));
                if effective && q.flag(cfg, "BifurcateCrit") {
                    chance = (1.0 - (1.0 - chance / 100.0).powi(2)) * 100.0;
                }
                if effective {
                    if q.flag(scfg, "Every3UseCrit") {
                        chance = (2.0 * chance + 100.0) / 3.0;
                    }
                    if q.flag(scfg, "Every5UseCrit") {
                        chance = (4.0 * chance + 100.0) / 5.0;
                    }
                    if q.flag(scfg, "Every6UseCrit") {
                        chance = (5.0 * chance + 100.0) / 6.0;
                    }
                    let accuracy = pget(env, target, "AccuracyHitChance").unwrap_or(0.0);
                    chance = chance * accuracy / 100.0;
                }
                out.push(("CritChance", chance));
            }
        }
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
}

/// Crit multiplier and the combined crit effect for one pass, unless the crit chance step
/// already set them (skills that can't crit).
fn crit_multiplier(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass) {
    let target = pass.target;
    if pget(env, target, "CritEffect").is_none() {
        let mut out: Vec<(&str, f64)> = Vec::new();
        let mut new: Vec<Mod> = Vec::new();
        {
            let q = SkillQ::new(env, &skill.mods);
            let enemy = Q::enemy(env);
            let cfg = Some(&pass.cfg);
            let scfg = Some(&skill.cfg);
            let effective = env.mode_effective;
            let crit_chance = pget(env, target, "CritChance").unwrap_or(0.0);
            let multiplier = if q.flag(cfg, "NoCritMultiplier") {
                1.0
            } else {
                let mut extra = q.sum(ModType::Base, cfg, &["CritMultiplier"]) / 100.0;
                if let Some(o) = q.override_number(scfg, "CritMultiplier") {
                    extra = (o - 100.0) / 100.0;
                }
                if effective {
                    let enemy_inc = 1.0 + enemy.sum(ModType::Inc, &["SelfCritMultiplier"]) / 100.0;
                    extra += enemy.sum(ModType::Base, &["SelfCritMultiplier"]) / 100.0;
                    extra = round_dec(extra * enemy_inc, 2);
                }
                // Bifurcated crits roll twice and add the multiplier for each crit.
                let crit_override = q.override_number(cfg, "CritChance");
                let pre_bifurcate = pget(env, target, "PreBifurcateCritChance");
                if let Some(pre) = pre_bifurcate
                    && effective
                    && q.flag(cfg, "BifurcateCrit")
                    && crit_override != Some(100.0)
                {
                    let mut double_chance = pre.powi(2) / 100.0;
                    // Guaranteed crits don't roll, so they can't bifurcate.
                    let mut use_chance = 1.0;
                    if q.flag(scfg, "Every3UseCrit") {
                        use_chance = use_chance * 2.0 / 3.0;
                    }
                    if q.flag(scfg, "Every5UseCrit") {
                        use_chance = use_chance * 4.0 / 5.0;
                    }
                    if q.flag(scfg, "Every6UseCrit") {
                        use_chance = use_chance * 5.0 / 6.0;
                    }
                    double_chance *= use_chance;
                    let conditional =
                        if crit_chance > 0.0 { double_chance / crit_chance } else { 0.0 };
                    out.push(("CritBifurcates", 1.0 + conditional));
                    extra += conditional * extra;
                    // Only shown in PoB's breakdowns; it changes nothing.
                    let m = Mod::new(
                        ModName::new("CritMultiplier"),
                        ModType::More,
                        floor_dec(conditional * 100.0, 2),
                    );
                    new.push(
                        m.with_source("Bifurcated Crit Damage Bonus").with_flags(ModFlags::Hit),
                    );
                }
                1.0 + extra.max(0.0)
            };
            let p = crit_chance / 100.0;
            out.push(("CritMultiplier", multiplier));
            out.push(("CritEffect", 1.0 - p + p * multiplier));
            let applies = q.sum(ModType::Base, cfg, &["CritMultiplierAppliesToDegen"]);
            let bonus = (q.sum(ModType::Base, cfg, &["CritMultiplier"]) - 50.0) * applies / 10000.0;
            out.push(("BonusCritDotMultiplier", bonus));
        }
        for (k, v) in out {
            pset(env, target, k, v);
        }
        skill.mods.add_list(new);
    }
    if pget(env, target, "CritChance") != Some(0.0) {
        skill.mods.conditions.insert(Var::new("CritInPast8Sec"), true);
    }
}

/// Double and triple damage, culling and the reservation DPS multiplier. Returns the pass's
/// hit rate (hits per second that land), which leech and culling use.
fn scaled_damage(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass) -> f64 {
    let target = pass.target;
    let mut out: Vec<(&str, f64)> = Vec::new();
    let mut global: Vec<(&str, f64)> = Vec::new();
    let hit_rate;
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let p = &env.player;
        let crit = pget(env, target, "CritChance").unwrap_or(0.0);
        let enemy_sum = |name: &str| {
            if env.mode_effective {
                enemy.q().sum(ModType::Base, cfg, &names(&[name]))
            } else {
                0.0
            }
        };
        let triple_on_crit = q.sum(ModType::Base, cfg, &["TripleDamageChanceOnCrit"]).min(100.0);
        // PoB writes `Sum(...) or 0 + (enemy chance) + (chance on crit)`: Lua reads that as
        // `Sum(...) or (...)`, and a sum is never nil, so the rest is dropped (see
        // docs/upstream-quirks.md, Q43).
        let triple = q.sum(ModType::Base, cfg, &["TripleDamageChance"]).min(100.0);
        let triple_effect = 2.0 * triple / 100.0;
        let double_on_crit = q.sum(ModType::Base, cfg, &["DoubleDamageChanceOnCrit"]).min(100.0);
        let mut double = (q.sum(ModType::Base, cfg, &["DoubleDamageChance"])
            + enemy_sum("SelfDoubleDamageChance")
            + double_on_crit * crit / 100.0)
            .min(100.0);
        if let Some(ratio) = p.get("IntimidatingUpTimeRatio") {
            double = if q.flag(None, "Condition:WarcryMaxHit") {
                100.0
            } else {
                (double + ratio).min(100.0)
            };
        }
        // Triple damage wins when both happen.
        if triple > 0.0 {
            double = (double - triple * double / 100.0).max(0.0);
        }
        let double_effect = double / 100.0;
        out.extend([
            ("TripleDamageChanceOnCrit", triple_on_crit),
            ("TripleDamageChance", triple),
            ("TripleDamageEffect", triple_effect),
            ("DoubleDamageChanceOnCrit", double_on_crit),
            ("DoubleDamageChance", double),
            ("DoubleDamageEffect", double_effect),
            ("ScaledDamageEffect", 1.0 + double_effect + triple_effect),
        ]);
        let hit_chance = pget(env, target, "HitChance").unwrap_or(0.0);
        let speed = p.get("HitSpeed").unwrap_or_else(|| p.out("Speed"));
        let dps_mult = data_num(&skill.skill_data, Key::DpsMultiplier).unwrap_or(1.0);
        hit_rate = hit_chance / 100.0 * speed * dps_mult;
        let mut critical_cull = q.max(cfg, "CriticalCullPercent").unwrap_or(0.0);
        if critical_cull > 0.0 {
            let chance = 1.0 - (1.0 - crit / 100.0).powf(hit_rate);
            critical_cull = critical_cull.min(critical_cull * chance);
        }
        let regular_cull = q.max(cfg, "CullPercent").unwrap_or(0.0);
        let cull = critical_cull.max(regular_cull);
        global.push(("CullPercent", cull));
        global.push(("CullMultiplier", 100.0 / (100.0 - cull)));
        let reserved = enemy.sum(ModType::Base, &["LifeReservationPercent"]);
        global.push(("ReservationDpsMultiplier", 100.0 / (100.0 - reserved)));
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
    for (k, v) in global {
        env.player.set(k, v);
    }
    hit_rate
}

/// Cryogenesis: all added damage becomes lightning or cold. The mods are converted before the
/// hits are worked out (Elemental Hit's own added damage is left alone).
fn added_damage_redirection(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass) {
    let mut converted: Vec<(String, Mod)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&pass.cfg);
        let redirect = if q.flag(cfg, "AllAddedDamageAsLightning") {
            "Lightning"
        } else if q.flag(cfg, "AllAddedDamageAsCold") {
            "Cold"
        } else {
            return;
        };
        for ty in DAMAGE_TYPES.iter().filter(|t| **t != redirect) {
            for end in ["Min", "Max"] {
                let name = format!("{ty}{end}");
                for row in q.tabulate(ModType::Base, cfg, &name) {
                    let m = row.m;
                    if m.source.to_string().contains("ElementalHit") {
                        continue;
                    }
                    // PoB also tags the new mod `{ type = "Cryogenesis Added Damage" }` for its
                    // breakdowns; mod evaluation ignores that tag, so it is left out.
                    let mut new = Mod::new(
                        ModName::new(&format!("{redirect}{end}")),
                        ModType::Base,
                        m.value.clone(),
                    )
                    .with_flags(m.flags)
                    .with_keyword_flags(m.keyword_flags);
                    new.source = m.source.clone();
                    new.tags = m.tags.clone();
                    converted.push((name.clone(), new));
                }
            }
        }
    }
    for (old, m) in converted {
        let mut chain: [&mut dyn ModStorageDyn; 2] = [&mut skill.mods, &mut env.player.mod_db];
        convert_mod_chain(&mut chain, ModName::new(&old), m);
    }
}

/// Base hit damage per type: the weapon's or skill's damage times the base multiplier, plus
/// added damage scaled by damage effectiveness.
fn base_damage(env: &mut Env<'_>, skill: &ActiveSkill<'_>, pass: &Pass) {
    let target = pass.target;
    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let data = &skill.skill_data;
        let level = super::granted_effect_level(skill);
        let base_multiplier = level
            .and_then(|l| l.base_multiplier)
            .or_else(|| data_num(data, Key::BaseMultiplier))
            .unwrap_or(1.0);
        let effectiveness = level
            .and_then(|l| l.damage_effectiveness)
            .or_else(|| data_num(data, Key::DamageEffectiveness))
            .unwrap_or(1.0);
        let source = |k: &str| pass.source.get(k).copied().unwrap_or(0.0);
        for ty in DAMAGE_TYPES {
            let mut bases = [0.0; 2];
            for (i, end) in ["Min", "Max"].iter().enumerate() {
                let name = format!("{ty}{end}");
                let added = q.sum(ModType::Base, cfg, &[&name])
                    + enemy.q().sum(ModType::Base, cfg, &names(&[&format!("Self{name}")]));
                let added_mult = q.modv(cfg, &[&format!("Added{ty}Damage"), "AddedDamage"]);
                let weapon = source(&name) + source(&format!("{ty}Bonus{end}"));
                bases[i] = weapon * base_multiplier + added * effectiveness * added_mult;
            }
            out.push((format!("{ty}MinBase"), bases[0]));
            out.push((format!("{ty}MaxBase"), bases[1]));
        }
    }
    for (k, v) in out {
        pset(env, target, &k, v);
    }
}

/// What the hit loop adds up for the steps after it.
struct HitTotals {
    hit_min: f64,
    hit_max: f64,
    hit_avg: f64,
    crit_avg: f64,
    /// With Ghost Reaver, the life leech that goes to energy shield instead.
    ghost_reaver_life_leech: Option<f64>,
}

/// PoB's `calcResistForType`: the enemy's resistance to a type, read with `cfg`, capped at its
/// maximum.
pub(super) fn resist_for_type(
    env: &Env<'_>,
    ty: &str,
    cfg: Option<&ModCfg>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let enemy = Q::enemy(env);
    let name = format!("{ty}Resist");
    let max = enemy_max_resist(env, ty, tables);
    let resist = enemy.q().override_number(cfg, &names(&[&name])).unwrap_or_else(|| {
        let flag = format!("Enemy{ty}ResistEqualToYours");
        if Q::player(env).flag(&flag) {
            env.player.out(&name)
        } else if env.party.flag(&flag) {
            // A party member's "enemies' resistance equal to yours" gives theirs.
            env.party.out(&name).unwrap_or(0.0)
        } else {
            let elemental = matches!(ty, "Lightning" | "Cold" | "Fire");
            let list: Vec<&str> =
                if elemental { vec![&name, "ElementalResist"] } else { vec![&name] };
            let list = names(&list);
            let q = enemy.q();
            let modv = (1.0 + q.sum(ModType::Inc, cfg, &list) / 100.0) * q.more(cfg, &list);
            q.sum(ModType::Base, cfg, &list) * modv.max(0.0)
        }
    });
    resist.min(max).max(misc(tables, "ResistFloor"))
}

/// PoB's `calcEnemyMaxResist`: the enemy's maximum resistance from the config tab.
pub(super) fn enemy_max_resist(env: &Env<'_>, ty: &str, tables: &BTreeMap<String, Value>) -> f64 {
    let default = misc(tables, "EnemyMaxResist");
    if Q::enemy(env).flag("DoNotChangeMaxResFromConfig") {
        return default;
    }
    let config = crate::defence::config_number(env, &format!("enemy{ty}Resist"));
    config.unwrap_or(default).max(default).min(misc(tables, "MaxResistCap"))
}

/// Hit damage per type for one pass, as a crit (first) and as a non-crit (second): damage with
/// conversions and the crit multiplier, luck, the enemy's resistances, armour and damage
/// taken, and leech from each hit.
fn hit_damage(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    pass: &mut Pass,
    conversion: &[Conversion; 5],
    can_deal: [bool; 5],
    tables: &BTreeMap<String, Value>,
) -> HitTotals {
    let target = pass.target;
    let num = |env: &Env<'_>, k: &str| pget(env, target, k).unwrap_or(0.0);
    let base: [(f64, f64); 5] =
        DAMAGE_TYPES.map(|t| (num(env, &format!("{t}MinBase")), num(env, &format!("{t}MaxBase"))));
    let crit_chance = num(env, "CritChance");
    let crit_multiplier = num(env, "CritMultiplier");
    let scaled = num(env, "ScaledDamageEffect");
    let ruthless = num(env, "RuthlessBlowHitEffect");
    let fist = num(env, "FistOfWarDamageEffect");
    let is_hit = skill.flags.contains(SkillFlag::Hit);
    let f = |n: SkillFlag| skill.flags.contains(n);
    let indirect = f(SkillFlag::Trap) || f(SkillFlag::Mine) || f(SkillFlag::Totem);
    let mut totals = HitTotals {
        hit_min: 0.0,
        hit_max: 0.0,
        hit_avg: 0.0,
        crit_avg: 0.0,
        ghost_reaver_life_leech: None,
    };
    let mut out: Vec<(String, f64)> = Vec::new();
    let (mut life_leech, mut es_leech, mut mana_leech, mut ghost_life) = (0.0, 0.0, 0.0, 0.0);
    let mut impale = 0.0;
    let ghost_reaver = SkillQ::new(env, &skill.mods).flag(None, "GhostReaver");
    for crit in [true, false] {
        pass.cfg.skill_cond.insert(Var::new("CriticalStrike"), crit);
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let player = Q::player(env);
        let cfg = &pass.cfg;
        let c = Some(cfg);
        let scfg = Some(&skill.cfg);
        let p = &env.player;
        let flag_any = |list: &[&str]| q.q().flag(c, &names(list));
        let no_life = flag_any(&["CannotLeechLife"])
            || enemy.flag("CannotLeechLifeFromSelf")
            || q.flag(c, "CannotGainLife");
        let no_es = flag_any(&["CannotLeechEnergyShield"])
            || enemy.flag("CannotLeechEnergyShieldFromSelf")
            || q.flag(c, "CannotGainEnergyShield");
        let no_mana = flag_any(&["CannotLeechMana"])
            || enemy.flag("CannotLeechManaFromSelf")
            || q.flag(c, "CannotGainMana");
        let (mut life_total, mut es_total, mut mana_total) = (0.0, 0.0, 0.0);
        let warcry_max_hit = q.flag(None, "Condition:WarcryMaxHit");
        let warcry = if warcry_max_hit {
            p.out("MaxOffensiveWarcryEffect")
        } else {
            p.out("OffensiveWarcryEffect")
        };
        for (i, ty) in DAMAGE_TYPES.iter().enumerate() {
            let ele = is_elemental(i);
            let (mut min, mut max, mut avg) = (0.0, 0.0, 0.0);
            if is_hit && can_deal[i] {
                (min, max) = calc_damage(&q, cfg, &base, conversion, i, 0, false);
                let all_mult = conversion[i].mult * scaled * ruthless * fist * warcry;
                out.push(("allMult".into(), all_mult));
                let all_mult = if crit { all_mult * crit_multiplier } else { all_mult };
                min *= all_mult;
                max *= all_mult;
                let lucky = q.flag(scfg, "LuckyHits")
                    || (!crit && *ty == "Lightning" && q.flag(scfg, "LightningNoCritLucky"))
                    || (crit && q.flag(scfg, "CritLucky"))
                    || (*ty == "Lightning" && player.flag("LightningLuckHits"))
                    || (*ty == "Chaos" && player.flag("ChaosLuckyHits"))
                    || (*ty == "Fire" && player.flag("FireLuckyHits"))
                    || (*ty == "Cold" && player.flag("ColdLuckyHits"))
                    || (ele && q.flag(scfg, "ElementalLuckHits"));
                let mut lucky_chance = if lucky {
                    1.0
                } else {
                    q.sum(ModType::Base, scfg, &["LuckyHitsChance"]).min(100.0) / 100.0
                };
                if q.flag(scfg, "UnluckyHits") {
                    lucky_chance -= 1.0;
                }
                let mut rolls = lucky_chance;
                // Extra rolls when lucky, apart from the chance (partly lucky hits average).
                let mut luck_rolls = 1.0;
                if q.flag(scfg, "ExtremeLuck") {
                    rolls *= 2.0;
                    luck_rolls = 2.0;
                }
                if q.flag(scfg, "Unexciting") {
                    rolls = 0.0;
                    luck_rolls = 0.0;
                }
                out.push(("DamageRolls".into(), rolls));
                if crit {
                    out.push(("CritDamageRolls".into(), rolls));
                }
                luck_rolls += 2.0;
                let not_lucky = (min + max) / 2.0;
                let lucky_avg = (min + (luck_rolls - 1.0) * max) / luck_rolls;
                let unlucky_avg = ((luck_rolls - 1.0) * min + max) / luck_rolls;
                avg = if lucky_chance >= 0.0 {
                    not_lucky * (1.0 - lucky_chance) + lucky_avg * lucky_chance
                } else {
                    not_lucky * (1.0 - lucky_chance.abs()) + unlucky_avg * lucky_chance.abs()
                };
                if (min != 0.0 || max != 0.0) && env.mode_effective {
                    let portion =
                        if crit { crit_chance / 100.0 } else { 1.0 - crit_chance / 100.0 };
                    if *ty == "Physical" {
                        // Physical damage before armour, for impale.
                        impale += avg * portion;
                    }
                    let eff_mult = enemy_mitigation(env, &q, cfg, skill, i, avg, tables);
                    min *= eff_mult;
                    max *= eff_mult;
                    avg *= eff_mult;
                    // PoB writes `<type>EffMult` only in its Calcs tab's calculation.
                    if env.mode == crate::env::CalcMode::Calcs {
                        out.push((format!("{ty}EffMult"), eff_mult));
                    }
                }
                // Leech from this type.
                let enemy_self =
                    |name: &str| enemy.q().sum(ModType::Base, c, &names(&[name])) / 100.0;
                let with_ele = |list: &mut Vec<String>, name: &str| {
                    if ele {
                        list.push(name.into());
                    }
                };
                let (mut life, mut es, mut mana) = (0.0, 0.0, 0.0);
                if indirect {
                    life = q.sum(ModType::Base, c, &["DamageLifeLeechToPlayer"]);
                } else {
                    if q.flag(None, "LifeLeechBasedOnChaosDamage") {
                        if *ty == "Chaos" {
                            let list = [
                                "DamageLeech",
                                "DamageLifeLeech",
                                "PhysicalDamageLifeLeech",
                                "LightningDamageLifeLeech",
                                "ColdDamageLifeLeech",
                                "FireDamageLifeLeech",
                                "ChaosDamageLifeLeech",
                                "ElementalDamageLifeLeech",
                            ];
                            life =
                                q.sum(ModType::Base, c, &list) + enemy_self("SelfDamageLifeLeech");
                        }
                    } else {
                        let mut list = vec![
                            "DamageLeech".to_string(),
                            "DamageLifeLeech".into(),
                            format!("{ty}DamageLifeLeech"),
                        ];
                        with_ele(&mut list, "ElementalDamageLifeLeech");
                        life =
                            sum_of(&q, ModType::Base, c, &list) + enemy_self("SelfDamageLifeLeech");
                    }
                    let mut list = vec![
                        "DamageEnergyShieldLeech".to_string(),
                        format!("{ty}DamageEnergyShieldLeech"),
                    ];
                    with_ele(&mut list, "ElementalDamageEnergyShieldLeech");
                    es = sum_of(&q, ModType::Base, c, &list)
                        + enemy_self("SelfDamageEnergyShieldLeech");
                    let mut list = vec![
                        "DamageLeech".to_string(),
                        "DamageManaLeech".into(),
                        format!("{ty}DamageManaLeech"),
                    ];
                    with_ele(&mut list, "ElementalDamageManaLeech");
                    mana = sum_of(&q, ModType::Base, c, &list) + enemy_self("SelfDamageManaLeech");
                }
                if life > 0.0 && !no_life {
                    life_total += avg * life / 100.0;
                }
                if mana > 0.0 && !no_mana {
                    mana_total += avg * mana / 100.0;
                }
                if es > 0.0 && !no_es {
                    es_total += avg * es / 100.0;
                }
            }
            if crit {
                // PoB also adds up crit min and max, but nothing reads them.
                out.push((format!("{ty}CritAverage"), avg));
                totals.crit_avg += avg;
            } else {
                // PoB writes `<type>Min`/`<type>Max` only in its Calcs tab's calculation.
                if env.mode == crate::env::CalcMode::Calcs {
                    out.push((format!("{ty}Min"), min));
                    out.push((format!("{ty}Max"), max));
                }
                out.push((format!("{ty}HitAverage"), avg));
                totals.hit_avg += avg;
                totals.hit_min += min;
                totals.hit_max += max;
            }
        }
        let data = &skill.skill_data;
        if let Some(per_use) = data_num(data, Key::LifeLeechPerUse)
            && !no_life
        {
            life_total += per_use;
        }
        if let Some(per_use) = data_num(data, Key::ManaLeechPerUse) {
            mana_total += per_use;
        }
        // Leech caps per instance.
        let max_es_instance = p.out("MaxEnergyShieldLeechInstance");
        life_total = life_total.min(if ghost_reaver {
            max_es_instance
        } else {
            p.out("MaxLifeLeechInstance")
        });
        es_total = es_total.min(max_es_instance);
        mana_total = mana_total.min(p.out("MaxManaLeechInstance"));
        if ghost_reaver && no_es {
            life_total = 0.0;
        }
        let portion = if crit { crit_chance / 100.0 } else { 1.0 - crit_chance / 100.0 };
        if ghost_reaver {
            ghost_life += life_total * portion;
        } else {
            life_leech += life_total * portion;
        }
        es_leech += es_total * portion;
        mana_leech += mana_total * portion;
    }
    totals.ghost_reaver_life_leech = ghost_reaver.then_some(ghost_life);
    out.push(("LifeLeech".into(), life_leech));
    out.push(("EnergyShieldLeech".into(), es_leech));
    out.push(("ManaLeech".into(), mana_leech));
    out.push(("impaleStoredHitAvg".into(), impale));
    out.push(("TotalMin".into(), totals.hit_min));
    out.push(("TotalMax".into(), totals.hit_max));
    for (k, v) in out {
        pset(env, target, &k, v);
    }
    totals
}

/// The multiplier the enemy applies to one type of a hit: damage taken, then armour and
/// physical damage reduction for physical damage, or resistance minus penetration for the
/// others (with resistance inversion and "uses the lowest resistance" mods).
fn enemy_mitigation(
    env: &Env<'_>,
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    skill: &ActiveSkill<'_>,
    i: usize,
    avg: f64,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let ty = DAMAGE_TYPES[i];
    let ele = is_elemental(i);
    let c = Some(cfg);
    let enemy = Q::enemy(env);
    let enemy_sum = |ty: ModType, list: &[&str]| enemy.q().sum(ty, c, &names(list));
    let taken_names = ["DamageTaken", &format!("{ty}DamageTaken")];
    let mut taken_inc = enemy_sum(ModType::Inc, &taken_names);
    let taken_more = enemy.q().more(c, &names(&taken_names));
    let (mut resist, mut pen) = (0.0, 0.0);
    let mut source_res = ty;
    // How much of a type's resistance applies: none when it is ignored, else less by the
    // chance to ignore it.
    let use_this_resist = |t: &str| {
        let t_ele = matches!(t, "Lightning" | "Cold" | "Fire");
        let mut ignore = vec![format!("Ignore{t}Resistance")];
        let mut chance = vec![format!("ChanceToIgnore{t}Resistance")];
        if t_ele {
            ignore.push("IgnoreElementalResistances".into());
            chance.push("ChanceToIgnoreElementalResistances".into());
        }
        let ignore: Vec<&str> = ignore.iter().map(String::as_str).collect();
        if q.q().flag(c, &names(&ignore)) || enemy.flag(&format!("SelfIgnore{t}Resistance")) {
            return 0.0;
        }
        let chance = sum_of(q, ModType::Base, c, &chance).clamp(0.0, 100.0);
        1.0 - chance / 100.0
    };
    if ty == "Physical" {
        let armour = enemy.val("Armour").max(0.0);
        let dealt = avg * q.more(c, &["CalcArmourAsThoughDealing"]);
        let armour_reduction = crate::estimates::armour_reduction_f(armour, dealt);
        let mut ignore_chance =
            q.sum(ModType::Base, c, &["ChanceToIgnoreEnemyPhysicalDamageReduction"]).min(100.0);
        if ignore_chance > 0.0 && ignore_chance < 100.0 {
            match config_str(env, "ChanceToIgnoreEnemyPhysicalDamageReductionMode") {
                Some("MAX") => ignore_chance = 100.0,
                Some("MIN") => ignore_chance = 0.0,
                _ => {}
            }
        }
        if !(q.flag(c, "IgnoreEnemyPhysicalDamageReduction") || ignore_chance >= 100.0) {
            resist = (enemy.sum(ModType::Base, &["PhysicalDamageReduction"])
                + q.sum(ModType::Base, c, &["EnemyPhysicalDamageReduction"])
                + armour_reduction)
                .max(0.0)
                .min(misc(tables, "EnemyPhysicalDamageReductionCap"));
            if resist > 0.0 {
                let partial =
                    q.sum(ModType::Base, None, &["PartialIgnoreEnemyPhysicalDamageReduction"]);
                resist *= 1.0 - (partial / 100.0 + ignore_chance / 100.0);
            }
        }
    } else {
        // PoB passes `dotCfg` here, which is not defined yet at this point of its code, so
        // the resistance is read with no config (see docs/upstream-quirks.md, Q44).
        resist = resist_for_type(env, ty, None, tables);
        let chaos_uses = q.flag(c, "ChaosDamageUsesLowestResistance")
            || q.flag(c, "ChaosDamageUsesHighestResistance");
        let penetration = |t: &str| {
            if matches!(t, "Lightning" | "Cold" | "Fire") {
                q.sum(ModType::Base, c, &[&format!("{t}Penetration"), "ElementalPenetration"])
            } else {
                q.sum(ModType::Base, c, &["ChaosPenetration"])
            }
        };
        if (chaos_uses && ty == "Chaos")
            || (q.flag(c, "ElementalDamageUsesLowestResistance") && ele)
        {
            let mut used = ty;
            if ele {
                taken_inc += enemy_sum(ModType::Inc, &["ElementalDamageTaken"]);
            }
            // Use the lowest (or highest) resistance of the elements that aren't ignored.
            let highest = q.flag(c, "ChaosDamageUsesHighestResistance");
            for (j, other) in DAMAGE_TYPES.iter().enumerate() {
                if is_elemental(j) && use_this_resist(other) > 0.0 && ty != *other {
                    let current = resist_for_type(env, other, None, tables);
                    if (highest && resist < current) || (!highest && resist > current) {
                        resist = current;
                        used = other;
                    }
                }
            }
            pen = penetration(used);
            source_res = used;
        } else if ele {
            pen = penetration(ty);
            taken_inc += enemy_sum(ModType::Inc, &["ElementalDamageTaken"]);
        } else if ty == "Chaos" {
            pen = penetration(ty);
        }
    }
    // A chance to invert the enemy's resistance for this hit.
    let clamp01 = |x: f64| x.clamp(0.0, 1.0);
    let invert = if ele {
        let list = ["HitsInvertEleResChance", &format!("HitsInvert{ty}ResChance")];
        clamp01(q.sum(ModType::Chance, c, &list))
    } else if ty == "Chaos" {
        clamp01(q.sum(ModType::Chance, c, &["HitsInvertChaosResChance"]))
    } else {
        0.0
    };
    // An inverted negative resistance is still capped by the enemy's maximum resistance.
    let inverted = if invert > 0.0 {
        (-resist).min(enemy_max_resist(env, source_res, tables))
    } else {
        -resist
    };
    let f = |n: SkillFlag| skill.flags.contains(n);
    if f(SkillFlag::Projectile) {
        taken_inc += enemy.sum(ModType::Inc, &["ProjectileDamageTaken"]);
    }
    if f(SkillFlag::Projectile) && f(SkillFlag::Attack) {
        taken_inc += enemy.sum(ModType::Inc, &["ProjectileAttackDamageTaken"]);
    }
    if f(SkillFlag::Trap) || f(SkillFlag::Mine) {
        taken_inc += enemy.sum(ModType::Inc, &["TrapMineDamageTaken"]);
    }
    let mut eff_mult = (1.0 + taken_inc / 100.0) * taken_more;
    let use_res_chance = use_this_resist(ty);
    if ele && q.flag(c, "CannotElePenIgnore") {
        let effective =
            if invert > 0.0 { resist * (1.0 - invert) + inverted * invert } else { resist };
        eff_mult *= 1.0 - effective / 100.0;
    } else if use_res_chance > 0.0 {
        let effective = if invert > 0.0 {
            ((resist - pen) * (1.0 - invert) + (inverted - pen) * invert) * use_res_chance
        } else {
            (resist - pen) * use_res_chance
        };
        eff_mult *= 1.0 - effective / 100.0;
    }
    eff_mult
}

/// After the hit loop: hit-type conditions, leech instances, gain on hit and kill, the
/// enemy's regeneration, and average damage and DPS.
fn after_hit_damage(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    pass: &Pass,
    totals: &HitTotals,
    hit_rate: f64,
    quantity: f64,
    tables: &BTreeMap<String, Value>,
) {
    let target = pass.target;
    let num = |env: &Env<'_>, k: &str| pget(env, target, k).unwrap_or(0.0);
    let hit_avg = |env: &Env<'_>, i: usize| num(env, &format!("{}HitAverage", DAMAGE_TYPES[i]));
    // Elemental Equilibrium marks which elements hit the enemy.
    let equilibrium = SkillQ::new(env, &skill.mods).flag(Some(&skill.cfg), "ElementalEquilibrium");
    let (lightning, cold, fire) = (hit_avg(env, 1), hit_avg(env, 2), hit_avg(env, 3));
    if equilibrium && !config_true(env, "EEIgnoreHitDamage") && fire + cold + lightning > 0.0 {
        let conditions = &mut env.enemy.mod_db.conditions;
        conditions.insert(Var::new("HitByFireDamage"), fire > 0.0);
        conditions.insert(Var::new("HitByColdDamage"), cold > 0.0);
        conditions.insert(Var::new("HitByLightningDamage"), lightning > 0.0);
    }
    // Which types the hit has, and the highest one.
    let mut new = Vec::new();
    let mut highest = 0;
    for (i, ty) in DAMAGE_TYPES.iter().enumerate() {
        if hit_avg(env, i) > 0.0 {
            let name = format!("Condition:{ty}HasDamage");
            new.push(Mod::new(ModName::new(&name), ModType::Flag, true).with_source("Config"));
            if hit_avg(env, i) > hit_avg(env, highest) {
                highest = i;
            }
        }
    }
    skill.mods.add_list(new);
    if !SkillQ::new(env, &skill.mods).flag(None, "IsHighestDamageTypeOVERRIDE") {
        let name = format!("Condition:{}IsHighestDamageType", DAMAGE_TYPES[highest]);
        skill
            .mods
            .add_mod(Mod::new(ModName::new(&name), ModType::Flag, true).with_source("Config"));
    }

    let mut out: Vec<(&str, f64)> = Vec::new();
    let mut global: Vec<(&str, f64)> = Vec::new();
    let show_burst;
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let p = &env.player;
        let leech_rate_base = misc(tables, "LeechRateBase");
        // How long leech lasts, and how many instances run at once.
        let leech_instances = |amount: f64, total: f64| {
            if total == 0.0 {
                return (0.0, 0.0);
            }
            let duration = amount / total / leech_rate_base;
            (duration, duration * hit_rate)
        };
        let instant = |name: &str| q.sum(ModType::Base, cfg, &[name]).clamp(0.0, 100.0) / 100.0;
        let mut life = num(env, "LifeLeech");
        let mut es = num(env, "EnergyShieldLeech");
        let mut mana = num(env, "ManaLeech");
        let (mut life_instant, mut es_instant, mut mana_instant) = (0.0, 0.0, 0.0);
        let life_proportion = instant("InstantLifeLeech");
        if life_proportion > 0.0 {
            life_instant = life * life_proportion;
            life *= 1.0 - life_proportion;
        }
        if let Some(ghost) = totals.ghost_reaver_life_leech
            && ghost > 0.0
        {
            es += ghost;
            life = 0.0;
            life_instant = 0.0;
        }
        let es_proportion = instant("InstantEnergyShieldLeech");
        if es_proportion > 0.0 {
            es_instant = es * es_proportion;
            es *= 1.0 - es_proportion;
        }
        let mana_proportion = instant("InstantManaLeech");
        if mana_proportion > 0.0 {
            mana_instant = mana * mana_proportion;
            mana *= 1.0 - mana_proportion;
        }
        let (life_duration, life_instances) = leech_instances(life, p.out("Life"));
        let (es_duration, es_instances) = leech_instances(es, p.out("EnergyShield"));
        let (mana_duration, mana_instances) = leech_instances(mana, p.out("Mana"));
        out.extend([
            ("LifeLeech", life),
            ("LifeLeechInstant", life_instant),
            ("LifeLeechInstantProportion", life_proportion),
            ("EnergyShieldLeech", es),
            ("EnergyShieldLeechInstant", es_instant),
            ("EnergyShieldLeechInstantProportion", es_proportion),
            ("ManaLeech", mana),
            ("ManaLeechInstant", mana_instant),
            ("ManaLeechInstantProportion", mana_proportion),
            ("LifeLeechDuration", life_duration),
            ("LifeLeechInstances", life_instances),
            ("LifeLeechInstantRate", life_instant * hit_rate),
            ("EnergyShieldLeechDuration", es_duration),
            ("EnergyShieldLeechInstances", es_instances),
            ("EnergyShieldLeechInstantRate", es_instant * hit_rate),
            ("ManaLeechDuration", mana_duration),
            ("ManaLeechInstances", mana_instances),
            ("ManaLeechInstantRate", mana_instant * hit_rate),
        ]);

        // Gain on hit and on kill (not for traps, mines and totems).
        let f = |n: SkillFlag| skill.flags.contains(n);
        let indirect = f(SkillFlag::Mine) || f(SkillFlag::Trap) || f(SkillFlag::Totem);
        let flag = |name: &str| q.flag(cfg, name);
        let sum = |name: &str| q.sum(ModType::Base, cfg, &[name]);
        let enemy_sum = |name: &str| enemy.q().sum(ModType::Base, cfg, &names(&[name]));
        let no_life = flag("CannotGainLife") || flag("CannotRecoverLifeOutsideLeech");
        let no_es = flag("CannotGainEnergyShield");
        let no_mana = flag("CannotGainMana");
        let gain = |blocked: bool, value: f64| if indirect || blocked { 0.0 } else { value };
        let life_on_hit = gain(no_life, sum("LifeOnHit") + enemy_sum("SelfLifeOnHit"));
        let es_on_hit = gain(no_es, sum("EnergyShieldOnHit") + enemy_sum("SelfEnergyShieldOnHit"));
        let mana_on_hit = gain(no_mana, sum("ManaOnHit") + enemy_sum("SelfManaOnHit"));
        out.extend([
            ("LifeOnHit", life_on_hit),
            ("EnergyShieldOnHit", es_on_hit),
            ("ManaOnHit", mana_on_hit),
            ("LifeOnHitRate", life_on_hit * hit_rate),
            ("EnergyShieldOnHitRate", es_on_hit * hit_rate),
            ("ManaOnHitRate", mana_on_hit * hit_rate),
            ("LifeOnKill", gain(no_life, sum("LifeOnKill").floor())),
            ("EnergyShieldOnKill", gain(no_es, sum("EnergyShieldOnKill").floor())),
            ("ManaOnKill", gain(no_mana, sum("ManaOnKill").floor())),
        ]);
        let enemy_inc = |name: &str| enemy.q().sum(ModType::Inc, cfg, &names(&[name]));
        out.extend([
            ("EnemyLifeRegen", enemy_inc("LifeRegen")),
            ("EnemyManaRegen", enemy_inc("ManaRegen")),
            ("EnemyEnergyShieldRegen", enemy_inc("EnergyShieldRegen")),
        ]);

        // Average damage and DPS.
        let crit = num(env, "CritChance");
        let average_hit = totals.hit_avg * (1.0 - crit / 100.0) + totals.crit_avg * crit / 100.0;
        out.push(("AverageHit", average_hit));
        let mut hit_chance = num(env, "HitChance");
        if f(SkillFlag::MonsterExplode) {
            let life = super::monster_life(env, skill, tables);
            out.push(("AverageHitToMonsterLifePercentage", average_hit / life * 100.0));
            if data_true(&skill.skill_data, Key::HitChanceIsExplodeChance) {
                hit_chance = num(env, "ExplodeChance");
                out.push(("HitChance", hit_chance));
            }
        }
        let average_damage = average_hit * hit_chance / 100.0;
        out.push(("AverageDamage", average_damage));
        let burst_hits = pget(env, target, "AverageBurstHits").unwrap_or(1.0);
        let seal_penalty = q.flag(None, "HasSeals")
            && skill.skill_types.contains(SkillType::CanRapidFire)
            && !q.flag(None, "NoRepeatBonuses");
        let repeat_penalty =
            if seal_penalty { q.modv(Some(&skill.cfg), &["SealRepeatPenalty"]) } else { 1.0 };
        global.push(("AverageBurstHits", burst_hits));
        let burst = average_damage + average_damage * (burst_hits - 1.0) * repeat_penalty;
        global.push(("AverageBurstDamage", burst));
        show_burst = burst_hits > 1.0;
        let speed = p.get("HitSpeed").unwrap_or_else(|| p.out("Speed"));
        let dps_mult = data_num(&skill.skill_data, Key::DpsMultiplier).unwrap_or(1.0);
        out.push(("TotalDPS", average_damage * speed * dps_mult * quantity));
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
    for (k, v) in global {
        env.player.set(k, v);
    }
    env.player.set_bool("ShowBurst", show_burst);
}

/// PvP damage, when the config tab scales damage for PvP.
fn pvp(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    pass: &Pass,
    totals: &HitTotals,
    tables: &BTreeMap<String, Value>,
) {
    let pvp = config_true(env, "PvpScaling");
    // A copy of the flags (`SkillFlags` is `Copy`), so `skill.flags` can change in the loop.
    let flags = skill.flags;
    let f = |n: SkillFlag| flags.contains(n);
    for (flag, on) in [
        (SkillFlag::IsPvP, true),
        (SkillFlag::AttackPvP, f(SkillFlag::Attack)),
        (SkillFlag::NotAttackPvP, !f(SkillFlag::Attack)),
        (SkillFlag::Weapon1AttackPvP, f(SkillFlag::Weapon1Attack)),
        (SkillFlag::Weapon2AttackPvP, f(SkillFlag::Weapon2Attack)),
        (SkillFlag::NotAveragePvP, f(SkillFlag::NotAverage)),
    ] {
        skill.flags.set(flag, pvp && on);
    }
    if !pvp {
        return;
    }
    let f = |n: SkillFlag| skill.flags.contains(n);
    let target = pass.target;
    let num = |k: &str| pget(env, target, k).unwrap_or(0.0);
    let q = SkillQ::new(env, &skill.mods);
    let cfg = Some(&pass.cfg);
    let p = &env.player;
    let speed = p.get("HitSpeed").unwrap_or_else(|| p.out("Speed"));
    let action_speed = p.out("ActionSpeedMod");
    let t = if let Some(value) = crate::defence::config_number(env, "multiplierPvpTvalueOverride") {
        value / 1000.0
    } else {
        let t = if let Some(cooldown) = data_num(&skill.skill_data, Key::Cooldown) {
            cooldown
        } else if f(SkillFlag::Mine) {
            pget(env, target, "MineLayingTime").unwrap_or(1.0) / action_speed
        } else if f(SkillFlag::Trap) {
            pget(env, target, "TrapThrowingTime").unwrap_or(1.0) / action_speed
        } else {
            1.0 / (speed / action_speed) * q.more(cfg, &["PvpTvalueMultiplier"])
        };
        if t > 2147483647.0 { 1.0 } else { t }
    };
    let multiplier = q.more(cfg, &["PvpDamageMultiplier"]);
    let (n1, n2) = (misc(tables, "PvpNonElemental1"), misc(tables, "PvpNonElemental2"));
    let (e1, e2) = (misc(tables, "PvpElemental1"), misc(tables, "PvpElemental2"));
    let non_elemental = (num("PhysicalHitAverage") + num("ChaosHitAverage"))
        / (totals.hit_min + totals.hit_max)
        * 2.0;
    let average_hit = num("AverageHit");
    let portion_non = (average_hit / t / n2).powf(n1) * t * n2 * non_elemental;
    let portion_ele = (average_hit / t / e2).powf(e1) * t * e2 * (1.0 - non_elemental);
    let dps_mult = data_num(&skill.skill_data, Key::DpsMultiplier).unwrap_or(1.0);
    let hit = (portion_non + portion_ele) * multiplier;
    let damage = hit * num("HitChance") / 100.0;
    let dps = damage * speed * dps_mult;
    // PoB turns NaN results into 0.
    let fix = |x: f64| if x.is_nan() { 0.0 } else { x };
    let values =
        [("PvpAverageHit", fix(hit)), ("PvpAverageDamage", fix(damage)), ("PvpTotalDPS", fix(dps))];
    for (k, v) in values {
        pset(env, target, k, v);
    }
}

/// Merges the hands' crit, damage, leech and gain stats after the passes (attacks only).
fn merge_hands(env: &mut Env<'_>, skill: &ActiveSkill<'_>) {
    use super::Combine::{Average, Dps};
    for stat in ["PreEffectiveCritChance", "CritChance", "CritMultiplier"] {
        super::combine_stat(env, skill, stat, Average);
    }
    let dps_stats = [
        "AverageDamage",
        "PvpAverageDamage",
        "TotalDPS",
        "PvpTotalDPS",
        "LifeLeechDuration",
        "LifeLeechInstances",
        "LifeLeechInstant",
        "LifeLeechInstantRate",
        "LifeLeechInstantProportion",
        "EnergyShieldLeechDuration",
        "EnergyShieldLeechInstances",
        "EnergyShieldLeechInstant",
        "EnergyShieldLeechInstantRate",
        "EnergyShieldLeechInstantProportion",
        "ManaLeechDuration",
        "ManaLeechInstances",
        "ManaLeechInstant",
        "ManaLeechInstantRate",
        "ManaLeechInstantProportion",
        "LifeOnHit",
        "LifeOnHitRate",
        "LifeOnKill",
        "EnergyShieldOnHit",
        "EnergyShieldOnHitRate",
        "EnergyShieldOnKill",
        "ManaOnHit",
        "ManaOnHitRate",
        "ManaOnKill",
        "impaleStoredHitAvg",
    ];
    for stat in dps_stats {
        super::combine_stat(env, skill, stat, Dps);
    }
}
