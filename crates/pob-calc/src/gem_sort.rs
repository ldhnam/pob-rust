//! The Skills tab's "Sort gems by DPS": a port of Path of Building's gem sort cache
//! (`GemSelectControl:UpdateSortCache`, `DPSBuilder`, `CalcOutputWithThisGem` and
//! `SortGemList` in `Classes/GemSelectControl.lua`) and of the Skills tab's default gem level
//! (`SkillsTab:ProcessGemLevel`).
//!
//! For a gem slot of a socket group, PoB first finds the support gems that can support the
//! group's skills (or, for a group without skills, the skills items grant in its slot). It then
//! calculates the build with each of those gems in the slot, and with each gem that has a
//! global effect (auras, heralds, ...), through the misc calculator, and keeps the chosen DPS
//! output. The gem picker lists the supports that fit first; each part is sorted by DPS (most
//! first), then by name.
//!
//! The calculations run in parallel on native targets (rayon), each worker with its own misc
//! calculator, and one after another in the browser.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::{Build, LoadContext};

use crate::active_skill::ActiveSkill;
use crate::env::{CalcOverride, Env, GemOverride, Output, OutputValue};
use crate::output::MiscCalculator;
use crate::power::Outputs;

/// PoB's DPS choices for the sort (`sortGemTypeList`): (label, output name).
pub const SORT_FIELDS: [(&str, &str); 9] = [
    ("Full DPS", "FullDPS"),
    ("Combined DPS", "CombinedDPS"),
    ("Hit DPS", "TotalDPS"),
    ("Average Hit", "AverageDamage"),
    ("DoT DPS", "TotalDot"),
    ("Bleed DPS", "BleedDPS"),
    ("Ignite DPS", "IgniteDPS"),
    ("Poison DPS", "TotalPoisonDPS"),
    ("Effective Hit Pool", "TotalEHP"),
];

/// PoB's "Default gem level" choices (`defaultGemLevelList`): (label, value).
pub const DEFAULT_GEM_LEVELS: [(&str, &str); 5] = [
    ("Normal Maximum", "normalMaximum"),
    ("Corrupted Maximum", "corruptedMaximum"),
    ("Awakened Maximum", "awakenedMaximum"),
    ("Match Character Level", "characterLevel"),
    ("Level 1", "levelOne"),
];

/// PoB's colours for a gem's DPS against the build's: more, less, the same.
pub const MORE_DPS: &str = "^x228866";
pub const LESS_DPS: &str = "^xFF4422";
pub const SAME_DPS: &str = "^xFFFF66";

/// The gem slot to sort for and the Skills tab's gem options.
#[derive(Debug, Clone)]
pub struct GemSortInput<'s> {
    /// The socket group, by place among the groups in use (the build's, then the granted
    /// ones), from 0.
    pub group: usize,
    /// The gem slot in the group, from 0; the group's gem count for the empty slot after its
    /// gems.
    pub index: usize,
    /// The output to sort by: one of [`SORT_FIELDS`]' names (PoB's `sortGemsByDPSField`).
    pub dps_field: &'s str,
    /// One of [`DEFAULT_GEM_LEVELS`]' values (PoB's `defaultGemLevel`).
    pub default_level: &'s str,
    /// The quality a gem in the empty slot gets (PoB's `defaultGemQuality`).
    pub default_quality: f64,
}

/// PoB's sort cache for a gem slot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GemSort {
    /// The build's DPS (PoB's `baseDPS`).
    pub base_dps: f64,
    /// The support gems that can support the group's skills, by gem id (PoB's `canSupport`).
    pub can_support: BTreeSet<String>,
    /// Each gem's DPS in the slot, by gem id; the build's for gems that weren't calculated.
    pub dps: BTreeMap<String, f64>,
    /// Each calculated gem's colour ([`MORE_DPS`], [`LESS_DPS`] or [`SAME_DPS`]); gems that
    /// weren't calculated have none (PoB's `""`).
    pub colours: BTreeMap<String, &'static str>,
}

/// PoB's `SkillsTab:ProcessGemLevel`: the level a gem gets with the "Default gem level"
/// choice. "Match Character Level" picks the highest level up to the gem's normal maximum
/// whose level requirement the character meets.
pub fn gem_level(ctx: &LoadContext<'_>, gem_id: &str, default_level: &str, character: u32) -> u32 {
    let Some(gem) = ctx.skills.gems.get(gem_id) else { return 1 };
    let max = gem.natural_max_level;
    let skill = ctx.skills.skills.get(&gem.granted_effect_id);
    match default_level {
        "levelOne" => 1,
        "awakenedMaximum" => max + 1,
        "corruptedMaximum" if skill.is_some_and(|s| s.plus_version_of.is_some()) => max,
        "corruptedMaximum" => max + 1,
        "normalMaximum" => max,
        _ => {
            let levels = skill.map(|s| s.levels.as_slice()).unwrap_or_default();
            let at = |n: u32| levels.iter().find(|l| l.level == n);
            // PoB's `levels[maxGemLevel]`, else `#levels` (levels are listed from 1).
            let top = if at(max).is_some() { max } else { levels.len() as u32 };
            (1..=top)
                .rev()
                .find(|n| at(*n).is_some_and(|l| l.level_requirement.unwrap_or(0) <= character))
                .unwrap_or(1)
        }
    }
}

/// An output as a number (PoB's `output[name]`, `nil` when missing or not a number).
fn num(output: &Output, name: &str) -> Option<f64> {
    match output.get(name) {
        Some(OutputValue::Num(n)) => Some(*n),
        _ => None,
    }
}

/// The DPS PoB sorts by: full DPS when chosen and present, else the minion's combined DPS
/// when there is a minion, else the chosen output (0 when missing).
fn dps_value(out: &Outputs, field: &str) -> f64 {
    if field == "FullDPS"
        && let Some(v) = num(&out.player, field)
    {
        return v;
    }
    if let Some(v) = out.minion.as_ref().and_then(|m| num(m, "CombinedDPS")) {
        return v;
    }
    num(&out.player, field).unwrap_or(0.0)
}

/// A group's skills in a calculation (PoB's `displaySkillList`).
fn group_skills<'e, 'a>(env: &'e Env<'a>, group: usize) -> Vec<&'e ActiveSkill<'a>> {
    env.active_skills
        .iter()
        .filter(|s| s.group.as_ref().and_then(|g| g.index) == Some(group))
        .collect()
}

/// PoB's `canSupport`: the support gems among `gems` that can support one of the group's
/// skills. A group without skills in a slot looks at the skills items grant in that slot, and
/// at the skills of the slots its slot's supports are linked to.
fn can_support(
    build: &Build,
    ctx: &LoadContext<'_>,
    env: &Env<'_>,
    group: usize,
    gems: &[String],
) -> BTreeSet<String> {
    let supports: Vec<(&String, &pob_data::raw::RawSkill)> = gems
        .iter()
        .filter_map(|id| {
            let gem = ctx.skills.gems.get(id)?;
            let skill = ctx.skills.skills.get(&gem.granted_effect_id)?;
            (skill.support == Some(true)).then_some((id, skill))
        })
        .collect();
    let mut out = BTreeSet::new();
    let mut check = |skills: &[&ActiveSkill<'_>]| {
        for (id, support) in &supports {
            if skills.iter().any(|s| crate::triggers::can_support(env, support, s)) {
                out.insert((*id).clone());
            }
        }
    };
    let own = group_skills(env, group);
    if !own.is_empty() {
        check(&own);
        return out;
    }
    // The group's slot: a saved group's (a granted group always has skills).
    let saved = build
        .skills
        .sets
        .iter()
        .find(|s| s.id == build.skills.active_skill_set)
        .map(|s| s.groups.as_slice())
        .unwrap_or_default();
    let Some(slot) = saved.get(group).and_then(|g| g.slot.clone()) else { return out };
    let unswapped = |s: &str| s.replace(" Swap", "");
    let linked: Vec<String> = crate::skills::cross_linked_slots(&env.player.mod_db)
        .into_iter()
        .filter(|(from, _)| *from == unswapped(&slot))
        .map(|(_, to)| to)
        .collect();
    // The other groups with skills, by place, with their source and slot.
    let mut others: BTreeMap<usize, (bool, Option<String>)> = BTreeMap::new();
    for s in &env.active_skills {
        if let Some(g) = &s.group
            && let Some(index) = g.index
        {
            others.entry(index).or_insert((g.source.is_some(), g.slot.clone()));
        }
    }
    for (index, (has_source, other_slot)) in others {
        let Some(other_slot) = other_slot else { continue };
        let skills = group_skills(env, index);
        if has_source && other_slot == slot {
            check(&skills);
        }
        for target in &linked {
            if *target == unswapped(&other_slot) {
                check(&skills);
            }
        }
    }
    out
}

/// Whether a gem is an active gem whose skill has a global effect (PoB's
/// `grantedEffect.hasGlobalEffect and not grantedEffect.support`).
fn global_effect(ctx: &LoadContext<'_>, gem_id: &str) -> bool {
    let gem = ctx.skills.gems.get(gem_id);
    let skill = gem.and_then(|g| ctx.skills.skills.get(&g.granted_effect_id));
    skill.is_some_and(|s| {
        s.support != Some(true) && crate::skills::has_global_effect(s, &ctx.game.skill_stat_map)
    })
}

/// PoB's sort cache for a gem slot: which of `gems` (gem ids, PoB's picker list) can support
/// the group, and the build's DPS with each gem that can, or that has a global effect, in the
/// slot.
pub fn gem_sort(
    build: &Build,
    ctx: &LoadContext<'_>,
    input: &GemSortInput<'_>,
    gems: &[String],
) -> GemSort {
    let use_full_dps = input.dps_field == "FullDPS";
    let (base_dps, can_support) = {
        let calculator = MiscCalculator::new(build, ctx);
        let base = dps_value(&Outputs::of(&calculator.base), input.dps_field);
        (base, can_support(build, ctx, &calculator.base, input.group, gems))
    };
    let pending: Vec<&String> =
        gems.iter().filter(|id| can_support.contains(*id) || global_effect(ctx, id)).collect();
    let run = |calc: &mut MiscCalculator<'_>, id: &&String| -> f64 {
        let gem = GemOverride {
            group: input.group,
            index: input.index,
            gem_id: (*id).clone(),
            level: gem_level(ctx, id, input.default_level, build.level),
            quality: input.default_quality,
        };
        let ov = CalcOverride { gem: Some(gem), ..CalcOverride::default() };
        dps_value(&Outputs::of(&calc.calc(ov, use_full_dps)), input.dps_field)
    };
    #[cfg(not(target_arch = "wasm32"))]
    let results: Vec<f64> = {
        use rayon::prelude::*;
        // `map_init` makes a calculator per piece of work rayon splits off, not per gem.
        pending.par_iter().map_init(|| MiscCalculator::new(build, ctx), run).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let results: Vec<f64> = {
        let mut calc = MiscCalculator::new(build, ctx);
        pending.iter().map(|id| run(&mut calc, id)).collect()
    };
    let mut dps: BTreeMap<String, f64> = gems.iter().map(|id| (id.clone(), base_dps)).collect();
    let mut colours = BTreeMap::new();
    for (id, value) in pending.into_iter().zip(results) {
        dps.insert(id.clone(), value);
        let colour = if value > base_dps {
            MORE_DPS
        } else if value < base_dps {
            LESS_DPS
        } else {
            SAME_DPS
        };
        colours.insert(id.clone(), colour);
    }
    GemSort { base_dps, can_support, dps, colours }
}

/// PoB's `SortGemList`: the supports that fit first; within each part, by DPS (most first)
/// when `by_dps` is on and the DPS differ, else by name. `name` gives a gem's name.
pub fn sort_gem_list<'n>(
    list: &mut [String],
    sort: &GemSort,
    by_dps: bool,
    name: impl Fn(&str) -> &'n str,
) {
    let dps = |id: &str| sort.dps.get(id).copied().unwrap_or(0.0);
    list.sort_by(|a, b| {
        let (fit_a, fit_b) = (sort.can_support.contains(a), sort.can_support.contains(b));
        if fit_a != fit_b {
            // `true` (fits) first.
            return fit_b.cmp(&fit_a);
        }
        if by_dps && dps(a) != dps(b) {
            return dps(b).total_cmp(&dps(a));
        }
        name(a).cmp(name(b))
    });
}
