//! What the Configuration tab shows: Path of Building's option list (`ConfigOptions.lua`, as
//! exported to `config_options.json`) and which options are relevant to a calculated build
//! (PoB's `Modules/ConfigVisibility.lua`).
//!
//! PoB hides most options until something in the build reads them. After a calculation it
//! collects what the mods use: conditions, multipliers, stats, tag types, mod names and skills
//! (`calcs.buildOutput`, the `env.conditionsUsed` and other tables), here [`Usage`]. Each option
//! names what it needs with `ifCond`, `ifSkill`, `ifFlag` and similar keys; it is shown when
//! every one of them is met ([`is_relevant`]).

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::ConfigValue;
use pob_mods::{ActorRef, DataValue, Mod, ModQuery, ModSource, Tag};
use pob_types::SkillDataKey;
use serde_json::Value;

use crate::env::Env;

/// One entry of PoB's option list: a section heading, an option, or a label-only row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigEntry {
    /// A section heading's title (the entry is a heading when set).
    pub section: Option<String>,
    /// The column a section prefers (PoB's `col`).
    pub col: Option<u32>,
    /// The input's name; label-only rows have none.
    pub var: Option<String>,
    /// `check`, `count`, `integer`, `countAllowZero`, `float` or `list`.
    pub kind: String,
    pub label: Option<String>,
    /// A list option's choices: label and value.
    pub list: Vec<(String, ConfigValue)>,
    pub default_state: Option<ConfigValue>,
    /// 1-based index into `list` of the default choice.
    pub default_index: Option<usize>,
    pub default_placeholder: Option<ConfigValue>,
    pub tooltip: Option<String>,
    /// The option's conditions (`ifCond`, `ifSkill`, ..., `implyCond`, ...), each a list of names.
    pub conds: BTreeMap<String, Vec<String>>,
    pub include_transfigured: bool,
    pub legacy: bool,
    /// The option adds mods (PoB's `apply`). The others are read by the calculation itself.
    pub has_apply: bool,
}

impl ConfigEntry {
    fn names(&self, key: &str) -> Option<&[String]> {
        self.conds.get(key).map(Vec::as_slice)
    }

    /// The default value: the default list choice, or the default state.
    pub fn default_value(&self) -> Option<ConfigValue> {
        match self.default_index {
            Some(i) => self.list.get(i.wrapping_sub(1)).map(|(_, v)| v.clone()),
            None => self.default_state.clone(),
        }
    }
}

fn config_value(v: &Value) -> Option<ConfigValue> {
    match v {
        Value::Bool(b) => Some(ConfigValue::Bool(*b)),
        Value::Number(n) => n.as_f64().map(ConfigValue::Number),
        Value::String(s) => Some(ConfigValue::String(s.clone())),
        _ => None,
    }
}

/// Every entry of `config_options.json`, in PoB's order.
pub fn config_entries(tables: &BTreeMap<String, Value>) -> Vec<ConfigEntry> {
    let entries = tables.get("config_options.json").and_then(Value::as_array);
    let text = |e: &Value, k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
    entries
        .into_iter()
        .flatten()
        .map(|e| {
            let mut conds = BTreeMap::new();
            if let Some(obj) = e.as_object() {
                for (k, v) in obj {
                    if k.starts_with("if") || k.starts_with("imply") {
                        let names: Vec<String> = v
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|n| n.as_str().map(str::to_string))
                            .collect();
                        conds.insert(k.clone(), names);
                    }
                }
            }
            ConfigEntry {
                section: text(e, "section"),
                col: e.get("col").and_then(Value::as_u64).map(|c| c as u32),
                var: text(e, "var"),
                kind: text(e, "type").unwrap_or_default(),
                label: text(e, "label"),
                list: e
                    .get("list")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|i| {
                        let label = i.get("label").and_then(Value::as_str)?.to_string();
                        Some((label, i.get("val").and_then(config_value)?))
                    })
                    .collect(),
                default_state: e.get("defaultState").and_then(config_value),
                default_index: e.get("defaultIndex").and_then(Value::as_u64).map(|i| i as usize),
                default_placeholder: e.get("defaultPlaceholderState").and_then(config_value),
                tooltip: text(e, "tooltip"),
                conds,
                include_transfigured: e.get("includeTransfigured") == Some(&Value::Bool(true)),
                has_apply: e.get("hasApply") == Some(&Value::Bool(true)),
                legacy: e
                    .get("legacy")
                    .is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false))),
            }
        })
        .collect()
}

/// What a calculated build's mods use (PoB's `env.conditionsUsed` and the other tables made
/// in `calcs.buildOutput`): names only.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub skills: BTreeSet<String>,
    pub conditions: BTreeSet<String>,
    pub enemy_conditions: BTreeSet<String>,
    pub minion_conditions: BTreeSet<String>,
    pub multipliers: BTreeSet<String>,
    pub enemy_multipliers: BTreeSet<String>,
    pub per_stats: BTreeSet<String>,
    pub enemy_per_stats: BTreeSet<String>,
    pub tag_types: BTreeSet<String>,
    pub mods: BTreeSet<String>,
}

impl Usage {
    /// PoB's `addTo`: mods from `"Base"` only describe other mods, so they don't count.
    fn add(set: &mut BTreeSet<String>, name: &str, m: &Mod) {
        if !matches!(&m.source, ModSource::Other(s) if s == "Base") {
            set.insert(name.to_string());
        }
    }

    /// PoB's `addVarTag`: a tag's `varList`, or its `var`.
    fn add_vars(
        set: &mut BTreeSet<String>,
        var: &Option<pob_types::Var>,
        list: &Option<Vec<pob_types::Var>>,
        m: &Mod,
    ) {
        match list {
            Some(list) => list.iter().for_each(|v| Usage::add(set, v.as_str(), m)),
            None => {
                if let Some(v) = var {
                    Usage::add(set, v.as_str(), m);
                }
            }
        }
    }

    /// PoB's `addModTags` for a mod of the player (`player`) or of a minion: a minion's
    /// conditions count as minion conditions, and its plain multipliers and stats don't count.
    fn add_mod(&mut self, m: &Mod, player: bool) {
        Usage::add(&mut self.mods, m.name.as_str(), m);
        // Mods about fire or cold damage make the enemy's ignite and freeze options relevant.
        let lower = m.name.as_str().to_lowercase();
        let has = |pat: &str| pob_lua_pattern::str::find(&lower, pat).ok().flatten().is_some();
        if has("[fi][ig][rn][ei]t?e?") {
            Usage::add(&mut self.enemy_conditions, "Ignited", m);
            Usage::add(&mut self.enemy_conditions, "Burning", m);
        }
        if has("[cf][or][le][de]z?e?") {
            Usage::add(&mut self.enemy_conditions, "Frozen", m);
        }
        for tag in &m.tags {
            Usage::add(&mut self.tag_types, tag.type_name(), m);
            match tag {
                Tag::IgnoreCond {} => break,
                Tag::Condition { var, var_list, .. } => {
                    let set =
                        if player { &mut self.conditions } else { &mut self.minion_conditions };
                    Usage::add_vars(set, var, var_list, m)
                }
                Tag::ActorCondition { actor, var: Some(var), .. } => {
                    let set = if *actor == Some(ActorRef::Enemy) {
                        &mut self.enemy_conditions
                    } else {
                        &mut self.conditions
                    };
                    Usage::add(set, var.as_str(), m);
                }
                Tag::Multiplier { var, var_list, actor, .. }
                | Tag::MultiplierThreshold { var, var_list, actor, .. } => match actor {
                    None if !player => {}
                    None => Usage::add_vars(&mut self.multipliers, var, var_list, m),
                    Some(ActorRef::Enemy) => {
                        Usage::add_vars(&mut self.enemy_multipliers, var, var_list, m)
                    }
                    Some(_) => {}
                },
                // PoB's `addStatTag` reads a stat list only from tags with a `varList`, which
                // stat tags don't have, so only a single `stat` counts.
                Tag::StatThreshold { stat: Some(stat), .. } if player => {
                    Usage::add(&mut self.per_stats, stat.as_str(), m)
                }
                Tag::PerStat { stat, actor, .. } => {
                    let set = match actor {
                        None if !player => None,
                        None => Some(&mut self.per_stats),
                        Some(ActorRef::Enemy) => Some(&mut self.enemy_per_stats),
                        Some(_) => None,
                    };
                    if let (Some(set), Some(stat)) = (set, stat) {
                        Usage::add(set, stat.as_str(), m);
                    }
                }
                _ => {}
            }
        }
    }

    /// The tags of an enemy mod.
    fn add_enemy_mod(&mut self, m: &Mod) {
        for tag in &m.tags {
            match tag {
                Tag::IgnoreCond {} => break,
                Tag::Condition { var, var_list, .. } => {
                    Usage::add_vars(&mut self.enemy_conditions, var, var_list, m)
                }
                Tag::ActorCondition { actor, var: Some(var), .. } => {
                    let set = if matches!(actor, Some(ActorRef::Enemy | ActorRef::Player)) {
                        &mut self.conditions
                    } else {
                        &mut self.enemy_conditions
                    };
                    Usage::add(set, var.as_str(), m);
                }
                Tag::Multiplier { var, var_list, actor: None, .. }
                | Tag::MultiplierThreshold { var, var_list, actor: None, .. } => {
                    Usage::add_vars(&mut self.enemy_multipliers, var, var_list, m)
                }
                _ => {}
            }
        }
    }
}

/// What the calculated build's mods use (the end of PoB's `calcs.buildOutput`).
pub fn usage(env: &Env<'_>) -> Usage {
    let mut u = Usage::default();
    for skill in &env.active_skills {
        for effect in &skill.effects {
            u.skills.insert(effect.skill.name.clone());
        }
    }
    // The minions' skills, by id: the main skill's minion's, and the other summoning skills'.
    let minion_skills = |i: usize| -> &[crate::active_skill::ActiveSkill<'_>] {
        match &env.minion {
            Some(m) if Some(i) == env.main_skill_index => &m.skills,
            _ => &env.active_skills[i].minion_skills,
        }
    };
    for (i, skill) in env.active_skills.iter().enumerate() {
        if skill.minion.is_some() {
            for s in minion_skills(i) {
                u.skills.insert(s.effects[0].skill_id.clone());
            }
        }
    }
    for m in env.player.mod_db.iter() {
        u.add_mod(m, true);
    }
    if let Some(minion) = &env.minion {
        for m in minion.actor.mod_db.iter() {
            u.add_mod(m, false);
        }
    }
    // The skills' mod lists as setup made them (PoB's `baseSkillModList`), and their minions'.
    for (i, skill) in env.active_skills.iter().enumerate() {
        for m in skill.mods.iter() {
            u.add_mod(m, true);
        }
        if skill.minion.is_some() {
            for m in minion_skills(i).iter().flat_map(|s| s.mods.iter()) {
                u.add_mod(m, false);
            }
        }
    }
    for m in env.enemy.mod_db.iter() {
        u.add_enemy_mod(m);
    }
    u
}

/// Lua's truth test of an input value.
fn truthy(v: Option<&ConfigValue>) -> bool {
    !matches!(v, None | Some(ConfigValue::Bool(false)))
}

/// Whether every condition of the option holds for the build (PoB's
/// `ConfigVisibility.isRelevantForBuild`). `input` is the active config set's values.
pub fn is_relevant(
    entry: &ConfigEntry,
    env: &Env<'_>,
    usage: &Usage,
    input: &BTreeMap<String, ConfigValue>,
) -> bool {
    // With a value set and one of its implied conditions used, the usage checks pass.
    let implied = || {
        let set = entry.var.as_ref().is_some_and(|v| truthy(input.get(v)));
        let any = |key: &str, used: &BTreeSet<String>| {
            entry.names(key).is_some_and(|l| l.iter().any(|c| used.contains(c)))
        };
        set && (any("implyCondList", &usage.conditions)
            || any("implyCond", &usage.conditions)
            || any("implyMinionCond", &usage.minion_conditions)
            || any("implyEnemyCond", &usage.enemy_conditions))
    };
    let simple: [(&str, &BTreeSet<String>); 8] = [
        ("ifCond", &usage.conditions),
        ("ifMinionCond", &usage.minion_conditions),
        ("ifEnemyCond", &usage.enemy_conditions),
        ("ifMult", &usage.multipliers),
        ("ifEnemyMult", &usage.enemy_multipliers),
        ("ifEnemyStat", &usage.enemy_per_stats),
        ("ifTagType", &usage.tag_types),
        ("ifMod", &usage.mods),
    ];
    for (key, used) in simple {
        if let Some(list) = entry.names(key)
            && !list.iter().any(|n| used.contains(n) || implied())
        {
            return false;
        }
    }
    if let Some(list) = entry.names("ifNode") {
        // PoB checks allocated node ids, or a keystone added some other way. Node ids aren't
        // kept in the calculation; no option uses this at the pinned version.
        let _ = list;
    }
    if let Some(list) = entry.names("ifOption")
        && !list.iter().any(|o| truthy(input.get(o)))
    {
        return false;
    }
    if let Some(list) = entry.names("ifCondTrue")
        && !list.iter().any(|c| env.player.mod_db.conditions.get(&c.as_str().into()) == Some(&true))
    {
        return false;
    }
    if let Some(list) = entry.names("ifStat")
        && !list.iter().any(|s| {
            usage.per_stats.contains(s) || usage.enemy_multipliers.contains(s) || implied()
        })
    {
        return false;
    }
    if let Some(list) = entry.names("ifFlag") {
        let Some(skill) = &env.main_skill else { return false };
        let has = |f: &String| {
            skill.flags.contains_name(f)
                || ModQuery::new(&skill.mods)
                    .with_parent(&env.player.mod_db)
                    .flag(None, &crate::tools::names(&[f.as_str()]))
        };
        if !list.iter().any(has) {
            return false;
        }
    }
    if let Some(list) = entry.names("ifSkill") {
        let found = if entry.include_transfigured {
            // A transfigured gem counts as its base gem.
            let names = env.skill_data.map(crate::skills::GemNames::new);
            list.iter().any(|opt| {
                let Some(names) = &names else { return false };
                let Some(id) = names.game_id(opt) else { return false };
                usage.skills.iter().any(|s| names.game_id(s) == Some(id))
            })
        } else {
            list.iter().any(|s| usage.skills.contains(s))
        };
        if !found {
            return false;
        }
    }
    if let Some(list) = entry.names("ifSkillFlag")
        && !list.iter().any(|f| env.active_skills.iter().any(|s| s.flags.contains_name(f)))
    {
        return false;
    }
    if let Some(list) = entry.names("ifSkillData")
        && !list.iter().filter_map(|k| SkillDataKey::from_name(k)).any(|k| {
            env.active_skills
                .iter()
                .any(|s| !matches!(s.skill_data.get(&k), None | Some(DataValue::Bool(false))))
        })
    {
        return false;
    }
    true
}

/// Options "Show All Configurations" still hides (PoB's `isShowAllExcluded`): ones tied to an
/// option, a skill or skill data, legacy ones, and labels about recent events or PvP.
pub fn show_all_excluded(entry: &ConfigEntry) -> bool {
    let tied = ["ifOption", "ifSkill", "ifSkillData", "ifSkillFlag"]
        .iter()
        .any(|k| entry.conds.contains_key(*k));
    if tied || entry.legacy {
        return true;
    }
    let label = entry.label.as_deref().unwrap_or_default().to_lowercase();
    ["recently", "in the last", "in the past", "in last", "in past", "pvp"]
        .iter()
        .any(|k| label.contains(k))
}
