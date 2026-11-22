//! Mod tags: conditions and scalings attached to a mod (upstream: the array part of a mod table,
//! read by `ModStore:EvalMod` and a few calc modules).
//!
//! Fields are the union of what upstream's `EvalMod` reads and what the ModCache contains, with
//! upstream's names (camelCase in the data). Unknown tag types or fields are rejected, so a new
//! upstream field shows up as a deserialization error instead of being dropped silently.

use pob_types::{KeywordFlags, ModFlags, SkillType, StatKey, Var};
use serde::{Deserialize, Serialize};

use crate::lua::{self, ActorRef};

/// Which sockets a `SocketedIn` tag counts: a list of socket numbers, or `"all"`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Sockets {
    List(Vec<u32>),
    Named(SocketsName),
    /// A number: matches when fewer gems of the colour are socketed.
    Count(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SocketsName {
    All,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Tag {
    /// Scales the value by a multiplier variable (`modDB.multipliers[var]`).
    Multiplier {
        #[serde(skip_serializing_if = "Option::is_none")]
        var: Option<Var>,
        #[serde(skip_serializing_if = "Option::is_none")]
        var_list: Option<Vec<Var>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        actor: Option<ActorRef>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        div: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        div_var: Option<Var>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        base: Option<f64>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        limit: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit_var: Option<Var>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit_stat: Option<StatKey>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit_actor: Option<ActorRef>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        limit_total: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        limit_neg_total: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        invert: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_floor: bool,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        global_limit: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        global_limit_key: Option<String>,
    },
    /// Applies when a multiplier variable reaches a threshold.
    MultiplierThreshold {
        #[serde(skip_serializing_if = "Option::is_none")]
        var: Option<Var>,
        #[serde(skip_serializing_if = "Option::is_none")]
        var_list: Option<Vec<Var>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        actor: Option<ActorRef>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        threshold: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        threshold_var: Option<Var>,
        #[serde(skip_serializing_if = "Option::is_none")]
        threshold_actor: Option<ActorRef>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        upper: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        equals: bool,
    },
    /// Scales the value per amount of an output stat.
    PerStat {
        #[serde(skip_serializing_if = "Option::is_none")]
        stat: Option<StatKey>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stat_list: Option<Vec<StatKey>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        actor: Option<ActorRef>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        div: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        div_var: Option<Var>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        base: Option<f64>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        limit: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit_var: Option<Var>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        limit_total: bool,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        global_limit: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        global_limit_key: Option<String>,
    },
    /// The value is a percentage of an output stat.
    PercentStat {
        #[serde(skip_serializing_if = "Option::is_none")]
        stat: Option<StatKey>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stat_list: Option<Vec<StatKey>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        actor: Option<ActorRef>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        percent: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        percent_var: Option<Var>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        base: Option<f64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        floor: bool,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        limit: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit_var: Option<Var>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        limit_total: bool,
    },
    /// Applies when an output stat reaches a threshold.
    StatThreshold {
        #[serde(skip_serializing_if = "Option::is_none")]
        stat: Option<StatKey>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stat_list: Option<Vec<StatKey>>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        threshold: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        threshold_stat: Option<StatKey>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        threshold_percent: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        threshold_percent_var: Option<Var>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        upper: bool,
    },
    /// Scales with distance to the enemy: `ramp` is a list of `{distance, multiplier}` points.
    DistanceRamp { ramp: Vec<Vec<f64>> },
    /// Melee proximity scaling: `{max, min}`.
    MeleeProximity { ramp: Vec<f64> },
    /// Caps the value.
    Limit {
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        limit: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit_var: Option<Var>,
    },
    /// Applies when a condition variable is set (`modDB.conditions[var]`).
    Condition {
        /// Set on some nested mods in the data; upstream's `EvalMod` doesn't read it for
        /// `Condition` (the mod is evaluated against the actor it is added to).
        #[serde(skip_serializing_if = "Option::is_none")]
        actor: Option<ActorRef>,
        #[serde(skip_serializing_if = "Option::is_none")]
        var: Option<Var>,
        #[serde(skip_serializing_if = "Option::is_none")]
        var_list: Option<Vec<Var>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// A condition on another actor.
    ActorCondition {
        /// Missing on a few nested enemy mods.
        #[serde(skip_serializing_if = "Option::is_none")]
        actor: Option<ActorRef>,
        #[serde(skip_serializing_if = "Option::is_none")]
        var: Option<Var>,
        #[serde(skip_serializing_if = "Option::is_none")]
        var_list: Option<Vec<Var>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// Applies depending on equipped items.
    ItemCondition {
        #[serde(skip_serializing_if = "Option::is_none")]
        item_slot: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        search_cond: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rarity_cond: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        name_cond: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        corrupted_cond: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        shaper_cond: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        elder_cond: Option<bool>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all_slots: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        both_slots: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        exclude_self: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// Applies to gems socketed in an item slot (`{SlotName}` is filled in per item).
    SocketedIn {
        slot_name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        keyword: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        socket_color: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sockets: Option<Sockets>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// Applies to skills by name.
    SkillName {
        #[serde(skip_serializing_if = "Option::is_none")]
        skill_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        skill_name_list: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        include_transfigured: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        summon_skill: bool,
        /// Not read by `EvalMod`; one ModCache line sets it.
        #[serde(skip_serializing_if = "Option::is_none")]
        skill_id: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// Applies to one skill by granted effect id.
    SkillId { skill_id: String },
    /// Applies to a skill part.
    SkillPart {
        #[serde(skip_serializing_if = "Option::is_none")]
        skill_part: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        skill_part_list: Option<Vec<u32>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// Applies to skills with a skill type.
    SkillType {
        #[serde(skip_serializing_if = "Option::is_none")]
        skill_type: Option<SkillType>,
        #[serde(skip_serializing_if = "Option::is_none")]
        skill_type_list: Option<Vec<SkillType>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// Applies when the skill's base flags (`skillGrantedEffect.baseFlags`, e.g. `spell`)
    /// include `baseFlag`. No upstream data builds this tag today.
    BaseFlag {
        base_flag: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// Applies to items in a slot.
    SlotName {
        #[serde(skip_serializing_if = "Option::is_none")]
        slot_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        slot_name_list: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
    },
    /// Matches if any of these mod flags is set.
    ModFlagOr { mod_flags: ModFlags },
    /// Matches only if all of these keyword flags are set.
    KeywordFlagAnd { keyword_flags: KeywordFlags },
    /// Applies against monsters with a tag.
    MonsterTag {
        #[serde(skip_serializing_if = "Option::is_none")]
        monster_tag: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        monster_tag_list: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        neg: bool,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        global_limit: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        global_limit_key: Option<String>,
    },
    /// Marks a mod as global (used by item and jewel processing).
    Global {},
    /// A buff, aura, curse or similar the mod belongs to (read by `CalcPerform`/`CalcSetup`).
    GlobalEffect {
        effect_type: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        effect_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        effect_cond: Option<Var>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mod_cond: Option<Var>,
        #[serde(skip_serializing_if = "Option::is_none")]
        effect_stack_var: Option<Var>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        effect_stack_limit: Option<f64>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        div: Option<f64>,
        #[serde(
            default,
            deserialize_with = "lua::opt_number",
            skip_serializing_if = "Option::is_none"
        )]
        limit: Option<f64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unscalable: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        allow_totem_buff: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        apply_not_player: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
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
