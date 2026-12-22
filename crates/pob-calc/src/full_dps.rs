//! Full DPS: a port of Path of Building's `calcs.calcFullDPS` (`Modules/Calcs.lua`).
//!
//! Each skill whose socket group is marked "Include in Full DPS" is calculated as the main
//! skill, in a side environment in PoB's `CALCULATOR` mode without damage estimates. Its hit
//! DPS (and its minion's and mirages'), times how many of it there are, adds up into the full
//! DPS; poison, impale, decay and stacking damage over time add up too, while bleed, ignite,
//! Corrupting Blood and burning and caustic ground count once, from the skill with the most.
//! The result goes on the main output as `FullDPS`, `FullDotDPS` and the list the sidebar
//! shows (`SkillDPS`).
//!
//! PoB sets up the side environment again after each skill, keeping the skills themselves
//! with their skill data rebuilt; here each skill gets a new environment.

use pob_types::SkillFlag;

use crate::env::{CalcMode, Env, Output, OutputValue};

/// One line of the full DPS list (PoB's `fullDPS.skills` entries).
#[derive(Debug, Clone, PartialEq)]
pub struct FullDpsSkill {
    pub name: String,
    pub dps: f64,
    pub count: f64,
    /// What triggers it (shown after the name).
    pub trigger: Option<String>,
    /// The skill part or minion (shown under it).
    pub skill_part: Option<String>,
    /// The skill a "best" ailment or ground effect comes from.
    pub source: Option<String>,
}

/// PoB's `calcFullDPS` result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FullDps {
    pub skills: Vec<FullDpsSkill>,
    pub combined: f64,
    pub total_dot: f64,
}

fn num(output: &Output, key: &str) -> Option<f64> {
    match output.get(key) {
        Some(OutputValue::Num(n)) => Some(*n),
        _ => None,
    }
}

/// The running totals.
#[derive(Default)]
struct Totals {
    combined: f64,
    poison: f64,
    caustic: (f64, String),
    impale: f64,
    ignite: (f64, String),
    burning: (f64, String),
    bleed: (f64, String),
    corrupting: (f64, String),
    decay: f64,
    dot: f64,
    cull: f64,
}

/// Keeps the larger of `best` and the output `key`, with its source.
fn best(best: &mut (f64, String), output: &Output, key: &str, source: &str) {
    if let Some(v) = num(output, key).filter(|v| *v > best.0) {
        *best = (v, source.to_string());
    }
}

/// PoB's `calcs.calcFullDPS` for the build `env` was set up from.
pub(crate) fn full_dps(env: &Env<'_>) -> FullDps {
    let Some(source) = env.source else { return FullDps::default() };
    let tables = &source.ctx.game.tables;
    // With the calculation's override (PoB passes it on).
    let ov = std::rc::Rc::clone(&env.calc_override);
    // Its calculations use the `CALCULATOR` cache.
    let cache = std::rc::Rc::clone(&env.calculator_cache);
    let main_cache = crate::skill_cache::main_cache(env);
    let new_env = || {
        let mut e =
            crate::setup::init_env_override(source.build, source.ctx, CalcMode::Calculator, &ov);
        e.skill_cache = std::rc::Rc::clone(&cache);
        e.calculator_cache = std::rc::Rc::clone(&cache);
        e.main_cache = Some(std::rc::Rc::clone(&main_cache));
        e
    };
    let mut full_env = new_env();
    let mut list = Vec::new();
    let mut t = Totals::default();
    for i in 0..full_env.active_skills.len() {
        let Some(group) = full_env.active_skills[i].group.clone() else { continue };
        if !group.include_in_full_dps || !group.full_dps_enabled {
            continue;
        }
        let mut count = group.full_dps_count;
        full_env.main_skill = Some(full_env.active_skills[i].clone());
        full_env.main_skill_index = Some(i);
        full_env.skip_ehp = true;
        crate::perform::perform(&mut full_env, tables);
        // PoB's `activeSkill` is the skill in the list; it is the main skill unless a mirage
        // replaced it (Saviour's Reflection, Tawhoa's Chosen).
        let skill = match (full_env.main_skill_index, &full_env.main_skill) {
            (Some(m), Some(main)) if m == i => main.clone(),
            _ => full_env.active_skills[i].clone(),
        };
        let name = skill.effects[0].skill.name.clone();
        let player = &full_env.player.output;
        let mut minion_named = false;
        let mut info2 = skill.info_message2.clone();
        if let Some(minion) = &full_env.minion {
            let mo = &minion.actor.output;
            if let Some(dps) = num(mo, "TotalDPS").filter(|d| *d > 0.0) {
                minion_named = true;
                let part = skill.skill_part_name.clone().unwrap_or_default();
                list.push(FullDpsSkill {
                    name: name.clone(),
                    dps,
                    count,
                    trigger: skill.info_trigger.clone(),
                    skill_part: Some(format!("{}: {part}", minion.data.name)),
                    source: None,
                });
                t.combined += dps * count;
            }
            best(&mut t.bleed, mo, "BleedDPS", &name);
            best(&mut t.ignite, mo, "IgniteDPS", &name);
            if num(mo, "PoisonDPS").is_some_and(|v| v > 0.0) {
                t.poison += num(mo, "TotalPoisonDPS").unwrap_or(0.0) * count;
            }
            if let Some(v) = num(mo, "ImpaleDPS").filter(|v| *v > 0.0) {
                t.impale += v * count;
            }
            if let Some(v) = num(mo, "DecayDPS").filter(|v| *v > 0.0) {
                t.decay += v;
            }
            if let Some(v) = num(mo, "TotalDot").filter(|v| *v > 0.0) {
                t.dot += v;
            }
            if let Some(v) = num(mo, "CullMultiplier").filter(|v| *v > 1.0 && *v > t.cull) {
                t.cull = v;
            }
            // Absolution, Dominating Blow and Holy Strike count their own hit once when their
            // minions' damage is counted once.
            let q = crate::tools::Q::player(&full_env);
            let once = |skill: &str, cond: &str| name.contains(skill) && q.flag(cond);
            if once("Absolution", "Condition:AbsolutionSkillDamageCountedOnce")
                || once("Dominating Blow", "Condition:DominatingBlowSkillDamageCountedOnce")
                || once("Holy Strike", "Condition:HolyStrikeSkillDamageCountedOnce")
            {
                count = 1.0;
                info2 = Some("Skill Damage".into());
            }
        }
        if let Some(mirage) = &skill.mirage {
            let m = &mirage.output;
            let mirage_count = mirage.count * count;
            let mirage_name = format!("{name} (Mirage)");
            if let Some(dps) = num(m, "TotalDPS").filter(|d| *d > 0.0) {
                list.push(FullDpsSkill {
                    name: format!("{} (Mirage)", mirage.name),
                    dps,
                    count: mirage_count,
                    trigger: None,
                    skill_part: mirage.skill_part_name.clone(),
                    source: None,
                });
                t.combined += dps * mirage_count;
            }
            best(&mut t.bleed, m, "BleedDPS", &mirage_name);
            best(&mut t.ignite, m, "IgniteDPS", &mirage_name);
            if num(m, "PoisonDPS").is_some_and(|v| v > 0.0) {
                t.poison += num(m, "TotalPoisonDPS").unwrap_or(0.0) * mirage_count;
            }
            if let Some(v) = num(m, "ImpaleDPS").filter(|v| *v > 0.0) {
                t.impale += v * mirage_count;
            }
            if let Some(v) = num(m, "DecayDPS").filter(|v| *v > 0.0) {
                t.decay += v;
            }
            let stacks = skill.flags.contains(SkillFlag::DotCanStack);
            if let Some(v) = num(m, "TotalDot").filter(|v| *v > 0.0)
                && (stacks || num(player, "TotalDot") == Some(0.0))
            {
                t.dot += v * if stacks { mirage_count } else { 1.0 };
            }
            if let Some(v) = num(m, "CullMultiplier").filter(|v| *v > 1.0 && *v > t.cull) {
                t.cull = v;
            }
            best(&mut t.burning, m, "BurningGroundDPS", &mirage_name);
            best(&mut t.caustic, m, "CausticGroundDPS", &mirage_name);
        }
        if let Some(dps) = num(player, "TotalDPS").filter(|d| *d > 0.0) {
            // With a minion line, the skill's own line shows its second note (PoB's
            // `minionName and infoMessage2 or skillPartName`: the part without a note).
            let part = if minion_named { info2.clone() } else { None };
            let part = part.or_else(|| skill.skill_part_name.clone());
            list.push(FullDpsSkill {
                name: name.clone(),
                dps,
                count,
                trigger: skill.info_trigger.clone(),
                skill_part: part,
                source: None,
            });
            t.combined += dps * count;
        }
        best(&mut t.bleed, player, "BleedDPS", &name);
        best(&mut t.corrupting, player, "CorruptingBloodDPS", &name);
        best(&mut t.ignite, player, "IgniteDPS", &name);
        best(&mut t.burning, player, "BurningGroundDPS", &name);
        if num(player, "PoisonDPS").is_some_and(|v| v > 0.0) {
            t.poison += num(player, "TotalPoisonDPS").unwrap_or(0.0) * count;
        }
        best(&mut t.caustic, player, "CausticGroundDPS", &name);
        if let Some(v) = num(player, "ImpaleDPS").filter(|v| *v > 0.0) {
            t.impale += v * count;
        }
        if let Some(v) = num(player, "DecayDPS").filter(|v| *v > 0.0) {
            t.decay += v;
        }
        if let Some(v) = num(player, "TotalDot").filter(|v| *v > 0.0) {
            t.dot += v * if skill.flags.contains(SkillFlag::DotCanStack) { count } else { 1.0 };
        }
        if let Some(v) = num(player, "CullMultiplier").filter(|v| *v > 1.0 && *v > t.cull) {
            t.cull = v;
        }
        full_env = new_env();
    }
    finish(list, t, crate::tools::misc(tables, "DotDpsCap"))
}

/// The ailment, ground and damage over time lines, and the totals.
fn finish(mut list: Vec<FullDpsSkill>, mut t: Totals, cap: f64) -> FullDps {
    let mut total_dot = 0.0;
    let line = |list: &mut Vec<FullDpsSkill>, name: &str, dps: f64, source: Option<String>| {
        list.push(FullDpsSkill {
            name: name.into(),
            dps,
            count: 1.0,
            trigger: None,
            skill_part: None,
            source,
        });
    };
    for (name, (dps, source)) in [
        ("Best Bleed DPS", &t.bleed),
        ("Corrupting Blood DPS", &t.corrupting),
        ("Best Ignite DPS", &t.ignite),
        ("Best Burning Ground DPS", &t.burning),
    ] {
        if *dps > 0.0 {
            line(&mut list, name, *dps, Some(source.clone()));
            total_dot += dps;
        }
    }
    if t.poison > 0.0 {
        t.poison = t.poison.min(cap);
        line(&mut list, "Full Poison DPS", t.poison, None);
        total_dot += t.poison;
    }
    if t.caustic.0 > 0.0 {
        line(&mut list, "Best Caustic Ground DPS", t.caustic.0, Some(t.caustic.1.clone()));
        total_dot += t.caustic.0;
    }
    if t.impale > 0.0 {
        line(&mut list, "Full Impale DPS", t.impale, None);
        t.combined += t.impale;
    }
    if t.decay > 0.0 {
        line(&mut list, "Full Decay DPS", t.decay, None);
        total_dot += t.decay;
    }
    if t.dot > 0.0 {
        line(&mut list, "Full DoT DPS", t.dot, None);
        total_dot += t.dot;
    }
    let total_dot = total_dot.min(cap);
    let mut combined = t.combined + total_dot;
    if t.cull > 0.0 {
        let culling = combined * (t.cull - 1.0);
        line(&mut list, "Full Culling DPS", culling, None);
        combined += culling;
    }
    FullDps { skills: list, combined, total_dot }
}
