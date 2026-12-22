//! PoB's `doActorMisc` (`CalcPerform.lua`): the effects of states an actor is in, once buffs
//! have applied. Run for the player (after counting charges again) and for the enemy.
//!
//! With the combat mode, in PoB's order: Cruelty, minimum rage, fortification, onslaught,
//! Arcane Surge, Fanaticism, spirit infusion, Unholy Might, Shepherd of Souls, Chaotic Might,
//! Tailwind, Adrenaline, Wild Savagery, Convergence, Her Embrace, consecrated ground, Phantasmal
//! Might, Elusive, wither, Excommunicated, blind, chill, shock, scorch and freeze on the actor,
//! leeching at full pools, rage, mana burn, Covered in Ash and Frost, Malediction, Maddening and
//! Shaper's presence, and Soul Eater. Then the actor's enemy modifiers, ones not applied yet.
//!
//! Each step adds its mods before the next one reads the database, as PoB does.

use pob_mods::{ListValue, Mod, ModCfg, ModQuery, ModStorage, ModValue, Tag};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType, SkillFlag, SkillType, Var};
use serde_json::Value;
use std::collections::BTreeMap;

use crate::env::{Actor, CalcActor, Env};
use crate::tools::{misc, names};

/// The actor `doActorMisc` runs for, with its enemy.
struct Misc<'x, 'a> {
    env: &'x mut Env<'a>,
    /// The player (else the enemy).
    player: bool,
}

impl Misc<'_, '_> {
    fn actor(&self) -> &Actor {
        if self.player { &self.env.player } else { &self.env.enemy }
    }
    fn actor_mut(&mut self) -> &mut Actor {
        if self.player { &mut self.env.player } else { &mut self.env.enemy }
    }
    fn enemy_mut(&mut self) -> &mut Actor {
        if self.player { &mut self.env.enemy } else { &mut self.env.player }
    }
    fn calc_actor(&self) -> CalcActor<'_> {
        if self.player {
            CalcActor::for_env(self.env)
        } else {
            CalcActor::of(&self.env.enemy, &self.env.player)
        }
    }
    /// A query result from the actor's mods (with the actor attached, for stat tags).
    fn with<T>(&self, f: impl FnOnce(&ModQuery<'_>) -> T) -> T {
        let actor = self.calc_actor();
        let q = ModQuery::new(actor.db).with_actor(&actor);
        f(&q)
    }
    fn flag(&self, name: &str) -> bool {
        self.with(|q| q.flag(None, &names(&[name])))
    }
    fn sum(&self, ty: ModType, list: &[&str]) -> f64 {
        self.with(|q| q.sum(ty, None, &names(list)))
    }
    fn sum_cfg(&self, ty: ModType, cfg: &ModCfg, list: &[&str]) -> f64 {
        self.with(|q| q.sum(ty, Some(cfg), &names(list)))
    }
    fn more(&self, list: &[&str]) -> f64 {
        self.with(|q| q.more(None, &names(list)))
    }
    fn max(&self, name: &str) -> Option<f64> {
        self.with(|q| q.max(None, &names(&[name])))
    }
    fn override_number(&self, name: &str) -> Option<f64> {
        self.with(|q| q.override_number(None, &names(&[name])))
    }
    /// PoB's `calcLib.mod(modDB, nil, ...)`.
    fn modv(&self, list: &[&str]) -> f64 {
        (1.0 + self.sum(ModType::Inc, list) / 100.0) * self.more(list)
    }
    fn add(&mut self, m: Mod) {
        self.actor_mut().mod_db.add_mod(m);
    }
    fn new_mod(&mut self, name: &str, ty: ModType, value: f64, source: &str) {
        self.add(Mod::new(ModName::new(name), ty, value).with_source(source));
    }
    fn new_flagged(&mut self, name: &str, ty: ModType, value: f64, source: &str, flags: ModFlags) {
        self.add(Mod::new(ModName::new(name), ty, value).with_source(source).with_flags(flags));
    }
    fn flag_mod(&mut self, name: &str, source: &str) {
        self.add(Mod::new(ModName::new(name), ModType::Flag, true).with_source(source));
    }
    fn cond(&mut self, name: &str) {
        self.actor_mut().cond(name, true);
    }
    fn multiplier(&self, name: &str) -> Option<f64> {
        self.actor().mod_db.multipliers.get(&Var::new(name)).copied()
    }
    fn set_multiplier(&mut self, name: &str, value: f64) {
        self.actor_mut().mod_db.multipliers.insert(Var::new(name), value);
    }
}

fn tag(json: serde_json::Value) -> Tag {
    serde_json::from_value(json).expect("a valid tag")
}

/// A `SkillType` tag for a skill type (`neg`: skills without it).
fn skill_type_tag(ty: SkillType, neg: bool) -> Tag {
    Tag::SkillType { skill_type: Some(ty), skill_type_list: None, neg }
}

/// PoB's `doActorMisc` for the player (`player`) or the enemy.
pub(crate) fn do_actor_misc(env: &mut Env<'_>, player: bool, tables: &BTreeMap<String, Value>) {
    let mut m = Misc { env, player };
    if m.env.mode_combat {
        combat_states(&mut m, tables);
        ailments_on_self(&mut m);
        rage_and_more(&mut m);
    }
    apply_enemy_modifiers(&mut m);
}

/// Cruelty, rage minimum, fortification, onslaught, Arcane Surge and the keystone-like states.
fn combat_states(m: &mut Misc<'_, '_>, tables: &BTreeMap<String, Value>) {
    // PoB checks the player's main skill, whichever actor this is.
    let cruelty = m.env.main_skill.as_ref().is_some_and(|s| {
        ModQuery::new(&s.mods)
            .with_parent(&m.env.player.mod_db)
            .flag(Some(&s.cfg), &names(&["Cruelty"]))
    });
    if cruelty {
        let value = m.override_number("Cruelty").unwrap_or(40.0);
        m.set_multiplier("Cruelty", value);
    }
    let min_rage = m.sum(ModType::Base, &["MinimumRage"]);
    if min_rage > m.multiplier("Rage").unwrap_or(0.0) {
        m.set_multiplier("Rage", min_rage);
    }
    // A minion's fortification equal to its parent's (PoB's `a and b or ...`: a parent without
    // stacks falls through to the party member's).
    let parent_fortify = m.env.parent.as_ref().and_then(|p| p.get("FortificationStacks"));
    let party = &m.env.party;
    let party_fortify =
        party.out("FortificationStacks").filter(|_| party.flag("PartyMemberFortifyEqualToYours"));
    let allied_fortify = match parent_fortify {
        Some(stacks) if m.flag("YourFortifyEqualToParent") => stacks,
        _ => party_fortify.unwrap_or(0.0_f64),
    };
    let has_fortify =
        m.flag("Fortified") || m.sum(ModType::Base, &["Multiplier:Fortification"]) > 0.0;
    let min_fortify = m.sum(ModType::Base, &["MinimumFortification"]);
    if min_fortify > 0.0 || allied_fortify > 0.0 {
        m.cond("Fortified");
    }
    let fortified = m.actor().mod_db.conditions.get(&Var::new("Fortified")).copied() == Some(true);
    if has_fortify || fortified {
        fortification(m, has_fortify, min_fortify, allied_fortify, tables);
    }
    if m.flag("Onslaught") {
        onslaught(m);
    }
    let surge = m.actor().mod_db.conditions.get(&Var::new("AffectedByArcaneSurge")).copied()
        == Some(true)
        || m.flag("Condition:ArcaneSurge");
    if surge {
        arcane_surge(m);
    }
    let self_cast = m.player
        && m.env.main_skill.as_ref().is_some_and(|s| s.flags.contains(SkillFlag::SelfCast));
    if m.flag("Fanaticism") && self_cast {
        let effect = (75.0 * (1.0 + m.sum(ModType::Inc, &["BuffEffectOnSelf"]) / 100.0)).floor();
        m.new_flagged("Speed", ModType::More, effect, "Fanaticism", ModFlags::Cast);
        m.new_flagged("Cost", ModType::More, -effect, "Fanaticism", ModFlags::Cast);
        m.new_flagged("AreaOfEffect", ModType::Inc, effect, "Fanaticism", ModFlags::Cast);
    }
    if m.flag("Condition:CanGainSpiritInfusion") {
        let global = tag(serde_json::json!({
            "type": "GlobalEffect", "effectType": "Buff", "effectName": "Spirit Infusion",
            "unscalable": true
        }));
        let per = tag(serde_json::json!({ "type": "Multiplier", "var": "SpiritInfusion" }));
        let channel = skill_type_tag(SkillType::Channel, false);
        let mut a = Mod::new("EnergyShieldRechargeFaster", ModType::Inc, 15.0)
            .with_source("Spirit Infusion");
        a.tags = vec![per.clone(), global.clone()];
        m.add(a);
        for (name, value) in [("Damage", 5.0), ("Cost", 10.0)] {
            let mut b = Mod::new(name, ModType::More, value)
                .with_source("Spirit Infusion")
                .with_keyword_flags(KeywordFlags::Spell);
            b.tags = vec![channel.clone(), per.clone(), global.clone()];
            m.add(b);
        }
    }
    if m.flag("UnholyMight") {
        let effect = 1.0 + m.sum(ModType::Inc, &["BuffEffectOnSelf"]) / 100.0;
        m.new_mod(
            "PhysicalDamageConvertToChaos",
            ModType::Base,
            (100.0 * effect).floor(),
            "Unholy Might",
        );
        m.flag_mod("Condition:CanWither", "Unholy Might");
        let pen = m.sum(ModType::Base, &["UnholyMightAlsoChaosPenetration"]);
        if pen != 0.0 {
            m.new_mod("ChaosPenetration", ModType::Base, pen * effect, "Unholy Might");
        }
    }
    if m.flag("ShepherdOfSouls") {
        let vaal = skill_type_tag(SkillType::Vaal, false);
        let not_aura = skill_type_tag(SkillType::Aura, true);
        let per =
            tag(serde_json::json!({ "type": "Multiplier", "var": "VaalSkillsUsedInPast8Seconds" }));
        let mut a = Mod::new("SoulCost", ModType::More, -80.0).with_source("Shepherd of Souls");
        a.tags = vec![vaal.clone(), not_aura.clone()];
        m.add(a);
        let mut b = Mod::new("SoulCost", ModType::Inc, 100.0).with_source("Shepherd of Souls");
        b.tags = vec![vaal, not_aura, per];
        m.add(b);
    }
    if m.flag("ChaoticMight") {
        let effect = (30.0 * (1.0 + m.sum(ModType::Inc, &["BuffEffectOnSelf"]) / 100.0)).floor();
        m.new_mod("PhysicalDamageGainAsChaos", ModType::Base, effect, "Chaotic Might");
    }
    if m.flag("Tailwind") {
        let inc = m.sum(ModType::Inc, &["TailwindEffectOnSelf", "BuffEffectOnSelf"]);
        m.new_mod("ActionSpeed", ModType::Inc, (8.0 * (1.0 + inc / 100.0)).floor(), "Tailwind");
    }
    if m.flag("Condition:TotemTailwind") {
        m.new_mod("TotemActionSpeed", ModType::Inc, 8.0, "Tailwind");
    }
    if m.flag("Adrenaline") {
        let effect = 1.0 + m.sum(ModType::Inc, &["BuffEffectOnSelf"]) / 100.0;
        let v = |n: f64| (n * effect).floor();
        m.new_mod("Damage", ModType::Inc, v(100.0), "Adrenaline");
        m.new_flagged("Speed", ModType::Inc, v(25.0), "Adrenaline", ModFlags::Attack);
        m.new_flagged("Speed", ModType::Inc, v(25.0), "Adrenaline", ModFlags::Cast);
        m.new_mod("MovementSpeed", ModType::Inc, v(25.0), "Adrenaline");
        m.new_mod("PhysicalDamageReduction", ModType::Base, v(10.0), "Adrenaline");
    }
    if m.flag("Condition:WildSavagery") && m.flag("WildSavagery") {
        m.new_mod("PhysicalDamage", ModType::Inc, 100.0, "Wild Savagery");
        m.new_mod("ActionSpeed", ModType::Inc, 10.0, "Wild Savagery");
        m.flag_mod("IgnoreEnemyPhysicalDamageReduction", "Wild Savagery");
        m.flag_mod("StunImmune", "Wild Savagery");
    }
    if m.flag("Convergence") {
        let effect = (30.0 * (1.0 + m.sum(ModType::Inc, &["BuffEffectOnSelf"]) / 100.0)).floor();
        m.new_mod("ElementalDamage", ModType::More, effect, "Convergence");
    }
    if m.flag("HerEmbrace") {
        m.cond("HerEmbrace");
        m.new_mod("AvoidStun", ModType::Base, 100.0, "Her Embrace");
        m.new_flagged(
            "PhysicalDamageGainAsFire",
            ModType::Base,
            123.0,
            "Her Embrace",
            ModFlags::Sword,
        );
        for avoid in ["AvoidFreeze", "AvoidChill", "AvoidIgnite"] {
            m.new_mod(avoid, ModType::Base, 100.0, "Her Embrace");
        }
        m.new_flagged("Speed", ModType::Inc, 20.0, "Her Embrace", ModFlags::Attack);
        m.new_flagged("Speed", ModType::Inc, 20.0, "Her Embrace", ModFlags::Cast);
        m.new_mod("MovementSpeed", ModType::Inc, 20.0, "Her Embrace");
    }
    if m.flag("Condition:OnConsecratedGround") {
        let effect = 1.0 + m.sum(ModType::Inc, &["ConsecratedGroundEffect"]) / 100.0;
        m.new_mod("LifeRegenPercent", ModType::Base, 5.0 * effect, "Consecrated Ground");
        let accuracy = (m.sum(ModType::Inc, &["ConsecratedGroundAlsoAccuracy"]) * effect).floor();
        m.new_mod("Accuracy", ModType::Inc, accuracy, "Consecrated Ground");
    }
    if m.flag("Condition:PhantasmalMight") {
        // A phantasm's buff counts once per phantasm (PoB counts the first one already).
        let limit = m.actor().get("ActivePhantasmLimit").unwrap_or(1.0);
        let have = m.multiplier("BuffOnSelf").unwrap_or(0.0);
        m.set_multiplier("BuffOnSelf", have + limit - 1.0);
    }
    if m.flag("Elusive") {
        elusive(m);
    }
}

/// Fortification: its stacks (the maximum when fortified, at least the minimum), damage taken
/// when hit, and outputs.
fn fortification(
    m: &mut Misc<'_, '_>,
    has_fortify: bool,
    min_fortify: f64,
    allied: f64,
    tables: &BTreeMap<String, Value>,
) {
    let main = if m.player { m.env.main_skill.as_ref() } else { None };
    let skill_cfg = main.map(|s| s.cfg.clone());
    let max_stacks = m
        .override_number("MaximumFortification")
        .unwrap_or_else(|| match &skill_cfg {
            Some(cfg) => m.sum_cfg(ModType::Base, cfg, &["MaximumFortification"]),
            None => m.sum(ModType::Base, &["MaximumFortification"]),
        })
        .max(allied);
    let min_stacks =
        if m.flag("Condition:HaveMaxFortification") { max_stacks } else { min_fortify }
            .min(max_stacks);
    let default = if has_fortify || allied > 0.0 { max_stacks } else { min_stacks };
    let stacks = m.override_number("FortificationStacks").unwrap_or(default).min(max_stacks);
    // The duration is read from the main skill's mods (or the actor's).
    let (inc_duration, duration_override) = match main {
        Some(s) => {
            let q = ModQuery::new(&s.mods).with_parent(&m.env.player.mod_db);
            (
                q.sum(ModType::Inc, None, &names(&["FortifyDuration"])),
                q.override_number(None, &names(&["FortifyDuration"])),
            )
        }
        None => (m.sum(ModType::Inc, &["FortifyDuration"]), m.override_number("FortifyDuration")),
    };
    let base_duration = duration_override.unwrap_or(misc(tables, "FortifyBaseDuration"));
    let mitigates = !m.flag("Condition:NoFortificationMitigation");
    let actor = m.actor_mut();
    actor.set("MaximumFortification", max_stacks);
    actor.set("MinimumFortification", min_stacks);
    actor.set("RemovableFortification", stacks - min_stacks);
    actor.set("FortificationStacks", stacks);
    actor.set("FortificationStacksOver20", (stacks - 20.0).max(0.0).min(max_stacks - 20.0));
    actor.set("FortifyDuration", base_duration * (1.0 + inc_duration / 100.0));
    // PoB keeps "0" as text so the stat still shows (for Willowgift).
    actor.set_str("FortificationEffect", "0");
    if mitigates {
        actor.set("FortificationEffect", stacks);
        m.new_mod("DamageTakenWhenHit", ModType::More, -stacks, "Fortification");
    }
    if stacks >= max_stacks {
        m.flag_mod("Condition:HaveMaximumFortification", "");
    }
    let have = m.multiplier("BuffOnSelf").unwrap_or(0.0);
    m.set_multiplier("BuffOnSelf", have + 1.0);
}

/// Onslaught: 20% attack, cast and movement speed, scaled by onslaught effect, and by the
/// strongest Silver Flask's effect when one is in use.
fn onslaught(m: &mut Misc<'_, '_>) {
    let player_cfg = ModCfg { actor: Some("player".into()), ..ModCfg::default() };
    let mut from_flask = false;
    // Negative so reduced flask effect still counts.
    let mut flask_inc = -100.0_f64;
    let silver: Vec<(f64, bool)> = m
        .env
        .gear
        .flasks
        .iter()
        .filter(|f| f.active)
        .filter(|f| f.item.base_name.as_deref().is_some_and(|b| b.contains("Silver Flask")))
        .map(|f| {
            let own = f
                .item
                .mods
                .as_ref()
                .and_then(|x| x.flask_data.as_ref())
                .map_or(0.0, |d| crate::items::data_num(d, "effectInc"));
            (own, f.item.rarity == "MAGIC")
        })
        .collect();
    for (own, magic) in silver {
        from_flask = true;
        let mut inc = own + m.sum_cfg(ModType::Inc, &player_cfg, &["FlaskEffect"]);
        if magic {
            inc += m.sum_cfg(ModType::Inc, &player_cfg, &["MagicUtilityFlaskEffect"]);
        }
        flask_inc = flask_inc.max(inc / 100.0);
    }
    let onslaught_inc = m.sum(ModType::Inc, &["OnslaughtEffect", "BuffEffectOnSelf"]) / 100.0;
    let effect = if from_flask {
        (20.0 * (1.0 + flask_inc + onslaught_inc)).floor()
    } else {
        (20.0 * (1.0 + onslaught_inc)).floor()
    };
    m.new_flagged("Speed", ModType::Inc, effect, "Onslaught", ModFlags::Attack);
    m.new_flagged("Speed", ModType::Inc, effect, "Onslaught", ModFlags::Cast);
    m.new_mod("MovementSpeed", ModType::Inc, effect, "Onslaught");
}

/// Arcane Surge: mana regeneration, cast speed (and movement speed or spell damage with the
/// right mods), scaled by its effect (and by flask effect with Doedre's Elixir mods).
fn arcane_surge(m: &mut Misc<'_, '_>) {
    m.cond("AffectedByArcaneSurge");
    let player_cfg = ModCfg { actor: Some("player".into()), ..ModCfg::default() };
    let mut effect = 1.0 + m.sum(ModType::Inc, &["ArcaneSurgeEffect", "BuffEffectOnSelf"]) / 100.0;
    effect += m.sum_cfg(ModType::Inc, &player_cfg, &["FlaskEffect"]) / 100.0
        * m.sum(ModType::Base, &["FlaskEffectToArcaneSurgeEffect"])
        / 100.0;
    let regen = m.max("ArcaneSurgeManaRegen").unwrap_or(30.0) * effect;
    m.new_mod("ManaRegen", ModType::Inc, regen, "Arcane Surge");
    let cast = m.max("ArcaneSurgeCastSpeed").unwrap_or(20.0) * effect;
    m.new_flagged("Speed", ModType::Inc, cast, "Arcane Surge", ModFlags::Cast);
    if m.flag("ArcaneSurgeCastSpeedToMovementSpeed") {
        m.new_mod("MovementSpeed", ModType::Inc, cast, "Arcane Surge");
    }
    let damage = m.max("ArcaneSurgeDamage").unwrap_or(0.0);
    if damage != 0.0 {
        m.new_flagged("Damage", ModType::More, damage * effect, "Arcane Surge", ModFlags::Spell);
    }
    // PoB walks these with `pairs`; each adds its own mod, so the order doesn't matter.
    for (name, ty) in [
        ("LifeRegen", ModType::Inc),
        ("ManaRecoup", ModType::Base),
        ("ManaCostEfficiency", ModType::Inc),
    ] {
        let value = m.sum(ty, &[&format!("ArcaneSurgeAlso{name}")]);
        if value != 0.0 {
            m.new_mod(name, ty, value * effect, "Arcane Surge");
        }
    }
}

/// Elusive: its average effect over its duration (rising for a while with some mods, then
/// falling to the minimum), unless overridden; avoidance and movement speed from it.
fn elusive(m: &mut Misc<'_, '_>) {
    let skill_source = ModCfg { source: Some("Skill".into()), ..ModCfg::default() };
    let max_skill_inc =
        m.with(|q| q.max(Some(&skill_source), &names(&["ElusiveEffect"]))).unwrap_or(0.0);
    let mut inc = m.sum(ModType::Inc, &["ElusiveEffect", "BuffEffectOnSelf"]);
    let nightblade = m.player
        && m.env.main_skill.as_ref().is_some_and(|s| {
            ModQuery::new(&s.mods)
                .with_parent(&m.env.player.mod_db)
                .flag(None, &names(&["SupportedByNightblade"]))
        });
    if nightblade {
        inc += m.sum(ModType::Inc, &["NightbladeSupportedElusiveEffect"]);
    }
    inc += max_skill_inc;
    let effect_mod = (1.0 + inc / 100.0) * m.more(&["ElusiveEffect", "BuffEffectOnSelf"]) * 100.0;
    let min_threshold = m.override_number("ElusiveEffectMinThreshold").unwrap_or(0.0);
    let increase_duration = m.sum(ModType::Base, &["ElusiveEffectIncreaseDuration"]);
    let mut peak = effect_mod;
    let mut average = if increase_duration > 0.0 {
        let rate = 20.0 / (1.0 + m.sum(ModType::Inc, &["ElusiveEffectLossSlower"]) / 100.0);
        peak = effect_mod + rate * increase_duration;
        let decrease_duration = (peak - min_threshold) / rate;
        let total = increase_duration + decrease_duration;
        let rising = (effect_mod + peak) / 2.0;
        let falling = (peak + min_threshold) / 2.0;
        (rising * increase_duration + falling * decrease_duration) / total
    } else {
        (effect_mod + min_threshold) / 2.0
    };
    m.new_mod("ElusiveEffect", ModType::Inc, max_skill_inc, "Max Skill Effect");
    if let Some(o) = m.override_number("ElusiveEffect") {
        average = o.min(peak);
    }
    m.actor_mut().set("ElusiveEffectMod", average);
    let effect = average / 100.0;
    m.cond("Elusive");
    m.new_mod("AvoidAllDamageFromHitsChance", ModType::Base, (15.0 * effect).floor(), "Elusive");
    m.new_mod("MovementSpeed", ModType::Inc, (30.0 * effect).floor(), "Elusive");
}

/// Wither, Excommunicated, blind, and chill, shock, scorch and freeze on the actor itself.
fn ailments_on_self(m: &mut Misc<'_, '_>) {
    if let Some(stack) = m.max("WitherEffectStack") {
        m.flag_mod("Condition:CanWither", "Config");
        let mut withered =
            Mod::new("ChaosDamageTaken", ModType::Inc, stack).with_source("Withered");
        withered.tags = vec![tag(
            serde_json::json!({ "type": "Multiplier", "var": "WitheredStack", "limit": 15 }),
        )];
        m.enemy_mut().mod_db.add_mod(withered);
    }
    if m.flag("Condition:CanBeWithered") {
        let effect = 6.0 * (100.0 + m.sum(ModType::Inc, &["WitherEffectOnSelf"])) / 100.0
            * m.more(&["WitherEffectOnSelf"]);
        let mut withered =
            Mod::new("ChaosDamageTaken", ModType::Inc, effect).with_source("Withered");
        withered.tags = vec![tag(
            serde_json::json!({ "type": "Multiplier", "var": "WitheredStack", "limit": 15 }),
        )];
        m.add(withered);
    }
    if m.flag("Excommunicated") {
        m.new_mod("ChaosDamage", ModType::More, -100.0, "Excommunicated");
    }
    if m.flag("Blind") && !m.flag("CannotBeBlinded") && !m.flag("UnaffectedByBlind") {
        let mut effect = 1.0 + m.sum(ModType::Inc, &["BlindEffect", "BuffEffectOnSelf"]) / 100.0;
        if let Some(o) = m.override_number("BlindEffect") {
            effect = (o / 100.0).min(effect);
        }
        m.new_mod("Accuracy", ModType::More, (-20.0 * effect).floor(), "Blind");
        m.new_mod("Evasion", ModType::More, (-20.0 * effect).floor(), "Blind");
    }
    // Avoidance of an ailment on the actor, out of 100.
    let avoid = |m: &Misc<'_, '_>, ailment: &str, shock_counts: bool| {
        if m.flag(&format!("{ailment}Immune")) || m.flag("ElementalAilmentImmune") {
            return 100.0;
        }
        let mut sum = m.sum(
            ModType::Base,
            &[&format!("Avoid{ailment}"), "AvoidAilments", "AvoidElementalAilments"],
        );
        if shock_counts && m.flag("ShockAvoidAppliesToElementalAilments") {
            sum += m.sum(ModType::Base, &["AvoidShock"]);
        }
        if m.flag("SpellSuppressionAppliesToAilmentAvoidance") {
            sum += m.sum(ModType::Base, &["SpellSuppressionChance"]) / 2.0;
        }
        sum.min(100.0).floor()
    };
    // The ailment's value on the actor: its strongest override (or the configured value, or the
    // default), scaled by the actor's effect on itself, up to the maximum.
    let value = |m: &Misc<'_, '_>, ailment: &str, default: f64, max: f64, avoided: f64| {
        if avoided == 100.0 {
            return 0.0;
        }
        let over = m.sum(ModType::Base, &[&format!("Self{ailment}Override")]);
        let val = match m.override_number(&format!("{ailment}Val")) {
            Some(v) => over.max(v),
            // `m_max(sum, nil)` would fail in Lua; a sum alone is the value then.
            None => over,
        };
        let val = if val.is_nan() { default } else { val };
        let effect = m.modv(&[&format!("Self{ailment}Effect")]);
        let cap = m.override_number(&format!("{ailment}Max")).unwrap_or(max);
        (val * effect).floor().max(0.0).min(cap)
    };
    let reversed = m.flag("SelfChillEffectIsReversed");
    if m.flag("Chill") {
        let avoided = avoid(m, "Chill", true);
        let effect = value(m, "Chill", 10.0, 30.0, avoided);
        if m.flag("SkitterbotBonechill") {
            let v = if reversed { -effect } else { effect };
            m.new_mod("ColdDamageTaken", ModType::Inc, v, "Bonechill");
        }
        m.new_mod("ActionSpeed", ModType::Inc, if reversed { effect } else { -effect }, "Chill");
    }
    if m.flag("Shock") {
        let avoided = avoid(m, "Shock", false);
        let effect = value(m, "Shock", 15.0, 50.0, avoided);
        m.new_mod("DamageTaken", ModType::Inc, effect, "Shock");
    }
    if m.flag("Scorch") {
        let avoided = avoid(m, "Scorch", true);
        let effect = value(m, "Scorch", 10.0, 30.0, avoided);
        m.new_mod("ElementalResist", ModType::Base, -effect, "Scorch");
    }
    if m.flag("Freeze") {
        let effect = (70.0 * m.modv(&["SelfChillEffect"])).floor().max(0.0);
        m.new_mod("ActionSpeed", ModType::Inc, -effect, "Freeze");
    }
}

/// Leeching at full pools, rage, mana burn, Covered in Ash and Frost, the Eater and Exarch's
/// presences, and Soul Eater.
fn rage_and_more(m: &mut Misc<'_, '_>) {
    if m.flag("CanLeechLifeOnFullLife") && !m.flag("GhostReaver") {
        m.cond("Leeching");
        m.cond("LeechingLife");
    }
    if m.flag("CanLeechEnergyShieldOnFullEnergyShield") {
        m.cond("Leeching");
        m.cond("LeechingEnergyShield");
    }
    if m.flag("Condition:CanGainRage") || m.sum(ModType::Base, &["RageRegen"]) > 0.0 {
        // PoB reads a `skillCfg` that isn't defined here (a global nil): no config.
        let max_stacks =
            (m.sum(ModType::Base, &["MaximumRage"]) * m.more(&["MaximumRage"])).floor();
        let min_stacks = m.sum(ModType::Base, &["MinimumRage"]).min(max_stacks);
        let configured = m.sum(ModType::Base, &["Multiplier:RageStack"]);
        let floor = if min_stacks > 0.0 { min_stacks } else { 0.0 };
        let stacks = configured.min(max_stacks).max(floor);
        let rage_effect = (stacks * m.modv(&["RageEffect"])).floor();
        m.actor_mut().set("RageEffect", rage_effect);
        m.new_mod("Multiplier:RageEffect", ModType::Base, rage_effect, "Base");
        m.actor_mut().set("Rage", stacks);
        m.actor_mut().set("MaximumRage", max_stacks);
        m.new_mod("Multiplier:Rage", ModType::Base, stacks, "Base");
        let flags =
            if m.flag("Condition:RageSpellDamage") { ModFlags::Spell } else { ModFlags::Attack };
        m.new_flagged("Damage", ModType::More, rage_effect, "Rage", flags);
        if stacks == max_stacks {
            m.flag_mod("Condition:HaveMaximumRage", "");
        }
        let delay = 2.0 + m.sum(ModType::Base, &["InherentRageLossDelay"]);
        let loss = if m.flag("InherentRageLossIsPrevented") {
            0.0
        } else {
            10.0 * (1.0 + m.sum(ModType::Inc, &["InherentRageLoss"]) / 100.0)
        };
        m.actor_mut().set("InherentRageLossDelay", delay);
        m.actor_mut().set("InherentRageLoss", loss);
    }
    let burn_config = match m.env.config_input.get("multiplierManaBurnStacks") {
        Some(pob_build::model::ConfigValue::Number(n)) => *n,
        _ => 0.0,
    };
    if burn_config > 0.0 {
        let mut max_burn = m.sum(ModType::Base, &["MaxManaBurnStacks"]);
        if max_burn == 0.0 {
            max_burn = 9999.0;
        }
        let mut stacks = burn_config.min(max_burn);
        m.new_mod("Multiplier:ManaBurnStacks", ModType::Base, stacks, "Config");
        let player_cfg = ModCfg { actor: Some("player".into()), ..ModCfg::default() };
        stacks += m.sum_cfg(ModType::Base, &player_cfg, &["EffectiveManaBurnStacks"]);
        let name = if m.flag("Condition:WeepingWoundsInsteadOfManaBurn") {
            "Multiplier:WeepingWoundsStacks"
        } else {
            "Multiplier:EffectiveManaBurnStacks"
        };
        m.new_mod(name, ModType::Base, stacks, "Config");
    }
    let ash = m.sum(ModType::Base, &["CoveredInAshEffect"]);
    if ash > 0.0 {
        let e =
            Mod::new("FireDamageTaken", ModType::Inc, ash.min(20.0)).with_source("Covered in Ash");
        m.enemy_mut().mod_db.add_mod(e);
    }
    let frost = m.sum(ModType::Base, &["CoveredInFrostEffect"]);
    if frost > 0.0 {
        let e = Mod::new("ColdDamageTaken", ModType::Inc, frost.min(20.0))
            .with_source("Covered in Frost");
        m.enemy_mut().mod_db.add_mod(e);
    }
    if m.flag("HasMalediction") {
        m.new_mod("DamageTaken", ModType::Inc, 10.0, "Malediction");
        m.new_mod("Damage", ModType::Inc, -10.0, "Malediction");
    }
    if m.flag("HasMaddeningPresence") {
        m.new_mod("ActionSpeed", ModType::Inc, -10.0, "Maddening Presence");
        m.new_mod("Damage", ModType::Inc, -10.0, "Maddening Presence");
    }
    if m.flag("HasShapersPresence") {
        m.new_mod("BuffExpireFaster", ModType::More, -20.0, "Shapers Presence");
    }
    if m.flag("Condition:CanHaveSoulEater") {
        let max = m
            .override_number("SoulEaterMax")
            .unwrap_or_else(|| m.sum(ModType::Base, &["SoulEaterMax"]));
        for flags in [ModFlags::Attack, ModFlags::Cast] {
            let mut s = Mod::new("Speed", ModType::Inc, 5.0).with_source("Base").with_flags(flags);
            s.tags = vec![tag(serde_json::json!({
                "type": "Multiplier", "var": "SoulEaterStack", "limit": max
            }))];
            m.add(s);
        }
    }
}

/// PoB's `applyEnemyModifiers(actor, clearCache)` for the player (`player`) or the enemy: the
/// actor's `EnemyModifier` mods go to its enemy, each once. PoB remembers the mods it applied
/// (`actor.appliedEnemyModifiers`); `clear` forgets them first, as perform's first call does.
pub(crate) fn apply_enemy_modifiers_for(env: &mut Env<'_>, player: bool, clear: bool) {
    let mut m = Misc { env, player };
    if clear {
        m.actor_mut().applied_enemy_mods.clear();
    }
    apply_enemy_modifiers(&mut m);
}

/// [`apply_enemy_modifiers_for`] without clearing: the mods not applied yet (from a buff, say).
fn apply_enemy_modifiers(m: &mut Misc<'_, '_>) {
    let key = ModName::new("EnemyModifier");
    let new: Vec<(usize, Mod)> = {
        let actor = m.calc_actor();
        let q = ModQuery::new(actor.db).with_actor(&actor);
        let rows = q.tabulate(None, None, &[key]);
        let list = actor.db.mods.get(&key).map(Vec::as_slice).unwrap_or_default();
        rows.into_iter()
            .filter_map(|row| {
                let index = list.iter().position(|x| std::ptr::eq(x, row.m))?;
                if m.actor().applied_enemy_mods.contains(&index) {
                    return None;
                }
                let ModValue::List(l) = row.value else { return None };
                let ListValue::Mod(payload) = *l else { return None };
                let mut inner = *payload.inner;
                let source = match inner.source {
                    pob_mods::ModSource::Unset => row.m.source.clone(),
                    ref s => s.clone(),
                };
                inner.set_source(source);
                Some((index, inner))
            })
            .collect()
    };
    for (index, inner) in new {
        m.actor_mut().applied_enemy_mods.insert(index);
        m.enemy_mut().mod_db.add_mod(inner);
    }
}
