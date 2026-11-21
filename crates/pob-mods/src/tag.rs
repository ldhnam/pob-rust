//! Mod tags: conditions and scalings attached to a mod (upstream: the array part of a mod table,
//! read by `ModStore:EvalMod` and a few calc modules).
//!
//! Fields are the union of what upstream's `EvalMod` reads and what the ModCache contains, with
//! upstream's names (camelCase in the data). Unknown tag types or fields are rejected, so a new
//! upstream field shows up as a deserialization error instead of being dropped silently.

use pob_types::{KeywordFlags, ModFlags, SkillType, StatKey, Var};
use serde::Deserialize;

use crate::lua::{self, ActorRef};

/// Which sockets a `SocketedIn` tag counts: a list of socket numbers, or `"all"`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Sockets {
    List(Vec<u32>),
    Named(SocketsName),
    /// A number: matches when fewer gems of the colour are socketed.
    Count(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SocketsName {
    All,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Tag {
    /// Scales the value by a multiplier variable (`modDB.multipliers[var]`).
    Multiplier {
        var: Option<Var>,
        var_list: Option<Vec<Var>>,
        actor: Option<ActorRef>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        div: Option<f64>,
        div_var: Option<Var>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        base: Option<f64>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        limit: Option<f64>,
        limit_var: Option<Var>,
        limit_stat: Option<StatKey>,
        limit_actor: Option<ActorRef>,
        #[serde(default)]
        limit_total: bool,
        #[serde(default)]
        limit_neg_total: bool,
        #[serde(default)]
        invert: bool,
        #[serde(default)]
        no_floor: bool,
        #[serde(default, deserialize_with = "lua::opt_number")]
        global_limit: Option<f64>,
        global_limit_key: Option<String>,
    },
    /// Applies when a multiplier variable reaches a threshold.
    MultiplierThreshold {
        var: Option<Var>,
        var_list: Option<Vec<Var>>,
        actor: Option<ActorRef>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        threshold: Option<f64>,
        threshold_var: Option<Var>,
        threshold_actor: Option<ActorRef>,
        #[serde(default)]
        upper: bool,
        #[serde(default)]
        equals: bool,
    },
    /// Scales the value per amount of an output stat.
    PerStat {
        stat: Option<StatKey>,
        stat_list: Option<Vec<StatKey>>,
        actor: Option<ActorRef>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        div: Option<f64>,
        div_var: Option<Var>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        base: Option<f64>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        limit: Option<f64>,
        limit_var: Option<Var>,
        #[serde(default)]
        limit_total: bool,
        #[serde(default, deserialize_with = "lua::opt_number")]
        global_limit: Option<f64>,
        global_limit_key: Option<String>,
    },
    /// The value is a percentage of an output stat.
    PercentStat {
        stat: Option<StatKey>,
        stat_list: Option<Vec<StatKey>>,
        actor: Option<ActorRef>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        percent: Option<f64>,
        percent_var: Option<Var>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        base: Option<f64>,
        #[serde(default)]
        floor: bool,
        #[serde(default, deserialize_with = "lua::opt_number")]
        limit: Option<f64>,
        limit_var: Option<Var>,
        #[serde(default)]
        limit_total: bool,
    },
    /// Applies when an output stat reaches a threshold.
    StatThreshold {
        stat: Option<StatKey>,
        stat_list: Option<Vec<StatKey>>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        threshold: Option<f64>,
        threshold_stat: Option<StatKey>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        threshold_percent: Option<f64>,
        threshold_percent_var: Option<Var>,
        #[serde(default)]
        upper: bool,
    },
    /// Scales with distance to the enemy: `ramp` is a list of `{distance, multiplier}` points.
    DistanceRamp { ramp: Vec<Vec<f64>> },
    /// Melee proximity scaling: `{max, min}`.
    MeleeProximity { ramp: Vec<f64> },
    /// Caps the value.
    Limit {
        #[serde(default, deserialize_with = "lua::opt_number")]
        limit: Option<f64>,
        limit_var: Option<Var>,
    },
    /// Applies when a condition variable is set (`modDB.conditions[var]`).
    Condition {
        /// Set on some nested mods in the data; upstream's `EvalMod` doesn't read it for
        /// `Condition` (the mod is evaluated against the actor it is added to).
        actor: Option<ActorRef>,
        var: Option<Var>,
        var_list: Option<Vec<Var>>,
        #[serde(default)]
        neg: bool,
    },
    /// A condition on another actor.
    ActorCondition {
        /// Missing on a few nested enemy mods.
        actor: Option<ActorRef>,
        var: Option<Var>,
        var_list: Option<Vec<Var>>,
        #[serde(default)]
        neg: bool,
    },
    /// Applies depending on equipped items.
    ItemCondition {
        item_slot: Option<String>,
        search_cond: Option<String>,
        rarity_cond: Option<String>,
        name_cond: Option<String>,
        corrupted_cond: Option<bool>,
        shaper_cond: Option<bool>,
        elder_cond: Option<bool>,
        #[serde(default)]
        all_slots: bool,
        #[serde(default)]
        both_slots: bool,
        #[serde(default)]
        exclude_self: bool,
        #[serde(default)]
        neg: bool,
    },
    /// Applies to gems socketed in an item slot (`{SlotName}` is filled in per item).
    SocketedIn {
        slot_name: String,
        keyword: Option<String>,
        socket_color: Option<String>,
        sockets: Option<Sockets>,
        #[serde(default)]
        neg: bool,
    },
    /// Applies to skills by name.
    SkillName {
        skill_name: Option<String>,
        skill_name_list: Option<Vec<String>>,
        #[serde(default)]
        include_transfigured: bool,
        #[serde(default)]
        summon_skill: bool,
        /// Not read by `EvalMod`; one ModCache line sets it.
        skill_id: Option<String>,
        #[serde(default)]
        neg: bool,
    },
    /// Applies to one skill by granted effect id.
    SkillId { skill_id: String },
    /// Applies to a skill part.
    SkillPart {
        skill_part: Option<u32>,
        skill_part_list: Option<Vec<u32>>,
        #[serde(default)]
        neg: bool,
    },
    /// Applies to skills with a skill type.
    SkillType {
        skill_type: Option<SkillType>,
        skill_type_list: Option<Vec<SkillType>>,
        #[serde(default)]
        neg: bool,
    },
    /// Applies when the skill's base flags (`skillGrantedEffect.baseFlags`, e.g. `spell`)
    /// include `baseFlag`. No upstream data builds this tag today.
    BaseFlag {
        base_flag: String,
        #[serde(default)]
        neg: bool,
    },
    /// Applies to items in a slot.
    SlotName {
        slot_name: Option<String>,
        slot_name_list: Option<Vec<String>>,
        #[serde(default)]
        neg: bool,
    },
    /// Matches if any of these mod flags is set.
    ModFlagOr { mod_flags: ModFlags },
    /// Matches only if all of these keyword flags are set.
    KeywordFlagAnd { keyword_flags: KeywordFlags },
    /// Applies against monsters with a tag.
    MonsterTag {
        monster_tag: Option<String>,
        monster_tag_list: Option<Vec<String>>,
        #[serde(default)]
        neg: bool,
        #[serde(default, deserialize_with = "lua::opt_number")]
        global_limit: Option<f64>,
        global_limit_key: Option<String>,
    },
    /// Marks a mod as global (used by item and jewel processing).
    Global {},
    /// A buff, aura, curse or similar the mod belongs to (read by `CalcPerform`/`CalcSetup`).
    GlobalEffect {
        effect_type: String,
        effect_name: Option<String>,
        effect_cond: Option<Var>,
        mod_cond: Option<Var>,
        effect_stack_var: Option<Var>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        effect_stack_limit: Option<f64>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        div: Option<f64>,
        #[serde(default, deserialize_with = "lua::opt_number")]
        limit: Option<f64>,
        #[serde(default)]
        unscalable: bool,
        #[serde(default)]
        allow_totem_buff: bool,
        #[serde(default)]
        apply_not_player: bool,
        #[serde(default)]
        apply_minions: bool,
    },
    /// Which of two matching item slots a mod applies to (e.g. "other ring").
    SlotNumber {
        #[serde(deserialize_with = "lua::number")]
        num: f64,
    },
    /// Applies only to the item in this slot number.
    InSlot {
        #[serde(deserialize_with = "lua::number")]
        num: f64,
    },
    /// Disables an item slot (`CanNotUseItem`).
    DisablesItem { slot_name: String, exclude_item_type: Option<String> },
}

impl Tag {
    /// The upstream tag type name.
    pub fn type_name(&self) -> &'static str {
        match self {
            Tag::Multiplier { .. } => "Multiplier",
            Tag::MultiplierThreshold { .. } => "MultiplierThreshold",
            Tag::PerStat { .. } => "PerStat",
            Tag::PercentStat { .. } => "PercentStat",
            Tag::StatThreshold { .. } => "StatThreshold",
            Tag::DistanceRamp { .. } => "DistanceRamp",
            Tag::MeleeProximity { .. } => "MeleeProximity",
            Tag::Limit { .. } => "Limit",
            Tag::Condition { .. } => "Condition",
            Tag::ActorCondition { .. } => "ActorCondition",
            Tag::ItemCondition { .. } => "ItemCondition",
            Tag::SocketedIn { .. } => "SocketedIn",
            Tag::SkillName { .. } => "SkillName",
            Tag::SkillId { .. } => "SkillId",
            Tag::SkillPart { .. } => "SkillPart",
            Tag::SkillType { .. } => "SkillType",
            Tag::BaseFlag { .. } => "BaseFlag",
            Tag::SlotName { .. } => "SlotName",
            Tag::ModFlagOr { .. } => "ModFlagOr",
            Tag::KeywordFlagAnd { .. } => "KeywordFlagAnd",
            Tag::MonsterTag { .. } => "MonsterTag",
            Tag::Global {} => "Global",
            Tag::GlobalEffect { .. } => "GlobalEffect",
            Tag::SlotNumber { .. } => "SlotNumber",
            Tag::InSlot { .. } => "InSlot",
            Tag::DisablesItem { .. } => "DisablesItem",
        }
    }
}
