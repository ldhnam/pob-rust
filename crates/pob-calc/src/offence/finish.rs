//! The end of PoB's `calcs.offence` (`CalcOffence.lua`), after the ailments: Decay, burning
//! ground from the player, the skill's own damage over time, per-second costs, damage the skill
//! deals to the player (self hits), and the combined DPS.
//!
//! This is a child module of [`super`] (`offence.rs`), like [`super::damage`] and
//! [`super::ailments`], whose helpers it reuses.

use std::collections::BTreeMap;

use pob_mods::{ListValue, ModCfg, ModValue};
use pob_types::{KeywordFlags, ModFlags, ModType, SkillDataKey as Key, SkillFlag, SkillType};
use serde_json::Value;

use super::ailments::debuff_duration_mult;
use super::damage::{DamageInfo, is_elemental, resist_for_type};
use super::skill_funcs::{self, SkillFunc};
use super::{
    ActiveSkill, COST_ORDER, DAMAGE_TYPES, PassTarget, SkillQ, data_num, data_num_named, data_true,
    monster_life, new_cost,
};
use crate::env::Env;
use crate::tools::{Q, misc, names, round};

/// The end of offence (see the file comment).
pub(super) fn finish(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    info: &DamageInfo,
    tables: &BTreeMap<String, Value>,
) {
    decay(env, skill, info, tables);
    burning_ground(env, info, tables);
    skill_dot(env, skill, info, tables);
    per_second_costs(env, skill);
    self_hits(env, skill);
    combined_dps(env, skill, info, tables);
}

/// The enemy's damage taken multiplier for damage over time: resistance, then increased and
/// more damage taken (the elemental ones too, for elemental types).
fn dot_eff_mult(
    env: &Env<'_>,
    ty: &str,
    resist: f64,
    taken_cfg: Option<&ModCfg>,
    extra: &[&str],
) -> f64 {
    let enemy = Q::enemy(env);
    let mut list = vec![
        "DamageTaken".to_string(),
        "DamageTakenOverTime".into(),
        format!("{ty}DamageTaken"),
        format!("{ty}DamageTakenOverTime"),
    ];
    list.extend(extra.iter().map(|s| s.to_string()));
    let list: Vec<&str> = list.iter().map(String::as_str).collect();
    let list = names(&list);
    let inc = enemy.q().sum(ModType::Inc, taken_cfg, &list);
    let more = enemy.q().more(taken_cfg, &list);
    (1.0 - resist / 100.0) * (1.0 + inc / 100.0) * more
}

/// Essence of Delirium's Decay: chaos damage over time from hits.
fn decay(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    info: &DamageInfo,
    tables: &BTreeMap<String, Value>,
) {
    let Some(base) = data_num(&skill.skill_data, Key::Decay) else { return };
    if !skill.flags.contains(SkillFlag::Hit) || !info.can_deal[4] {
        return;
    }
    skill.flags.insert(SkillFlag::Decay);
    let cfg = ModCfg {
        flags: ModFlags::Dot,
        keyword_flags: (skill.cfg.keyword_flags - KeywordFlags::Hit) | KeywordFlags::ChaosDot,
        ..dot_cfg_base(skill)
    };
    skill.named_cfgs.insert("decay".into(), cfg.clone());
    let mut out: Vec<(&str, f64)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let c = Some(&cfg);
        let mut eff_mult = 1.0;
        if env.mode_effective {
            let resist = resist_for_type(env, "Chaos", c, tables);
            // PoB reads the damage taken here with no config.
            eff_mult = dot_eff_mult(env, "Chaos", resist, None, &[]);
            out.push(("DecayEffMult", eff_mult));
        }
        let inc = q.sum(ModType::Inc, c, &["Damage", "ChaosDamage"]);
        let more = q.more(c, &["Damage", "ChaosDamage"]);
        let mult = q.override_number(c, "DotMultiplier").unwrap_or_else(|| {
            q.sum(ModType::Base, c, &["DotMultiplier"])
                + q.sum(ModType::Base, c, &["ChaosDotMultiplier"])
        });
        out.push(("DecayDPS", base * (1.0 + inc / 100.0) * more * (1.0 + mult / 100.0) * eff_mult));
        out.push(("DecayDuration", 8.0 * debuff_duration_mult(env, skill, tables)));
    }
    for (k, v) in out {
        env.player.set(k, v);
    }
}

/// The parts of the skill's config that PoB copies into its damage over time configs: names,
/// types, part and slot (no conditions or distance).
fn dot_cfg_base(skill: &ActiveSkill<'_>) -> ModCfg {
    let s = &skill.cfg;
    ModCfg {
        skill_name: s.skill_name.clone(),
        summon_skill_name: s.summon_skill_name.clone(),
        skill_types: s.skill_types,
        skill_part: s.skill_part,
        slot_name: s.slot_name.clone(),
        ..ModCfg::default()
    }
}

/// Burning ground the player drops (from the player's mods, not the skill's).
fn burning_ground(env: &mut Env<'_>, info: &DamageInfo, tables: &BTreeMap<String, Value>) {
    let base = Q::player(env).sum(ModType::Base, &["DropsBurningGround"]);
    if base <= 0.0 || !info.can_deal[3] {
        return;
    }
    let taken_cfg = ModCfg { flags: ModFlags::Dot, ..ModCfg::default() };
    let type_cfg = ModCfg { keyword_flags: KeywordFlags::FireDot, ..taken_cfg.clone() };
    let total = {
        let player = Q::player(env);
        let mut eff_mult = 1.0;
        if env.mode_effective {
            let resist = resist_for_type(env, "Fire", Some(&type_cfg), tables);
            eff_mult =
                dot_eff_mult(env, "Fire", resist, Some(&taken_cfg), &["ElementalDamageTaken"]);
        }
        let list = names(&["Damage", "FireDamage", "ElementalDamage"]);
        let q = player.q();
        let inc = q.sum(ModType::Inc, Some(&type_cfg), &list);
        let more = q.more(Some(&type_cfg), &list);
        let mult =
            q.override_number(Some(&type_cfg), &names(&["DotMultiplier"])).unwrap_or_else(|| {
                q.sum(ModType::Base, Some(&type_cfg), &names(&["DotMultiplier"]))
                    + q.sum(ModType::Base, Some(&type_cfg), &names(&["FireDotMultiplier"]))
            });
        base * (1.0 + inc / 100.0) * more * (1.0 + mult / 100.0) * eff_mult
    };
    if env.player.get("BurningGroundDPS").is_none_or(|dps| dps < total) {
        env.player.set("BurningGroundDPS", total);
        env.player.set_bool("BurningGroundFromIgnite", false);
    }
}

/// The skill's own damage over time (PoB's `skillData.<Type>Dot`), and how it adds up: stacking,
/// as burning, caustic or corrupting ground, or per attached brand.
fn skill_dot(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    info: &DamageInfo,
    tables: &BTreeMap<String, Value>,
) {
    let data = &skill.skill_data;
    // The skill's flags, without the kinds its damage over time doesn't count as.
    let mut flags = ModFlags::Dot | skill.cfg.flags;
    for (flag, key) in [
        (ModFlags::Area, Key::DotIsArea),
        (ModFlags::Projectile, Key::DotIsProjectile),
        (ModFlags::Spell, Key::DotIsSpell),
        (ModFlags::Attack, Key::DotIsAttack),
        (ModFlags::Hit, Key::DotIsHit),
    ] {
        if flags.contains(flag) && !data_true(data, key) {
            flags -= flag;
        }
    }
    let dot_cfg = ModCfg {
        flags,
        keyword_flags: skill.cfg.keyword_flags - KeywordFlags::Hit,
        ..dot_cfg_base(skill)
    };
    // "Spell damage modifiers apply to skill damage over time" doesn't reach the enemy's damage
    // taken.
    let mut taken_cfg = dot_cfg.clone();
    if data_true(data, Key::DotIsSpell) {
        taken_cfg.flags -= ModFlags::Spell;
    }
    skill.named_cfgs.insert("dot".into(), dot_cfg.clone());
    let cap = misc(tables, "DotDpsCap");
    // No skill in PoB's data has a `preDotFunc` today; the hook stays for when one does.
    skill_funcs::run(SkillFunc::PreDot, env, skill, PassTarget::Main, tables);
    let data = &skill.skill_data;
    let mut instance = 0.0;
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut has_dot = false;
    {
        let q = SkillQ::new(env, &skill.mods);
        let enemy = Q::enemy(env);
        let types = &skill.skill_types;
        for (i, ty) in DAMAGE_TYPES.iter().enumerate() {
            let ele = is_elemental(i);
            let keyword =
                KeywordFlags::from_name(&format!("{ty}Dot")).unwrap_or(KeywordFlags::empty());
            let type_cfg =
                ModCfg { keyword_flags: dot_cfg.keyword_flags | keyword, ..dot_cfg.clone() };
            skill.named_cfgs.insert(format!("dot{ty}"), type_cfg.clone());
            let c = Some(&type_cfg);
            let base = if info.can_deal[i] {
                data_num_named(data, &format!("{ty}Dot")).unwrap_or(0.0)
            } else {
                0.0
            };
            let existing = env.player.get(&format!("{ty}Dot"));
            if base <= 0.0 && existing.unwrap_or(0.0) <= 0.0 {
                continue;
            }
            has_dot = true;
            let mut eff_mult = 1.0;
            if env.mode_effective {
                let resist = if *ty == "Physical" {
                    enemy
                        .sum(ModType::Base, &["PhysicalDamageReduction"])
                        .min(misc(tables, "EnemyPhysicalDamageReductionCap"))
                        .max(0.0)
                } else {
                    resist_for_type(env, ty, c, tables)
                };
                let extra: &[&str] = if ele { &["ElementalDamageTaken"] } else { &[] };
                eff_mult = dot_eff_mult(env, ty, resist, Some(&taken_cfg), extra);
                out.push((format!("{ty}DotEffMult"), eff_mult));
            }
            let mut list = vec!["Damage".to_string(), format!("{ty}Damage")];
            if ele {
                list.push("ElementalDamage".into());
            }
            let list: Vec<&str> = list.iter().map(String::as_str).collect();
            let mut inc = q.sum(ModType::Inc, c, &list);
            if q.flag(None, "dotIsHeraldOfAsh") {
                // Herald of Ash's burning doesn't count the skill's own increased damage again.
                inc = (inc - q.sum(ModType::Inc, Some(&skill.cfg), &list)).max(0.0);
            }
            let more = q.more(c, &list);
            let mult = q.override_number(c, "DotMultiplier").unwrap_or_else(|| {
                q.sum(ModType::Base, c, &["DotMultiplier"])
                    + q.sum(ModType::Base, c, &[&format!("{ty}DotMultiplier")])
            });
            let is_aura = types.contains(SkillType::Aura)
                && !types.contains(SkillType::RemoteMined)
                && !types.contains(SkillType::Banner);
            let aura = if is_aura { q.modv(c, &["AuraEffect"]) } else { 1.0 };
            let total = base * (1.0 + inc / 100.0) * more * (1.0 + mult / 100.0) * aura * eff_mult;
            match existing {
                Some(v) if v != 0.0 => instance = (instance + total + v).min(cap),
                _ => {
                    out.push((format!("{ty}Dot"), total));
                    instance = (instance + total).min(cap);
                }
            }
        }
    }
    for (k, v) in out {
        env.player.set(&k, v);
    }
    if has_dot {
        skill.flags.insert(SkillFlag::Dot);
    }
    env.player.set("TotalDotInstance", instance);
    let (can_stack, burning, caustic, corrupting, as_totems) = {
        let q = SkillQ::new(env, &skill.mods);
        (
            q.flag(None, "DotCanStack"),
            q.flag(None, "dotIsBurningGround"),
            q.flag(None, "dotIsCausticGround"),
            q.flag(None, "dotIsCorruptingBlood"),
            q.flag(None, "DotCanStackAsTotems"),
        )
    };
    let p = &mut env.player;
    // Ground effects deal their damage as the ground's DPS, not as the skill's.
    let ground = |p: &mut crate::env::Actor, key: &str, from: &str| {
        if p.get(key).is_none_or(|dps| dps < instance) {
            p.set(key, p.get(key).unwrap_or(0.0).max(instance));
            if !from.is_empty() {
                p.set_bool(from, false);
            }
        }
    };
    if can_stack {
        skill.flags.insert(SkillFlag::DotCanStack);
        let speed = if dot_cfg.keyword_flags.intersects(KeywordFlags::Mine) {
            p.out("MineLayingSpeed")
        } else if dot_cfg.keyword_flags.intersects(KeywordFlags::Trap) {
            p.out("TrapThrowingSpeed")
        } else {
            p.out("Speed")
        };
        let dps_mult = data_num(&skill.skill_data, Key::DpsMultiplier).unwrap_or(1.0);
        let total = (instance * speed * p.out("Duration") * dps_mult * info.quantity).min(cap);
        p.set("TotalDot", total);
        p.set("TotalDotCalcSection", total);
    } else if burning || caustic || corrupting {
        p.set("TotalDot", 0.0);
        p.set("TotalDotCalcSection", instance);
        if burning {
            ground(p, "BurningGroundDPS", "BurningGroundFromIgnite");
        } else if caustic {
            ground(p, "CausticGroundDPS", "CausticGroundFromPoison");
        } else {
            ground(p, "CorruptingBloodDPS", "");
        }
    } else {
        if as_totems && skill.flags.contains(SkillFlag::Totem) {
            skill.flags.insert(SkillFlag::DotCanStack);
        }
        // Each attached brand's damage over time counts.
        let counts_brands = skill.skill_types.contains(SkillType::Brand)
            && !data_true(&skill.skill_data, Key::CountsAttachedBrandsInDamage);
        let brands = if counts_brands { p.get("AttachedBrandCount").unwrap_or(1.0) } else { 1.0 };
        let total = if brands > 1.0 { (instance * brands).min(cap) } else { instance };
        p.set("TotalDot", total);
        p.set("TotalDotCalcSection", total);
    }
}

/// Costs per second for skills that pay on use: each upfront cost times how often the skill is
/// used (PoB shows it for skills without a per-second cost of their own).
fn per_second_costs(env: &mut Env<'_>, skill: &ActiveSkill<'_>) {
    let (eb, refund, seals_unleash) = {
        let q = SkillQ::new(env, &skill.mods);
        (
            Q::player(env).flag("EnergyShieldProtectsMana"),
            q.flag(Some(&skill.cfg), "Every2UseManaCostRefund"),
            q.flag(None, "HasSeals") && q.flag(None, "UseMaxUnleash"),
        )
    };
    let f = |n: SkillFlag| skill.flags.contains(n);
    for resource in COST_ORDER {
        let p = &mut env.player;
        let cost = p.out(&format!("{resource}Cost"));
        // PoB checks `not (perSecondHasCost and not (EB and Sum(...)))`; a sum is never nil,
        // so it comes down to Eldritch Battery alone.
        let per_second = p.truthy(&format!("{resource}PerSecondHasCost"));
        let speed = p.out("Speed");
        let cooldown = p.get("Cooldown");
        if !(new_cost(resource).upfront
            && p.truthy(&format!("{resource}HasCost"))
            && cost > 0.0
            && !(per_second && !eb)
            && (speed > 0.0 || cooldown.is_some()))
        {
            continue;
        }
        let used = if eb && resource == "Mana" { "ES" } else { resource };
        let repeats = p.get("Repeats").unwrap_or(1.0);
        // How often the skill is used, by trap throwing, mine laying, totem placement, Seals'
        // full unleash or its own speed.
        let positive_cooldown = cooldown.filter(|c| *c > 0.0);
        let use_speed = if f(SkillFlag::Trap) || f(SkillFlag::Mine) {
            let pre = p.get("TrapThrowingSpeed").or_else(|| p.get("MineLayingSpeed"));
            let cd = p.get("TrapCooldown").or(cooldown);
            match cd {
                Some(c) if c > 0.0 => 1.0 / c,
                _ => pre.unwrap_or(0.0),
            }
        } else if f(SkillFlag::Totem) {
            let placement = p.out("TotemPlacementSpeed");
            let base = match positive_cooldown {
                Some(c) => {
                    if placement > 0.0 {
                        placement
                    } else {
                        1.0 / c
                    }
                }
                None => placement,
            };
            base / repeats
        } else if let (true, Some(time)) =
            (seals_unleash, data_num(&skill.skill_data, Key::HitTimeOverride))
        {
            time / repeats
        } else {
            let base = match positive_cooldown {
                Some(c) => {
                    if speed > 0.0 {
                        speed
                    } else {
                        1.0 / c
                    }
                }
                None => speed,
            };
            base / repeats
        };
        let refund_mult = if used == "Mana" && refund { 0.5 } else { 1.0 };
        p.set_bool(&format!("{used}PerSecondHasCost"), true);
        let key = format!("{used}PerSecondCost");
        let total = p.get(&key).unwrap_or(0.0) + cost * use_speed * refund_mult;
        p.set(&key, total);
    }
}

/// PoB's `calcs.applyDmgTakenConversion`: the damage the player takes from a hit of their own
/// (after damage taken as other types, resistances, armour and damage reduction).
fn self_hit_damage(env: &Env<'_>, skill: &ActiveSkill<'_>, source: &str, base: f64) -> f64 {
    let q = SkillQ::new(env, &skill.mods);
    let p = &env.player;
    let source_ele = matches!(source, "Lightning" | "Cold" | "Fire");
    let mut shift = [0.0; 5];
    let mut total_taken_as = 0.0;
    for (i, ty) in DAMAGE_TYPES.iter().enumerate() {
        let mut list = vec![
            format!("{source}DamageTakenAs{ty}"),
            format!("{source}DamageFromHitsTakenAs{ty}"),
        ];
        if source_ele {
            list.push(format!("ElementalDamageTakenAs{ty}"));
            list.push(format!("ElementalDamageFromHitsTakenAs{ty}"));
        }
        shift[i] = super::damage::sum_of(&q, ModType::Base, None, &list);
        total_taken_as += shift[i];
    }
    let mut total = 0.0;
    for (i, ty) in DAMAGE_TYPES.iter().enumerate() {
        let taken_as =
            if *ty == source { (1.0 - total_taken_as / 100.0).max(0.0) } else { shift[i] / 100.0 };
        if taken_as == 0.0 {
            continue;
        }
        let damage = base * taken_as;
        let taken = [
            "DamageTaken",
            &format!("{ty}DamageTaken"),
            "DamageTakenWhenHit",
            &format!("{ty}DamageTakenWhenHit"),
        ];
        let mut inc = q.sum(ModType::Inc, None, &taken);
        let mut more = q.more(None, &taken);
        if is_elemental(i) {
            inc +=
                q.sum(ModType::Inc, None, &["ElementalDamageTaken", "ElementalDamageTakenWhenHit"]);
            more *= q.more(None, &["ElementalDamageTaken", "ElementalDamageTakenWhenHit"]);
        }
        let taken_mods = ((1.0 + inc / 100.0) * more).max(0.0);
        let reduction = if q.flag(None, &format!("SelfIgnoreBase{ty}DamageReduction")) {
            0.0
        } else {
            p.get(&format!("Base{ty}DamageReductionWhenHit"))
                .or_else(|| p.get(&format!("Base{ty}DamageReduction")))
                .unwrap_or(0.0)
        };
        let resist = if q.flag(None, &format!("SelfIgnore{ty}Resistance")) {
            0.0
        } else {
            p.get(&format!("{ty}ResistWhenHit"))
                .or_else(|| p.get(&format!("{ty}Resist")))
                .unwrap_or(0.0)
        };
        let res_mult = 1.0 - resist / 100.0;
        let armour_applies = if q.flag(None, &format!("ArmourDoesNotApplyTo{ty}DamageTaken")) {
            0.0
        } else {
            q.sum(ModType::Base, None, &[&format!("ArmourAppliesTo{ty}DamageTaken")])
        }
        .min(100.0);
        let ward_based = *ty == "Physical" && q.flag(None, "PhysicalReductionBasedOnWard");
        let max_reduction = p.out("DamageReductionMax");
        let mut armour_reduction = 0.0;
        if armour_applies > 0.0 || ward_based {
            let mut armour =
                (p.out("Armour") * armour_applies / 100.0) * (1.0 + p.out("ArmourDefense"));
            if ward_based {
                let percent =
                    q.override_number(None, "PhysicalReductionBasedOnWardPercent").unwrap_or(0.0);
                armour = p.out("Ward") * percent / 100.0;
            }
            let effective_damage = damage * res_mult;
            armour_reduction = if armour != 0.0 && effective_damage != 0.0 {
                round(armour / (armour + effective_damage * 5.0) * 100.0)
            } else {
                0.0
            };
            armour_reduction = armour_reduction.min(max_reduction);
        }
        let reduct_mult =
            (1.0 - (armour_reduction + reduction).min(max_reduction).max(0.0) / 100.0) * taken_mods;
        total += damage * res_mult * reduct_mult;
    }
    total
}

/// The self-damage list mods of one source (`<Name>SelfDamage`): each mod's damage type, base
/// damage and damage multiplier.
fn self_damage_mods(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    name: &str,
) -> Vec<(String, Option<f64>, Option<f64>)> {
    let q = SkillQ::new(env, &skill.mods);
    q.q()
        .list(None, &names(&[name]))
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::SelfDamage(d) => {
                    // PoB capitalises each word of the damage type.
                    let mut chars = d.damage_type.chars();
                    let ty = chars
                        .next()
                        .map_or(String::new(), |c| c.to_uppercase().chain(chars).collect());
                    Some((ty, d.base_damage, d.dmg_mult))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Damage the skill deals to the player: Heartbound Loop, Storm Secret, Eye of Innocence,
/// Echoes of Creation, Scold's Bridle, Trauma and Enmity's Embrace.
fn self_hits(env: &mut Env<'_>, skill: &ActiveSkill<'_>) {
    let name = skill.effects[0].skill.name.as_str();
    let p = &env.player;
    // Sources whose rings add up (both rings deal the same type), and those that read one mod.
    let summed = |list: &str| -> Option<(String, f64)> {
        let mods = self_damage_mods(env, skill, list);
        let ty = mods.last()?.0.clone();
        Some((ty, mods.iter().map(|m| m.1.unwrap_or(0.0)).sum()))
    };
    let first = |list: &str| self_damage_mods(env, skill, list).into_iter().next();
    let mut taken: Vec<f64> = Vec::new();
    if name == "Summon Skeletons"
        && let Some((ty, base)) = summed("HeartboundLoopSelfDamage")
    {
        taken.push(self_hit_damage(env, skill, &ty, base) * p.out("SummonedMinionsPerCast"));
    }
    if name == "Herald of Thunder"
        && let Some((ty, base)) = summed("StormSecretSelfDamage")
    {
        taken.push(self_hit_damage(env, skill, &ty, base));
    }
    if let Some((ty, Some(base), _)) = first("EyeOfInnocenceSelfDamage")
        && skill.flags.contains(SkillFlag::Ignite)
    {
        taken.push(self_hit_damage(env, skill, &ty, base));
    }
    if let Some((ty, _, Some(mult))) = first("EchoesOfCreationSelfDamage") {
        let q = SkillQ::new(env, &skill.mods);
        let warcries = if q.flag(None, "Condition:WarcryMaxHit") {
            Q::player(env).sum(ModType::Base, &["Multiplier:ExertingWarcryCount"])
        } else {
            p.out("GlobalWarcryUptimeRatio") / 100.0
        };
        let base = p.out("Life") * mult / 100.0 * warcries;
        taken.push(self_hit_damage(env, skill, &ty, base));
    }
    if let Some((ty, _, Some(mult))) = first("ScoldsBridleSelfDamage")
        && p.truthy("ManaHasCost")
    {
        taken.push(self_hit_damage(env, skill, &ty, p.out("ManaCost") * mult / 100.0));
    }
    {
        let q = SkillQ::new(env, &skill.mods);
        // PoB reads `HasTrauma` from the skill's own mods, below those it gained since.
        let own = SkillQ::new(env, skill.mods.base.as_deref().unwrap_or(&skill.mods));
        if own.flag(None, "HasTrauma") {
            let stacks = q.sum(ModType::Base, None, &["Multiplier:TraumaStacks"]).max(1.0);
            let per_trauma = q.sum(ModType::Base, None, &["TraumaSelfDamageTakenLife"]);
            taken.push(self_hit_damage(env, skill, "Physical", per_trauma * stacks));
        }
    }
    if let Some((ty, base)) = summed("EnmitysEmbraceSelfDamage") {
        taken.push(self_hit_damage(env, skill, &ty, base));
    }
    // PoB adds Forbidden Rite's self damage with `ipairs` over a table that only has a named
    // key, so the loop never runs (see docs/upstream-quirks.md, Q48).
    if !taken.is_empty() {
        let total = env.player.get("SelfHitDamage").unwrap_or(0.0) + taken.iter().sum::<f64>();
        env.player.set("SelfHitDamage", total);
    }
}

/// The combined DPS: hits, damage over time, ailments, impale, culling and the reservation DPS
/// multiplier.
/// A number output of another calculation (a mirage's).
fn num(output: &crate::env::Output, key: &str) -> Option<f64> {
    match output.get(key) {
        Some(crate::env::OutputValue::Num(n)) => Some(*n),
        _ => None,
    }
}

fn combined_dps(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    info: &DamageInfo,
    tables: &BTreeMap<String, Value>,
) {
    let show_average = data_true(&skill.skill_data, Key::ShowAverage);
    let cap = misc(tables, "DotDpsCap");
    let monster = monster_life(env, skill, tables);
    let dps_mult = data_num(&skill.skill_data, Key::DpsMultiplier).unwrap_or(1.0);
    let f = |n: SkillFlag| skill.flags.contains(n);
    let (dot, ignite, can_stack, explode, bleed, impale, attack) = (
        f(SkillFlag::Dot),
        f(SkillFlag::Ignite),
        f(SkillFlag::IgniteCanStack),
        f(SkillFlag::MonsterExplode),
        f(SkillFlag::Bleed),
        f(SkillFlag::Impale),
        f(SkillFlag::Attack),
    );
    let double_hits = data_true(&skill.skill_data, Key::DoubleHitsWhenDualWielding)
        && f(SkillFlag::BothWeaponAttack);
    let hand = |env: &Env<'_>, i: usize, k: &str| match env.player.hands[i].get(k) {
        Some(crate::env::OutputValue::Num(n)) => Some(*n),
        _ => None,
    };
    let impale_hands = if attack && double_hits {
        let per_hand = |i: usize| {
            hand(env, i, "impaleStoredHitAvg").unwrap_or(0.0)
                * (hand(env, i, "ImpaleModifier").unwrap_or(1.0) - 1.0)
                * hand(env, i, "HitChance").unwrap_or(0.0)
                / 100.0
                * dps_mult
        };
        Some(per_hand(0) + per_hand(1))
    } else {
        None
    };
    let p = &mut env.player;
    let base = p.out(if show_average { "AverageDamage" } else { "TotalDPS" });
    let mut combined = base;
    let mut average = base;
    if dot {
        p.set("WithDotDPS", base + p.get("TotalDot").unwrap_or(0.0));
    }
    if info.quantity > 1.0
        && let Some(poison) = p.get("TotalPoisonDPS")
    {
        p.set("TotalPoisonDPS", (poison * info.quantity).min(cap));
    }
    if show_average {
        let poison = p.get("TotalPoisonAverageDamage").unwrap_or(0.0);
        average += poison;
        p.set("WithPoisonDPS", base + poison);
    } else {
        p.set("WithPoisonDPS", base + p.get("TotalPoisonDPS").unwrap_or(0.0));
    }
    if ignite {
        if can_stack {
            if show_average {
                average = combined + p.out("IgniteDamage");
            } else {
                p.set("WithIgniteDPS", base + p.out("TotalIgniteDPS"));
            }
        } else if show_average {
            p.set("WithIgniteDPS", base + p.out("IgniteDamage"));
            average += p.out("IgniteDamage");
        } else {
            p.set("WithIgniteDPS", base + p.out("IgniteDPS"));
        }
    } else {
        p.set("WithIgniteDPS", base);
    }
    if explode {
        p.set("CombinedAvgToMonsterLife", average / monster * 100.0);
    }
    if bleed {
        if show_average {
            p.set("WithBleedDPS", base + p.out("BleedDamage"));
            average += p.out("BleedDamage");
        } else {
            p.set("WithBleedDPS", base + p.out("BleedDPS"));
        }
    } else {
        p.set("WithBleedDPS", base);
    }
    if impale {
        let mut impale_dps = impale_hands.unwrap_or_else(|| {
            p.out("impaleStoredHitAvg")
                * (p.get("ImpaleModifier").unwrap_or(1.0) - 1.0)
                * p.out("HitChance")
                / 100.0
                * dps_mult
        });
        if p.out("ImpaleDuration") <= 0.0 {
            impale_dps = 0.0;
        }
        if show_average {
            p.set("WithImpaleDPS", p.out("AverageDamage") + impale_dps);
            average += impale_dps;
        } else {
            skill.flags.insert(SkillFlag::NotAverage);
            impale_dps *= p.get("HitSpeed").unwrap_or_else(|| p.out("Speed"));
            p.set("WithImpaleDPS", p.out("TotalDPS") + impale_dps);
        }
        if info.quantity > 1.0 {
            impale_dps *= info.quantity;
        }
        p.set("ImpaleDPS", impale_dps);
        combined += impale_dps;
    }
    // The mirages' damage (Mirage Archer, Sacred Wisps): their hits and stacking damage over
    // time per mirage; their ignite or bleed when stronger than the player's.
    let mut best_cull = 1.0;
    if let Some(mirage) = &skill.mirage
        && let Some(mirage_dps) = num(&mirage.output, "TotalDPS")
    {
        let m = |k: &str| num(&mirage.output, k);
        let count = mirage.count;
        let mut mirage_total = mirage_dps * count;
        combined += mirage_dps * count;
        if let Some(v) = m("BurningGroundDPS") {
            p.set("MirageBurningGroundDPS", v);
        }
        if let Some(v) = m("CausticGroundDPS") {
            p.set("MirageCausticGroundDPS", v);
        }
        if let Some(v) = m("IgniteDPS").filter(|v| *v > p.get("IgniteDPS").unwrap_or(0.0)) {
            mirage_total += v;
            p.set("IgniteDPS", 0.0);
        }
        if let Some(v) = m("BleedDPS").filter(|v| *v > p.get("BleedDPS").unwrap_or(0.0)) {
            mirage_total += v;
            p.set("BleedDPS", 0.0);
        }
        if let Some(v) = m("PoisonDPS") {
            mirage_total += v * count;
            combined += v * count;
        }
        if let Some(v) = m("ImpaleDPS") {
            mirage_total += v * count;
            combined += v * count;
        }
        if let Some(v) = m("DecayDPS") {
            mirage_total += v;
            combined += v;
        }
        let stacks = skill.flags.contains(SkillFlag::DotCanStack);
        if let Some(v) = m("TotalDot")
            && (stacks || p.get("TotalDot").is_none_or(|t| t == 0.0))
        {
            let v = v * if stacks { count } else { 1.0 };
            mirage_total += v;
            combined += v;
        }
        let cull = m("CullMultiplier").unwrap_or(0.0);
        if cull > 1.0 {
            best_cull = cull;
        }
        p.set("MirageDPS", mirage_total);
    }
    let get = |k: &str| p.get(k).unwrap_or(0.0);
    let total_dot = get("TotalDot")
        + get("TotalPoisonDPS")
        + get("CausticGroundDPS").max(get("MirageCausticGroundDPS"))
        + p.get("TotalIgniteDPS").or_else(|| p.get("IgniteDPS")).unwrap_or(0.0)
        + get("BurningGroundDPS").max(get("MirageBurningGroundDPS"))
        + get("BleedDPS")
        + get("CorruptingBloodDPS")
        + get("DecayDPS");
    let capped = total_dot.min(cap);
    p.set("TotalDotDPS", capped);
    if capped != total_dot {
        p.set_bool("showTotalDotDPS", true);
    }
    if !show_average {
        combined += capped;
    }
    let cull = p.out("CullMultiplier").max(best_cull);
    p.set("CullingDPS", combined * (cull - 1.0));
    let reservation = p.out("ReservationDpsMultiplier");
    p.set("ReservationDPS", combined * (reservation - 1.0));
    p.set("CombinedDPS", combined * cull * reservation);
    p.set("CombinedAvg", average);
}
