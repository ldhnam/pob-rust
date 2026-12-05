//! Damage estimates: a port of PoB's `calcs.buildDefenceEstimations` (`CalcDefence.lua`).
//!
//! After the defence pass, PoB estimates what enemy hits do to the player. It runs these steps
//! in order, and this file keeps that order:
//! 1. the chance not to be hit (evade, dodge, avoid);
//! 2. the enemy's damage per type, from the config tab and enemy mods, with crits and
//!    conversion;
//! 3. damage "taken as" another type, and the damage taken multipliers for hits, reflects and
//!    damage over time;
//! 4. each type's damage after resistances, armour and flat reductions;
//! 5. stun threshold, avoidance and duration;
//! 6. the life that can be recovered, and the pools (life loss prevention, energy shield
//!    bypass, Mind over Matter, guard, aegis, allies that take damage first);
//! 7. hits to die and effective health, recoup, maximum hit taken, effective health against
//!    damage over time, and degeneration.
//!
//! Draining the pools hit by hit lives in `pools.rs`. The formulas are written out in
//! `docs/11-calc-formulas.md`.

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_mods::ModCfg;
use pob_types::{KeywordFlags, ModFlags, ModType};
use serde_json::Value;

use crate::env::Env;
use crate::pools::{ALLY_POOLS, DAMAGE_TYPES, is_elemental, life_hit_pool};
use crate::tools::{Q, misc, round};

/// PoB's `hitSourceList`.
const HIT_SOURCES: [&str; 2] = ["Attack", "Spell"];

/// `[name, "Elemental<suffix>"]` for elements, `[name]` otherwise (PoB's
/// `isElemental[damageType] and "Elemental..." or nil` in a name list).
fn names_with_elemental(name: String, damage: &str, suffix: &str) -> Vec<String> {
    let mut list = vec![name];
    if is_elemental(damage) {
        list.push(format!("Elemental{suffix}"));
    }
    list
}

/// Borrowed string slices of owned names, for the query helpers.
fn strs(list: &[String]) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}

/// PoB's `tonumber(value)`: numbers as they are, and strings that read as numbers.
fn to_number(value: Option<&ConfigValue>) -> Option<f64> {
    match value? {
        ConfigValue::Number(n) => Some(*n),
        ConfigValue::String(s) => s.trim().parse().ok(),
        ConfigValue::Bool(_) => None,
    }
}

/// A config tab number: the input, else nothing (PoB's `env.configInput[name]`).
fn input(env: &Env<'_>, name: &str) -> Option<f64> {
    to_number(env.config_input.get(name))
}

/// A config tab placeholder number (PoB's `env.configPlaceholder[name]`).
fn placeholder(env: &Env<'_>, name: &str) -> Option<f64> {
    to_number(env.config_placeholder.get(name))
}

/// PoB's `calcs.armourReductionF`: the percentage of a hit of `raw` damage that `armour` stops.
pub(crate) fn armour_reduction_f(armour: f64, raw: f64) -> f64 {
    if armour == 0.0 && raw == 0.0 {
        return 0.0;
    }
    armour / (armour + raw * 5.0) * 100.0
}

/// PoB's `calcs.armourReduction`: [`armour_reduction_f`], rounded.
fn armour_reduction(armour: f64, raw: f64) -> f64 {
    round(armour_reduction_f(armour, raw))
}

/// Where each damage type's damage goes after "taken as" mods, in percent (PoB's
/// `actor.damageShiftTable`): `shift[from][to]`.
pub type ShiftTable = BTreeMap<&'static str, BTreeMap<&'static str, f64>>;

/// What the later steps of the estimates need from the earlier ones.
#[derive(Debug, Clone, Default)]
pub struct Estimates {
    /// The config tab's enemy damage type (`Average`, `Melee`, `Spell`, ...).
    pub damage_category: String,
    /// Damage shifts for hits and for damage over time.
    pub hit_shift: ShiftTable,
    pub dot_shift: ShiftTable,
}

/// PoB's `calcs.buildDefenceEstimations` for the player, as far as it is ported (see the file
/// comment).
pub fn defence_estimations(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) -> Estimates {
    let damage_category = match env.config_input.get("enemyDamageType") {
        Some(ConfigValue::String(s)) => s.clone(),
        _ => "Average".to_string(),
    };
    let mut est = Estimates { damage_category, ..Estimates::default() };
    if est.damage_category != "DamageOverTime" {
        not_hit_chances(env, &est);
    }
    enemy_damage(env, &est, tables);
    damage_taken_as(env, &mut est);
    taken_multipliers(env);
    incoming_hits(env, &est, tables);
    stun(env, &est, tables);
    life_recoverable(env, tables);
    life_loss_prevention(env);
    energy_shield_bypass(env);
    mind_over_matter(env);
    guard_and_aegis(env);
    allies_taken_before_you(env, &est);
    total_pools(env);
    if est.damage_category != "DamageOverTime" {
        hits_to_die(env, &est, tables);
        recoup_recovery(env);
    }
    life_loss_over_time(env);
    pvp_scaling(env, tables);
    maximum_hit_taken(env, &est, tables);
    for damage in DAMAGE_TYPES {
        let pool = env.player.out(&format!("{damage}TotalPool"));
        let dot_mult = env.player.out(&format!("{damage}TakenDotMult"));
        env.player.set(&format!("{damage}DotEHP"), pool / dot_mult);
    }
    degens(env, &est, tables);
    est
}

/// The chance for each kind of hit not to hit: evade, dodge and avoidance combined.
fn not_hit_chances(env: &mut Env<'_>, est: &Estimates) {
    let p = &env.player;
    let o = |name: &str| p.out(name);
    let worst_of = input(env, "EHPUnluckyWorstOf").unwrap_or(1.0);
    let avoid_all = 1.0 - o("AvoidAllDamageFromHitsChance") / 100.0;
    let attack_dodge = 1.0 - o("EffectiveAttackDodgeChance") / 100.0;
    let spell_dodge = 1.0 - o("EffectiveSpellDodgeChance") / 100.0;
    // Projectile avoidance doesn't count when some damage type can be avoided instead.
    let projectiles = if p.truthy("specificTypeAvoidance") {
        1.0
    } else {
        1.0 - o("AvoidProjectilesChance") / 100.0
    };
    let melee = 100.0 - (1.0 - o("MeleeEvadeChance") / 100.0) * attack_dodge * avoid_all * 100.0;
    let projectile = 100.0
        - (1.0 - o("ProjectileEvadeChance") / 100.0)
            * attack_dodge
            * avoid_all
            * projectiles
            * 100.0;
    let spell = 100.0 - spell_dodge * avoid_all * 100.0;
    let spell_projectile = 100.0 - spell_dodge * avoid_all * projectiles * 100.0;
    let untyped = 100.0 - avoid_all * 100.0;
    let average = (melee + projectile + spell + spell_projectile) / 4.0;
    // PoB divides the two evade chances by 4 (see docs/upstream-quirks.md, Q34).
    let average_evade = (o("MeleeEvadeChance") + o("ProjectileEvadeChance")) / 4.0;
    let mut values: BTreeMap<String, f64> = BTreeMap::new();
    for (name, value) in [
        ("MeleeNotHitChance", melee),
        ("ProjectileNotHitChance", projectile),
        ("SpellNotHitChance", spell),
        ("SpellProjectileNotHitChance", spell_projectile),
        ("UntypedNotHitChance", untyped),
        ("AverageNotHitChance", average),
        ("AverageEvadeChance", average_evade),
    ] {
        values.insert(name.to_string(), value);
    }
    let category = &est.damage_category;
    let lookup = |name: String| values.get(&name).copied().or_else(|| p.get(&name));
    let mut not_hit = lookup(format!("{category}NotHitChance")).unwrap_or(0.0);
    let mut evade = lookup(format!("{category}EvadeChance")).unwrap_or(0.0);
    // "Unlucky" config for effective health: worst of 2 (or 4) rolls.
    if worst_of > 1.0 {
        not_hit = not_hit / 100.0 * not_hit;
        evade = evade / 100.0 * evade;
        if worst_of == 4.0 {
            not_hit = not_hit / 100.0 * not_hit;
            evade = evade / 100.0 * evade;
        }
    }
    values.insert("ConfiguredNotHitChance".into(), not_hit);
    values.insert("ConfiguredEvadeChance".into(), evade);
    for (name, value) in values {
        env.player.set(&name, value);
    }
}

/// The enemy's damage per type: config tab values (or their placeholders) plus enemy mods,
/// with its crits, physical conversion and damage multipliers.
fn enemy_damage(env: &mut Env<'_>, est: &Estimates, tables: &BTreeMap<String, Value>) {
    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = Q::player(env);
        let enemy = Q::enemy(env);
        let damage_mult = |types: &[&str]| {
            let mut list = vec!["Damage".to_string()];
            for t in types {
                list.push(format!("{t}Damage"));
            }
            for t in types {
                if is_elemental(t) {
                    list.push("ElementalDamage".into());
                }
            }
            enemy.modv(&strs(&list))
        };
        let mut total_in = 0.0;
        let mut total = 0.0;
        if est.damage_category == "DamageOverTime" {
            for damage in DAMAGE_TYPES {
                out.push((format!("{damage}EnemyPen"), 0.0));
                out.push((format!("{damage}EnemyDamageMult"), damage_mult(&[damage])));
                out.push((format!("{damage}EnemyOverwhelm"), 0.0));
                out.push((format!("{damage}EnemyDamage"), 0.0));
            }
        } else {
            let crit_chance = if enemy.flag("NeverCrit") {
                0.0
            } else if enemy.flag("AlwaysCrit") {
                100.0
            } else {
                let base = q
                    .override_number("enemyCritChance")
                    .or_else(|| input(env, "enemyCritChance"))
                    .or_else(|| placeholder(env, "enemyCritChance"))
                    .unwrap_or(0.0);
                let inc = 1.0
                    + q.sum(ModType::Inc, &["EnemyCritChance"]) / 100.0
                    + enemy.sum(ModType::Inc, &["CritChance"]) / 100.0;
                let evade = 1.0 - env.player.out("ConfiguredEvadeChance") / 100.0;
                (base * inc * evade).clamp(0.0, 100.0)
            };
            out.push(("EnemyCritChance".into(), crit_chance));
            let crit_damage = (input(env, "enemyCritDamage")
                .or_else(|| placeholder(env, "enemyCritDamage"))
                .unwrap_or(0.0)
                + enemy.sum(ModType::Base, &["CritMultiplier"]))
            .max(0.0);
            let crit_effect = 1.0
                + crit_chance / 100.0
                    * (crit_damage / 100.0)
                    * (1.0 - env.player.out("CritExtraDamageReduction") / 100.0);
            out.push(("EnemyCritEffect".into(), crit_effect));
            // Enemy min/max damage mods match any keyword flags.
            let enemy_cfg = ModCfg { keyword_flags: !KeywordFlags::MatchAll, ..ModCfg::default() };
            // Damage converted from one type into another: `conversion[to][from]`.
            let mut conversion: BTreeMap<&str, BTreeMap<&str, f64>> = BTreeMap::new();
            for damage in DAMAGE_TYPES {
                let mult = damage_mult(&[damage]);
                let mut enemy_damage = input(env, &format!("enemy{damage}Damage"))
                    .or_else(|| placeholder(env, &format!("enemy{damage}Damage")))
                    .unwrap_or(0.0);
                let pen = input(env, &format!("enemy{damage}Pen"))
                    .or_else(|| placeholder(env, &format!("enemy{damage}Pen")))
                    .unwrap_or(0.0);
                // PoB looks up the placeholder `enemy<type>enemyOverwhelm`, which never exists
                // (see docs/upstream-quirks.md, Q36).
                let mut overwhelm = input(env, &format!("enemy{damage}Overwhelm"))
                    .or_else(|| placeholder(env, &format!("enemy{damage}enemyOverwhelm")))
                    .unwrap_or(0.0);
                let sum_cfg = |name: &str| enemy.sum_cfg(ModType::Base, &enemy_cfg, &[name]);
                enemy_damage +=
                    (sum_cfg(&format!("{damage}Min")) + sum_cfg(&format!("{damage}Max"))) / 2.0;

                let mut conversion_total = 0.0;
                if damage == "Physical" {
                    let mut skill: BTreeMap<&str, f64> = BTreeMap::new();
                    let mut plain: BTreeMap<&str, f64> = BTreeMap::new();
                    for to in DAMAGE_TYPES {
                        skill.insert(to, sum_cfg(&format!("{damage}DamageSkillConvertTo{to}")));
                        plain.insert(to, sum_cfg(&format!("{damage}DamageConvertTo{to}")));
                    }
                    let mut total_skill: f64 = skill.values().sum();
                    let mut total_plain: f64 = plain.values().sum();
                    // Conversion is capped at 100%, skill conversion first.
                    if total_skill > 100.0 {
                        let m = 100.0 / total_skill;
                        total_skill *= m;
                        total_plain = 0.0;
                        skill.values_mut().for_each(|v| *v *= m);
                        plain.values_mut().for_each(|v| *v = 0.0);
                    } else if total_plain + total_skill > 100.0 {
                        let m = (100.0 - total_skill) / total_plain;
                        total_plain *= m;
                        plain.values_mut().for_each(|v| *v *= m);
                    }
                    conversion_total = total_plain + total_skill;
                    for to in DAMAGE_TYPES {
                        let gain_as = sum_cfg(&format!("{damage}DamageGainAs{to}")) / 100.0;
                        let mut percent = plain[to] / 100.0;
                        let mut skill_percent = skill[to] / 100.0;
                        if skill_percent > 0.0 {
                            if to != "Chaos" {
                                // Monster skills convert more physical damage at higher levels.
                                let level = env.enemy_level as usize;
                                let bonus = tables["misc.json"]["monsterPhysConversionMultiTable"]
                                    [level.saturating_sub(1)]
                                .as_f64()
                                .unwrap_or(0.0);
                                skill_percent *= 1.0 + bonus / 100.0;
                            }
                            percent += skill_percent;
                        }
                        if gain_as > 0.0 || percent > 0.0 {
                            conversion
                                .entry(to)
                                .or_default()
                                .insert(damage, enemy_damage * gain_as + enemy_damage * percent);
                        }
                    }
                }
                // PoB adds physical overwhelm to every damage type.
                overwhelm += enemy.sum(ModType::Base, &["PhysicalOverwhelm"])
                    + q.sum(ModType::Base, &["EnemyPhysicalOverwhelm"]);
                out.push((format!("{damage}EnemyPen"), pen));
                out.push((format!("{damage}EnemyDamageMult"), mult));
                out.push((format!("{damage}EnemyOverwhelm"), overwhelm));
                total_in += enemy_damage;
                let mut damage_out =
                    enemy_damage * (1.0 - conversion_total / 100.0) * mult * crit_effect;
                if let Some(from_types) = conversion.get(damage) {
                    for (from, converted) in from_types {
                        damage_out += converted * damage_mult(&[damage, from]) * crit_effect;
                    }
                }
                total += damage_out;
                out.push((format!("{damage}EnemyDamage"), damage_out));
            }
        }
        out.push(("totalEnemyDamageIn".into(), total_in));
        out.push(("totalEnemyDamage".into(), total));
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
}

/// Damage "taken as" another type: the shift tables, and each type's damage after shifting.
fn damage_taken_as(env: &mut Env<'_>, est: &mut Estimates) {
    {
        let q = Q::player(env);
        for damage in DAMAGE_TYPES {
            let mut hit: BTreeMap<&str, f64> = BTreeMap::new();
            let mut dot: BTreeMap<&str, f64> = BTreeMap::new();
            let (mut hit_total, mut dot_total) = (0.0, 0.0);
            for dest in DAMAGE_TYPES.iter().filter(|d| **d != damage) {
                // `<type><middle><dest>`, plus `Elemental<middle><dest>` for elements.
                let sum = |middle: &str| {
                    let list = names_with_elemental(
                        format!("{damage}{middle}{dest}"),
                        damage,
                        &format!("{middle}{dest}"),
                    );
                    q.sum(ModType::Base, &strs(&list))
                };
                let taken_as = sum("DamageTakenAs");
                let dot_value = taken_as + sum("DamageTakenOverTimeAs");
                dot_total += dot_value;
                dot.insert(dest, dot_value);
                let hit_value = taken_as + sum("DamageFromHitsTakenAs");
                hit_total += hit_value;
                hit.insert(dest, hit_value);
            }
            dot.insert(damage, (100.0 - dot_total).max(0.0));
            hit.insert(damage, (100.0 - hit_total).max(0.0));
            est.dot_shift.insert(damage, dot);
            est.hit_shift.insert(damage, hit);
        }
    }
    let mut taken: BTreeMap<&str, f64> = BTreeMap::new();
    for damage in DAMAGE_TYPES {
        let enemy_damage = env.player.out(&format!("{damage}EnemyDamage"));
        taken.insert(damage, enemy_damage * est.hit_shift[damage][damage] / 100.0);
    }
    for damage in DAMAGE_TYPES {
        let enemy_damage = env.player.out(&format!("{damage}EnemyDamage"));
        for to in DAMAGE_TYPES.iter().filter(|t| **t != damage) {
            *taken.get_mut(to).unwrap() += enemy_damage * est.hit_shift[damage][to] / 100.0;
        }
    }
    let mut total = 0.0;
    for damage in DAMAGE_TYPES {
        total += taken[damage];
        env.player.set(&format!("{damage}TakenDamage"), taken[damage]);
    }
    env.player.set("totalTakenDamage", total);
}

/// Damage taken multipliers for hits (by source), reflected damage and damage over time.
fn taken_multipliers(env: &mut Env<'_>) {
    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = Q::player(env);
        let p = &env.player;
        let inc = |list: &[String]| q.sum(ModType::Inc, &strs(list));
        let more = |list: &[String]| q.more_of(&strs(list));
        let pair = |a: &str, b: String| vec![a.to_string(), b];
        for damage in DAMAGE_TYPES {
            let elemental = is_elemental(damage);
            // Adds the elemental version of a name to the running totals.
            let elemental_part = |name: &str, inc_total: &mut f64, more_total: &mut f64| {
                if elemental {
                    *inc_total += inc(&[name.to_string()]);
                    *more_total *= more(&[name.to_string()]);
                }
            };
            let mut base_inc = inc(&pair("DamageTaken", format!("{damage}DamageTaken")));
            let mut base_more = more(&pair("DamageTaken", format!("{damage}DamageTaken")));
            elemental_part("ElementalDamageTaken", &mut base_inc, &mut base_more);

            // Hits.
            let when_hit = pair("DamageTakenWhenHit", format!("{damage}DamageTakenWhenHit"));
            let mut taken_inc = base_inc + inc(&when_hit);
            let mut taken_more = base_more * more(&when_hit);
            elemental_part("ElementalDamageTakenWhenHit", &mut taken_inc, &mut taken_more);
            let hit_mult = ((1.0 + taken_inc / 100.0) * taken_more).max(0.0);
            out.push((format!("{damage}TakenHitMult"), hit_mult));
            for source in HIT_SOURCES {
                let name = format!("{source}DamageTaken");
                let source_inc = taken_inc + inc(std::slice::from_ref(&name));
                let source_more = taken_more * more(&[name]);
                let mult = ((1.0 + source_inc / 100.0) * source_more).max(0.0);
                // PoB overwrites the per-source total for each damage type, so the last one
                // (chaos) stays.
                out.push((format!("{source}TakenHitMult"), mult));
                out.push((format!("{damage}{source}TakenHitMult"), mult));
            }
            // Reflected damage.
            let reflect = pair("ReflectedDamageTaken", format!("{damage}ReflectedDamageTaken"));
            taken_inc += inc(&reflect);
            taken_more *= more(&reflect);
            elemental_part("ElementalReflectedDamageTaken", &mut taken_inc, &mut taken_more);
            out.push((
                format!("{damage}TakenReflect"),
                ((1.0 + taken_inc / 100.0) * taken_more).max(0.0),
            ));

            // Damage over time.
            let over_time = pair("DamageTakenOverTime", format!("{damage}DamageTakenOverTime"));
            let mut dot_inc = base_inc + inc(&over_time);
            let mut dot_more = base_more * more(&over_time);
            elemental_part("ElementalDamageTakenOverTime", &mut dot_inc, &mut dot_more);
            let resist = if q.flag(&format!("SelfIgnore{damage}Resistance")) {
                0.0
            } else {
                p.get(&format!("{damage}ResistOverTime"))
                    .or_else(|| p.get(&format!("{damage}Resist")))
                    .unwrap_or(0.0)
            };
            let reduction = if q.flag(&format!("SelfIgnoreBase{damage}DamageReduction")) {
                0.0
            } else {
                p.out(&format!("Base{damage}DamageReduction"))
            };
            let dot_mult = ((1.0 - resist / 100.0)
                * (1.0 - reduction / 100.0)
                * (1.0 + dot_inc / 100.0)
                * dot_more)
                .max(0.0);
            out.push((format!("{damage}TakenDotMult"), dot_mult));
        }
    }
    // PoB's reflect check is switched off and always leaves this false.
    env.player.set_bool("AnyTakenReflect", false);
    for (name, value) in out {
        env.player.set(&name, value);
    }
}

/// Each type's damage per hit after resistances, armour, flat reductions and multipliers.
fn incoming_hits(env: &mut Env<'_>, est: &Estimates, tables: &BTreeMap<String, Value>) {
    let category = est.damage_category.as_str();
    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = Q::player(env);
        let enemy = Q::enemy(env);
        let p = &env.player;
        let attack_like = matches!(category, "Melee" | "Projectile" | "Average");
        let impale_cfg = ModCfg {
            flags: if attack_like { ModFlags::Attack } else { ModFlags::empty() },
            ..ModCfg::default()
        };
        // PoB subtracts the avoid chance as a fraction although it is a percentage
        // (see docs/upstream-quirks.md, Q37).
        let impale_chance = enemy.sum_cfg(ModType::Base, &impale_cfg, &["ImpaleChance"])
            * if category == "Average" { 0.5 } else { 1.0 }
            * (1.0 - p.out("ImpaleAvoidChance"));
        let dr_max = p.out("DamageReductionMax");
        let mut total_hit = 0.0;
        for damage in DAMAGE_TYPES {
            let resist = if q.flag(&format!("SelfIgnore{damage}Resistance")) {
                0.0
            } else {
                p.get(&format!("{damage}ResistWhenHit"))
                    .or_else(|| p.get(&format!("{damage}Resist")))
                    .unwrap_or(0.0)
            };
            let reduction = if q.flag(&format!("SelfIgnoreBase{damage}DamageReduction")) {
                0.0
            } else {
                p.get(&format!("Base{damage}DamageReductionWhenHit"))
                    .or_else(|| p.get(&format!("Base{damage}DamageReduction")))
                    .unwrap_or(0.0)
            };
            let pen = if q.flag_any(&[
                &format!("SelfIgnore{damage}Resistance"),
                &format!("EnemyCannotPen{damage}Resistance"),
            ]) {
                0.0
            } else {
                p.out(&format!("{damage}EnemyPen"))
            };
            let overwhelm = if q.flag(&format!("SelfIgnore{damage}DamageReduction")) {
                0.0
            } else {
                p.out(&format!("{damage}EnemyOverwhelm"))
            };
            let incoming = p.out(&format!("{damage}TakenDamage"));
            let mut impale = if impale_chance > 0.0 && damage == "Physical" {
                incoming * misc(tables, "ImpaleStoredDamageBase")
            } else {
                0.0
            };
            let armour_applies = if q.flag(&format!("ArmourDoesNotApplyTo{damage}DamageTaken")) {
                0.0
            } else {
                q.sum(ModType::Base, &[&format!("ArmourAppliesTo{damage}DamageTaken")])
            }
            .min(100.0);
            let mut applied_armour =
                (p.out("Armour") * armour_applies / 100.0) * (1.0 + p.out("ArmourDefense"));
            let ward_based = damage == "Physical" && q.flag("PhysicalReductionBasedOnWard");
            if ward_based {
                let percent =
                    q.override_number("PhysicalReductionBasedOnWardPercent").unwrap_or(0.0);
                applied_armour = p.out("Ward") * percent / 100.0;
            }
            let res_mult = 1.0 - (resist - pen) / 100.0;
            let sum = |list: &[String]| q.sum(ModType::Base, &strs(list));
            let mut taken_flat = sum(&[
                "DamageTaken".into(),
                format!("{damage}DamageTaken"),
                "DamageTakenWhenHit".into(),
                format!("{damage}DamageTakenWhenHit"),
            ]);
            taken_flat += match category {
                "Melee" | "Projectile" => sum(&[
                    "DamageTakenFromAttacks".into(),
                    format!("{damage}DamageTakenFromAttacks"),
                    format!("{damage}DamageTakenFrom{category}Attacks"),
                ]),
                "Spell" | "SpellProjectile" => sum(&[
                    "DamageTakenFromSpells".into(),
                    format!("{damage}DamageTakenFromSpells"),
                    format!("{damage}DamageTakenFromSpellProjectiles"),
                ]),
                "Average" => {
                    sum(&[
                        "DamageTakenFromAttacks".into(),
                        format!("{damage}DamageTakenFromAttacks"),
                    ]) / 2.0
                        + sum(&[format!("{damage}DamageTakenFromProjectileAttacks")]) / 4.0
                        + sum(&[
                            "DamageTakenFromSpells".into(),
                            format!("{damage}DamageTakenFromSpells"),
                        ]) / 2.0
                        + sum(&[
                            "DamageTakenFromSpellProjectiles".into(),
                            format!("{damage}DamageTakenFromSpellProjectiles"),
                        ]) / 4.0
                }
                _ => 0.0,
            };
            out.push((format!("{damage}takenFlat"), taken_flat));
            let (mut armour_reduct, mut impale_armour_reduct) = (0.0, 0.0);
            if armour_applies > 0.0 || ward_based {
                armour_reduct = armour_reduction(applied_armour, incoming * res_mult).min(dr_max);
                if impale > 0.0 {
                    impale_armour_reduct =
                        armour_reduction(applied_armour, impale * res_mult).min(dr_max);
                }
            }
            let total_reduct = (armour_reduct + reduction).min(dr_max);
            let reduct_mult = 1.0 - (total_reduct - overwhelm).min(dr_max).max(0.0) / 100.0;
            out.push((format!("{damage}DamageReduction"), 100.0 - reduct_mult * 100.0));
            let reflect = p.out(&format!("{damage}TakenReflect"));
            if impale > 0.0 {
                let impale_reduct = (impale_armour_reduct + reduction).min(dr_max);
                // Left to right, as PoB multiplies.
                impale = impale
                    * res_mult
                    * (1.0 - (impale_reduct - overwhelm).min(dr_max).max(0.0) / 100.0);
                impale = impale * impale_chance / 100.0 * 5.0 * reflect;
            }
            let suppression = p.out("EffectiveSpellSuppressionChance");
            let suppression_effect = p.out("SpellSuppressionEffect");
            let (taken_mult, suppress_mult) = match category {
                "Melee" | "Projectile" => (p.out(&format!("{damage}AttackTakenHitMult")), 1.0),
                "Spell" | "SpellProjectile" => (
                    p.out(&format!("{damage}SpellTakenHitMult")),
                    if suppression == 100.0 { 1.0 - suppression_effect / 100.0 } else { 1.0 },
                ),
                "Average" => (
                    (p.out(&format!("{damage}SpellTakenHitMult"))
                        + p.out(&format!("{damage}AttackTakenHitMult")))
                        / 2.0,
                    if suppression == 100.0 { 1.0 - suppression_effect / 100.0 / 2.0 } else { 1.0 },
                ),
                _ => (p.out(&format!("{damage}TakenHitMult")), 1.0),
            };
            out.push((format!("{damage}EffectiveAppliedArmour"), applied_armour));
            out.push((format!("{damage}ResistTakenHitMulti"), res_mult));
            let after_reduction = taken_mult * suppress_mult;
            out.push((format!("{damage}AfterReductionTakenHitMulti"), after_reduction));
            let base_mult = res_mult * reduct_mult;
            out.push((format!("{damage}BaseTakenHitMult"), base_mult * after_reduction));
            let taken_hit =
                (incoming * base_mult + taken_flat).max(0.0) * taken_mult * suppress_mult + impale;
            out.push((format!("{damage}TakenHit"), taken_hit));
            let hit_mult = if incoming > 0.0 { taken_hit / incoming } else { 0.0 };
            out.push((format!("{damage}TakenHitMult"), hit_mult));
            total_hit += taken_hit;
        }
        out.push(("totalTakenHit".into(), total_hit));
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
}

/// Stun threshold, chance to avoid stun, stun and block durations, and the chance for the
/// configured enemy hit to stun.
fn stun(env: &mut Env<'_>, est: &Estimates, tables: &BTreeMap<String, Value>) {
    let mut out: Vec<(&str, f64)> = Vec::new();
    {
        let q = Q::player(env);
        let p = &env.player;
        let sum = |name: &str| q.sum(ModType::Base, &[name]);
        let mut threshold_base = if q.flag("StunThresholdBasedOnEnergyShieldInsteadOfLife") {
            p.out("EnergyShield") * sum("StunThresholdEnergyShieldPercent") / 100.0
        } else if q.flag("StunThresholdBasedOnManaInsteadOfLife") {
            p.out("Mana") * sum("StunThresholdManaPercent") / 100.0
        } else if q.flag("ChaosInoculation") {
            sum("Life")
        } else {
            p.out("Life")
        };
        if q.flag("AddESToStunThreshold") {
            threshold_base += p.out("EnergyShield") * sum("ESToStunThresholdPercent") / 100.0;
        }
        let threshold = threshold_base * (1.0 + q.sum(ModType::Inc, &["StunThreshold"]) / 100.0);
        out.push(("StunThreshold", threshold));
        let mut not_avoid =
            if q.flag("StunImmune") { 0.0 } else { 100.0 - sum("AvoidStun").min(100.0) };
        // Any energy shield when hit halves the chance to be stunned; PoB counts it only when
        // energy shield is above the whole hit.
        let total_hit = p.out("totalTakenHit");
        if p.out("EnergyShield") > total_hit && !q.flag("EnergyShieldProtectsMana") {
            not_avoid *= 0.5;
        }
        let avoid = 100.0 - not_avoid;
        out.push(("StunAvoidChance", avoid));
        if avoid >= 100.0 {
            out.push(("StunDuration", 0.0));
            out.push(("BlockDuration", 0.0));
        } else {
            let tick = misc(tables, "ServerTickRate");
            let duration = 1.0 + q.sum(ModType::Inc, &["StunDuration"]) / 100.0;
            let base = misc(tables, "StunBaseDuration");
            let recovery = 1.0 + q.sum(ModType::Inc, &["StunRecovery"]) / 100.0;
            let block_recovery =
                1.0 + q.sum(ModType::Inc, &["StunRecovery", "BlockRecovery"]) / 100.0;
            out.push(("StunDuration", (base * duration / recovery * tick).ceil() / tick));
            out.push(("BlockDuration", (base * duration / block_recovery * tick).ceil() / tick));
        }
        out.push(("InterruptStunAvoidChance", sum("AvoidInterruptStun").min(100.0)));
        let mut effective_damage = total_hit + p.out("PhysicalTakenHit") * 0.25;
        // These branches look swapped in PoB: `Average` gets the not-melee multiplier, and
        // every other setting gets the average of one melee and three other hits
        // (see docs/upstream-quirks.md, Q35).
        let not_melee = misc(tables, "StunNotMeleeDamageMult");
        if est.damage_category != "Average" {
            effective_damage *= (1.0 + not_melee * 3.0) / 4.0;
        } else {
            effective_damage *= not_melee;
        }
        let base_chance = (misc(tables, "StunBaseMult") * effective_damage / threshold).min(100.0);
        let chance =
            if base_chance > misc(tables, "MinStunChanceNeeded") { base_chance } else { 0.0 };
        out.push(("SelfStunChance", chance * not_avoid / 100.0));
    }
    for (name, value) in out {
        env.player.set(name, value);
    }
}

/// The life that recovery can fill: unreserved life, capped at low life when the config says
/// the player is on low life, or the cancellable part with Dissolution of the Flesh.
fn life_recoverable(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let p = &env.player;
    let unreserved = p.out("LifeUnreserved");
    let mut recoverable = unreserved;
    let mut capping = false;
    if matches!(env.config_input.get("conditionLowLife"), Some(ConfigValue::Bool(true))) {
        let low = p.get("LowLifePercentage").unwrap_or(misc(tables, "LowPoolThreshold"));
        recoverable = (p.out("Life") * low / 100.0).min(unreserved);
        capping = recoverable < unreserved;
    }
    if Q::player(env).flag("DamageInsteadReservesLife") {
        recoverable = p.out("LifeCancellableReservation") / 100.0 * p.out("Life");
    }
    env.player.set("LifeRecoverable", recoverable.max(1.0));
    if capping {
        env.player.set_bool("CappingLife", true);
    }
}

/// Life loss prevented (taken over 4 seconds instead), and the life pool against hits.
fn life_loss_prevention(env: &mut Env<'_>) {
    let (prevented, below_half) = {
        let q = Q::player(env);
        (
            q.sum(ModType::Base, &["LifeLossPrevented"]).min(100.0),
            q.sum(ModType::Base, &["LifeLossBelowHalfPrevented"]),
        )
    };
    let p = &env.player;
    let recoverable = p.out("LifeRecoverable");
    let life = p.out("Life");
    let prevented_below_half = (1.0 - prevented / 100.0) * below_half;
    let low_life =
        matches!(env.config_input.get("conditionLowLife"), Some(ConfigValue::Bool(true)));
    let total = if low_life {
        prevented + prevented_below_half
    } else {
        // The share of the pool that is below half life.
        prevented + prevented_below_half * (life * 0.5 / recoverable).min(1.0)
    };
    let hit_pool = life_hit_pool(recoverable, life, prevented, below_half);
    env.player.set("preventedLifeLoss", prevented);
    env.player.set("preventedLifeLossBelowHalf", prevented_below_half);
    env.player.set("preventedLifeLossTotal", total);
    env.player.set("LifeHitPool", hit_pool);
}

/// How much of each damage type skips energy shield.
fn energy_shield_bypass(env: &mut Env<'_>) {
    let mut any = false;
    let mut minimum: f64 = 100.0;
    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = Q::player(env);
        for damage in DAMAGE_TYPES {
            let name = format!("{damage}EnergyShieldBypass");
            let mut bypass = if q.flag("UnblockedDamageDoesBypassES") {
                any = true;
                100.0
            } else {
                let mut bypass =
                    q.override_number(&name).unwrap_or_else(|| q.sum(ModType::Base, &[&name]));
                any |= bypass != 0.0;
                if damage == "Chaos" {
                    // Chaos damage skips energy shield unless a mod says otherwise; PoB marks
                    // "any bypass" in the other case.
                    if q.flag("ChaosNotBypassEnergyShield") {
                        any = true;
                    } else {
                        bypass += 100.0;
                    }
                }
                bypass
            };
            bypass = bypass.clamp(0.0, 100.0);
            minimum = minimum.min(bypass);
            out.push((name, bypass));
        }
    }
    env.player.set_bool("AnyBypass", any);
    env.player.set("MinimumBypass", minimum);
    for (name, value) in out {
        env.player.set(&name, value);
    }
    env.player.set_bool("ehpSectionAnySpecificTypes", false);
}

/// PoB's `calcMoMEBPool`: the life pool with Mind over Matter (and Eldritch Battery, which
/// lets energy shield protect mana) taking part of each hit from mana first.
fn mom_pool(env: &Env<'_>, life_pool: f64, effect: f64, es_bypass: f64) -> f64 {
    let p = &env.player;
    let mana = p.get("ManaUnreserved").unwrap_or(0.0).max(0.0);
    let max_pool =
        if effect < 1.0 { life_pool / (1.0 - effect) - life_pool } else { f64::INFINITY };
    let max_mana = mana.min(max_pool).floor();
    let max_es = if Q::player(env).flag("EnergyShieldProtectsMana") && es_bypass < 1.0 {
        p.out("EnergyShieldRecoveryCap")
            .min(max_pool * (1.0 - es_bypass))
            .min(
                (life_pool + max_mana) / (1.0 - (1.0 - es_bypass) * effect)
                    - (life_pool + max_mana),
            )
            .floor()
    } else {
        0.0
    };
    let mana_used = (max_pool - max_es).min(max_mana).floor();
    life_pool + mana_used + max_es
}

/// Mind over Matter: the shared pools, and each damage type's own when it differs.
fn mind_over_matter(env: &mut Env<'_>) {
    let shared = Q::player(env).sum(ModType::Base, &["DamageTakenFromManaBeforeLife"]).min(100.0);
    let p = &env.player;
    let (recoverable, hit_pool) = (p.out("LifeRecoverable"), p.out("LifeHitPool"));
    let minimum_bypass = p.out("MinimumBypass");
    let (shared_life, shared_hit) = if shared > 0.0 {
        let effect = shared / 100.0;
        let bypass = minimum_bypass / 100.0;
        (mom_pool(env, recoverable, effect, bypass), mom_pool(env, hit_pool, effect, bypass))
    } else {
        (recoverable, hit_pool)
    };
    let mut out: Vec<(String, f64)> = vec![
        ("sharedMindOverMatter".into(), shared),
        ("sharedManaEffectiveLife".into(), shared_life),
        ("sharedMoMHitPool".into(), shared_hit),
    ];
    let mut any_specific = false;
    for damage in DAMAGE_TYPES {
        let own = Q::player(env)
            .sum(ModType::Base, &[&format!("{damage}DamageTakenFromManaBeforeLife")])
            .min(100.0 - shared);
        let bypass = env.player.out(&format!("{damage}EnergyShieldBypass"));
        let (life_pool, hit) = if own > 0.0 || (bypass > minimum_bypass && shared > 0.0) {
            any_specific = true;
            let effect = (own + shared) / 100.0;
            let bypass = bypass / 100.0;
            (mom_pool(env, recoverable, effect, bypass), mom_pool(env, hit_pool, effect, bypass))
        } else {
            (shared_life, shared_hit)
        };
        out.push((format!("{damage}MindOverMatter"), own));
        out.push((format!("{damage}ManaEffectiveLife"), life_pool));
        out.push((format!("{damage}MoMHitPool"), hit));
    }
    // PoB sets "only shared" to false in every case.
    env.player.set_bool("OnlySharedMindOverMatter", false);
    env.player.set_bool("AnySpecificMindOverMatter", any_specific);
    if any_specific {
        env.player.set_bool("ehpSectionAnySpecificTypes", true);
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
}

/// Guard skills (absorbing part of each hit up to a limit) and aegis (absorbing hits of some
/// types up to a value).
fn guard_and_aegis(env: &mut Env<'_>) {
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut bools: Vec<(&str, bool)> = Vec::new();
    {
        let q = Q::player(env);
        let mut specific = false;
        let shared_rate = q.sum(ModType::Base, &["GuardAbsorbRate"]).min(100.0);
        out.push(("sharedGuardAbsorbRate".into(), shared_rate));
        let mut only_shared_guard = None;
        if shared_rate > 0.0 {
            only_shared_guard = Some(true);
            out.push(("sharedGuardAbsorb".into(), q.val("GuardAbsorbLimit")));
        }
        let mut any_guard = false;
        for damage in DAMAGE_TYPES {
            let rate = q.sum(ModType::Base, &[&format!("{damage}GuardAbsorbRate")]).min(100.0);
            out.push((format!("{damage}GuardAbsorbRate"), rate));
            if rate > 0.0 {
                specific = true;
                any_guard = true;
                only_shared_guard = Some(false);
                out.push((
                    format!("{damage}GuardAbsorb"),
                    q.val(&format!("{damage}GuardAbsorbLimit")),
                ));
            }
        }
        bools.push(("AnyGuard", any_guard));
        if let Some(only) = only_shared_guard {
            bools.push(("OnlySharedGuard", only));
        }

        let shared_aegis = q.max("AegisValue").unwrap_or(0.0);
        let shared_elemental = q.max("ElementalAegisValue").unwrap_or(0.0);
        let mut any_aegis = shared_aegis > 0.0;
        if shared_elemental > 0.0 {
            specific = true;
            any_aegis = true;
        }
        out.push(("sharedAegis".into(), shared_aegis));
        out.push(("sharedElementalAegis".into(), shared_elemental));
        for damage in DAMAGE_TYPES {
            let aegis = q.max(&format!("{damage}AegisValue")).unwrap_or(0.0);
            if aegis > 0.0 {
                specific = true;
                any_aegis = true;
            }
            out.push((format!("{damage}Aegis"), aegis.max(0.0)));
            if is_elemental(damage) {
                out.push((format!("{damage}AegisDisplay"), aegis.max(0.0) + shared_elemental));
            }
        }
        bools.push(("AnyAegis", any_aegis));
        if specific {
            bools.push(("ehpSectionAnySpecificTypes", true));
        }
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
    for (name, value) in bools {
        env.player.set_bool(name, value);
    }
}

/// Damage taken by allies before the player: Frost Shield, minions, totems, Soul Link and the
/// like.
fn allies_taken_before_you(env: &mut Env<'_>, est: &Estimates) {
    let (frost_life, frost_mitigation) = {
        let q = Q::player(env);
        (
            q.sum(ModType::Base, &["FrostGlobeHealth"]),
            q.sum(ModType::Base, &["FrostGlobeDamageMitigation"]),
        )
    };
    env.player.set("FrostShieldLife", frost_life);
    env.player.set("FrostShieldDamageMitigation", frost_mitigation);
    for ally in &ALLY_POOLS {
        let Some(redirect) = ally.redirect else { continue };
        let (mitigation, life) = {
            let q = Q::player(env);
            let mut mitigation = q.sum(ModType::Base, &[redirect]);
            if ally.melee_only {
                mitigation = match est.damage_category.as_str() {
                    "Melee" => mitigation,
                    "Average" => mitigation / 4.0,
                    _ => 0.0,
                };
            }
            let life = (mitigation != 0.0).then(|| {
                let mut life = q.sum(ModType::Base, &[ally.life]);
                if life == 0.0
                    && let Some(fallback) = ally.fallback
                {
                    life = q.sum(ModType::Base, &[fallback]);
                }
                q.override_number(ally.life).unwrap_or(life)
            });
            (mitigation, life)
        };
        env.player.set(ally.mitigation, mitigation);
        if let Some(life) = life {
            env.player.set(ally.life, life);
        }
    }
    // Companionship: an ally's redirect spends the minion's life instead.
    for ally in &ALLY_POOLS {
        let (shares, specific_override, minion_override) = {
            let q = Q::player(env);
            (
                q.flag(&format!("MinionLifeShares{}", ally.life)),
                q.override_number(ally.life),
                q.override_number("TotalMinionLife"),
            )
        };
        if !shares {
            continue;
        }
        let p = &mut env.player;
        if minion_override.is_none()
            && let Some(over) = specific_override
        {
            p.set("TotalMinionLife", over);
        } else if p.get("TotalMinionLife").is_none_or(|v| v == 0.0) {
            match p.get(ally.life) {
                Some(life) => p.set("TotalMinionLife", life),
                None => {
                    p.output.remove("TotalMinionLife");
                }
            }
        }
        let added = p.get(ally.mitigation).unwrap_or(0.0);
        let minion = p.out("MinionAllyDamageMitigation");
        p.set("MinionAllyDamageMitigation", minion + added);
        p.set(ally.mitigation, 0.0);
        p.output.remove(ally.life);
    }
    // Vaal Rejuvenation Totem as the nearest totem: both redirects use its life.
    let p = &mut env.player;
    if p.get("TotemAllyDamageMitigation").unwrap_or(0.0) > 0.0
        && p.get("TotalTotemLife").unwrap_or(0.0) == 0.0
        && p.get("TotalVaalRejuvenationTotemLife").unwrap_or(0.0) > 0.0
    {
        let total =
            p.out("VaalRejuvenationTotemAllyDamageMitigation") + p.out("TotemAllyDamageMitigation");
        p.set("VaalRejuvenationTotemAllyDamageMitigation", total);
        p.set("TotemAllyDamageMitigation", 0.0);
        p.output.remove("TotalTotemLife");
    }
    // Soul Link: part of each hit taken from the parent's (a minion's) or a party member's
    // energy shield, up to its recovery cap.
    let (parent, party) = {
        let q = Q::player(env);
        (
            q.sum(ModType::Base, &["TakenFromParentESBeforeYou"]),
            q.sum(ModType::Base, &["TakenFromPartyMemberESBeforeYou"]),
        )
    };
    env.player.set("SoulLinkMitigation", if parent != 0.0 { parent } else { party });
    if parent != 0.0 {
        let cap = env.parent.as_ref().map_or(0.0, |p| p.out("EnergyShieldRecoveryCap"));
        env.player.set("AlliedEnergyShield", cap);
    } else if party != 0.0 {
        let party = env.player.party.as_deref().and_then(|p| p.out("EnergyShieldRecoveryCap"));
        env.player.set("AlliedEnergyShield", party.unwrap_or(0.0));
    }

    let (arctic_life, arctic_mitigation) = {
        let q = Q::player(env);
        (
            q.sum(ModType::Base, &["VaalArcticArmourMaxHits"]),
            (-q.sum(ModType::More, &["VaalArcticArmourMitigation"]) / 100.0).min(1.0),
        )
    };
    env.player.set("VaalArcticArmourLife", arctic_life);
    env.player.set("VaalArcticArmourMitigation", arctic_mitigation);
}

/// Each damage type's total pool: life with Mind over Matter, plus the energy shield it doesn't
/// bypass.
fn total_pools(env: &mut Env<'_>) {
    let es_protects_mana = Q::player(env).flag("EnergyShieldProtectsMana");
    let p = &mut env.player;
    let es = p.out("EnergyShieldRecoveryCap");
    for damage in DAMAGE_TYPES {
        let mut pool = p.out(&format!("{damage}ManaEffectiveLife"));
        let mut hit_pool = p.out(&format!("{damage}MoMHitPool"));
        let bypass = p.out(&format!("{damage}EnergyShieldBypass"));
        // With Eldritch Battery, energy shield is already in the Mind over Matter pool.
        if bypass < 100.0 && !es_protects_mana {
            if bypass > 0.0 {
                let fraction = bypass / 100.0;
                let protected = es / (1.0 - fraction) * fraction;
                pool = (pool - protected).max(0.0) + pool.min(protected) / fraction;
                hit_pool = (hit_pool - protected).max(0.0) + hit_pool.min(protected) / fraction;
            } else {
                pool += es;
                hit_pool += es;
            }
        }
        p.set(&format!("{damage}TotalPool"), pool);
        p.set(&format!("{damage}TotalHitPool"), hit_pool);
    }
}

/// The incoming hits for [`number_of_hits_to_die`] (PoB's `DamageIn` table).
#[derive(Debug, Clone)]
struct DamageIn {
    /// Damage per hit, per type.
    damage: [f64; 5],
    /// How many real hits one simulated hit stands for (the speed-up multiplies it).
    cycles: f64,
    /// Simulated hits so far, shared with the nested speed-up runs.
    iterations: u32,
    track_recoupable: bool,
    track_life_loss: bool,
    limit_speedup: bool,
    cycles_ran: bool,
    /// Life, mana and energy shield gained per hit (on block and suppress).
    gain_when_hit: bool,
    life_when_hit: f64,
    mana_when_hit: f64,
    energy_shield_when_hit: f64,
    /// Missing life and mana recovered before each enemy hit (Defiance of Destiny).
    missing_life_before: Option<f64>,
    missing_mana_before: Option<f64>,
}

impl DamageIn {
    fn new(damage: [f64; 5]) -> DamageIn {
        DamageIn {
            damage,
            cycles: 1.0,
            iterations: 0,
            track_recoupable: false,
            track_life_loss: false,
            limit_speedup: false,
            cycles_ran: false,
            gain_when_hit: false,
            life_when_hit: 0.0,
            mana_when_hit: 0.0,
            energy_shield_when_hit: 0.0,
            missing_life_before: None,
            missing_mana_before: None,
        }
    }
}

/// PoB's `numberOfHitsToDie`: drains the pools hit after hit until life runs out. To keep it
/// fast it runs ahead with bigger hits (`ehpCalcSpeedUp` at a time) and then counts that many
/// hits at once.
fn number_of_hits_to_die(
    env: &mut Env<'_>,
    tables: &BTreeMap<String, Value>,
    d: &mut DamageIn,
) -> f64 {
    let total: f64 = d.damage.iter().sum();
    if total == 0.0 {
        return f64::INFINITY;
    }
    let ward_avoid_break = {
        let q = Q::player(env);
        if q.flag("Condition:WardNotBreak") {
            1.0
        } else {
            (q.sum(ModType::Base, &["WardAvoidBreakChance"]) / 100.0).min(1.0)
        }
    };
    let p = &env.player;
    // Permanent ward that is bigger than the whole hit means the hits never get through.
    if ward_avoid_break == 1.0 && p.out("Ward") > 0.0 && total < p.out("Ward") {
        return f64::INFINITY;
    }
    let mut num_hits = 0.0;
    let mut pools = crate::pools::Pools::from_output(env);
    // Ward that can break isn't used in the sped-up runs, as it wouldn't reset per hit there.
    if ward_avoid_break < 1.0 && d.cycles > 1.0 {
        pools.ward = 0.0;
    }
    let p = &env.player;
    pools.life_loss_lost_over_time = p.get("LifeLossLostOverTime").unwrap_or(0.0);
    pools.life_below_half_loss_lost_over_time =
        p.get("LifeBelowHalfLossLostOverTime").unwrap_or(0.0);
    if d.cycles != 1.0 {
        d.track_recoupable = false;
        d.track_life_loss = false;
    }
    let mut vaal_hits_left = if d.cycles > 1.0 { 0.0 } else { p.out("VaalArcticArmourLife") };
    let vaal_mitigation = p.out("VaalArcticArmourMitigation");
    let (life_recoverable, life_unreserved) = (p.out("LifeRecoverable"), p.out("LifeUnreserved"));
    let mana_unreserved = p.get("ManaUnreserved").unwrap_or(0.0);
    let es_cap = p.out("EnergyShieldRecoveryCap");
    let max_damage = misc(tables, "ehpCalcMaxDamage");
    let max_iterations = misc(tables, "ehpCalcMaxIterationsToCalc") as u32;
    let mut iteration_mult = 1.0;
    let mut damage_total = 0.0;
    while pools.life > 0.0 && d.iterations < max_iterations {
        d.iterations += 1;
        damage_total = 0.0;
        let vaal_mult = if vaal_hits_left > 0.0 {
            1.0 - vaal_mitigation * (vaal_hits_left / iteration_mult).min(1.0)
        } else {
            1.0
        };
        vaal_hits_left -= iteration_mult;
        let mut damage = [None; 5];
        for (i, value) in d.damage.iter().enumerate() {
            if *value > 0.0 {
                damage[i] = Some(value * iteration_mult * vaal_mult);
            }
            damage_total += value;
        }
        if (d.gain_when_hit || d.missing_life_before.is_some() || d.missing_mana_before.is_some())
            && (iteration_mult > 1.0 || d.cycles > 1.0)
        {
            let gain_mult = iteration_mult * d.cycles;
            if let Some(missing) = d.missing_life_before {
                pools.life = (pools.life
                    + missing * (life_unreserved - pools.life) * (gain_mult - 1.0) / 100.0)
                    .min(gain_mult * life_recoverable);
            }
            if let Some(missing) = d.missing_mana_before {
                pools.mana = (pools.mana
                    + missing * (mana_unreserved - pools.mana) * (gain_mult - 1.0) / 100.0)
                    .min(gain_mult * mana_unreserved);
            }
            if d.gain_when_hit {
                pools.life = (pools.life + d.life_when_hit * (gain_mult - 1.0))
                    .min(gain_mult * life_recoverable);
                pools.mana = (pools.mana + d.mana_when_hit * (gain_mult - 1.0))
                    .min(gain_mult * mana_unreserved);
                pools.energy_shield = (pools.energy_shield
                    + d.energy_shield_when_hit * (gain_mult - 1.0))
                    .min(gain_mult * es_cap);
            }
        }
        if let Some(missing) = d.missing_life_before.filter(|m| *m != 0.0)
            && pools.life > 0.0
        {
            pools.life = (pools.life + missing * (life_unreserved - pools.life) / 100.0)
                .min(life_recoverable);
        }
        if let Some(missing) = d.missing_mana_before.filter(|m| *m != 0.0)
            && pools.mana > 0.0
        {
            pools.mana = (pools.mana + missing * (mana_unreserved - pools.mana) / 100.0)
                .min(mana_unreserved);
        }
        pools = crate::pools::reduce_pools(env, pools, damage);
        // Still alive with damage past the cap: the player survives any number of hits.
        if pools.life > 0.0 && damage_total >= max_damage {
            return f64::INFINITY;
        }
        if d.gain_when_hit && pools.life > 0.0 {
            pools.life = (pools.life + d.life_when_hit).min(life_recoverable);
            pools.mana = (pools.mana + d.mana_when_hit).min(mana_unreserved);
            pools.energy_shield = (pools.energy_shield + d.energy_shield_when_hit).min(es_cap);
        }
        iteration_mult = 1.0;
        // Run ahead with bigger hits, slower when Mind over Matter or life loss prevention
        // could fold too many hits into one.
        let speed_up = if d.limit_speedup { 4.0 } else { misc(tables, "ehpCalcSpeedUp") };
        let ward_break_active =
            ward_avoid_break < 1.0 && pools.ward_active_chance.unwrap_or(0.0) > 0.01;
        if !d.cycles_ran && !ward_break_active && pools.life > 0.0 && d.iterations < max_iterations
        {
            let mut ahead = DamageIn::new(d.damage.map(|v| v * speed_up));
            ahead.limit_speedup = d.limit_speedup;
            if d.gain_when_hit {
                ahead.gain_when_hit = true;
                ahead.life_when_hit = d.life_when_hit;
                ahead.mana_when_hit = d.mana_when_hit;
                ahead.energy_shield_when_hit = d.energy_shield_when_hit;
            }
            ahead.cycles = d.cycles * speed_up;
            ahead.iterations = d.iterations;
            iteration_mult =
                ((number_of_hits_to_die(env, tables, &mut ahead) - 1.0) * speed_up - 1.0).max(1.0);
            if iteration_mult == f64::INFINITY {
                return f64::INFINITY;
            }
            d.iterations = ahead.iterations;
            d.cycles_ran = true;
        }
        num_hits += iteration_mult;
    }
    if d.track_recoupable {
        for (i, damage) in DAMAGE_TYPES.iter().enumerate() {
            let name = format!("{damage}RecoupableDamageTaken");
            let value = env.player.out(&name) + pools.recoupable[i];
            env.player.set(&name, value);
        }
    }
    if d.track_life_loss {
        let p = &mut env.player;
        let lost = p.out("LifeLossLostOverTime") + pools.life_loss_lost_over_time;
        p.set("LifeLossLostOverTime", lost);
        let below =
            p.out("LifeBelowHalfLossLostOverTime") + pools.life_below_half_loss_lost_over_time;
        p.set("LifeBelowHalfLossLostOverTime", below);
    }
    // Overkill damage doesn't count, on the final (not sped-up) run only.
    if pools.life == 0.0 && d.cycles == 1.0 {
        num_hits -= pools.overkill / damage_total;
    }
    let damage_total: f64 = d.damage.iter().map(|v| v * num_hits).sum();
    if pools.life >= 0.0 && damage_total >= max_damage {
        return f64::INFINITY;
    }
    if num_hits.is_nan() {
        return 0.0;
    }
    num_hits.max(0.0)
}

/// Hits to die with and without block, suppression and avoidance, the effective health pool
/// and how long the player survives.
fn hits_to_die(env: &mut Env<'_>, est: &Estimates, tables: &BTreeMap<String, Value>) {
    let category = est.damage_category.as_str();
    let taken = DAMAGE_TYPES.map(|damage| env.player.out(&format!("{damage}TakenHit")));
    let mut plain = DamageIn::new(taken);
    plain.limit_speedup = env.player.out("preventedLifeLossTotal") > 0.0;
    let damaging_hits = number_of_hits_to_die(env, tables, &mut plain);
    env.player.set("NumberOfDamagingHits", damaging_hits);

    let mut d = DamageIn::new([0.0; 5]);
    let (cannot_be_blocked, missing_life, missing_mana) = {
        let q = Q::player(env);
        (
            Q::enemy(env).flag("CannotBeBlocked"),
            q.sum(ModType::Base, &["MissingLifeBeforeEnemyHit"]),
            q.sum(ModType::Base, &["MissingManaBeforeEnemyHit"]),
        )
    };
    let p = &env.player;
    let mut block_chance = if category != "Melee" && category != "Untyped" {
        p.out(&format!("Effective{category}BlockChance")) / 100.0
    } else {
        p.out("EffectiveBlockChance") / 100.0
    };
    if cannot_be_blocked {
        block_chance = 0.0;
    }
    let block_effect = 1.0 - block_chance * p.out("BlockEffect") / 100.0;
    let gain_on_block =
        !matches!(env.config_input.get("DisableEHPGainOnBlock"), Some(ConfigValue::Bool(true)))
            && damaging_hits > 1.0;
    let mut life_when_hit = 0.0;
    let mut mana_when_hit = 0.0;
    let mut es_when_hit = 0.0;
    if gain_on_block {
        life_when_hit = p.out("LifeOnBlock") * block_chance;
        mana_when_hit = p.out("ManaOnBlock") * block_chance;
        es_when_hit = p.out("EnergyShieldOnBlock") * block_chance;
        match category {
            "Spell" | "SpellProjectile" => {
                es_when_hit += p.out("EnergyShieldOnSpellBlock") * block_chance
            }
            "Average" => es_when_hit += p.out("EnergyShieldOnSpellBlock") / 2.0 * block_chance,
            _ => {}
        }
    }
    // Suppression counts as damage reduction at 100%, otherwise as a chance here.
    let mut suppress_chance = if matches!(category, "Spell" | "SpellProjectile" | "Average") {
        p.out("EffectiveSpellSuppressionChance") / 100.0
    } else {
        0.0
    };
    let mut suppression_effect = 1.0;
    if suppress_chance < 1.0 {
        if category == "Average" {
            suppress_chance /= 2.0;
        }
        es_when_hit += p.out("EnergyShieldOnSuppress") * suppress_chance;
        life_when_hit += p.out("LifeOnSuppress") * suppress_chance;
        suppression_effect = 1.0 - suppress_chance * p.out("SpellSuppressionEffect") / 100.0;
    } else {
        let share = if category == "Average" { 0.5 } else { 1.0 };
        es_when_hit += p.out("EnergyShieldOnSuppress") * share;
        life_when_hit += p.out("LifeOnSuppress") * share;
    }
    let extra_avoid = match category {
        "Projectile" | "SpellProjectile" => p.out("AvoidProjectilesChance"),
        "Average" => p.out("AvoidProjectilesChance") / 2.0,
        _ => 0.0,
    };
    if gain_on_block {
        d.missing_life_before = Some(missing_life);
        d.missing_mana_before = Some(missing_mana);
        if life_when_hit != 0.0
            || mana_when_hit != 0.0
            || es_when_hit != 0.0
            || missing_life != 0.0
            || missing_mana != 0.0
        {
            d.gain_when_hit = true;
        }
        d.life_when_hit = life_when_hit;
        d.mana_when_hit = mana_when_hit;
        d.energy_shield_when_hit = es_when_hit;
    }
    // Emperor's Vigilance ("Damage taken from Blocked Hits cannot bypass Energy Shield") lowers
    // the bypass on PoB's incoming damage table, which the pool code never reads, so it changes
    // nothing (see docs/upstream-quirks.md, Q65).
    let worst_of = input(env, "EHPUnluckyWorstOf").unwrap_or(1.0);
    let specific = p.truthy("specificTypeAvoidance");
    let avoid_cap = misc(tables, "AvoidChanceCap");
    let mut average_avoid = 0.0;
    for (i, damage) in DAMAGE_TYPES.iter().enumerate() {
        let mut avoid = 0.0;
        if specific {
            avoid = (p.out(&format!("Avoid{damage}DamageChance")) + extra_avoid).min(avoid_cap);
            if worst_of > 1.0 {
                avoid = avoid / 100.0 * avoid;
                if worst_of == 4.0 {
                    avoid = avoid / 100.0 * avoid;
                }
            }
            average_avoid += avoid;
        }
        d.damage[i] = taken[i] * (block_effect * suppression_effect * (1.0 - avoid / 100.0));
    }
    if p.out("anyRecoup") > 0.0 {
        d.track_recoupable = true;
        for damage in DAMAGE_TYPES {
            env.player.set(&format!("{damage}RecoupableDamageTaken"), 0.0);
        }
    }
    if env.player.out("preventedLifeLossTotal") > 0.0 {
        d.track_life_loss = true;
        env.player.set("LifeLossLostOverTime", 0.0);
        env.player.set("LifeBelowHalfLossLostOverTime", 0.0);
    }
    d.limit_speedup = d.track_recoupable || d.track_life_loss || d.gain_when_hit;
    let average_avoid = average_avoid / 5.0;
    let damage_chance = 100.0 * (block_effect * suppression_effect * (1.0 - average_avoid / 100.0));
    env.player.set("ConfiguredDamageChance", damage_chance);
    let mitigated = if damage_chance != 100.0 || d.limit_speedup {
        number_of_hits_to_die(env, tables, &mut d)
    } else {
        damaging_hits
    };
    env.player.set("NumberOfMitigatedDamagingHits", mitigated);
    let total_hits = mitigated / (1.0 - env.player.out("ConfiguredNotHitChance") / 100.0);
    env.player.set("TotalNumberOfHits", total_hits);
    let total_in = env.player.out("totalEnemyDamageIn");
    env.player.set("TotalEHP", total_hits * total_in);
    // Survival time from the enemy's attack time.
    let base_time =
        input(env, "enemySpeed").or_else(|| placeholder(env, "enemySpeed")).unwrap_or(700.0);
    let enemy_speed_inc = Q::enemy(env).sum(ModType::Inc, &["Speed"]);
    let enemy_action_speed = crate::defence::action_speed_mod(&env.enemy, &env.player, tables);
    let skill_time = base_time / (1.0 + enemy_speed_inc / 100.0) / 1000.0 / enemy_action_speed;
    env.player.set("enemySkillTime", skill_time);
    env.player.set("EHPSurvivalTime", total_hits * skill_time);
}

/// Recoup recovered from the damage of the hits to die, per second at most and on average.
fn recoup_recovery(env: &mut Env<'_>) {
    if env.player.out("anyRecoup") <= 0.0 {
        return;
    }
    const TYPES: [&str; 3] = ["Life", "Mana", "EnergyShield"];
    let p = &env.player;
    let recoupable = |damage: &str| p.out(&format!("{damage}RecoupableDamageTaken"));
    let total: f64 = DAMAGE_TYPES.iter().map(|d| recoupable(d)).sum();
    let total_elemental: f64 =
        DAMAGE_TYPES.iter().filter(|d| is_elemental(d)).map(|d| recoupable(d)).sum();
    let physical_mitigated = p.out("NumberOfMitigatedDamagingHits")
        * (p.out("PhysicalTakenDamage") - p.out("PhysicalTakenHit"));
    let survival = p.out("EHPSurvivalTime");
    let mut out: Vec<(String, f64)> = Vec::new();
    // Pious Path: pseudo recoup of one resource also recovers a later one.
    let mut extra: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    {
        let q = Q::player(env);
        for (i, ty) in TYPES.iter().enumerate() {
            let recoup_time = if q.flag(&format!("3Second{ty}Recoup")) || q.flag("3SecondRecoup") {
                3.0
            } else {
                4.0
            };
            let mut recovery = p.get(&format!("{ty}Recoup")).unwrap_or(0.0) / 100.0 * total;
            let elemental = p.get(&format!("Elemental{ty}Recoup")).unwrap_or(0.0);
            if elemental > 0.0 && total_elemental > 0.0 {
                recovery += elemental / 100.0 * total_elemental;
            }
            for damage in DAMAGE_TYPES {
                let percent = p.get(&format!("{damage}{ty}Recoup")).unwrap_or(0.0);
                if percent > 0.0 && recoupable(damage) > 0.0 {
                    recovery += percent / 100.0 * recoupable(damage);
                }
            }
            let mut pseudo =
                p.get(&format!("PhysicalDamageMitigated{ty}PseudoRecoup")).unwrap_or(0.0) / 100.0
                    * physical_mitigated;
            let pseudo_duration =
                p.get(&format!("PhysicalDamageMitigated{ty}PseudoRecoupDuration")).unwrap_or(4.0);
            if pseudo != 0.0 {
                for later in &TYPES[i + 1..] {
                    if q.flag(&format!("{ty}RegenerationRecovers{later}"))
                        && !q.flag(&format!("UnaffectedBy{later}Regen"))
                        && !q.flag(&format!("No{later}Regen"))
                        && !q.flag(&format!("CannotGain{later}"))
                    {
                        let scaled = pseudo * p.out(&format!("{later}RecoveryRateMod"))
                            / p.out(&format!("{ty}RecoveryRateMod"));
                        extra.insert(later, (scaled, pseudo_duration));
                    }
                }
            }
            if q.flag(&format!("UnaffectedBy{ty}Regen")) {
                pseudo = 0.0;
            }
            let (extra_max, extra_avg) =
                extra.get(ty).map_or((0.0, 0.0), |(v, dur)| (v / dur, v / (survival + dur)));
            out.push((format!("Total{ty}RecoupRecovery"), recovery));
            out.push((format!("Total{ty}PseudoRecoup"), pseudo));
            out.push((
                format!("{ty}RecoupRecoveryMax"),
                recovery / recoup_time + pseudo / pseudo_duration + extra_max,
            ));
            out.push((
                format!("{ty}RecoupRecoveryAvg"),
                recovery / (survival + recoup_time)
                    + pseudo / (survival + pseudo_duration)
                    + extra_avg,
            ));
        }
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
}

/// Petrified Blood's life loss over time, and the net of recoup and that loss.
fn life_loss_over_time(env: &mut Env<'_>) {
    let below_half_lost = Q::player(env).sum(ModType::Base, &["LifeLossBelowHalfLost"]) / 100.0;
    let p = &mut env.player;
    let prevented_total = p.out("preventedLifeLossTotal");
    if prevented_total > 0.0
        && let (Some(lost), Some(below)) =
            (p.get("LifeLossLostOverTime"), p.get("LifeBelowHalfLossLostOverTime"))
    {
        let amount = lost + below * below_half_lost;
        let survival = p.out("EHPSurvivalTime");
        p.set("LifeLossLostMax", amount / 4.0);
        p.set("LifeLossLostAvg", amount / (survival + 4.0));
    }
    let recoup_avg = p.get("LifeRecoupRecoveryAvg").unwrap_or(0.0);
    if recoup_avg > 0.0 || prevented_total > 0.0 {
        let max =
            p.get("LifeRecoupRecoveryMax").unwrap_or(0.0) - p.get("LifeLossLostMax").unwrap_or(0.0);
        let avg = recoup_avg - p.get("LifeLossLostAvg").unwrap_or(0.0);
        p.set("netLifeRecoupAndLossLostOverTimeMax", max);
        p.set("netLifeRecoupAndLossLostOverTimeAvg", avg);
        if recoup_avg > 0.0 && prevented_total > 0.0 {
            p.set_bool("showNetRecoup", true);
        }
    }
}

/// PvP damage scaling of the enemy's hit, when the config asks for it.
fn pvp_scaling(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    if !matches!(env.config_input.get("PvpScaling"), Some(ConfigValue::Bool(true))) {
        return;
    }
    let p = &env.player;
    let t = p.get("enemySkillTime").unwrap_or(1.0);
    let multiplier = input(env, "enemyMultiplierPvpDamage").unwrap_or(100.0) / 100.0;
    let total = p.out("totalTakenHit");
    let non_elemental = (p.out("PhysicalTakenHit") + p.out("ChaosTakenHit")) / total;
    let portion = |exp_key: &str, scale_key: &str, share: f64| {
        let (exp, scale) = (misc(tables, exp_key), misc(tables, scale_key));
        (total / t / scale).powf(exp) * t * scale * share
    };
    let value = (portion("PvpNonElemental1", "PvpNonElemental2", non_elemental)
        + portion("PvpElemental1", "PvpElemental2", 1.0 - non_elemental))
        * multiplier;
    env.player.set("PvPTotalTakenHit", value);
}

/// The biggest hit of each damage type the player survives, worked backwards from the pools
/// through armour, resistances and conversion.
fn maximum_hit_taken(env: &mut Env<'_>, est: &Estimates, tables: &BTreeMap<String, Value>) {
    // Add ward, aegis, guard and allies to each type's hit pool.
    let ward_bypass = Q::player(env).sum(ModType::Base, &["WardBypass"]);
    {
        let p = &mut env.player;
        let ward = p.get("Ward").unwrap_or(0.0);
        // A pool part that only absorbs a share of each hit, made into the raw damage it soaks.
        let protected = |pool: f64, amount: f64, share: f64| {
            let protected = amount / share * (1.0 - share);
            (pool - protected).max(0.0) + pool.min(protected) / (1.0 - share)
        };
        for damage in DAMAGE_TYPES {
            let name = format!("{damage}TotalHitPool");
            let mut pool = p.out(&name);
            if ward_bypass > 0.0 {
                let fraction = ward_bypass / 100.0;
                let ward_protected = ward / (1.0 - fraction) * fraction;
                pool = (pool - ward_protected).max(0.0) + pool.min(ward_protected) / fraction;
            } else {
                pool += ward;
            }
            let elemental_aegis =
                if is_elemental(damage) { p.out(&format!("{damage}AegisDisplay")) } else { 0.0 };
            pool += p.out(&format!("{damage}Aegis")).max(p.out("sharedAegis")).max(elemental_aegis);
            // PoB's `shared or 0 + typed or 0` keeps only the shared guard values
            // (see docs/upstream-quirks.md, Q38).
            let guard_rate = p.out("sharedGuardAbsorbRate");
            if guard_rate > 0.0 {
                let guard = p.get("sharedGuardAbsorb").unwrap_or(0.0);
                if guard_rate >= 100.0 {
                    pool += guard;
                } else {
                    pool = protected(pool, guard, guard_rate / 100.0);
                }
            }
            // Undo the ally drains in reverse order.
            for ally in crate::pools::ALLY_POOLS.iter().rev() {
                if let (Some(life), Some(mitigation)) = (p.get(ally.life), p.get(ally.mitigation))
                    && life > 0.0
                    && mitigation > 0.0
                {
                    let mitigation = mitigation.min(100.0);
                    if mitigation == 100.0 {
                        pool += life;
                    } else {
                        pool = protected(pool, life, mitigation / 100.0);
                    }
                }
            }
            p.set(&name, pool);
        }
    }

    let mut results: Vec<(String, f64)> = Vec::new();
    for damage in DAMAGE_TYPES {
        let mut part_min = f64::INFINITY;
        let mut smoothing = false;
        {
            let q = Q::player(env);
            let p = &env.player;
            for to in DAMAGE_TYPES {
                let percent = est.hit_shift[damage][to];
                let flat = p.out(&format!("{to}takenFlat"));
                if percent <= 0.0 && flat == 0.0 {
                    continue;
                }
                let applied_armour = p.out(&format!("{to}EffectiveAppliedArmour"));
                let converted = percent / 100.0;
                let hit_pool = p.out(&format!("{to}TotalHitPool"));
                let taken_mult = p.out(&format!("{to}AfterReductionTakenHitMulti"))
                    * (1.0 - p.out("VaalArcticArmourMitigation"));
                let resist_mult = p.out(&format!("{to}ResistTakenHitMulti"));
                let hit_taken = if converted <= 0.0 {
                    // Flat damage taken alone kills or doesn't.
                    if flat.max(0.0) * taken_mult >= hit_pool { 0.0 } else { f64::INFINITY }
                } else if applied_armour == 0.0 && percent == 100.0 {
                    let dr_mult =
                        resist_mult * (1.0 - p.out(&format!("{to}DamageReduction")) / 100.0);
                    (hit_pool / converted / dr_mult - flat).max(0.0) / taken_mult
                } else {
                    let flat_dr = if q.flag(&format!("SelfIgnoreBase{to}DamageReduction")) {
                        0.0
                    } else {
                        p.get(&format!("Base{to}DamageReductionWhenHit"))
                            .or_else(|| p.get(&format!("Base{to}DamageReduction")))
                            .unwrap_or(0.0)
                    } / 100.0;
                    let overwhelm = if q.flag(&format!("SelfIgnore{to}DamageReduction")) {
                        0.0
                    } else {
                        p.out(&format!("{to}EnemyOverwhelm"))
                    };
                    // The armour formula solved for the raw hit: a quadratic in it.
                    let rc = resist_mult * converted;
                    let a = 5.0 * (1.0 - flat_dr + overwhelm / 100.0) * taken_mult * rc * rc;
                    let b = ((overwhelm / 100.0 - flat_dr) * applied_armour * taken_mult
                        - 5.0 * (hit_pool - flat * taken_mult))
                        * rc;
                    let c = -applied_armour * (hit_pool - flat * taken_mult);
                    let raw = if a != 0.0 {
                        ((b * b - 4.0 * a * c).max(0.0).sqrt() - b) / (2.0 * a)
                    } else {
                        f64::INFINITY
                    };
                    // Capped between no reduction and the maximum reduction.
                    let no_dr = hit_pool / converted / resist_mult / taken_mult
                        * (1.0 - flat * taken_mult / hit_pool);
                    let max_dr = no_dr / (1.0 - (p.out("DamageReductionMax") - overwhelm) / 100.0);
                    smoothing |= percent != 100.0;
                    raw.min(max_dr).max(no_dr).floor()
                };
                part_min = part_min.min(hit_taken);
            }
        }
        let enemy_mult = env.player.out(&format!("{damage}EnemyDamageMult"));
        let max_hit = if part_min == f64::INFINITY {
            f64::INFINITY
        } else if smoothing {
            // Converted hits: adjust the estimate until the pools are just used up.
            let mut incoming = part_min;
            let mut previous: Option<f64> = None;
            let passes = misc(tables, "maxHitSmoothingPasses") as u32;
            for n in 1..=passes {
                let (_, damages) =
                    crate::pools::taken_hit_from_damage(env, &est.hit_shift, incoming, damage);
                let pools =
                    crate::pools::reduce_pools(env, crate::pools::Pools::from_output(env), damages);
                let overkill = pools.overkill - pools.hit_pool_remaining;
                let mut ratio: f64 = 0.0;
                for (i, part) in damages.iter().enumerate() {
                    if part.is_some() {
                        let pool = env
                            .player
                            .get(&format!("{}TotalHitPool", DAMAGE_TYPES[i]))
                            .unwrap_or(0.0);
                        if pool > 0.0 {
                            ratio = ratio.max((overkill + pool) / pool);
                        }
                    }
                }
                if ratio <= 0.0 {
                    ratio = 1.0;
                }
                let mut step = 1.0;
                if n > 1
                    && let Some(prev) = previous
                    && prev != 0.0
                    && !prev.is_nan()
                {
                    step = ((overkill - prev) / prev).abs().min(2.0);
                }
                let adjust = if step > 1.0 {
                    -overkill / step
                } else if n > 1 {
                    -overkill * step
                } else {
                    0.0
                };
                previous = Some(overkill);
                incoming = (incoming + adjust) / ratio.sqrt();
                if overkill < 1.0 && overkill > -1.0 {
                    break;
                }
            }
            round(incoming / enemy_mult)
        } else {
            round(part_min / enemy_mult)
        };
        results.push((format!("{damage}MaximumHitTaken"), max_hit));
    }
    // The second smallest, used for power calculations.
    let (mut minimum, mut second) = (f64::INFINITY, f64::INFINITY);
    for (_, value) in &results {
        if *value < minimum {
            second = minimum;
            minimum = *value;
        } else if *value < second {
            second = *value;
        }
    }
    for (name, value) in results {
        env.player.set(&name, value);
    }
    env.player.set("SecondMinimalMaximumHitTaken", second);
}

/// Splits damage over time between life, mana and energy shield (bypass and Mind over Matter).
fn split_degen(
    env: &Env<'_>,
    damage: &str,
    amount: f64,
    es_protects_mana: bool,
) -> (f64, f64, f64) {
    let p = &env.player;
    let from_mana =
        (p.out(&format!("{damage}MindOverMatter")) + p.out("sharedMindOverMatter")) / 100.0;
    let bypass = p.out(&format!("{damage}EnergyShieldBypass")) / 100.0;
    if p.out("EnergyShieldRegenRecovery") > 0.0 {
        let (life, es) = if es_protects_mana {
            (amount * (1.0 - from_mana), amount * (1.0 - bypass) * from_mana)
        } else {
            (amount * bypass * (1.0 - from_mana), amount * (1.0 - bypass))
        };
        (life, amount * bypass * from_mana, es)
    } else {
        (amount * (1.0 - from_mana), amount * from_mana, 0.0)
    }
}

/// Degeneration: the build's own, and with the config's damage over time or enemy ailments,
/// the net regeneration left.
fn degens(env: &mut Env<'_>, est: &Estimates, tables: &BTreeMap<String, Value>) {
    let category = est.damage_category.as_str();
    let es_protects_mana = Q::player(env).flag("EnergyShieldProtectsMana");
    // The build's own degeneration, shifted by "taken as" mods.
    let mut build_degen: BTreeMap<&str, f64> = BTreeMap::new();
    let mut total_build = 0.0;
    for damage in DAMAGE_TYPES {
        let base = Q::player(env).sum(ModType::Base, &[&format!("{damage}Degen")]);
        if base > 0.0 {
            for to in DAMAGE_TYPES {
                let percent = est.dot_shift[damage][to];
                if percent > 0.0 {
                    let total =
                        base * (percent / 100.0) * env.player.out(&format!("{to}TakenDotMult"));
                    *build_degen.entry(to).or_default() += total;
                    total_build += total;
                }
            }
        }
    }
    for (damage, value) in &build_degen {
        env.player.set(&format!("{damage}BuildDegen"), *value);
    }
    let p = &env.player;
    let (life_regen, mana_regen, es_regen) = (
        p.out("LifeRegenRecovery"),
        p.out("ManaRegenRecovery"),
        p.out("EnergyShieldRegenRecovery"),
    );
    if total_build != 0.0 {
        env.player.set("TotalBuildDegen", total_build);
        let (mut life, mut mana, mut es) = (0.0, 0.0, 0.0);
        for (damage, value) in &build_degen {
            let (l, m, e) = split_degen(env, damage, *value, es_protects_mana);
            life += l;
            mana += m;
            es += e;
        }
        let p = &mut env.player;
        p.set("NetLifeRegen", life_regen - life);
        p.set("NetManaRegen", mana_regen - mana);
        p.set("NetEnergyShieldRegen", es_regen - es);
        p.set("TotalNetRegen", (life_regen - life) + (mana_regen - mana) + (es_regen - es));
    }

    // Enemy ailments on the player.
    let p = &env.player;
    let enemy_crit = p.get("EnemyCritChance").unwrap_or(0.0);
    let crit_ailment_effect =
        1.0 + enemy_crit / 100.0 * 0.5 * (1.0 - p.out("CritExtraDamageReduction") / 100.0);
    // Ailments show only when the enemy can apply them some other way or crits often enough.
    let crit_threshold = 10.1;
    let bleed_chance = 0.0;
    let mut ignite_chance = 0.0;
    let mut poison_chance = 0.0;
    {
        let q = Q::player(env);
        let enemy = Q::enemy(env);
        if p.out("SelfIgniteEffect") != 0.0
            && p.out("IgniteAvoidChance") < 100.0
            && p.out("SelfIgniteDuration") != 0.0
            && category != "DamageOverTime"
        {
            ignite_chance = enemy.sum(ModType::Base, &["IgniteChance", "ElementalAilmentChance"]);
            let crit_ailment = if q.flag("CritsOnYouDontAlwaysApplyElementalAilments") {
                0.0
            } else if enemy_crit > crit_threshold || ignite_chance > 0.0 {
                enemy_crit
            } else {
                0.0
            };
            ignite_chance = (crit_ailment + (1.0 - crit_ailment / 100.0) * ignite_chance)
                * (1.0 - p.out("IgniteAvoidChance") / 100.0);
        }
        if p.out("SelfPoisonEffect") != 0.0
            && p.out("PoisonAvoidChance") < 100.0
            && p.out("SelfPoisonDuration") != 0.0
            && category != "DamageOverTime"
        {
            poison_chance = enemy.sum(ModType::Base, &["PoisonChance"])
                * (1.0 - p.out("PoisonAvoidChance") / 100.0);
        }
    }
    if category != "DamageOverTime" && ignite_chance + poison_chance + bleed_chance <= 0.0 {
        return;
    }
    let mut enemy_degen: BTreeMap<&str, f64> = BTreeMap::new();
    let mut total = total_build;
    let mut add_shifted = |env: &Env<'_>, from: &str, base: f64, total: &mut f64| {
        for to in DAMAGE_TYPES {
            let percent = est.dot_shift[from][to];
            if percent > 0.0 {
                let value = base * (percent / 100.0) * env.player.out(&format!("{to}TakenDotMult"));
                *enemy_degen.entry(to).or_default() += value;
                *total += value;
            }
        }
    };
    if category == "DamageOverTime" {
        for damage in DAMAGE_TYPES {
            let base = input(env, &format!("enemy{damage}Damage"))
                .or_else(|| placeholder(env, &format!("enemy{damage}Damage")))
                .unwrap_or(0.0);
            if base > 0.0 {
                add_shifted(env, damage, base, &mut total);
            }
        }
    } else {
        let all_damage_ignites = Q::enemy(env).flag("AllDamageIgnites");
        // (ailment, damage type, source types), in PoB's table order.
        let mut ailments: Vec<(&str, &str, Vec<&str>)> = Vec::new();
        if ignite_chance > 0.0 {
            let sources = if all_damage_ignites { DAMAGE_TYPES.to_vec() } else { vec!["Fire"] };
            ailments.push(("Ignite", "Fire", sources));
        }
        if poison_chance > 0.0 {
            ailments.push(("Poison", "Chaos", vec!["Physical", "Chaos"]));
        }
        for (ailment, damage_type, sources) in ailments {
            let p = &env.player;
            let mut base: f64 = sources.iter().map(|s| p.out(&format!("{s}TakenDamage"))).sum();
            base *= misc(tables, &format!("{ailment}PercentBase"))
                * (crit_ailment_effect / p.out("EnemyCritEffect"))
                * p.out(&format!("Self{ailment}Effect"))
                / 100.0;
            if base > 0.0 {
                add_shifted(env, damage_type, base, &mut total);
            }
        }
    }
    for (damage, value) in &enemy_degen {
        env.player.set(&format!("{damage}EnemyDegen"), *value);
    }
    if total == total_build {
        return;
    }
    env.player.set("TotalDegen", total);
    let (mut life, mut mana, mut es) = (0.0, 0.0, 0.0);
    for damage in DAMAGE_TYPES {
        let degen = build_degen.get(damage).copied().unwrap_or(0.0)
            + enemy_degen.get(damage).copied().unwrap_or(0.0);
        if degen != 0.0 {
            let (l, m, e) = split_degen(env, damage, degen, es_protects_mana);
            life += l;
            mana += m;
            es += e;
        }
    }
    let p = &mut env.player;
    let net_life = life_regen + p.get("LifeRecoupRecoveryAvg").unwrap_or(0.0)
        - life
        - p.get("LifeLossLostAvg").unwrap_or(0.0);
    let net_mana = mana_regen + p.get("ManaRecoupRecoveryAvg").unwrap_or(0.0) - mana;
    let net_es = es_regen + p.get("EnergyShieldRecoupRecoveryAvg").unwrap_or(0.0) - es;
    p.set("ComprehensiveNetLifeRegen", net_life);
    p.set("ComprehensiveNetManaRegen", net_mana);
    p.set("ComprehensiveNetEnergyShieldRegen", net_es);
    p.set("ComprehensiveTotalNetRegen", net_life + net_mana + net_es);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn armour_reduction_like_pob() {
        assert_eq!(armour_reduction(0.0, 0.0), 0.0);
        assert_eq!(armour_reduction(1000.0, 0.0), 100.0);
        // 1000 / (1000 + 200 * 5) = 50%.
        assert_eq!(armour_reduction(1000.0, 200.0), 50.0);
    }

    /// A physical hit of 1000 against an enemy with 100% chance to impale, and the player's
    /// chance to avoid impale.
    fn physical_hit_with_impale(avoid: f64) -> f64 {
        let mut env = Env::default();
        let impale =
            pob_mods::Mod::new(pob_types::ModName::new("ImpaleChance"), ModType::Base, 100.0);
        pob_mods::ModStorage::add_mod(&mut env.enemy.mod_db, impale);
        let p = &mut env.player;
        for (name, value) in [
            ("PhysicalTakenDamage", 1000.0),
            ("PhysicalTakenReflect", 1.0),
            ("PhysicalAttackTakenHitMult", 1.0),
            ("PhysicalSpellTakenHitMult", 1.0),
            ("DamageReductionMax", 90.0),
            ("ImpaleAvoidChance", avoid),
        ] {
            p.set(name, value);
        }
        let est = Estimates { damage_category: "Average".into(), ..Estimates::default() };
        let tables: BTreeMap<String, Value> =
            [("data_misc.json".to_string(), serde_json::json!({ "ImpaleStoredDamageBase": 0.1 }))]
                .into();
        incoming_hits(&mut env, &est, &tables);
        env.player.out("PhysicalTakenHit")
    }

    /// PoB subtracts the impale avoid chance (a percentage) from 1, so any avoid chance above 1%
    /// removes impale damage instead of scaling it (see docs/upstream-quirks.md, Q37).
    #[test]
    fn impale_avoid_is_subtracted_as_a_fraction() {
        // No avoid: 1000 + 10% stored × 50% chance (average of attacks and spells) × 5 hits.
        assert_eq!(physical_hit_with_impale(0.0), 1250.0);
        // 50% avoid would halve the impale part (1125); PoB drops it.
        assert_eq!(physical_hit_with_impale(50.0), 1000.0);
    }

    /// With only a typed guard (no shared guard rate), PoB's `shared or 0 + typed or 0` keeps the
    /// shared rate of 0, so the guard doesn't add to the maximum hit
    /// (see docs/upstream-quirks.md, Q38).
    #[test]
    fn maximum_hit_uses_only_the_shared_guard() {
        let mut env = Env::default();
        let p = &mut env.player;
        p.set("sharedGuardAbsorbRate", 0.0);
        p.set("PhysicalGuardAbsorbRate", 50.0);
        p.set("PhysicalGuardAbsorb", 100.0);
        for damage in DAMAGE_TYPES {
            p.set(&format!("{damage}TotalHitPool"), 500.0);
        }
        let mut est = Estimates::default();
        for from in DAMAGE_TYPES {
            let shift = DAMAGE_TYPES.iter().map(|to| (*to, if *to == from { 100.0 } else { 0.0 }));
            est.hit_shift.insert(from, shift.collect());
        }
        let tables: BTreeMap<String, Value> =
            [("data_misc.json".to_string(), serde_json::json!({ "maxHitSmoothingPasses": 8 }))]
                .into();
        maximum_hit_taken(&mut env, &est, &tables);
        assert_eq!(env.player.out("PhysicalTotalHitPool"), 500.0);
    }
}
