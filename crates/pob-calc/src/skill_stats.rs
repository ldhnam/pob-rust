//! A skill's stats at a gem level and quality, and the mods they become. Ports of PoB's
//! `calcLib.buildSkillInstanceStats` (`CalcTools.lua`) and `calcs.mergeSkillInstanceMods`
//! (`CalcActiveSkill.lua`).
//!
//! A skill (granted effect) lists stat ids, and each gem level gives their values. Some values
//! scale with the character's level ("effectiveness"); quality adds more. Each stat then maps
//! to mods through the skill's own stat map, or else the shared one (`skill_stat_map.json`).
//!
//! PoB walks the stats with `pairs`, so the order of the mods it adds changes from run to run
//! (see docs/upstream-quirks.md, Q27); this port uses stat id order.

use std::collections::BTreeMap;

use pob_data::raw::{RawMod, RawModOrGroup, RawSkill, RawStatMapEntry};
use pob_mods::Mod;
use serde_json::{Value, json};

/// One use of a skill: the skill, gem level and quality, and the level of whoever uses it.
#[derive(Debug, Clone, Copy)]
pub struct SkillInstance<'a> {
    /// The skill id (`Fireball`): mods get the source `Skill:<id>`.
    pub skill_id: &'a str,
    pub skill: &'a RawSkill,
    pub level: u32,
    pub quality: f64,
    /// The level used for effectiveness scaling; the gem level's requirement when `None`.
    pub actor_level: Option<f64>,
}

/// PoB's `round`: half up.
fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// PoB's `calcLib.buildSkillInstanceStats`: the skill's stat values for this instance.
pub fn instance_stats(inst: &SkillInstance<'_>, game_constants: &Value) -> BTreeMap<String, f64> {
    let skill = inst.skill;
    let mut stats: BTreeMap<String, f64> = BTreeMap::new();
    if inst.quality > 0.0 {
        for (stat, per) in &skill.quality_stats {
            // Lua's `math.modf` keeps the whole part (rounding towards zero).
            *stats.entry(stat.clone()).or_default() += (per * inst.quality).trunc();
        }
    }
    let level = skill.levels.iter().find(|l| l.level == inst.level);
    let actor_level = inst
        .actor_level
        .or_else(|| level.and_then(|l| l.level_requirement).map(f64::from))
        .unwrap_or(1.0);
    let constant = |k: &str| game_constants.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let effectiveness = (constant("SkillDamageBaseEffectiveness")
        + constant("SkillDamageIncrementalEffectiveness") * (actor_level - 1.0))
        * skill.base_effectiveness.unwrap_or(1.0)
        * (1.0 + skill.incremental_effectiveness.unwrap_or(0.0)).powf(actor_level - 1.0);
    for (i, stat) in skill.stats.iter().enumerate() {
        // A missing value counts as 1 (PoB assumes a fixed value of 1).
        let raw = level.and_then(|l| l.values.get(i).copied().flatten());
        let mut value = raw.unwrap_or(1.0);
        if let Some(l) = level
            && !l.stat_interpolation.is_empty()
        {
            match l.stat_interpolation.get(i) {
                Some(3) => value = round(effectiveness * raw.unwrap_or(f64::NAN)),
                Some(2) => {
                    if let Some(v) = linear_interpolation(skill, inst.level, i, actor_level) {
                        value = v;
                    }
                }
                _ => {}
            }
        }
        *stats.entry(stat.clone()).or_default() += value;
    }
    for (stat, value) in &skill.constant_stats {
        *stats.entry(stat.clone()).or_default() += value;
    }
    stats
}

/// PoB's linear interpolation between the instance's level and the next one, by level
/// requirement.
fn linear_interpolation(
    skill: &RawSkill,
    level: u32,
    index: usize,
    actor_level: f64,
) -> Option<f64> {
    let mut ordered: Vec<u32> = skill.levels.iter().map(|l| l.level).collect();
    ordered.sort_unstable();
    let current = ordered.iter().position(|l| *l == level)?;
    let get = |lvl: u32| skill.levels.iter().find(|l| l.level == lvl);
    let stat = |lvl: u32| get(lvl).and_then(|l| l.values.get(index).copied().flatten());
    if ordered.len() > 1 {
        let next = (current + 1).min(ordered.len() - 1);
        let (hi, lo) = (ordered[next], ordered[next - 1]);
        let next_req = f64::from(get(hi)?.level_requirement.unwrap_or(0));
        let prev_req = f64::from(get(lo)?.level_requirement.unwrap_or(0));
        let (next_stat, prev_stat) = (stat(hi)?, stat(lo)?);
        Some(round(
            prev_stat + (next_stat - prev_stat) * (actor_level - prev_req) / (next_req - prev_req),
        ))
    } else {
        stat(ordered[current]).map(round)
    }
}

/// A raw mod as PoB's Lua table (JSON), with PoB's load-time processing (`processMod` in
/// `Data.lua`) when `processed`: the source `Skill:<id>`, and for stats the skill doesn't pass to
/// minions, a tag that keeps the mod off them.
fn lua_mod(
    m: &RawMod,
    skill_id: &str,
    skill: &RawSkill,
    stat: Option<&str>,
    processed: bool,
) -> Value {
    let mut v = serde_json::to_value(m).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.retain(|_, x| !x.is_null());
        if processed {
            o.insert("source".into(), json!(format!("Skill:{skill_id}")));
            if let Some(inner) =
                o.get_mut("value").and_then(|x| x.get_mut("mod")).and_then(Value::as_object_mut)
            {
                inner.insert("source".into(), json!(format!("Skill:{skill_id}")));
            }
            let is_buff = skill.skill_types.iter().any(|t| t == "Buff");
            let not_minion = stat.is_some_and(|s| {
                (skill.support == Some(true) || is_buff)
                    && skill.not_minion_stat.iter().any(|n| n == s)
            });
            if not_minion {
                let tags = o.entry("tags").or_insert_with(|| json!([]));
                if let Some(t) = tags.as_array_mut() {
                    t.push(json!({ "type": "ActorCondition", "actor": "parent", "neg": true }));
                }
            }
        }
    }
    v
}

/// PoB's `mergeLevelMod`: a copy of the mod with its value (or its nested mod's, or its
/// `{ key, value }`'s) set to `value`.
fn with_value(mut m: Value, value: f64) -> Value {
    let v = json!(value);
    match m.get_mut("value") {
        Some(Value::Object(o)) => {
            if let Some(Value::Object(inner)) = o.get_mut("mod") {
                inner.insert("value".into(), v);
            } else {
                o.insert("value".into(), v);
            }
        }
        _ => {
            if let Some(o) = m.as_object_mut() {
                o.insert("value".into(), v);
            }
        }
    }
    m
}

/// PoB's `calcs.mergeSkillInstanceMods` (without extra stats): the instance's stat mods, then
/// the skill's base mods. The level is first moved to one the skill has (`validateGemLevel`).
pub fn merge_skill_instance_mods(
    inst: &SkillInstance<'_>,
    shared_stat_map: &BTreeMap<String, RawStatMapEntry>,
    game_constants: &Value,
) -> Vec<Mod> {
    merge_skill_instance_mods_with(inst, shared_stat_map, game_constants, &[])
}

/// [`merge_skill_instance_mods`] with extra stats added first (PoB's `extraStats`, from
/// `ExtraSkillStat` mods).
pub fn merge_skill_instance_mods_with(
    inst: &SkillInstance<'_>,
    shared_stat_map: &BTreeMap<String, RawStatMapEntry>,
    game_constants: &Value,
    extra: &[(String, f64)],
) -> Vec<Mod> {
    let level = pob_skills::rules::validate_level(inst.level, inst.skill, None);
    let inst = SkillInstance { level, ..*inst };
    let skill = inst.skill;
    let mut out: Vec<Value> = Vec::new();
    let mut stats = instance_stats(&inst, game_constants);
    for (stat, value) in extra {
        *stats.entry(stat.clone()).or_default() += value;
    }
    for (stat, value) in stats {
        // The skill's own map entry; else the shared one, whose groups' mods PoB leaves
        // unprocessed (no source; see docs/upstream-quirks.md, Q28).
        let (entry, own) = match skill.stat_map.get(&stat) {
            Some(e) => (e, true),
            None => match shared_stat_map.get(&stat) {
                Some(e) => (e, false),
                None => continue,
            },
        };
        let scaled = |v: Option<f64>, mult: Option<f64>, div: Option<f64>, base: Option<f64>| {
            v.unwrap_or(value * mult.unwrap_or(1.0) / div.unwrap_or(1.0) + base.unwrap_or(0.0))
        };
        for item in &entry.mods {
            match item {
                RawModOrGroup::Mod(m) => {
                    let v = scaled(entry.value, entry.mult, entry.div, entry.base);
                    out.push(with_value(lua_mod(m, inst.skill_id, skill, Some(&stat), true), v));
                }
                RawModOrGroup::Group(g) => {
                    let v = scaled(g.value, g.mult, g.div, g.base);
                    for m in &g.mods {
                        out.push(with_value(lua_mod(m, inst.skill_id, skill, Some(&stat), own), v));
                    }
                }
            }
        }
    }
    for item in &skill.base_mods {
        if let RawModOrGroup::Mod(m) = item {
            out.push(lua_mod(m, inst.skill_id, skill, None, true));
        }
    }
    // One at a time, so a mod in a shape the parser doesn't know can't drop the others.
    out.into_iter()
        .filter_map(|m| pob_modparser::mods_from_json(Value::Array(vec![m])).ok())
        .flatten()
        .collect()
}
