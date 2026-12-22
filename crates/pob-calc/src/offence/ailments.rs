//! Leech rates and ailments: a port of PoB's `calcs.offence` (`CalcOffence.lua`) from
//! "Calculate leech rates" to the secondary effect stats merged after the ailment passes.
//!
//! For each damage pass (one per attacking hand, or one for the skill): Perfect Agony, the
//! chance to inflict each ailment, bleed, poison and ignite damage, non-damaging ailments
//! (chill, freeze, shock, scorch, brittle, sap), knockback, stun and impale. Then the hands are
//! merged for attacks.
//!
//! This is a child module of [`super`] (`offence.rs`), like [`super::damage`], whose helpers
//! (`calc_damage`, `resist_for_type`, ...) it reuses.

use std::collections::BTreeMap;

use pob_mods::{Mod, ModCfg, ModStorage, Tag};
use pob_types::{
    KeywordFlags, ModFlags, ModName, ModType, SkillDataKey as Key, SkillFlag, SkillType, Var,
};
use serde_json::Value;

use super::damage::{
    Conversion, DamageInfo, TYPE_FLAGS, calc_damage, conversion_table, pget, pset, resist_for_type,
};
use super::{
    ActiveSkill, Combine, DAMAGE_TYPES, Pass, PassTarget, SkillQ, combine_stat, config_str,
    data_num, data_true,
};
use crate::env::Env;
use crate::tools::{Q, misc, names, round, round_dec};

/// PoB's `data.ailmentTypeList`.
const AILMENTS: [&str; 9] =
    ["Bleed", "Poison", "Ignite", "Chill", "Freeze", "Shock", "Scorch", "Brittle", "Sap"];

/// PoB's `data.elementalAilmentTypeList`.
const ELEMENTAL_AILMENTS: [&str; 7] =
    ["Ignite", "Chill", "Freeze", "Shock", "Scorch", "Brittle", "Sap"];

/// A non-damaging ailment's data (PoB's `data.nonDamagingAilment`, written by hand in
/// `Data.lua`): the damage type that inflicts it, whether it is an "alternative" ailment
/// (crits don't always inflict it), and its base duration.
struct NonDamaging {
    name: &'static str,
    associated: &'static str,
    alt: bool,
    duration: Option<f64>,
}

const NON_DAMAGING: [NonDamaging; 6] = [
    NonDamaging { name: "Chill", associated: "Cold", alt: false, duration: Some(2.0) },
    NonDamaging { name: "Freeze", associated: "Cold", alt: false, duration: None },
    NonDamaging { name: "Shock", associated: "Lightning", alt: false, duration: Some(2.0) },
    NonDamaging { name: "Scorch", associated: "Fire", alt: true, duration: Some(4.0) },
    NonDamaging { name: "Brittle", associated: "Cold", alt: true, duration: Some(4.0) },
    NonDamaging { name: "Sap", associated: "Lightning", alt: true, duration: Some(4.0) },
];

fn non_damaging(name: &str) -> Option<&'static NonDamaging> {
    NON_DAMAGING.iter().find(|a| a.name == name)
}

/// Values every ailment pass uses.
struct Ctx<'t> {
    can_deal: [bool; 5],
    quantity: f64,
    /// The skill's conversion table. PoB's ailment configs have no table of their own, so
    /// even an attack's ailments use the skill's (`activeSkill.conversionTable`).
    conversion: [Conversion; 5],
    /// PoB's `debuffDurationMult`: how much longer debuffs last on the enemy.
    debuff_mult: f64,
    /// The config tab's ailment mode (`AVERAGE` or `CRIT`).
    ailment_mode: String,
    tables: &'t BTreeMap<String, Value>,
}

/// Leech rates, then the ailment passes (see the file comment).
pub(super) fn ailments(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    info: &DamageInfo,
    tables: &BTreeMap<String, Value>,
) {
    leech_rates(env, skill, tables);
    for flag in AILMENTS.into_iter().filter_map(ailment_flag) {
        skill.flags.remove(flag);
    }
    let debuff_mult = debuff_duration_mult(env, skill, tables);
    let (ignite_can_stack, ignite_to_chaos, conversion) = {
        let q = SkillQ::new(env, &skill.mods);
        let scfg = Some(&skill.cfg);
        (
            q.flag(scfg, "IgniteCanStack"),
            q.flag(scfg, "IgniteToChaos"),
            conversion_table(&q, &skill.cfg),
        )
    };
    skill.flags.set(SkillFlag::IgniteCanStack, ignite_can_stack);
    skill.flags.set(SkillFlag::IgniteToChaos, ignite_to_chaos);
    skill.flags.remove(SkillFlag::Impale);
    let ctx = Ctx {
        can_deal: info.can_deal,
        quantity: info.quantity,
        conversion,
        debuff_mult,
        ailment_mode: config_str(env, "ailmentMode").unwrap_or("AVERAGE").to_string(),
        tables,
    };
    for mut pass in super::damage_passes(env, skill) {
        perfect_agony(env, skill, &pass);
        inflict_chances(env, skill, &mut pass, &ctx);
        bleed(env, skill, &pass, &ctx);
        poison(env, skill, &pass, &ctx);
        ignite(env, skill, &pass, &ctx);
        non_damaging_ailments(env, skill, &mut pass, &ctx);
        knockback_and_stun(env, skill, &pass);
        impale(env, skill, &pass, &ctx);
        if pass.target == PassTarget::Main {
            // A non-attack's pass config is the skill's own config in PoB (see `damage`).
            skill.cfg.skill_cond = pass.cfg.skill_cond.clone();
        }
    }
    if skill.flags.contains(SkillFlag::Attack) {
        merge_hands(env, skill);
    }
}

/// PoB's `debuffDurationMult`: how much longer debuffs last on the enemy (shorter when its
/// debuffs expire faster). PoB works it out with the skill durations; nothing in between
/// changes it.
pub(super) fn debuff_duration_mult(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    if !env.mode_effective {
        return 1.0;
    }
    let scfg = Some(&skill.cfg);
    let enemy = Q::enemy(env);
    let enemy = enemy.q();
    let list = names(&["BuffExpireFaster"]);
    let expire = (1.0 + enemy.sum(ModType::Inc, scfg, &list) / 100.0) * enemy.more(scfg, &list);
    1.0 / expire.max(misc(tables, "BuffExpirationSlowCap"))
}

/// The flag of a skill that inflicts an ailment: its name in lower case (PoB's
/// `skillFlags[ailment:lower()]`).
fn ailment_flag(ailment: &str) -> Option<SkillFlag> {
    SkillFlag::from_name(&ailment.to_lowercase())
}

/// Leech per second and per hit, limited by the maximum leech rates, and the gain rates with
/// gain on hit added.
fn leech_rates(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    let base = misc(tables, "LeechRateBase");
    let (life_mod, es_mod, mana_mod, immortal, no_life) = {
        let q = SkillQ::new(env, &skill.mods);
        let scfg = Some(&skill.cfg);
        (
            q.modv(scfg, &["LifeLeechRate"]),
            q.modv(scfg, &["EnergyShieldLeechRate"]),
            q.modv(scfg, &["ManaLeechRate"]),
            q.flag(None, "ImmortalAmbition"),
            q.flag(None, "UnaffectedByNonInstantLifeLeech"),
        )
    };
    let p = &mut env.player;
    let mut out: Vec<(&str, f64)> = Vec::new();
    let life_instance = p.out("Life") * base * life_mod;
    let es_instance = p.out("EnergyShield") * base * es_mod;
    let mana_instance = p.out("Mana") * base * mana_mod;
    out.push(("LifeLeechInstanceRate", life_instance));
    out.push(("EnergyShieldLeechInstanceRate", es_instance));
    out.push(("ManaLeechInstanceRate", mana_instance));
    let mut life_rate = p.out("LifeLeechInstances") * life_instance;
    let mut es_rate = p.out("EnergyShieldLeechInstances") * es_instance;
    let mana_rate = p.out("ManaLeechInstances") * mana_instance;
    let (mut life_per_hit, mut es_per_hit, mana_per_hit) =
        (life_instance, es_instance, mana_instance);
    // On full life, Immortal Ambition turns life leech into energy shield leech.
    if immortal {
        es_rate += life_rate;
        es_per_hit += life_per_hit;
        life_rate = 0.0;
        life_per_hit = 0.0;
    }
    if no_life {
        life_rate = 0.0;
        life_per_hit = 0.0;
        p.set("LifeLeechInstances", 0.0);
    }
    // Instant leech, plus leech over time up to the maximum rate.
    let rate = |p: &crate::env::Actor, res: &str, rate: f64, per_hit: f64| {
        let max = p.out(&format!("Max{res}LeechRate"));
        let recovery = p.out(&format!("{res}RecoveryRateMod"));
        (
            p.out(&format!("{res}LeechInstantRate")) + rate.min(max) * recovery,
            p.out(&format!("{res}LeechInstant"))
                + per_hit.min(max) * p.out(&format!("{res}LeechDuration")) * recovery,
        )
    };
    let (life_rate, life_per_hit) = rate(p, "Life", life_rate, life_per_hit);
    let (es_rate, es_per_hit) = rate(p, "EnergyShield", es_rate, es_per_hit);
    let (mana_rate, mana_per_hit) = rate(p, "Mana", mana_rate, mana_per_hit);
    out.extend([
        ("LifeLeechRate", life_rate),
        ("LifeLeechPerHit", life_per_hit),
        ("EnergyShieldLeechRate", es_rate),
        ("EnergyShieldLeechPerHit", es_per_hit),
        ("ManaLeechRate", mana_rate),
        ("ManaLeechPerHit", mana_per_hit),
    ]);
    if data_true(&skill.skill_data, Key::ShowAverage) {
        out.extend([
            ("LifeLeechGainPerHit", life_per_hit + p.out("LifeOnHit")),
            ("EnergyShieldLeechGainPerHit", es_per_hit + p.out("EnergyShieldOnHit")),
            ("ManaLeechGainPerHit", mana_per_hit + p.out("ManaOnHit")),
        ]);
    } else {
        out.extend([
            ("LifeLeechGainRate", life_rate + p.out("LifeOnHitRate")),
            ("EnergyShieldLeechGainRate", es_rate + p.out("EnergyShieldOnHitRate")),
            ("ManaLeechGainRate", mana_rate + p.out("ManaOnHitRate")),
        ]);
    }
    for (k, v) in out {
        p.set(k, v);
    }
    skill.flags.set(SkillFlag::LeechLife, life_rate > 0.0);
    skill.flags.set(SkillFlag::LeechES, es_rate > 0.0);
    skill.flags.set(SkillFlag::LeechMana, mana_rate > 0.0);
}

/// A `Condition` tag on a variable.
fn condition(var: &str) -> Tag {
    Tag::Condition { actor: None, var: Some(Var::new(var)), var_list: None, neg: false }
}

/// Perfect Agony: crit multiplier also counts as damage over time multiplier for ailments
/// from crits.
fn perfect_agony(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass) {
    let hand = match pass.label {
        "Off Hand" => Some(condition("OffHandAttack")),
        "Main Hand" => Some(condition("MainHandAttack")),
        _ => None,
    };
    let mut new: Vec<Mod> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&pass.cfg);
        // The older version: half of each crit multiplier mod (not the base one).
        if q.sum(ModType::Base, None, &["CritMultiplierAppliesToDegen"]) > 0.0 {
            for row in q.tabulate(ModType::Base, cfg, "CritMultiplier") {
                let m = row.m;
                if m.source.to_string() == "Base" {
                    continue;
                }
                let value = (m.value.as_number().unwrap_or(0.0) / 2.0).floor();
                let mut copy = Mod::new(ModName::new("DotMultiplier"), ModType::Base, value)
                    .with_flags(ModFlags::Ailment)
                    .with_tag(condition("CriticalStrike"));
                copy.source = m.source.clone();
                // PoB passes the hand condition and then the mod's own tags. Without a hand
                // (a non-attack), the hand condition is nil, and the nil ends the tag list, so
                // the mod's own tags are dropped (see docs/upstream-quirks.md, Q45).
                if let Some(hand) = &hand {
                    copy.tags.push(hand.clone());
                    copy.tags.extend(m.tags.iter().cloned());
                }
                new.push(copy);
            }
        }
        if q.flag(None, "DotMultiplierIsCritMultiplier") {
            // The enemy's crit multiplier taken also counts.
            let multiplier = q
                .override_number(cfg, "CritMultiplier")
                .map(|o| o - 100.0)
                .unwrap_or_else(|| q.sum(ModType::Base, cfg, &["CritMultiplier"]));
            let enemy = Q::enemy(env).q().sum(ModType::Base, cfg, &names(&["SelfCritMultiplier"]));
            let mut m =
                Mod::new(ModName::new("DotMultiplier"), ModType::Override, multiplier + enemy)
                    .with_source("Perfect Agony")
                    .with_flags(ModFlags::Ailment)
                    .with_tag(condition("CriticalStrike"));
            if let Some(hand) = &hand {
                m.tags.push(hand.clone());
            }
            new.push(m);
        }
    }
    skill.mods.add_list(new);
}

/// The chance to inflict each ailment, knockback and impale, on a hit and on a crit.
fn inflict_chances(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &mut Pass, ctx: &Ctx) {
    let target = pass.target;
    let is_attack = skill.flags.contains(SkillFlag::Attack);
    let is_hit = skill.flags.contains(SkillFlag::Hit);
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut flags: Vec<SkillFlag> = Vec::new();
    let mut new: Vec<Mod> = Vec::new();
    let push = |out: &mut Vec<(String, f64)>, k: &str, v: f64| out.push((k.into(), v));
    for crit in [true, false] {
        pass.cfg.skill_cond.insert(Var::new("CriticalStrike"), crit);
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let suffix = if crit { "OnCrit" } else { "OnHit" };
        let chance = |name: &str, self_name: &str| {
            (q.sum(ModType::Base, cfg, &[name]) + enemy.sum(ModType::Base, &[self_name])).min(100.0)
        };
        let bleed = if !is_attack || q.flag(cfg, "CannotBleed") {
            0.0
        } else {
            chance("BleedChance", "SelfBleedChance")
        };
        push(&mut out, &format!("BleedChance{suffix}"), bleed);
        if !is_hit || q.flag(cfg, "CannotPoison") {
            push(&mut out, &format!("PoisonChance{suffix}"), 0.0);
            if !crit {
                push(&mut out, "ChaosPoisonChance", 0.0);
            }
        } else {
            push(
                &mut out,
                &format!("PoisonChance{suffix}"),
                chance("PoisonChance", "SelfPoisonChance"),
            );
            if !crit {
                let chaos = q.sum(ModType::Base, cfg, &["ChaosPoisonChance"]).min(100.0);
                push(&mut out, "ChaosPoisonChance", chaos);
            }
        }
        if crit {
            let impale = if is_hit && env.mode_effective {
                q.sum(ModType::Base, cfg, &["ImpaleChance"]).min(100.0)
            } else {
                0.0
            };
            push(&mut out, "ImpaleChanceOnCrit", impale);
        } else {
            // The elemental ailments, with the enemy's avoidance.
            for ailment in ELEMENTAL_AILMENTS {
                let mut chance = q.sum(ModType::Base, cfg, &[&format!("Enemy{ailment}Chance")])
                    + enemy.sum(ModType::Base, &[&format!("Self{ailment}Chance")]);
                let immune =
                    enemy.flag_any(&[&format!("{ailment}Immune"), "ElementalAilmentImmune"]);
                let avoided = if immune {
                    100.0
                } else {
                    let list = [
                        &format!("Avoid{ailment}") as &str,
                        "AvoidAilments",
                        "AvoidElementalAilments",
                    ];
                    enemy.sum(ModType::Base, &list)
                };
                let avoid = 1.0 - avoided.min(100.0) / 100.0;
                if ailment == "Chill" {
                    chance = 100.0;
                }
                chance *= avoid;
                let player = Q::player(env);
                // Warden's Oath of Summer: ignite chance also scorches.
                if ailment == "Ignite" && player.flag("IgniteCanScorch") {
                    push(&mut out, "ScorchChance", chance.min(100.0));
                    new.push(
                        Mod::new(ModName::new("EnemyScorchChance"), ModType::Base, chance)
                            .with_source("Ignite Chance"),
                    );
                }
                let (on_hit, on_crit) =
                    if is_hit && !(q.flag(cfg, &format!("Cannot{ailment}")) || avoid == 0.0) {
                        let on_hit = chance.min(100.0);
                        let alt = non_damaging(ailment).is_some_and(|a| a.alt);
                        let crits_dont = q.flag(cfg, &format!("CritsDontAlways{ailment}"))
                            || (alt && !q.flag(cfg, "CritAlwaysAltAilments"));
                        (on_hit, if crits_dont { on_hit } else { 100.0 })
                    } else {
                        (0.0, 0.0)
                    };
                push(&mut out, &format!("{ailment}ChanceOnHit"), on_hit);
                let mut on_crit = on_crit;
                // Warden's Oath of Summer scorches on every crit.
                if ailment == "Scorch" && player.flag("IgniteCanScorch") && avoid != 0.0 {
                    on_crit = 100.0;
                    push(&mut out, "ScorchChanceOnCrit", on_crit);
                } else {
                    push(&mut out, &format!("{ailment}ChanceOnCrit"), on_crit);
                }
                let crit_part = if q.flag(cfg, "NeverCrit") { 0.0 } else { on_crit };
                if on_hit + crit_part > 0.0 {
                    // `extend` takes an `Option` too: it adds the flag if there is one.
                    flags.extend(SkillFlag::from_name(&format!("inflict{ailment}")));
                }
            }
        }
        let knockback = if !is_hit || q.flag(cfg, "CannotKnockback") {
            0.0
        } else {
            q.sum(ModType::Base, cfg, &["EnemyKnockbackChance"])
        };
        push(&mut out, &format!("KnockbackChance{suffix}"), knockback);
        if !crit {
            let impale = if env.mode_effective {
                q.sum(ModType::Base, cfg, &["ImpaleChance"]).min(100.0)
            } else {
                0.0
            };
            push(&mut out, "ImpaleChance", impale);
            for element in ["Fire", "Cold", "Lightning"] {
                if q.sum(ModType::Base, cfg, &[&format!("{element}ExposureChance")]) > 0.0 {
                    flags.extend(SkillFlag::from_name(&format!("apply{element}Exposure")));
                }
            }
        }
    }
    // Later values replace earlier ones, as PoB's assignments do.
    let mut values: BTreeMap<String, f64> = BTreeMap::new();
    for (k, v) in out {
        values.insert(k, v);
    }
    let get = |values: &BTreeMap<String, f64>, k: &str| values.get(k).copied().unwrap_or(0.0);
    let enemy = Q::enemy(env);
    let player = Q::player(env);
    if env.mode_effective {
        for ailment in AILMENTS {
            let mult = if enemy.flag(&format!("{ailment}Immune")) {
                0.0
            } else {
                1.0 - enemy.sum(ModType::Base, &[&format!("Avoid{ailment}")]) / 100.0
            };
            for suffix in ["ChanceOnHit", "ChanceOnCrit"] {
                let k = format!("{ailment}{suffix}");
                let v = get(&values, &k) * mult;
                values.insert(k, v);
            }
            if ailment == "Poison" {
                let v = get(&values, "ChaosPoisonChance") * mult;
                values.insert("ChaosPoisonChance".into(), v);
            }
        }
    }
    if ctx.ailment_mode == "CRIT" || player.flag("AilmentsOnlyFromCrit") {
        for ailment in AILMENTS {
            values.insert(format!("{ailment}ChanceOnHit"), 0.0);
        }
    }
    // Elemental Overload: ailments never come from crits (and with Perfect Agony, never at
    // all).
    if player.flag("AilmentsAreNeverFromCrit") {
        let only_crit = player.flag("AilmentsOnlyFromCrit");
        for ailment in AILMENTS {
            let on_hit = get(&values, &format!("{ailment}ChanceOnHit"));
            values.insert(format!("{ailment}ChanceOnCrit"), if only_crit { 0.0 } else { on_hit });
        }
    }
    for (k, v) in values {
        pset(env, target, &k, v);
    }
    skill.flags.extend(flags);
    skill.mods.add_list(new);
}

/// The name PoB keeps an ailment's config under on the skill: `bleed`, or `OHbleed` for the
/// off hand's pass.
fn cfg_name(pass: &Pass, name: &str) -> String {
    if pass.label == "Off Hand" { format!("OH{name}") } else { name.to_string() }
}

/// An ailment's config (PoB's `bleedCfg`, `poisonCfg`, `igniteCfg`): damage over time from an
/// ailment, with the pass's weapon flags. Its conditions fall back to the skill's and the
/// pass's, and it starts as a crit.
fn ailment_cfg(skill: &ActiveSkill<'_>, cfg: &ModCfg, keyword: KeywordFlags) -> ModCfg {
    let s = &skill.cfg;
    let mut flags = ModFlags::Dot | ModFlags::Ailment | (cfg.flags & ModFlags::WeaponMask);
    if cfg.flags.intersects(ModFlags::Melee) {
        flags |= ModFlags::MeleeHit;
    }
    // PoB's `checkWeapon1HFlags`.
    flags |= cfg.flags & ModFlags::Weapon1H;
    let keyword_flags = (cfg.keyword_flags - KeywordFlags::Hit) | keyword | KeywordFlags::Ailment;
    // A condition is set when the skill's or the pass's config sets it.
    let mut skill_cond = s.skill_cond.clone();
    for (k, v) in &cfg.skill_cond {
        if *v {
            skill_cond.insert(*k, true);
        }
    }
    skill_cond.insert(Var::new("CriticalStrike"), true);
    ModCfg {
        flags,
        keyword_flags,
        skill_name: s.skill_name.clone(),
        summon_skill_name: s.summon_skill_name.clone(),
        skill_types: s.skill_types,
        skill_part: s.skill_part,
        slot_name: s.slot_name.clone(),
        skill_cond,
        skill_dist: s.skill_dist,
        ..ModCfg::default()
    }
}

/// The pass's base damage per type, for [`calc_damage`].
fn base_damage(env: &Env<'_>, target: PassTarget) -> [(f64, f64); 5] {
    DAMAGE_TYPES.map(|t| {
        let get = |k: String| pget(env, target, &k).unwrap_or(0.0);
        (get(format!("{t}MinBase")), get(format!("{t}MaxBase")))
    })
}

/// PoB's `calcAilmentSourceDamage`: one type's min and max damage for an ailment, scaled by
/// the share of the type that isn't converted away.
fn ailment_source_damage(
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    base: &[(f64, f64); 5],
    ctx: &Ctx,
    i: usize,
    type_flags: u8,
) -> (f64, f64) {
    let (min, max) = calc_damage(q, cfg, base, &ctx.conversion, i, type_flags, false);
    let mult = ctx.conversion[i].mult;
    (min * mult, max * mult)
}

/// PoB's `calcAilmentDamage`: the chance an ailment is inflicted per hit (PoB writes it to
/// `<Type>Chance`) and its base damage, the hit and crit damage weighted by how often each
/// inflicts it. `chances` are the chance on a hit and on a crit.
///
/// PoB calls it several times per ailment (for the minimum, maximum and average shown in its
/// breakdowns); only the last call's chance stays in the output, and only the average's
/// damage is used, so the port makes that call alone.
fn ailment_damage(chances: (f64, f64), source_crit: f64, hit: f64, crit: f64) -> (f64, f64) {
    let from_hit = chances.0 * (1.0 - source_crit / 100.0);
    let from_crit = chances.1 * source_crit / 100.0;
    let total = from_hit + from_crit;
    (total, hit * from_hit / total + crit * from_crit / total)
}

/// An ailment's chance on a hit and on a crit, from the pass's output.
fn chances(env: &Env<'_>, target: PassTarget, ty: &str) -> (f64, f64) {
    let get = |suffix: &str| pget(env, target, &format!("{ty}Chance{suffix}")).unwrap_or(0.0);
    (get("OnHit"), get("OnCrit"))
}

/// PoB's damage over time multiplier for an ailment: an override, or the general and the
/// type's multipliers.
fn dot_multiplier(q: &SkillQ<'_>, cfg: &ModCfg, ty_multiplier: &str) -> f64 {
    let c = Some(cfg);
    let total = q.override_number(c, "DotMultiplier").unwrap_or_else(|| {
        q.sum(ModType::Base, c, &["DotMultiplier"]) + q.sum(ModType::Base, c, &[ty_multiplier])
    });
    1.0 + total / 100.0
}

/// The crit-pass damage over time multiplier. With Elemental Overload (ailments never come
/// from crits), it is read as a non-crit.
fn crit_dot_multiplier(
    env: &Env<'_>,
    q: &SkillQ<'_>,
    cfg: &mut ModCfg,
    ty_multiplier: &str,
) -> f64 {
    if Q::player(env).flag("AilmentsAreNeverFromCrit") {
        cfg.skill_cond.insert(Var::new("CriticalStrike"), false);
        let m = dot_multiplier(q, cfg, ty_multiplier);
        cfg.skill_cond.insert(Var::new("CriticalStrike"), true);
        m
    } else {
        dot_multiplier(q, cfg, ty_multiplier)
    }
}

/// The enemy's damage taken multiplier for an ailment's damage over time.
fn dot_eff_mult(env: &Env<'_>, cfg: &ModCfg, resist: f64, taken: &[&str]) -> f64 {
    let enemy = Q::enemy(env);
    let list = names(taken);
    let inc = enemy.q().sum(ModType::Inc, Some(cfg), &list);
    let more = enemy.q().more(Some(cfg), &list);
    (1.0 - resist / 100.0) * (1.0 + inc / 100.0) * more
}

/// The damage over time multiplier PoB shows when it differs on crits: the hit and crit
/// multipliers weighted by how often each inflicts the ailment. `on_hit` and `on_crit` are
/// (chance to inflict, crit chance used).
///
/// PoB works this out in its breakdown code, which runs whenever it builds breakdowns: for
/// the main output (`MAIN` mode) and the calcs tab. It replaces the plain multiplier in the
/// output (see docs/upstream-quirks.md, Q46).
fn blended_dot_multi(
    hit_multi: f64,
    crit_multi: f64,
    on_hit: (f64, f64),
    on_crit: (f64, f64),
) -> Option<f64> {
    if crit_multi == hit_multi {
        return None;
    }
    let from_hit = on_hit.0 / 100.0 * (1.0 - on_hit.1 / 100.0);
    let from_crit = on_crit.0 / 100.0 * on_crit.1 / 100.0;
    let total = from_hit + from_crit;
    Some(hit_multi * (from_hit / total) + crit_multi * (from_crit / total))
}

/// Bleed: chance, duration, stacks, and damage per second.
fn bleed(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass, ctx: &Ctx) {
    let target = pass.target;
    let num = |env: &Env<'_>, k: &str| pget(env, target, k).unwrap_or(0.0);
    if !ctx.can_deal[0] || num(env, "BleedChanceOnHit") + num(env, "BleedChanceOnCrit") <= 0.0 {
        return;
    }
    let mut dot_cfg =
        ailment_cfg(skill, &pass.cfg, KeywordFlags::Bleed | KeywordFlags::PhysicalDot);
    skill.named_cfgs.insert(cfg_name(pass, "bleed"), dot_cfg.clone());
    let cfg = Some(&pass.cfg);
    let tables = ctx.tables;
    let mut out: Vec<(&str, f64)> = Vec::new();
    let mut global: Vec<(&str, f64)> = Vec::new();
    let mut new: Vec<Mod> = Vec::new();
    let mut bleeding = false;
    let (max_stacks, duration, rate_mod, crit, stacks, potential, roll) = {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let data = &skill.skill_data;
        let p = &env.player;
        let config_stacks = enemy.sum(ModType::Base, &["Multiplier:BleedStacks"]);
        let max_stacks = q
            .override_number(cfg, "BleedStacksMax")
            .unwrap_or_else(|| q.sum(ModType::Base, cfg, &["BleedStacksMax"]));
        let override_potential =
            q.override_number(None, "BleedStackPotentialOverride").map(|o| o / max_stacks);
        global.push(("BleedStacksMax", max_stacks));
        let duration_base = q
            .override_number(Some(&dot_cfg), "BleedDurationBase")
            .or_else(|| {
                data_true(data, Key::BleedDurationIsSkillDuration)
                    .then(|| data_num(data, Key::Duration))
                    .flatten()
            })
            .unwrap_or_else(|| misc(tables, "BleedDurationBase"));
        let mut list =
            vec!["EnemyBleedDuration", "EnemyAilmentDuration", "DamagingAilmentDuration"];
        if data_true(data, Key::BleedIsSkillEffect) {
            list.push("Duration");
        }
        let expire = {
            let l = names(&["BleedExpireRate"]);
            let e = enemy.q();
            (1.0 + e.sum(ModType::Inc, Some(&dot_cfg), &l) / 100.0) * e.more(Some(&dot_cfg), &l)
        };
        let duration_mod = (q.modv(Some(&dot_cfg), &list)
            * enemy.modv(&["SelfBleedDuration", "SelfAilmentDuration"])
            / expire)
            .max(0.0);
        let rate_mod =
            q.modv(cfg, &["BleedFaster"]) + enemy.sum(ModType::Inc, &["SelfBleedFaster"]) / 100.0;
        let duration = duration_base * duration_mod / rate_mod * ctx.debuff_mult;
        global.push(("BleedDuration", duration));
        let crit = num(env, "CritChance");
        let chance = num(env, "BleedChanceOnHit") / 100.0 * (1.0 - crit / 100.0)
            + num(env, "BleedChanceOnCrit") / 100.0 * crit / 100.0;
        let dps_mult = data_num(data, Key::DpsMultiplier).unwrap_or(1.0);
        // The average number of bleeds on the enemy at once.
        let mut stacks = num(env, "HitChance") / 100.0 * chance * dps_mult;
        let speed = p.get("HitSpeed").unwrap_or_else(|| p.out("Speed"));
        if speed > 0.0 {
            // Left to right, as PoB multiplies (the float result can differ otherwise).
            stacks = stacks * duration * speed;
        }
        let totems = Q::player(env).override_number("TotemsSummoned").unwrap_or_else(|| {
            q.sum(ModType::Base, Some(&skill.cfg), &["ActiveTotemLimit", "ActiveBallistaLimit"])
        });
        if skill.flags.contains(SkillFlag::Totem) {
            stacks *= totems;
        }
        if config_stacks > 0.0 {
            stacks = config_stacks;
        }
        if stacks < 1.0 && override_potential.unwrap_or(0.0) <= 1.0 {
            new.push(
                Mod::new(ModName::new("Condition:SingleBleed"), ModType::Flag, true)
                    .with_source("bleed"),
            );
        }
        let potential = override_potential.unwrap_or(stacks / max_stacks);
        global.push(("BleedStackPotential", potential));
        // Past the stack limit only the strongest bleeds count, so the average roll is higher.
        let roll = if potential > 1.0 {
            (stacks - (max_stacks - 1.0) / 2.0) / (stacks + 1.0) * 100.0
        } else {
            50.0
        };
        global.push(("BleedRollAverage", roll));
        (max_stacks, duration, rate_mod, crit, stacks, potential, roll)
    };
    // The single-bleed condition applies to the damage below.
    skill.mods.add_list(std::mem::take(&mut new));
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let data = &skill.skill_data;
        let p = &env.player;
        let base = base_damage(env, target);
        // Each pass's (min, max, roll average) damage.
        let mut hit = (0.0, 0.0, 0.0);
        let mut crit_dmg = (0.0, 0.0, 0.0);
        let (mut hit_multi, mut crit_multi) = (1.0, 1.0);
        for crit_pass in [false, true] {
            dot_cfg.skill_cond.insert(Var::new("CriticalStrike"), crit_pass);
            let (min, max) = ailment_source_damage(&q, &dot_cfg, &base, ctx, 0, 0);
            out.push(("BleedPhysicalMin", min));
            out.push(("BleedPhysicalMax", max));
            if crit_pass {
                crit_multi = crit_dot_multiplier(env, &q, &mut dot_cfg, "PhysicalDotMultiplier");
                out.push(("CritBleedDotMulti", crit_multi));
                let (lo, hi) = (min * crit_multi, max * crit_multi);
                crit_dmg = (lo, hi, lo + (hi - lo) * roll / 100.0);
            } else {
                hit_multi = dot_multiplier(&q, &dot_cfg, "PhysicalDotMultiplier");
                out.push(("BleedDotMulti", hit_multi));
                let (lo, hi) = (min * hit_multi, max * hit_multi);
                hit = (lo, hi, lo + (hi - lo) * roll / 100.0);
            }
        }
        let base_percent = data_num(data, Key::BleedBasePercent)
            .unwrap_or_else(|| misc(tables, "BleedPercentBase"));
        let ruthless = num(env, "RuthlessBlowAilmentEffect");
        let fist = num(env, "FistOfWarDamageEffect");
        let warcry = p.out("AilmentWarcryEffect");
        let effects = ruthless * fist * warcry;
        // More bleeds than the limit make a crit bleed more likely to be among them.
        let ailment_crit = 100.0 * (1.0 - (1.0 - crit / 100.0).powf(potential.max(1.0)));
        let cap = misc(tables, "DotDpsCap");
        let mut eff_mult = 1.0;
        let mut eff_out = None;
        if env.mode_effective {
            let resist = enemy
                .sum(ModType::Base, &["PhysicalDamageReduction"])
                .max(0.0)
                .min(misc(tables, "EnemyPhysicalDamageReductionCap"));
            let taken = [
                "DamageTaken",
                "DamageTakenOverTime",
                "PhysicalDamageTaken",
                "PhysicalDamageTakenOverTime",
            ];
            eff_mult = dot_eff_mult(env, &dot_cfg, resist, &taken);
            eff_out = Some(eff_mult);
        }
        let effect_mod = q.modv(Some(&dot_cfg), &["AilmentEffect"]);
        let active = stacks.min(max_stacks);
        // PoB also works out the minimum and maximum (from `hit.0`, `hit.1` and `crit_dmg.1`)
        // for its breakdowns.
        let (chance, average) =
            ailment_damage(chances(env, target, "Bleed"), ailment_crit, hit.2, crit_dmg.2);
        out.push(("BleedChance", chance));
        let base_dps = average * base_percent / 100.0 * effects;
        if base_dps > 0.0 {
            bleeding = true;
            if let Some(e) = eff_out {
                global.push(("BleedEffMult", e));
            }
            let dps = base_dps * effect_mod * rate_mod * active * eff_mult;
            out.push(("BaseBleedDPS", dps));
            out.push(("BleedDPS", dps.min(cap)));
            global.push(("BleedStacks", stacks));
            global.push(("BleedDamage", dps * duration));
            let on_hit = (num(env, "BleedChanceOnHit"), p.out("CritChance"));
            let on_crit = (num(env, "BleedChanceOnCrit"), ailment_crit);
            if env.build_breakdown
                && let Some(multi) = blended_dot_multi(hit_multi, crit_multi, on_hit, on_crit)
            {
                out.push(("BleedDotMulti", multi));
            }
        }
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
    for (k, v) in global {
        env.player.set(k, v);
    }
    skill.mods.add_list(new);
    if bleeding {
        skill.flags.extend([SkillFlag::Bleed, SkillFlag::Duration]);
    }
}

/// Poison: chance, duration, stacks, and damage per second.
fn poison(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass, ctx: &Ctx) {
    let target = pass.target;
    let num = |env: &Env<'_>, k: &str| pget(env, target, k).unwrap_or(0.0);
    let total_chance = num(env, "PoisonChanceOnHit")
        + num(env, "PoisonChanceOnCrit")
        + num(env, "ChaosPoisonChance");
    if !ctx.can_deal[4] || total_chance <= 0.0 {
        return;
    }
    let mut dot_cfg = ailment_cfg(skill, &pass.cfg, KeywordFlags::Poison | KeywordFlags::ChaosDot);
    skill.named_cfgs.insert(cfg_name(pass, "poison"), dot_cfg.clone());
    let cfg = Some(&pass.cfg);
    let tables = ctx.tables;
    let mut out: Vec<(&str, f64)> = Vec::new();
    let mut global: Vec<(&str, f64)> = Vec::new();
    let mut new: Vec<Mod> = Vec::new();
    let (rate_mod, duration, stacks, additional) = {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let data = &skill.skill_data;
        let p = &env.player;
        let rate_mod =
            q.modv(cfg, &["PoisonFaster"]) + enemy.sum(ModType::Inc, &["SelfPoisonFaster"]) / 100.0;
        let duration_base = q
            .override_number(Some(&dot_cfg), "PoisonDurationBase")
            .or_else(|| {
                data_true(data, Key::PoisonDurationIsSkillDuration)
                    .then(|| data_num(data, Key::Duration))
                    .flatten()
            })
            .unwrap_or_else(|| misc(tables, "PoisonDurationBase"));
        let mut list =
            vec!["EnemyPoisonDuration", "EnemyAilmentDuration", "DamagingAilmentDuration"];
        if data_true(data, Key::PoisonIsSkillEffect) {
            list.push("Duration");
        }
        let duration_mod = (q.modv(Some(&dot_cfg), &list)
            * enemy.modv(&["SelfPoisonDuration", "SelfAilmentDuration"]))
        .max(0.0);
        let duration = duration_base * duration_mod / rate_mod * ctx.debuff_mult;
        global.push(("PoisonDuration", duration));
        let crit = num(env, "CritChance");
        let chaos_chance =
            if num(env, "ChaosHitAverage") > 0.0 { num(env, "ChaosPoisonChance") } else { 0.0 };
        let on_hit = (num(env, "PoisonChanceOnHit") + chaos_chance).min(100.0);
        let on_crit = (num(env, "PoisonChanceOnCrit") + chaos_chance).min(100.0);
        let chance = on_hit / 100.0 * (1.0 - crit / 100.0) + on_crit / 100.0 * crit / 100.0;
        // "Inflict an additional poison".
        let additional = if q.flag(None, "CannotMultiplePoison") {
            1.0
        } else {
            1.0 + (q.sum(ModType::Base, cfg, &["AdditionalPoisonChance"]) / 100.0).min(1.0)
                + q.sum(ModType::Base, cfg, &["AdditionalPoisonStacks"])
        };
        // The average number of poisons on the enemy at once.
        let limit = q.q().min(cfg, &names(&["PoisonStackLimit"]));
        let dps_mult = data_num(data, Key::DpsMultiplier).unwrap_or(1.0);
        let stack_mult = data_num(data, Key::StackMultiplier).unwrap_or(1.0);
        let mut stacks = num(env, "HitChance") / 100.0
            * chance
            * additional
            * dps_mult
            * stack_mult
            * ctx.quantity;
        let speed = p.get("HitSpeed").unwrap_or_else(|| p.out("Speed"));
        if speed > 0.0 {
            stacks = stacks * duration * speed;
            // With a stack limit, the poisoning hits stop when the limit is reached, which can
            // be past it because of additional poisons.
            if let Some(limit) = limit
                && limit > 0.0
                && stacks > limit
            {
                let poisoning_hits = (limit / additional).ceil();
                stacks = stacks.min(poisoning_hits * additional);
            }
        }
        let on_enemy = crate::defence::config_number(env, "multiplierPoisonOnEnemy").unwrap_or(0.0);
        if stacks < additional && on_enemy == 0.0 {
            new.push(
                Mod::new(ModName::new("Condition:NonPoisonedOnly"), ModType::Flag, true)
                    .with_source("Calculation"),
            );
        }
        (rate_mod, duration, stacks, additional)
    };
    // The non-poisoned condition applies to the damage below.
    skill.mods.add_list(std::mem::take(&mut new));
    let mut poisoned = false;
    let mut caustic = false;
    {
        let q = SkillQ::new(env, &skill.mods);
        let data = &skill.skill_data;
        let p = &env.player;
        let base = base_damage(env, target);
        let crit = num(env, "CritChance");
        // The chances, which the chaos-only chance can raise below.
        let mut on_hit = num(env, "PoisonChanceOnHit");
        let mut on_crit = num(env, "PoisonChanceOnCrit");
        let chaos_poison = num(env, "ChaosPoisonChance");
        let (mut hit_avg, mut crit_avg) = (0.0, 0.0);
        let (mut hit_multi, mut crit_multi) = (1.0, 1.0);
        for crit_pass in [false, true] {
            dot_cfg.skill_cond.insert(Var::new("CriticalStrike"), crit_pass);
            let (chaos_min, chaos_max) = ailment_source_damage(&q, &dot_cfg, &base, ctx, 4, 0);
            out.push(("PoisonChaosMin", chaos_min));
            out.push(("PoisonChaosMax", chaos_max));
            let (mut total_min, mut total_max) = (chaos_min, chaos_max);
            // The chaos-only poison chance only applies to the chaos part.
            let mut non_chaos_mult = 1.0;
            if chaos_poison > 0.0 && chaos_max > 0.0 {
                let chance = if crit_pass { &mut on_crit } else { &mut on_hit };
                let chaos_chance = (*chance + chaos_poison).min(100.0);
                non_chaos_mult = *chance / chaos_chance;
                *chance = chaos_chance;
            }
            let chaos_flag = TYPE_FLAGS[4];
            let others = [
                (1, "LightningCanPoison", "PoisonLightningMin", "PoisonLightningMax"),
                (2, "ColdCanPoison", "PoisonColdMin", "PoisonColdMax"),
                (3, "FireCanPoison", "PoisonFireMin", "PoisonFireMax"),
            ];
            for (i, can, min_key, max_key) in others {
                if ctx.can_deal[i] && q.flag(cfg, can) {
                    let (min, max) = ailment_source_damage(&q, &dot_cfg, &base, ctx, i, chaos_flag);
                    out.push((min_key, min));
                    out.push((max_key, max));
                    total_min += min * non_chaos_mult;
                    total_max += max * non_chaos_mult;
                }
            }
            if ctx.can_deal[0] {
                let (min, max) = ailment_source_damage(&q, &dot_cfg, &base, ctx, 0, chaos_flag);
                out.push(("PoisonPhysicalMin", min));
                out.push(("PoisonPhysicalMax", max));
                total_min += min * non_chaos_mult;
                total_max += max * non_chaos_mult;
            }
            if crit_pass {
                crit_multi = crit_dot_multiplier(env, &q, &mut dot_cfg, "ChaosDotMultiplier");
                out.push(("CritPoisonDotMulti", crit_multi));
                crit_avg = (total_min + total_max) / 2.0 * crit_multi;
            } else {
                hit_multi = dot_multiplier(&q, &dot_cfg, "ChaosDotMultiplier");
                out.push(("PoisonDotMulti", hit_multi));
                hit_avg = (total_min + total_max) / 2.0 * hit_multi;
            }
        }
        out.push(("PoisonChanceOnHit", on_hit));
        out.push(("PoisonChanceOnCrit", on_crit));
        let effects = num(env, "RuthlessBlowAilmentEffect")
            * num(env, "FistOfWarDamageEffect")
            * p.out("AilmentWarcryEffect");
        let (chance, average) = ailment_damage((on_hit, on_crit), crit, hit_avg, crit_avg);
        out.push(("PoisonChance", chance));
        let base_val = average * misc(tables, "PoisonPercentBase") * effects;
        if base_val > 0.0 {
            poisoned = true;
            let mut eff_mult = 1.0;
            if env.mode_effective {
                let resist = resist_for_type(env, "Chaos", Some(&dot_cfg), tables);
                let taken = [
                    "DamageTaken",
                    "DamageTakenOverTime",
                    "ChaosDamageTaken",
                    "ChaosDamageTakenOverTime",
                ];
                eff_mult = dot_eff_mult(env, &dot_cfg, resist, &taken);
                global.push(("PoisonEffMult", eff_mult));
            }
            let stacks = if q.flag(None, "Condition:NonPoisonedOnly") {
                additional.min(stacks)
            } else {
                stacks
            };
            global.push(("PoisonStacks", stacks));
            let effect_mod = q.modv(Some(&dot_cfg), &["AilmentEffect"]);
            let cap = misc(tables, "DotDpsCap");
            let single = (base_val * effect_mod * rate_mod * eff_mult).min(cap);
            out.push(("PoisonDPS", single));
            out.push(("PoisonDamage", single * duration));
            let enemy = Q::enemy(env);
            let ground = q
                .max(None, "PoisonDpsAsCausticGround")
                .unwrap_or(0.0)
                .max(enemy.max("PoisonDpsAsCausticGround").unwrap_or(0.0));
            if ground > 0.0 {
                let dps = base_val * effect_mod * rate_mod * eff_mult * ground / 100.0;
                out.push(("CausticGroundDPS", dps.min(cap)));
                caustic = true;
            }
            if data_true(data, Key::ShowAverage) {
                out.push(("TotalPoisonAverageDamage", single * duration));
                out.push(("TotalPoisonDPS", single));
            } else {
                out.push(("TotalPoisonDPS", (single * stacks).min(cap)));
            }
            let global_crit = p.out("CritChance");
            let blend = blended_dot_multi(
                hit_multi,
                crit_multi,
                (on_hit, global_crit),
                (on_crit, global_crit),
            );
            if let Some(multi) = blend.filter(|_| env.build_breakdown) {
                out.push(("PoisonDotMulti", multi));
            }
        }
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
    for (k, v) in global {
        env.player.set(k, v);
    }
    if caustic {
        env.player.set_bool("CausticGroundFromPoison", true);
    }
    if poisoned {
        skill.flags.extend([SkillFlag::Poison, SkillFlag::Duration]);
    }
}

/// Ignite: chance, duration, stacks (for skills whose ignites stack), and damage per second.
fn ignite(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass, ctx: &Ctx) {
    let target = pass.target;
    let num = |env: &Env<'_>, k: &str| pget(env, target, k).unwrap_or(0.0);
    if !ctx.can_deal[3] || num(env, "IgniteChanceOnHit") + num(env, "IgniteChanceOnCrit") <= 0.0 {
        return;
    }
    let mut dot_cfg = ailment_cfg(skill, &pass.cfg, KeywordFlags::Ignite | KeywordFlags::FireDot);
    skill.named_cfgs.insert(cfg_name(pass, "ignite"), dot_cfg.clone());
    let cfg = Some(&pass.cfg);
    let tables = ctx.tables;
    let can_stack = skill.flags.contains(SkillFlag::IgniteCanStack);
    let mut out: Vec<(&str, f64)> = Vec::new();
    let mut global: Vec<(&str, f64)> = Vec::new();
    let mut igniting = false;
    let mut burning_ground = false;
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let data = &skill.skill_data;
        let p = &env.player;
        let crit = num(env, "CritChance");
        let (on_hit, on_crit) = chances(env, target, "Ignite");
        global.push(("IgniteChancePerHit", on_hit * (1.0 - crit / 100.0) + on_crit * crit / 100.0));
        let mut max_stacks = 1.0;
        if can_stack {
            max_stacks = q
                .override_number(cfg, "IgniteStacks")
                .unwrap_or_else(|| max_stacks + q.sum(ModType::Base, cfg, &["IgniteStacks"]));
        }
        let override_potential =
            q.override_number(None, "IgniteStackPotentialOverride").map(|o| o / max_stacks);
        global.push(("IgniteStacksMax", max_stacks));
        let rate_mod = (q.modv(cfg, &["IgniteBurnFaster"])
            + enemy.sum(ModType::Inc, &["SelfIgniteBurnFaster"]) / 100.0)
            / q.modv(cfg, &["IgniteBurnSlower"]);
        let duration_base = q
            .override_number(Some(&dot_cfg), "IgniteDurationBase")
            .unwrap_or_else(|| misc(tables, "IgniteDurationBase"));
        let list = [
            "EnemyIgniteDuration",
            "EnemyAilmentDuration",
            "EnemyElementalAilmentDuration",
            "DamagingAilmentDuration",
        ];
        let self_list =
            ["SelfIgniteDuration", "SelfAilmentDuration", "SelfElementalAilmentDuration"];
        let duration_mod = (q.modv(Some(&dot_cfg), &list) * enemy.modv(&self_list)).max(0.0);
        let duration = duration_base * duration_mod / rate_mod * ctx.debuff_mult;
        global.push(("IgniteDuration", duration));
        let chance = on_hit / 100.0 * (1.0 - crit / 100.0) + on_crit / 100.0 * crit / 100.0;
        // The average number of ignites on the enemy at once.
        let dps_mult = data_num(data, Key::DpsMultiplier).unwrap_or(1.0);
        let mut stacks = num(env, "HitChance") / 100.0 * chance * dps_mult;
        if !data_true(data, Key::TriggeredOnDeath) {
            let speed = p.get("HitSpeed").unwrap_or_else(|| p.out("Speed"));
            if let Some(cooldown) = pget(env, target, "Cooldown") {
                let time = pget(env, target, "HitTime").or_else(|| pget(env, target, "Time"));
                stacks = stacks * duration / cooldown.max(time.unwrap_or(f64::NAN));
            } else if speed > 0.0 {
                stacks = stacks * duration * speed;
            }
        }
        let potential = override_potential.unwrap_or(stacks / max_stacks);
        global.push(("IgniteStackPotential", potential));
        let roll = if potential > 1.0 {
            (stacks - (max_stacks - 1.0) / 2.0) / (stacks + 1.0) * 100.0
        } else {
            50.0
        };
        global.push(("IgniteRollAverage", roll));
        let base = base_damage(env, target);
        let fire_flag = TYPE_FLAGS[3];
        let (mut hit_avg, mut crit_avg) = (0.0, 0.0);
        let (mut hit_multi, mut crit_multi) = (1.0, 1.0);
        for crit_pass in [false, true] {
            dot_cfg.skill_cond.insert(Var::new("CriticalStrike"), crit_pass);
            let (mut total_min, mut total_max) = (0.0, 0.0);
            let sources = [
                (0, q.flag(cfg, "PhysicalCanIgnite"), fire_flag, "Physical"),
                (1, q.flag(cfg, "LightningCanIgnite"), fire_flag, "Lightning"),
                (2, q.flag(cfg, "ColdCanIgnite"), fire_flag, "Cold"),
                (3, !q.flag(cfg, "FireCannotIgnite"), 0, "Fire"),
                (4, q.flag(cfg, "ChaosCanIgnite"), fire_flag, "Chaos"),
            ];
            for (i, can, flags, ty) in sources {
                if ctx.can_deal[i] && can {
                    let (min, max) = ailment_source_damage(&q, &dot_cfg, &base, ctx, i, flags);
                    out.push((ignite_key(ty, "Min"), min));
                    out.push((ignite_key(ty, "Max"), max));
                    total_min += min;
                    total_max += max;
                }
            }
            let rolled = total_min + (total_max - total_min) * roll / 100.0;
            if crit_pass {
                crit_multi = crit_dot_multiplier(env, &q, &mut dot_cfg, "FireDotMultiplier");
                out.push(("CritIgniteDotMulti", crit_multi));
                crit_avg = rolled * crit_multi;
            } else {
                hit_multi = dot_multiplier(&q, &dot_cfg, "FireDotMultiplier");
                out.push(("IgniteDotMulti", hit_multi));
                hit_avg = rolled * hit_multi;
            }
            out.push(("IgniteTotalMin", total_min));
            out.push(("IgniteTotalMax", total_max));
        }
        // More ignites than the limit make a crit ignite more likely to be among them.
        let ailment_crit = 100.0 * (1.0 - (1.0 - crit / 100.0).powf(stacks.max(1.0)));
        let effects = num(env, "RuthlessBlowAilmentEffect")
            * num(env, "FistOfWarDamageEffect")
            * p.out("AilmentWarcryEffect");
        let (chance, average) = ailment_damage((on_hit, on_crit), ailment_crit, hit_avg, crit_avg);
        out.push(("IgniteChance", chance));
        let base_val = average * misc(tables, "IgnitePercentBase") * effects;
        if base_val > 0.0 {
            igniting = true;
            let fire_taken = [
                "DamageTaken",
                "DamageTakenOverTime",
                "FireDamageTaken",
                "FireDamageTakenOverTime",
                "ElementalDamageTaken",
            ];
            let mut eff_mult = 1.0;
            if env.mode_effective {
                eff_mult = if q.flag(cfg, "IgniteToChaos") {
                    let resist = resist_for_type(env, "Chaos", Some(&dot_cfg), tables);
                    let taken = [
                        "DamageTaken",
                        "DamageTakenOverTime",
                        "ChaosDamageTaken",
                        "ChaosDamageTakenOverTime",
                    ];
                    dot_eff_mult(env, &dot_cfg, resist, &taken)
                } else {
                    let resist = resist_for_type(env, "Fire", Some(&dot_cfg), tables);
                    dot_eff_mult(env, &dot_cfg, resist, &fire_taken)
                };
                global.push(("IgniteEffMult", eff_mult));
            }
            let effect_mod = q.modv(Some(&dot_cfg), &["AilmentEffect"]);
            let active = stacks.min(max_stacks);
            let cap = misc(tables, "DotDpsCap");
            let dps = (base_val * effect_mod * rate_mod * active * eff_mult).min(cap);
            out.push(("IgniteDPS", dps));
            let ground = q
                .max(None, "IgniteDpsAsBurningGround")
                .unwrap_or(0.0)
                .max(enemy.max("IgniteDpsAsBurningGround").unwrap_or(0.0));
            if ground > 0.0 {
                // Burning ground always takes fire damage.
                let resist = resist_for_type(env, "Fire", Some(&dot_cfg), tables);
                let fire_eff = dot_eff_mult(env, &dot_cfg, resist, &fire_taken);
                let ground_dps = base_val * effect_mod * rate_mod * fire_eff * ground / 100.0;
                global.push(("BurningGroundDPS", ground_dps.min(cap)));
                burning_ground = true;
            }
            let blend = blended_dot_multi(
                hit_multi,
                crit_multi,
                (on_hit, p.out("CritChance")),
                (on_crit, ailment_crit),
            );
            if let Some(multi) = blend.filter(|_| env.build_breakdown) {
                out.push(("IgniteDotMulti", multi));
            }
            global.push(("IgniteDamage", dps * duration));
            if can_stack {
                out.push(("IgniteDamage", dps * duration));
                out.push(("IgniteStacksMax", max_stacks));
                out.push(("TotalIgniteDPS", dps));
            }
        }
    }
    // PoB writes these to the main output first, then the pass's (the same table for a
    // non-attack), so the pass values win there.
    for (k, v) in global {
        env.player.set(k, v);
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
    if burning_ground {
        env.player.set_bool("BurningGroundFromIgnite", true);
    }
    if igniting {
        skill.flags.insert(SkillFlag::Ignite);
    }
}

/// The output names of one type's ignite damage (`Ignite<Type>Min`/`Max`).
fn ignite_key(ty: &str, end: &str) -> &'static str {
    match (ty, end) {
        ("Physical", "Min") => "IgnitePhysicalMin",
        ("Physical", _) => "IgnitePhysicalMax",
        ("Lightning", "Min") => "IgniteLightningMin",
        ("Lightning", _) => "IgniteLightningMax",
        ("Cold", "Min") => "IgniteColdMin",
        ("Cold", _) => "IgniteColdMax",
        ("Fire", "Min") => "IgniteFireMin",
        ("Fire", _) => "IgniteFireMax",
        ("Chaos", "Min") => "IgniteChaosMin",
        _ => "IgniteChaosMax",
    }
}

/// PoB's `calcAverageSourceDamage`: the hit and crit damage of the types that can inflict a
/// non-damaging ailment (its own type unless a mod stops it, others when a mod allows it).
fn average_source_damage(
    env: &Env<'_>,
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    target: PassTarget,
    ailment: &NonDamaging,
    ctx: &Ctx,
) -> (f64, f64) {
    let (mut hit, mut crit) = (0.0, 0.0);
    for (i, ty) in DAMAGE_TYPES.iter().enumerate() {
        let can = if *ty == ailment.associated {
            !q.flag(Some(cfg), &format!("{ty}Cannot{}", ailment.name))
        } else {
            q.flag(Some(cfg), &format!("{ty}Can{}", ailment.name))
        };
        if ctx.can_deal[i] && can {
            hit += pget(env, target, &format!("{ty}HitAverage")).unwrap_or(0.0);
            crit += pget(env, target, &format!("{ty}CritAverage")).unwrap_or(0.0);
        }
    }
    (hit, crit)
}

/// Non-damaging ailments: chilling areas, freeze, and the effect and duration of chill, shock,
/// scorch, brittle and sap.
fn non_damaging_ailments(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    pass: &mut Pass,
    ctx: &Ctx,
) {
    let target = pass.target;
    let num = |env: &Env<'_>, k: &str| pget(env, target, k).unwrap_or(0.0);
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut flags: Vec<SkillFlag> = Vec::new();
    let crit = num(env, "CritChance");
    // PoB also works out the enemy's ailment threshold here, for its breakdowns only.
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let types = &skill.skill_types;
        // Chilling areas (like Frost Wall's ground) chill without a hit.
        if types.contains(SkillType::ChillingArea) || types.contains(SkillType::NonHitChill) {
            flags.push(SkillFlag::Chill);
            let effect = (1.0 + q.sum(ModType::Inc, cfg, &["EnemyChillEffect"]) / 100.0)
                * q.more(cfg, &["EnemyChillEffect"])
                * enemy.modv(&["SelfChillEffect"]);
            out.push(("ChillEffectMod".into(), effect));
            let list =
                ["EnemyChillDuration", "EnemyAilmentDuration", "EnemyElementalAilmentDuration"];
            let self_list =
                ["SelfChillDuration", "SelfAilmentDuration", "SelfElementalAilmentDuration"];
            let inc = q.sum(ModType::Inc, cfg, &list) + enemy.sum(ModType::Inc, &self_list);
            let more = q.more(cfg, &list) * enemy.more_of(&self_list);
            out.push(("ChillDurationMod".into(), (1.0 + inc / 100.0) * more));
            // Maximum chill mods raise the cap for chilling areas too.
            let max = q
                .override_number(None, "ChillMax")
                .unwrap_or_else(|| 30.0 + q.sum(ModType::Base, None, &["ChillMax"]));
            out.push(("ChillSourceEffect".into(), max.min((10.0 * effect).floor())));
        }
    }
    // Freeze is worked out apart from the others.
    let freeze = non_damaging("Freeze").expect("freeze is a non-damaging ailment");
    let (on_hit, on_crit) = chances(env, target, "Freeze");
    if on_hit + on_crit > 0.0 {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let (hit, crit_dmg) = average_source_damage(env, &q, &pass.cfg, target, freeze, ctx);
        let (chance, damage) = ailment_damage((on_hit, on_crit), crit, hit, crit_dmg);
        out.push(("FreezeChance".into(), chance));
        if damage * q.more(cfg, &["FreezeAsThoughDealing"]) > 0.0 {
            flags.push(SkillFlag::Freeze);
            let list =
                ["EnemyFreezeDuration", "EnemyAilmentDuration", "EnemyElementalAilmentDuration"];
            let self_list = [
                "SelfFreezeDuration",
                "SelfElementalAilmentDuration",
                "SelfAilmentDuration",
                "HoarfrostFreezeDuration",
            ];
            let duration = 1.0
                + q.sum(ModType::Inc, cfg, &list) / 100.0
                + enemy.sum(ModType::Inc, &self_list) / 100.0;
            out.push(("FreezeDurationMod".into(), duration));
        }
    }
    // The others. PoB walks them with `pairs` (in no fixed order); each writes its own outputs.
    let never_from_crit = Q::player(env).flag("AilmentsAreNeverFromCrit");
    for ailment in NON_DAMAGING.iter().filter(|a| a.name != "Freeze") {
        let name = ailment.name;
        let (on_hit, on_crit) = chances(env, target, name);
        if on_hit + on_crit <= 0.0 {
            continue;
        }
        // The crit condition follows the ailment mode.
        let crit_mode = ctx.ailment_mode == "CRIT" && !never_from_crit;
        pass.cfg.skill_cond.insert(Var::new("CriticalStrike"), crit_mode);
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let (hit, crit_dmg) = average_source_damage(env, &q, &pass.cfg, target, ailment, ctx);
        let (chance, damage) = ailment_damage((on_hit, on_crit), crit, hit, crit_dmg);
        out.push((format!("{name}Chance"), chance));
        // Dealing no damage applies nothing.
        if damage * q.more(cfg, &[&format!("{name}AsThoughDealing")]) > 0.0 {
            flags.extend(ailment_flag(name));
            let list = [
                &format!("Enemy{name}Duration") as &str,
                "EnemyElementalAilmentDuration",
                "EnemyAilmentDuration",
            ];
            let self_list = [
                &format!("Self{name}Duration") as &str,
                "SelfElementalAilmentDuration",
                "SelfAilmentDuration",
            ];
            let inc = q.sum(ModType::Inc, cfg, &list) + enemy.sum(ModType::Inc, &self_list);
            let more = q.more(cfg, &list) * enemy.more_of(&self_list);
            let base = ailment.duration.unwrap_or(0.0);
            let duration = base * (1.0 + inc / 100.0) * more * ctx.debuff_mult;
            out.push((format!("{name}Duration"), duration));
            let effect = q.modv(cfg, &[&format!("Enemy{name}Effect")])
                * enemy.modv(&[&format!("Self{name}Effect")]);
            out.push((format!("{name}EffectMod"), effect));
        }
    }
    for (k, v) in out {
        pset(env, target, &k, v);
    }
    skill.flags.extend(flags);
}

/// Knockback chance and distance, and the enemy's stun threshold and stun duration.
fn knockback_and_stun(env: &mut Env<'_>, skill: &ActiveSkill<'_>, pass: &Pass) {
    let target = pass.target;
    let num = |k: &str| pget(env, target, k).unwrap_or(0.0);
    let crit = num("CritChance");
    let mut out: Vec<(&str, f64)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let knockback = (num("KnockbackChanceOnHit") * (1.0 - crit / 100.0)
            + num("KnockbackChanceOnCrit") * crit / 100.0
            + enemy.sum(ModType::Base, &["SelfKnockbackChance"]))
        .min(100.0);
        out.push(("KnockbackChance", knockback));
        if knockback > 0.0 {
            out.push(("KnockbackDistance", round(4.0 * q.modv(cfg, &["EnemyKnockbackDistance"]))));
        }
        // Reductions to the enemy's stun threshold past 75% have diminishing returns.
        let reduction = -q.sum(ModType::Inc, cfg, &["EnemyStunThreshold"]);
        let threshold = if reduction > 75.0 {
            1.0 - (75.0 + (reduction - 75.0) * 25.0 / (reduction - 50.0)) / 100.0
        } else {
            1.0 - reduction / 100.0
        };
        out.push(("EnemyStunThresholdMod", threshold));
        let base = data_num(&skill.skill_data, Key::BaseStunDuration).unwrap_or(0.35);
        let inc = q.sum(ModType::Inc, cfg, &["EnemyStunDuration"]);
        let inc_crit = q.sum(ModType::Inc, cfg, &["EnemyStunDurationOnCrit"]);
        let more = q.more(cfg, &["EnemyStunDuration"]);
        let double = (q.sum(ModType::Base, cfg, &["DoubleEnemyStunDurationChance"])
            + enemy.q().sum(ModType::Base, cfg, &names(&["SelfDoubleStunDurationChance"])))
        .min(100.0);
        let recovery = enemy.sum(ModType::Inc, &["StunRecovery"]);
        let minimum = base * more / (1.0 + recovery / 100.0);
        // PoB also tracks the shortest and longest stun for its breakdowns.
        let mut duration = if inc_crit != 0.0 && crit != 0.0 {
            if crit == 100.0 {
                minimum * (1.0 + (inc + inc_crit) / 100.0)
            } else {
                minimum * (1.0 + (inc + inc_crit * crit / 100.0) / 100.0)
            }
        } else {
            minimum * (1.0 + inc / 100.0)
        };
        if double != 0.0 {
            duration *= 1.0 + double / 100.0;
        }
        out.push(("EnemyStunDuration", duration));
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
}

/// Impale: how much of each hit is stored and dealt again, against the enemy's armour.
fn impale(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, pass: &Pass, ctx: &Ctx) {
    let target = pass.target;
    let num = |env: &Env<'_>, k: &str| pget(env, target, k).unwrap_or(0.0);
    let (chance, chance_on_crit) = (num(env, "ImpaleChance"), num(env, "ImpaleChanceOnCrit"));
    if !ctx.can_deal[0] || chance + chance_on_crit <= 0.0 {
        return;
    }
    skill.flags.insert(SkillFlag::Impale);
    let tables = ctx.tables;
    let mut out: Vec<(&str, f64)> = Vec::new();
    let mut global: Vec<(&str, f64)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let cfg = Some(&pass.cfg);
        let crit = num(env, "CritChance") / 100.0;
        let impale_chance =
            (chance / 100.0).min(1.0) * (1.0 - crit) + (chance_on_crit / 100.0).min(1.0) * crit;
        let max_stacks = q.sum(ModType::Base, cfg, &["ImpaleStacksMax"])
            * (1.0 + q.sum(ModType::Base, cfg, &["ImpaleAdditionalDurationChance"]) / 100.0);
        let config_stacks = enemy.q().sum(ModType::Base, cfg, &names(&["Multiplier:ImpaleStacks"]));
        let stacks = max_stacks.min(config_stacks);
        let on_bleed = q.sum(ModType::Inc, cfg, &["ImpaleEffectOnBleed"])
            * (q.sum(ModType::Base, cfg, &["BleedChance"]) / 100.0).min(1.0);
        let inc = (q.sum(ModType::Inc, cfg, &["ImpaleEffect"]) + on_bleed) / 100.0;
        let more = round_dec(q.more(cfg, &["ImpaleEffect"]), 2);
        let stored = misc(tables, "ImpaleStoredDamageBase") * (1.0 + inc) * more;
        let hit_mod = stored * stacks;
        let armour = enemy.val("Armour").max(0.0);
        let stored_hit = num(env, "impaleStoredHitAvg");
        let armour_reduction = crate::estimates::armour_reduction_f(armour, hit_mod * stored_hit);
        let mut resist = (enemy.sum(ModType::Base, &["PhysicalDamageReduction"])
            + q.sum(ModType::Base, cfg, &["EnemyImpalePhysicalDamageReduction"])
            + armour_reduction)
            .max(0.0)
            .min(misc(tables, "EnemyPhysicalDamageReductionCap"));
        if q.flag(cfg, "IgnoreEnemyImpalePhysicalDamageReduction") {
            resist = 0.0;
        }
        // Impale damage counts as a hit for the enemy's damage taken.
        let taken_cfg = ModCfg { flags: ModFlags::Hit, ..ModCfg::default() };
        let list = names(&["DamageTaken", "PhysicalDamageTaken", "ReflectedDamageTaken"]);
        let e = enemy.q();
        let taken = (1.0 + e.sum(ModType::Inc, Some(&taken_cfg), &list) / 100.0)
            * e.more(Some(&taken_cfg), &list);
        let modifier = hit_mod * (1.0 - resist / 100.0) * impale_chance * taken;
        global.push(("ImpaleStacksMax", max_stacks));
        global.push(("ImpaleStacks", stacks));
        out.push(("ImpaleStoredDamage", stored * 100.0));
        out.push(("ImpaleModifier", 1.0 + modifier));
    }
    for (k, v) in global {
        env.player.set(k, v);
    }
    for (k, v) in out {
        pset(env, target, k, v);
    }
}

/// Merges the hands' ailment, knockback and impale stats after the passes (attacks only).
fn merge_hands(env: &mut Env<'_>, skill: &ActiveSkill<'_>) {
    use Combine::{Average, Chance, ChanceAilment, Dps};
    let show_average = data_true(&skill.skill_data, Key::ShowAverage);
    let mut list: Vec<(&'static str, Combine)> = vec![
        ("BleedChance", Average),
        ("BleedDPS", ChanceAilment("BleedChance")),
        ("PoisonChance", Average),
        ("PoisonDPS", Chance("PoisonChance")),
        ("CausticGroundDPS", Chance("PoisonChance")),
        ("TotalPoisonDPS", Dps),
        ("PoisonDamage", Chance("PoisonChance")),
    ];
    list.push(if show_average {
        ("TotalPoisonAverageDamage", Dps)
    } else {
        ("TotalPoisonStacks", Dps)
    });
    list.push(("IgniteChance", Average));
    list.push(("IgniteDPS", ChanceAilment("IgniteChance")));
    if skill.flags.contains(SkillFlag::IgniteCanStack) {
        list.push(("IgniteDamage", Chance("IgniteChance")));
        if show_average {
            list.push(("TotalIgniteAverageDamage", Dps));
        }
        list.push(("IgniteStacksMax", Dps));
        list.push(("TotalIgniteDPS", Dps));
    }
    for stat in [
        "ChillEffectMod",
        "ChillDuration",
        "ShockChance",
        "ShockDuration",
        "ShockEffectMod",
        "FreezeChance",
        "FreezeDurationMod",
        "ScorchChance",
        "ScorchEffectMod",
        "ScorchDuration",
        "BrittleChance",
        "BrittleEffectMod",
        "BrittleDuration",
        "SapChance",
        "SapEffectMod",
        "SapDuration",
        "ImpaleChance",
        "ImpaleStoredDamage",
    ] {
        list.push((stat, Average));
    }
    list.push(("ImpaleModifier", Chance("ImpaleChance")));
    for (stat, mode) in list {
        combine_stat(env, skill, stat, mode);
    }
}
