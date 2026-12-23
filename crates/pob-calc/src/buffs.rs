//! Buffs, auras, debuffs and curses: a port of the player's side of PoB's buff loop in
//! `calcs.perform` (`CalcPerform.lua`, "Combine buffs/debuffs" to "Process misc
//! buffs/modifiers").
//!
//! Each active skill's buffs (from the `GlobalEffect` tags of its mods) are scaled by their
//! effect and collected by name; buffs of the same name don't stack, the highest value of each
//! mod wins (`mergeBuff`). By kind:
//! - `GlobalDB`: mods that go straight to the player, for other skills to see;
//! - `Buff`: the skill's buffs on the player, scaled by buff effect;
//! - `Guard`: guard skills, of which one non-Vaal and the Vaal ones apply;
//! - `Warcry`: warcry buffs, scaled by warcry power and by how long they last against their
//!   cooldown, plus exerted attack counts;
//! - `Aura`: auras on the player (scaled by aura effect, with extra aura mods), on totems when
//!   the main skill is a totem, and on enemies with "auras affect enemies";
//! - `Debuff` and `AuraDebuff`: debuffs on the enemy, scaled by debuff effect and stacks;
//! - `Curse` and `CurseBuff`: curses, scaled by curse effect; they compete for curse slots by
//!   priority (`determineCursePriority`), with `ExtraCurse` mods adding more.
//!
//! Buffs that reach the main skill's minion are collected for it too. The skills of each
//! summoned minion (the main skill's, and those PoB builds for every other summoning skill) add
//! their own buffs, auras, debuffs and curses; minions' curses take slots after the player's.
//!
//! After the loop the collected buffs, debuffs and slotted curses apply, then the extra auras
//! (`ExtraAura`, which includes life or mana reserved granted as an aura), keystones granted by
//! buffs, and The Dancing Dervish's weapon.
//!
//! Links go on the main skill's minion when the player can link to it. Spectres' own mods make
//! a "Spectre" buff.
//!
//! The party tab's buffs come after the skills' (`party_buffs`), and its curses take slots
//! after the player's and the minions' (`party_curses`); a stronger party copy of an aura
//! replaces the player's own.

use std::collections::{BTreeMap, BTreeSet};

use pob_mods::{DataValue, ListValue, Mod, ModCfg, ModQuery, ModStorage, ModValue, Tag};
use pob_types::{ModName, ModType, SkillDataKey as Key, SkillFlag, SkillType, Var};
use serde_json::Value;

use crate::active_skill::{ActiveSkill, SkillBuff};
use crate::env::Env;
use crate::flasks::{Buffs, merge_buff, scaled};
use crate::party_export::{BuffExport, BuffExports};
use crate::tools::names;

/// What the buff loop collects, to apply once every skill is done.
#[derive(Debug, Default)]
pub(crate) struct BuffState {
    /// The player's buffs by name, in the order first seen.
    buffs: Buffs,
    /// Buffs that don't count as buffs (`thisIsNotABuff`), by name.
    not_buffs: BTreeSet<String>,
    /// Guard skill buffs, in the order first seen.
    guards: Buffs,
    /// Debuffs on the enemy by name.
    debuffs: Buffs,
    /// The player's curses, before they are assigned to curse slots.
    curses: Vec<Curse>,
    /// Buffs on the main skill's minion by name (PoB's `minionBuffs`), and the minion's
    /// `AffectedBy<name>` conditions they set.
    minion_buffs: Buffs,
    minion_conditions: Vec<String>,
    /// Curses from minions' skills (PoB's `minionCurses`): they take curse slots after the
    /// player's, up to their own limit.
    minion_curses: Vec<Curse>,
    /// How many curse slots minions' curses may take (PoB's `minionCurses.limit`): one, or what
    /// an active spectre's `EnemyCurseLimit` allows.
    minion_curse_limit: f64,
    /// The link on the minion (PoB's `linkSkills[1]`): only the first link skill applies.
    link: Option<String>,
    /// A link's extra mods made non-unique flasks apply to the minion, which the flask recovery
    /// pass needs to know (PoB sets `nonUniqueFlasksApplyToMinion` in the buff loop).
    pub(crate) non_unique_flasks_to_minion: bool,
    /// What the build gives to its party, while it's exported.
    exports: Option<BuffExports>,
}

/// The minion's buff effect on itself: `(inc, more)` of the names, from its own mods.
fn minion_self_effect(env: &Env<'_>, cfg: Option<&ModCfg>, list: &[&str]) -> (f64, f64) {
    match &env.minion {
        Some(m) => {
            let q = ModQuery::new(&m.actor.mod_db);
            (q.sum(ModType::Inc, cfg, &names(list)), q.more(cfg, &names(list)))
        }
        None => (0.0, 1.0),
    }
}

/// A curse the player applies (PoB's `curse` table): it takes a curse slot by priority.
#[derive(Debug, Clone, Default)]
struct Curse {
    name: String,
    priority: f64,
    is_mark: bool,
    /// Doesn't take one of the limited curse slots ("curses ignore the hex limit").
    ignore_hex_limit: bool,
    /// Counts against the limit for curses socketed in an item (`SocketedCursesHexLimitValue`).
    socketed_hex_limit: bool,
    /// The mods on the enemy.
    mods: Vec<Mod>,
    /// A curse that grants the player a buff (`CurseBuff`): the buff's mods.
    buff_mods: Vec<Mod>,
    /// The same buff for the minion, scaled by its own buff effect.
    minion_buff_mods: Vec<Mod>,
}

/// The party tab has a stronger copy of this aura or aura debuff (`kind`: `Aura`,
/// `AuraDebuff`) than `mult`, PoB's `allyBuffs[kind][name].effectMult / 100 > mult`. PoB looks
/// the name up among the party's non-Vaal buffs only, so a Vaal aura never has one.
fn party_stronger(env: &Env<'_>, kind: &str, name: &str, mult: f64) -> bool {
    let buff = env.party.auras.get(kind).and_then(|b| b.named.get(name));
    buff.is_some_and(|b| b.effect_mult / 100.0 > mult)
}

/// A skill's name without spaces, for its `AffectedBy<name>` condition.
fn compact(name: &str) -> String {
    name.replace(' ', "")
}

fn data_true(data: &BTreeMap<Key, DataValue>, key: Key) -> bool {
    !matches!(data.get(&key), None | Some(DataValue::Bool(false)))
}

/// The mods of a list value (`ExtraAuraEffect`, `ExtraAuraDebuffEffect`) for this skill,
/// added up by name, type, flags and tags.
fn extra_effect_mods(env: &Env<'_>, cfg: &ModCfg, name: &str) -> Vec<Mod> {
    extra_effect_mods_in(&env.player.mod_db, cfg, name)
}

/// [`extra_effect_mods`] from another actor's mods (a minion's, for its auras).
fn extra_effect_mods_in(db: &pob_mods::ModDb, cfg: &ModCfg, name: &str) -> Vec<Mod> {
    let mut out: Vec<Mod> = Vec::new();
    let values = ModQuery::new(db).list(Some(cfg), &names(&[name]));
    for value in values {
        let ModValue::List(list) = value else { continue };
        let ListValue::Mod(payload) = *list else { continue };
        let m = *payload.inner;
        match out.iter_mut().find(|o| o.same_params(&m)) {
            Some(o) => {
                if let (ModValue::Number(a), ModValue::Number(b)) = (&mut o.value, &m.value) {
                    *a += *b;
                }
            }
            None => out.push(m),
        }
    }
    out
}

/// PoB's buff loop over the player's active skills, for the player's own buffs (see the file
/// comment). Sets the `AffectedBy...` conditions and the player mods the loop adds directly;
/// the buffs themselves apply in [`apply_buffs`].
pub(crate) fn collect_buffs(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) -> BuffState {
    let mut state = BuffState {
        minion_curse_limit: 1.0,
        exports: env.buff_exports.take(),
        ..BuffState::default()
    };
    spectre_buffs(env, &mut state);
    let mut warcries: BTreeSet<String> = BTreeSet::new();
    let mut applied_combustion = false;
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        let mut conditions: Vec<String> = Vec::new();
        let mut player_mods: Vec<Mod> = Vec::new();
        let mut enemy_mods: Vec<Mod> = Vec::new();
        let mut enemy_conditions: Vec<String> = Vec::new();
        // Conditions that can be set to false (`SelfCast<curse>`).
        let mut player_flags: Vec<(String, bool)> = Vec::new();
        // Conditions set on the main skill's own mod list (auras on totems).
        let mut main_skill_conditions: Vec<String> = Vec::new();
        for buff in &skill.buffs {
            let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
            if let Some(c) = buff.cond
                && !skill_q.get_condition(c, Some(&skill.cfg), false)
            {
                continue;
            }
            match buff.ty.as_str() {
                "GlobalDB" => player_mods.extend(buff.mods.iter().cloned()),
                "Buff" => self_buff(env, skill, buff, &mut conditions, &mut state),
                "Guard" => guard_buff(env, skill, buff, &mut state),
                "Warcry" => warcry_buff(
                    env,
                    skill,
                    buff,
                    tables,
                    &mut warcries,
                    &mut conditions,
                    &mut player_mods,
                    &mut state,
                ),
                "Aura" => aura_buff(
                    env,
                    skill,
                    buff,
                    &mut conditions,
                    &mut main_skill_conditions,
                    &mut state,
                ),
                "Debuff" | "AuraDebuff" => {
                    debuff(env, skill, buff, &mut conditions, &mut enemy_conditions, &mut state)
                }
                "Curse" | "CurseBuff" => {
                    let types = |t: SkillType| skill.skill_types.contains(t);
                    // A curse the player casts (not triggered, not an aura).
                    let self_cast = !(types(SkillType::Triggered) || types(SkillType::Aura));
                    player_flags.push((format!("SelfCast{}", compact(&buff.name)), self_cast));
                    if let Some(c) = curse(env, skill, buff, tables, &mut state.exports) {
                        state.curses.push(c);
                    }
                }
                "Link" => link_buff(env, skill, buff, &mut state),
                _ => {}
            }
        }
        let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
        let player_q = ModQuery::new(&env.player.mod_db);
        // Wither stacks from this skill, or from the main skill's minion when this skill
        // summons minions and the minion can wither.
        let can_wither = names(&["Condition:CanWither"]);
        let minion_withers = skill.minion.is_some()
            && env
                .minion
                .as_ref()
                .is_some_and(|m| ModQuery::new(&m.actor.mod_db).flag(None, &can_wither));
        if skill_q.flag(None, &can_wither) || minion_withers {
            let stat = if skill.minion.is_some() { "MinionWitherEffect" } else { "WitherEffect" };
            let mut effect = player_q.sum(ModType::Inc, None, &names(&[stat]));
            if skill.minion.is_none() && player_q.flag(None, &names(&["UnholyMight"])) {
                effect +=
                    player_q.sum(ModType::Inc, None, &names(&["UnholyMightAlsoWitherEffect"]));
            }
            let stack = (6.0 * (1.0 + effect / 100.0)).floor();
            player_mods.push(Mod::new("WitherEffectStack", ModType::Max, stack));
        }
        // Combustion: the first ignite-capable damaging skill it supports lowers the ignited
        // enemy's fire resistance.
        let enemy_ignited =
            ModQuery::new(&env.enemy.mod_db).flag(None, &names(&["Condition:Ignited"]));
        let damaging = skill.skill_types.contains(SkillType::Damage)
            || skill.skill_types.contains(SkillType::Attack);
        if enemy_ignited && damaging && !applied_combustion {
            let combustion = skill.effects.iter().skip(1).any(|e| e.skill.name == "Combustion");
            if combustion && !skill_q.flag(Some(&skill.cfg), &names(&["CannotIgnite"])) {
                let value =
                    skill_q.sum(ModType::Base, Some(&skill.cfg), &names(&["CombustionFireResist"]));
                let tags = [
                    serde_json::json!({
                        "type": "GlobalEffect", "effectType": "Debuff",
                        "effectName": "Combustion"
                    }),
                    serde_json::json!({ "type": "Condition", "var": "Ignited" }),
                ];
                let mut m = Mod::new("FireResist", ModType::Base, value).with_source("Combustion");
                m.tags = tags
                    .into_iter()
                    .map(|t| serde_json::from_value(t).expect("a valid tag"))
                    .collect();
                enemy_mods.push(m);
                applied_combustion = true;
            }
        }
        // The buffs, auras, curses and debuffs of this skill's minion's skills.
        let mut pending = Pending {
            conditions: &mut conditions,
            enemy_conditions: &mut enemy_conditions,
            main_skill_conditions: &mut main_skill_conditions,
        };
        minion_skill_buffs(env, i, tables, &mut pending, &mut state);
        for c in conditions {
            env.player.cond(&c, true);
        }
        for (c, on) in player_flags {
            env.player.cond(&c, on);
        }
        for c in enemy_conditions {
            env.enemy.cond(&c, true);
        }
        env.player.mod_db.add_list(player_mods);
        env.enemy.mod_db.add_list(enemy_mods);
        if !main_skill_conditions.is_empty()
            && let Some(m) = env.main_skill_index.and_then(|m| env.active_skills.get_mut(m))
        {
            for c in main_skill_conditions {
                m.mods.conditions.insert(Var::new(&c), true);
            }
        }
    }
    env.buff_exports = state.exports.take();
    party_buffs(env, &mut state);
    crate::perform::sync_main_skill(env);
    state
}

/// After the skills' buffs, the party tab's: its "other effects" (scaled by the buff effect
/// on self), auras not already on the player or minion, aura debuffs not already on the enemy,
/// warcries and links. Each at its own effect.
fn party_buffs(env: &mut Env<'_>, state: &mut BuffState) {
    let party = std::rc::Rc::clone(&env.party);
    let player_has = |env: &Env<'_>, c: &str| {
        env.player.mod_db.conditions.get(&Var::new(c)).copied().unwrap_or(false)
    };
    let minion_has = |env: &Env<'_>, state: &BuffState, c: &str| {
        env.minion
            .as_ref()
            .is_some_and(|m| has_condition(&m.actor.mod_db, &state.minion_conditions, c))
    };
    let on_self = names(&["BuffEffectOnSelf", "AuraEffectOnSelf"]);
    if let Some(list) = party.auras.get("otherEffects") {
        for (name, buff) in &list.named {
            let cond = format!("AffectedBy{}", compact(name));
            env.player.cond(&cond, true);
            let q = ModQuery::new(&env.player.mod_db);
            let mult = (buff.effect_mult + q.sum(ModType::Inc, None, &on_self)) / 100.0
                * q.more(None, &on_self);
            merge_buff(&scaled(&buff.mods, mult), &mut state.buffs, name);
            if let Some(minion) = &env.minion {
                state.minion_conditions.push(cond);
                let q = ModQuery::new(&minion.actor.mod_db);
                let mult = (buff.effect_mult + q.sum(ModType::Inc, None, &on_self)) / 100.0
                    * q.more(None, &on_self);
                merge_buff(&scaled(&buff.mods, mult), &mut state.minion_buffs, name);
            }
        }
    }
    let allies_blocked =
        ModQuery::new(&env.player.mod_db).flag(None, &names(&["AlliesAurasCannotAffectSelf"]));
    if let Some(list) = party.auras.get("Aura") {
        let all = list.named.iter().map(|b| (b, false)).chain(list.vaal.iter().map(|b| (b, true)));
        for ((name, aura), vaal) in all {
            let cond = format!("AffectedBy{}", compact(name));
            if !allies_blocked && !player_has(env, &cond) {
                env.player.cond("AffectedByAura", true);
                if vaal {
                    env.player
                        .cond(&format!("AffectedBy{}", compact(name.get(5..).unwrap_or(""))), true);
                }
                env.player.cond(&cond, true);
                merge_buff(&scaled(&aura.mods, aura.effect_mult / 100.0), &mut state.buffs, name);
            }
            if env.minion.is_some() && !minion_has(env, state, &cond) {
                state.minion_conditions.push("AffectedByAura".into());
                state.minion_conditions.push(cond);
                merge_buff(
                    &scaled(&aura.mods, aura.effect_mult / 100.0),
                    &mut state.minion_buffs,
                    name,
                );
            }
        }
    }
    if env.mode_effective
        && let Some(list) = party.auras.get("AuraDebuff")
    {
        for (name, aura) in list.named.iter().chain(&list.vaal) {
            let cond = format!("AffectedBy{}", compact(name));
            if !env.enemy.mod_db.conditions.get(&Var::new(&cond)).copied().unwrap_or(false) {
                env.enemy.cond(&cond, true);
                env.player.cond(&cond, true);
                merge_buff(&scaled(&aura.mods, aura.effect_mult / 100.0), &mut state.debuffs, name);
            }
        }
    }
    if let Some(list) = party.warcries.get("Warcry") {
        for (name, warcry) in &list.named {
            let cond = format!("AffectedBy{}", compact(name));
            // Each mod with the bonus from the member's warcry power.
            let mut src = Vec::new();
            for m in &warcry.mods {
                let mult = warcry.effect_mult / 100.0 * warcry_power_bonus(m);
                src.extend(scaled(std::slice::from_ref(m), mult));
            }
            if !player_has(env, &cond) {
                env.player.cond("AffectedByWarcry", true);
                env.player.cond(&cond, true);
                merge_buff(&src, &mut state.buffs, name);
            }
            if env.minion.is_some() && !minion_has(env, state, &cond) {
                state.minion_conditions.push("AffectedByWarcry".into());
                state.minion_conditions.push(cond);
                merge_buff(&src, &mut state.minion_buffs, name);
            }
        }
    }
    if let Some(list) = party.links.get("Link") {
        for (name, link) in &list.named {
            let cond = format!("AffectedBy{}", compact(name));
            if !player_has(env, &cond) {
                env.player.cond("AffectedByLink", true);
                env.player.cond(&cond, true);
                merge_buff(&scaled(&link.mods, link.effect_mult / 100.0), &mut state.buffs, name);
            }
        }
    }
}

/// PoB's spectre step before the buff loop: for each spectre in the build's list that an active
/// Raise Spectre skill raises, a beast sets `HaveBeastSpectre`, `EnemyCurseLimit` sets the
/// minions' curse limit, and its `AllyModifier` (player and minion), `MinionModifier` (minion)
/// and `PlayerModifier` (player) mods join a "Spectre" buff.
fn spectre_buffs(env: &mut Env<'_>, state: &mut BuffState) {
    let raisers: Vec<&ActiveSkill<'_>> = env
        .active_skills
        .iter()
        .filter(|s| {
            !s.flags.contains(SkillFlag::Disable)
                && s.effects[0].skill_id.starts_with("RaiseSpectre")
        })
        .collect();
    let Some(first) = raisers.first() else { return };
    let active: BTreeSet<&str> =
        raisers.iter().filter_map(|s| s.minion.as_ref().map(|m| m.ty.as_str())).collect();
    let Some(monsters) = env.monsters else { return };
    // The build's spectre list, which a spectre skill keeps as its minion list.
    let list = first.minion_list.clone();
    let mut beast = false;
    let mut player_mods = Vec::new();
    let mut minion_mods = Vec::new();
    for id in list.iter().filter(|id| active.contains(id.as_str())) {
        let Some(data) = monsters.get(id) else { continue };
        beast |= data.monster_tags.iter().any(|t| t == "beast");
        for raw in &data.mod_list {
            let pob_data::raw::RawModOrGroup::Mod(m) = raw else { continue };
            // A list mod's value is `{ mod = ... }`; PoB copies that inner mod.
            let inner = || -> Option<Mod> {
                let v = m.value.as_ref()?.get("mod")?.clone();
                let mut inner: Mod = serde_json::from_value(v).ok()?;
                inner.source = pob_mods::ModSource::parse(&format!("Spectre:{}", data.name));
                Some(inner)
            };
            let is_list = m.mod_type.as_deref() == Some("LIST");
            match m.name.as_str() {
                "EnemyCurseLimit" => {
                    let value = m.value.as_ref().and_then(Value::as_f64).unwrap_or(0.0);
                    state.minion_curse_limit = value + 1.0;
                    // PoB stops reading this spectre's mods here.
                    break;
                }
                "AllyModifier" if is_list => {
                    if let Some(inner) = inner() {
                        minion_mods.push(inner.clone());
                        player_mods.push(inner);
                    }
                }
                "MinionModifier" if is_list => minion_mods.extend(inner()),
                "PlayerModifier" if is_list => player_mods.extend(inner()),
                _ => {}
            }
        }
    }
    if beast {
        env.player.cond("HaveBeastSpectre", true);
    }
    // PoB adds the mods to the "Spectre" lists as they are (no merging).
    if !player_mods.is_empty() {
        state.buffs.push(("Spectre".into(), player_mods));
    }
    if !minion_mods.is_empty() {
        state.minion_buffs.push(("Spectre".into(), minion_mods));
    }
}

/// Conditions the buff loop has collected for the current skill but not set yet (PoB sets them
/// at once, and later buffs check them).
struct Pending<'p> {
    conditions: &'p mut Vec<String>,
    enemy_conditions: &'p mut Vec<String>,
    main_skill_conditions: &'p mut Vec<String>,
}

/// Whether a condition is set on `db` or waiting in `pending`.
fn has_condition(db: &pob_mods::ModDb, pending: &[String], name: &str) -> bool {
    db.conditions.get(&Var::new(name)).copied().unwrap_or(false)
        || pending.iter().any(|c| c == name)
}

/// The part of PoB's buff loop for the skills of the minion that skill `index` summons: their
/// `Buff`s (on the player with `applyAllies`, on the main skill's minion), `Aura`s (on the
/// player, the main skill's minion and a totem main skill), `Curse`s (into the minions' curse
/// slots) and debuffs on the enemy. Only skills with `enable` in their skill data (set by the
/// config tab) give buffs, auras and curses.
fn minion_skill_buffs(
    env: &Env<'_>,
    index: usize,
    tables: &BTreeMap<String, Value>,
    pending: &mut Pending<'_>,
    state: &mut BuffState,
) {
    let summon = &env.active_skills[index];
    let Some(spec) = &summon.minion else { return };
    // The minion casting them: the main skill's is `env.minion` (with its mods); another
    // skill's minion has an empty mod database.
    let is_main = Some(index) == env.main_skill_index && env.minion.is_some();
    let empty = pob_mods::ModDb::new();
    let (skills, caster_db) = match &env.minion {
        Some(m) if is_main => (&m.skills, &m.actor.mod_db),
        _ => (&summon.minion_skills, &empty),
    };
    let caster = ModQuery::new(caster_db);
    let player = ModQuery::new(&env.player.mod_db);
    let enemy = ModQuery::new(&env.enemy.mod_db);
    // Spectres' buffs are named after the spectre.
    let spectre_name = summon
        .flags
        .contains(SkillFlag::Spectre)
        .then(|| env.monsters.and_then(|m| m.get(&spec.ty)).map(|d| d.name.clone()))
        .flatten();
    let spectre_source = |mods: &mut Vec<Mod>, buff: Option<&str>| {
        if let Some(name) = &spectre_name {
            let source = match buff {
                Some(b) => format!("Spectre:{b} - {name}"),
                None => format!("Spectre:{name}"),
            };
            for m in mods.iter_mut() {
                m.source = pob_mods::ModSource::parse(&source);
            }
        }
    };
    for ms in skills {
        let cfg = Some(&ms.cfg);
        let skill_q = ModQuery::new(&ms.mods).with_parent(caster_db);
        let enabled = data_true(&ms.skill_data, Key::Enable);
        let affected_by = |name: &str| format!("AffectedBy{}", compact(name));
        for buff in &ms.buffs {
            match buff.ty.as_str() {
                "Buff" if env.mode_buffs && enabled => {
                    let (store, scfg) =
                        if buff.active_skill_buff { (&skill_q, cfg) } else { (&caster, None) };
                    if buff.apply_allies {
                        pending.conditions.push(affected_by(&buff.name));
                        let on_self = names(&["BuffEffectOnSelf"]);
                        let n = names(&["BuffEffect", "BuffEffectOnPlayer"]);
                        let inc = store.sum(ModType::Inc, scfg, &n)
                            + player.sum(ModType::Inc, None, &on_self);
                        let more = store.more(scfg, &n) * player.more(None, &on_self);
                        let mult = (1.0 + inc / 100.0) * more;
                        merge_minion_buff(&buff.mods, mult, &mut state.buffs, &buff.name);
                        if data_true(&ms.skill_data, Key::ThisIsNotABuff) {
                            state.not_buffs.insert(buff.name.clone());
                        }
                        if let Some(exports) = &mut state.exports {
                            let n = names(&["BuffEffect"]);
                            let inc = store.sum(ModType::Inc, scfg, &n);
                            let export = BuffExport {
                                effect_mult: (1.0 + inc / 100.0) * store.more(scfg, &n),
                                mods: buff.mods.clone(),
                                ..BuffExport::default()
                            };
                            exports.other_effects.insert(buff.name.clone(), export);
                        }
                    }
                    let to_env_minion = env.minion.is_some() && (is_main || buff.apply_allies);
                    if buff.apply_minions || to_env_minion {
                        if to_env_minion {
                            state.minion_conditions.push(affected_by(&buff.name));
                        }
                        let n = if is_main {
                            names(&["BuffEffect", "BuffEffectOnSelf"])
                        } else {
                            names(&["BuffEffect"])
                        };
                        let inc = store.sum(ModType::Inc, scfg, &n);
                        let more = store.more(scfg, &n);
                        let mult = (1.0 + inc / 100.0) * more;
                        merge_minion_buff(&buff.mods, mult, &mut state.minion_buffs, &buff.name);
                        if data_true(&ms.skill_data, Key::ThisIsNotABuff) {
                            state.not_buffs.insert(buff.name.clone());
                        }
                    }
                }
                "Aura" if env.mode_buffs && enabled => {
                    let extra = extra_effect_mods_in(caster_db, &ms.cfg, "ExtraAuraEffect");
                    let cflag = |n: &str| caster.flag(None, &names(&[n]));
                    let reaches_allies = !(cflag("SelfAurasCannotAffectAllies")
                        || cflag("SelfAurasOnlyAffectYou")
                        || cflag("SelfAuraSkillsCannotAffectAllies")
                        || skill_q.flag(cfg, &names(&["SelfAurasAffectYouAndLinkedTarget"])));
                    if !reaches_allies {
                        continue;
                    }
                    let scale_with = |src: &mut Vec<Mod>, mult: f64| {
                        src.extend(scaled(&buff.mods, mult));
                        src.extend(scaled(&extra, mult));
                    };
                    // On the player.
                    let player_affected = has_condition(
                        &env.player.mod_db,
                        pending.conditions,
                        &affected_by(&buff.name),
                    );
                    if !player.flag(None, &names(&["AlliesAurasCannotAffectSelf"]))
                        && !player_affected
                    {
                        let own =
                            ["AuraEffect", "BuffEffect", "BuffEffectOnPlayer", "AuraBuffEffect"];
                        let on_self = names(&["BuffEffectOnSelf", "AuraEffectOnSelf"]);
                        let inc = skill_q.sum(ModType::Inc, cfg, &names(&own))
                            + player.sum(ModType::Inc, cfg, &on_self);
                        let more = skill_q
                            .more(cfg, &names(&["AuraEffect", "BuffEffect", "AuraBuffEffect"]))
                            * player.more(cfg, &on_self);
                        let mult = (1.0 + inc / 100.0) * more;
                        // A stronger copy from the party tab wins.
                        if !party_stronger(env, "Aura", &buff.name, mult) {
                            pending.conditions.push("AffectedByAura".into());
                            if let Some(rest) = buff.name.strip_prefix("Vaal ") {
                                pending.conditions.push(affected_by(rest));
                            }
                            pending.conditions.push(affected_by(&buff.name));
                            let mut src = Vec::new();
                            scale_with(&mut src, mult);
                            spectre_source(&mut src, Some(&buff.name));
                            merge_buff(&src, &mut state.buffs, &buff.name);
                        }
                    }
                    // On the main skill's minion (the caster too, unless the aura can't
                    // affect it).
                    if let Some(minion) = &env.minion {
                        let minion_affected = has_condition(
                            &minion.actor.mod_db,
                            &state.minion_conditions,
                            &affected_by(&buff.name),
                        );
                        let self_ok =
                            !is_main || !data_true(&summon.skill_data, Key::AuraCannotAffectSelf);
                        if !minion_affected && self_ok {
                            let mdb = ModQuery::new(&minion.actor.mod_db);
                            let n = names(&["AuraEffect", "BuffEffect"]);
                            let on_self = names(&["BuffEffectOnSelf", "AuraEffectOnSelf"]);
                            let inc = skill_q.sum(ModType::Inc, cfg, &n)
                                + mdb.sum(ModType::Inc, cfg, &on_self);
                            let more = skill_q.more(cfg, &n) * mdb.more(cfg, &on_self);
                            let mult = (1.0 + inc / 100.0) * more;
                            if !party_stronger(env, "Aura", &buff.name, mult) {
                                state.minion_conditions.push(affected_by(&buff.name));
                                state.minion_conditions.push("AffectedByAura".into());
                                let mut src = Vec::new();
                                scale_with(&mut src, mult);
                                spectre_source(&mut src, Some(&buff.name));
                                merge_buff(&src, &mut state.minion_buffs, &buff.name);
                            }
                        }
                    }
                    if let Some(exports) = &mut state.exports {
                        let n = names(&["AuraEffect", "BuffEffect"]);
                        let inc = skill_q.sum(ModType::Inc, cfg, &n);
                        let mut mods = buff.mods.clone();
                        mods.extend(extra.iter().cloned());
                        spectre_source(&mut mods, Some(&buff.name));
                        let effect_mult = (1.0 + inc / 100.0) * skill_q.more(cfg, &n);
                        let export = BuffExport { effect_mult, mods, ..BuffExport::default() };
                        exports.aura(&buff.name, export);
                    }
                    // On a totem main skill: its defences.
                    let main = env.main_skill_index.and_then(|m| env.active_skills.get(m));
                    if let Some(main) = main.filter(|m| m.flags.contains(SkillFlag::Totem)) {
                        let cond = affected_by(&buff.name);
                        let main_cfg_set =
                            main.mods.conditions.get(&Var::new(&cond)).copied().unwrap_or(false);
                        if !main_cfg_set && !pending.main_skill_conditions.contains(&cond) {
                            pending.main_skill_conditions.push(cond);
                            pending.main_skill_conditions.push("AffectedByAura".into());
                            let n = names(&["AuraEffect", "BuffEffect", "AuraBuffEffect"]);
                            let scale = ((1.0 + skill_q.sum(ModType::Inc, cfg, &n) / 100.0)
                                * skill_q.more(cfg, &n))
                            .max(0.0);
                            let mut src = totem_copies(extra.iter().chain(&buff.mods), scale);
                            spectre_source(&mut src, None);
                            merge_buff(&src, &mut state.buffs, &format!("Totem {}", buff.name));
                        }
                    }
                }
                "Curse"
                    if env.mode_effective
                        && enabled
                        && (!enemy.flag(None, &names(&["Hexproof"]))
                            || ms.skill_types.contains(SkillType::Mark)) =>
                {
                    let on_self = names(&["CurseEffectOnSelf"]);
                    let inc = skill_q.sum(ModType::Inc, cfg, &names(&["CurseEffect"]))
                        + enemy.sum(ModType::Inc, None, &on_self);
                    let more =
                        skill_q.more(cfg, &names(&["CurseEffect"])) * enemy.more(None, &on_self);
                    state.minion_curses.push(Curse {
                        name: buff.name.clone(),
                        priority: curse_priority(&buff.name, Some(ms), tables),
                        mods: scaled(&buff.mods, (1.0 + inc / 100.0) * more),
                        ..Curse::default()
                    });
                }
                "Debuff" | "AuraDebuff" => {
                    let stacks = match buff.stack_var {
                        Some(var) => {
                            let n = skill_q.sum(
                                ModType::Base,
                                cfg,
                                &names(&[&format!("Multiplier:{var}")]),
                            );
                            buff.stack_limit.map_or(n, |limit| n.min(limit))
                        }
                        None => match ms.skill_data.get(&Key::StackCount) {
                            Some(DataValue::Number(n)) => *n,
                            _ => 1.0,
                        },
                    };
                    if !env.mode_effective || stacks <= 0.0 {
                        continue;
                    }
                    let effect = |list: &[&str]| {
                        let n = names(list);
                        (1.0 + skill_q.sum(ModType::Inc, cfg, &n) / 100.0) * skill_q.more(cfg, &n)
                    };
                    let cond = affected_by(&buff.name);
                    let mut mult = 1.0;
                    if buff.ty == "AuraDebuff" {
                        mult = 0.0;
                        let only_you = skill_q.flag(None, &names(&["SelfAurasOnlyAffectYou"]));
                        let linked =
                            skill_q.flag(cfg, &names(&["SelfAurasAffectYouAndLinkedTarget"]));
                        if !only_you || linked {
                            // A stronger copy from the party tab replaces it.
                            let m = effect(&["AuraEffect", "BuffEffect", "DebuffEffect"]);
                            if !has_condition(&env.enemy.mod_db, pending.enemy_conditions, &cond) {
                                if let Some(exports) = &mut state.exports {
                                    let mods = buff.mods.clone();
                                    let export = BuffExport {
                                        effect_mult: m,
                                        mods,
                                        ..BuffExport::default()
                                    };
                                    exports.aura_debuff(&buff.name, export);
                                }
                                if !party_stronger(env, "AuraDebuff", &buff.name, m) {
                                    mult = m;
                                }
                            }
                        }
                    }
                    pending.enemy_conditions.push(cond.clone());
                    if is_main {
                        state.minion_conditions.push(cond);
                    }
                    if buff.ty == "Debuff" {
                        mult = effect(&["DebuffEffect"]);
                    }
                    let mut src = scaled(&buff.mods, mult * stacks);
                    if let Some(DataValue::Number(n)) = ms.skill_data.get(&Key::StackCount) {
                        let name = format!("Multiplier:{}Stack", buff.name);
                        src.push(
                            Mod::new(name.as_str(), ModType::Base, *n).with_source(&buff.name),
                        );
                    }
                    merge_buff(&src, &mut state.debuffs, &buff.name);
                }
                _ => {}
            }
        }
    }
}

/// A minion skill's `Buff` merged into a group: PoB merges the mods scaled by buff effect, then
/// the unscaled mods too, so the larger value of each wins and less buff effect is lost
/// (see docs/upstream-quirks.md, Q62).
fn merge_minion_buff(mods: &[Mod], mult: f64, dest: &mut Buffs, name: &str) {
    merge_buff(&scaled(mods, mult), dest, name);
    merge_buff(mods, dest, name);
}

/// A totem's copies of an aura's defence mods (`Totem<name>`), scaled for the totem.
fn totem_copies<'m>(mods: impl Iterator<Item = &'m Mod>, scale: f64) -> Vec<Mod> {
    let mut out = Vec::new();
    for m in mods {
        let name = m.name.as_str();
        let defence = matches!(name, "EnergyShield" | "Armour" | "Evasion")
            || name.ends_with("Resist")
            || name.ends_with("ResistMax");
        if !defence {
            continue;
        }
        let mut totem = m.clone();
        totem.name = ModName::new(&format!("Totem{name}"));
        if scale != 1.0 {
            scale_totem_value(&mut totem.value, scale);
        }
        out.push(totem);
    }
    out
}

/// The query a buff's effect is read from: the skill's mod list and config for the skill's own
/// buff, else the player's mods without a config (PoB's `modStore` and `skillCfg`).
fn effect_store<'q>(
    env: &'q Env<'_>,
    skill: &'q ActiveSkill<'_>,
    buff: &SkillBuff,
) -> (ModQuery<'q>, Option<&'q ModCfg>) {
    if buff.active_skill_buff {
        (ModQuery::new(&skill.mods).with_parent(&env.player.mod_db), Some(&skill.cfg))
    } else {
        (ModQuery::new(&env.player.mod_db), None)
    }
}

/// A `Buff`: on the player unless it applies to others only, scaled by buff effect.
fn self_buff(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    buff: &SkillBuff,
    conditions: &mut Vec<String>,
    state: &mut BuffState,
) {
    if !env.mode_buffs || (skill.flags.contains(SkillFlag::Totem) && !buff.allow_totem_buff) {
        return;
    }
    let (store, cfg) = effect_store(env, skill, buff);
    if !buff.apply_not_player {
        conditions.push(format!("AffectedBy{}", compact(&buff.name)));
        let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
        let own = format!("{}Effect", compact(&buff.name));
        let inc = store.sum(
            ModType::Inc,
            cfg,
            &names(&["BuffEffect", "BuffEffectOnSelf", "BuffEffectOnPlayer"]),
        ) + skill_q.sum(ModType::Inc, Some(&skill.cfg), &names(&[&own]));
        let more = store.more(cfg, &names(&["BuffEffect", "BuffEffectOnSelf"]));
        merge_buff(&scaled(&buff.mods, (1.0 + inc / 100.0) * more), &mut state.buffs, &buff.name);
        if data_true(&skill.skill_data, Key::ThisIsNotABuff) {
            state.not_buffs.insert(buff.name.clone());
        }
    }
    // On a friendly minion when the buff applies to minions or allies.
    let to_allies = ModQuery::new(&skill.mods)
        .with_parent(&env.player.mod_db)
        .flag(None, &names(&["BuffAppliesToAllies"]));
    if env.minion.as_ref().is_some_and(|m| !m.hostile)
        && (buff.apply_minions || buff.apply_allies || to_allies)
    {
        state.minion_conditions.push(format!("AffectedBy{}", compact(&buff.name)));
        let (m_inc, m_more) = minion_self_effect(env, None, &["BuffEffectOnSelf"]);
        let inc = store.sum(ModType::Inc, cfg, &names(&["BuffEffect"])) + m_inc;
        let more = store.more(cfg, &names(&["BuffEffect"])) * m_more;
        let src = scaled(&buff.mods, (1.0 + inc / 100.0) * more);
        merge_buff(&src, &mut state.minion_buffs, &buff.name);
    }
    // On the party.
    let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    if let Some(exports) = &mut state.exports
        && (buff.apply_allies
            || to_allies
            || skill_q.flag(None, &names(&["BuffAppliesToPartyMembers"])))
    {
        let own = format!("{}Effect", compact(&buff.name));
        let inc = store.sum(ModType::Inc, cfg, &names(&["BuffEffect"]))
            + skill_q.sum(ModType::Inc, cfg, &names(&[&own]));
        let export = BuffExport {
            effect_mult: (1.0 + inc / 100.0) * store.more(cfg, &names(&["BuffEffect"])),
            mods: buff.mods.clone(),
            ..BuffExport::default()
        };
        exports.other_effects.insert(buff.name.clone(), export);
    }
}

/// A `Link` buff: on the main skill's minion, when the player can link to minions and the config
/// tab says the link targets it (and the minion can be damaged). Only the first link applies.
/// Scaled by link effect, with the player's extra link mods.
fn link_buff(env: &Env<'_>, skill: &ActiveSkill<'_>, buff: &SkillBuff, state: &mut BuffState) {
    let player = ModQuery::new(&env.player.mod_db);
    let pflag = |n: &str| player.flag(None, &names(&[n]));
    // The minion, when the link applies to it.
    let minion = env.minion.as_ref().filter(|minion| {
        let undamageable = ModQuery::new(&minion.actor.mod_db)
            .flag(None, &names(&["Condition:CannotBeDamaged"]))
            || env
                .main_skill
                .as_ref()
                .is_some_and(|s| s.skill_types.contains(SkillType::MinionsAreUndamagable));
        pflag("Condition:CanLinkToMinions") && pflag("Condition:LinkedToMinion") && !undamageable
    });
    let exporting = state.exports.is_some();
    if !env.mode_buffs || state.link.is_some() || !(exporting || minion.is_some()) {
        return;
    }
    let extra = extra_effect_mods(env, &skill.cfg, "ExtraLinkEffect");
    if extra.iter().any(|m| m.name.as_str() == "ParentNonUniqueFlasksAppliedToYou") {
        state.non_unique_flasks_to_minion = true;
    }
    let cfg = Some(&skill.cfg);
    let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    let own = names(&["LinkEffect", "BuffEffect"]);
    if let Some(exports) = &mut state.exports {
        let mut mods = buff.mods.clone();
        mods.extend(extra.iter().cloned());
        let inc = skill_q.sum(ModType::Inc, cfg, &own);
        let effect_mult = (1.0 + inc / 100.0) * skill_q.more(cfg, &own);
        let export = BuffExport { effect_mult, mods, ..BuffExport::default() };
        exports.links.insert(buff.name.clone(), export);
    }
    let Some(minion) = minion else { return };
    let mdb = ModQuery::new(&minion.actor.mod_db);
    let on_self = names(&["BuffEffectOnSelf", "LinkEffectOnSelf"]);
    let inc = skill_q.sum(ModType::Inc, cfg, &own) + mdb.sum(ModType::Inc, None, &on_self);
    let more = skill_q.more(cfg, &own) * mdb.more(None, &on_self);
    let mult = (1.0 + inc / 100.0) * more;
    state.minion_conditions.push(format!("AffectedBy{}", compact(&buff.name)));
    state.minion_conditions.push("AffectedByLink".into());
    let mut src = scaled(&buff.mods, mult);
    src.extend(scaled(&extra, mult));
    merge_buff(&src, &mut state.minion_buffs, &buff.name);
    state.link = Some(buff.name.clone());
}

/// A `Guard` buff: collected apart; [`apply_buffs`] picks which guards apply.
fn guard_buff(env: &Env<'_>, skill: &ActiveSkill<'_>, buff: &SkillBuff, state: &mut BuffState) {
    if !env.mode_buffs || (skill.flags.contains(SkillFlag::Totem) && !buff.allow_totem_buff) {
        return;
    }
    if buff.apply_not_player {
        return;
    }
    let (store, cfg) = effect_store(env, skill, buff);
    let inc = store.sum(
        ModType::Inc,
        cfg,
        &names(&["BuffEffect", "BuffEffectOnSelf", "BuffEffectOnPlayer"]),
    );
    let more = store.more(cfg, &names(&["BuffEffect", "BuffEffectOnSelf"]));
    merge_buff(&scaled(&buff.mods, (1.0 + inc / 100.0) * more), &mut state.guards, &buff.name);
}

/// A `Warcry`: exerted attacks, and the warcry's buff scaled by warcry power and uptime.
#[allow(clippy::too_many_arguments)]
fn warcry_buff(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    buff: &SkillBuff,
    tables: &BTreeMap<String, Value>,
    warcries: &mut BTreeSet<String>,
    conditions: &mut Vec<String>,
    player_mods: &mut Vec<Mod>,
    state: &mut BuffState,
) {
    if !env.mode_buffs {
        return;
    }
    let store = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    let cfg = Some(&skill.cfg);
    let player = ModQuery::new(&env.player.mod_db);
    // "Intimidating Cry" → "Intimidating", "General's Cry" → "General".
    let warcry = buff.name.replace(" Cry", "").replace("'s", "").replace(' ', "");
    let main_cfg = env.main_skill.as_ref().map(|m| &m.cfg);
    let base_exerts =
        store.sum(ModType::Base, main_cfg, &names(&[&format!("{warcry}ExertedAttacks")]));
    if base_exerts > 0.0 {
        let extra = store.sum(ModType::Base, None, &names(&["ExtraExertedAttacks"]));
        let mult = store.more(None, &names(&["ExtraExertedAttacks"]));
        let exerts = ((base_exerts + extra) * mult).floor();
        player_mods.push(Mod::new(format!("Num{warcry}Exerts").as_str(), ModType::Base, exerts));
        if warcries.insert(buff.name.clone()) {
            player_mods.push(
                Mod::new("Multiplier:ExertingWarcryCount", ModType::Base, 1.0)
                    .with_source(&buff.name),
            );
        }
    }
    if store.flag(None, &names(&["CannotShareWarcryBuffs"])) {
        return;
    }
    let power = player.override_number(None, &names(&["WarcryPower"])).unwrap_or_else(|| {
        let base = player.sum(ModType::Base, None, &names(&["WarcryPower"]));
        let inc = player.sum(ModType::Inc, None, &names(&["WarcryPower"]));
        (base * (1.0 + inc / 100.0)).max(player.sum(
            ModType::Base,
            None,
            &names(&["MinimumWarcryPower"]),
        ))
    });
    // Each warcry mod's bonus from warcry power, kept on its first tag.
    let mut buff_mods = buff.mods.clone();
    for m in &mut buff_mods {
        if let Some(Tag::GlobalEffect {
            effect_type,
            div: Some(div),
            limit,
            warcry_power_bonus,
            ..
        }) = m.tags.first_mut()
            && effect_type == "Warcry"
        {
            let counted = limit.map_or(power, |l| power.min(l));
            *warcry_power_bonus = Some((counted / *div).floor());
        }
    }
    let duration = crate::offence::skill_duration_of(env, skill, tables);
    let cooldown = store.override_number(cfg, &names(&["CooldownRecovery"])).unwrap_or_else(|| {
        let base = match skill.skill_data.get(&Key::Cooldown) {
            Some(DataValue::Number(n)) => *n,
            _ => 0.0,
        };
        let recovery = names(&["CooldownRecovery"]);
        let modv =
            (1.0 + store.sum(ModType::Inc, cfg, &recovery) / 100.0) * store.more(cfg, &recovery);
        (base + store.sum(ModType::Base, cfg, &recovery)) / modv
    });
    let uptime = if player.flag(None, &names(&["Condition:WarcryMaxHit"])) {
        1.0
    } else {
        (duration / cooldown).min(1.0)
    };
    if !player.flag(None, &names(&["CannotGainWarcryBuffs"])) && !buff.apply_not_player {
        conditions.push(format!("AffectedBy{warcry}"));
        let inc = store.sum(
            ModType::Inc,
            cfg,
            &names(&["BuffEffect", "BuffEffectOnSelf", "BuffEffectOnPlayer"]),
        );
        let more = store.more(cfg, &names(&["BuffEffect", "BuffEffectOnSelf"]));
        let mut src = Vec::new();
        for m in &buff_mods {
            let mult = (1.0 + inc / 100.0) * more * warcry_power_bonus(m) * uptime;
            src.extend(scaled(std::slice::from_ref(m), mult));
        }
        merge_buff(&src, &mut state.buffs, &buff.name);
    }
    // Rallying Cry's extra mods, which PoB only works out for a minion.
    let mut extra = Vec::new();
    if env.minion.is_some() {
        state.minion_conditions.push(format!("AffectedBy{warcry}"));
        let (m_inc, m_more) = minion_self_effect(env, cfg, &["BuffEffectOnSelf"]);
        let inc = store.sum(ModType::Inc, cfg, &names(&["BuffEffect"])) + m_inc;
        let more = store.more(cfg, &names(&["BuffEffect"])) * m_more;
        let mut src = Vec::new();
        for m in &buff_mods {
            let mult = (1.0 + inc / 100.0) * more * warcry_power_bonus(m) * uptime;
            src.extend(scaled(std::slice::from_ref(m), mult));
        }
        // Rallying Cry also gives minions a share of the player's main hand damage.
        if skill.effects[0].skill.name == "Rallying Cry" {
            let power_steps = (power.min(30.0) / 5.0).floor();
            let effect = (store.sum(
                ModType::Base,
                main_cfg,
                &names(&["RallyingCryAllyDamageBonusPer5Power"]),
            ) * power_steps)
                .floor();
            let bonus = 1.0
                + store.sum(
                    ModType::Base,
                    main_cfg,
                    &names(&["RallyingCryMinionDamageBonusMultiplier"]),
                );
            let tag: Tag = serde_json::from_value(serde_json::json!({
                "type": "GlobalEffect", "effectType": "Warcry", "div": 5, "limit": 30
            }))
            .expect("a valid tag");
            let weapon = &env.weapons.weapon_data1.values;
            for ty in ["Physical", "Lightning", "Cold", "Fire", "Chaos"] {
                for end in ["Min", "Max"] {
                    if let Some(v) = weapon.get(&format!("{ty}{end}")) {
                        extra.push(
                            Mod::new(
                                format!("{ty}{end}").as_str(),
                                ModType::Base,
                                v * effect / 100.0,
                            )
                            .with_source("Rallying Cry")
                            .with_keyword_flags(pob_types::KeywordFlags::Attack)
                            .with_tag(tag.clone()),
                        );
                    }
                }
            }
            src.extend(scaled(&extra, (1.0 + inc / 100.0) * bonus * uptime));
        }
        merge_buff(&src, &mut state.minion_buffs, &buff.name);
    }
    if let Some(exports) = &mut state.exports {
        let effect = names(&["BuffEffect"]);
        let inc = store.sum(ModType::Inc, cfg, &effect);
        buff_mods.extend(extra);
        let export = BuffExport {
            effect_mult: (1.0 + inc / 100.0) * store.more(cfg, &effect) * uptime,
            mods: buff_mods,
            ..BuffExport::default()
        };
        exports.warcries.insert(buff.name.clone(), export);
    }
}

/// A warcry mod's bonus from warcry power (PoB's `warcryPowerBonus` on its first tag).
fn warcry_power_bonus(m: &Mod) -> f64 {
    match m.tags.first() {
        Some(Tag::GlobalEffect { warcry_power_bonus: Some(bonus), .. }) => *bonus,
        _ => 1.0,
    }
}

/// An `Aura`: on the player (unless it can't affect the player), with the extra aura mods the
/// player has, scaled by aura effect; on totems' resistances and defences when the main skill
/// is a totem; and on enemies with "auras affect enemies".
fn aura_buff(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    buff: &SkillBuff,
    conditions: &mut Vec<String>,
    main_skill_conditions: &mut Vec<String>,
    state: &mut BuffState,
) {
    if !env.mode_buffs {
        return;
    }
    let cfg = Some(&skill.cfg);
    let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    let player = ModQuery::new(&env.player.mod_db);
    let pflag = |n: &str| player.flag(None, &names(&[n]));
    let extra = extra_effect_mods(env, &skill.cfg, "ExtraAuraEffect");
    let effect = |list: &[&str]| {
        let n = names(list);
        (1.0 + skill_q.sum(ModType::Inc, cfg, &n) / 100.0) * skill_q.more(cfg, &n)
    };
    if !data_true(&skill.skill_data, Key::AuraCannotAffectSelf) {
        let mult = effect(&[
            "AuraEffect",
            "BuffEffect",
            "BuffEffectOnSelf",
            "AuraEffectOnSelf",
            "AuraBuffEffect",
            "SkillAuraEffectOnSelf",
        ]);
        // A stronger copy from the party tab wins, unless allies' auras can't affect you.
        if pflag("AlliesAurasCannotAffectSelf") || !party_stronger(env, "Aura", &buff.name, mult) {
            conditions.push("AffectedByAura".into());
            if let Some(rest) = buff.name.strip_prefix("Vaal ") {
                conditions.push(format!("AffectedBy{}", compact(rest)));
            }
            conditions.push(format!("AffectedBy{}", compact(&buff.name)));
            let mut src = scaled(&buff.mods, mult);
            src.extend(scaled(&extra, mult));
            merge_buff(&src, &mut state.buffs, &buff.name);
        }
    }
    let reaches_allies = !(pflag("SelfAurasCannotAffectAllies")
        || pflag("SelfAurasOnlyAffectYou")
        || pflag("SelfAuraSkillsCannotAffectAllies"));
    if reaches_allies {
        // On the minion (a hostile one only with "auras affect enemies").
        if env.minion.as_ref().is_some_and(|m| !m.hostile || pflag("AurasAffectEnemies")) {
            let (m_inc, m_more) =
                minion_self_effect(env, cfg, &["BuffEffectOnSelf", "AuraEffectOnSelf"]);
            let n = names(&["AuraEffect", "BuffEffect"]);
            let inc = skill_q.sum(ModType::Inc, cfg, &n) + m_inc;
            let more = skill_q.more(cfg, &n) * m_more;
            let mult = (1.0 + inc / 100.0) * more;
            if !party_stronger(env, "Aura", &buff.name, mult) {
                state.minion_conditions.push(format!("AffectedBy{}", compact(&buff.name)));
                state.minion_conditions.push("AffectedByAura".into());
                let mut src = scaled(&buff.mods, mult);
                src.extend(scaled(&extra, mult));
                merge_buff(&src, &mut state.minion_buffs, &buff.name);
            }
        }
        let mult = effect(&["AuraEffect", "BuffEffect"]);
        let on_enemies = pflag("AurasAffectEnemies")
            && !skill_q.flag(cfg, &names(&["SelfAurasAffectYouAndLinkedTarget"]));
        if let Some(exports) = &mut state.exports {
            let mut mods = buff.mods.clone();
            mods.extend(extra.iter().cloned());
            let export = BuffExport { effect_mult: mult, mods, ..BuffExport::default() };
            exports.aura(&buff.name, export.clone());
            if on_enemies {
                exports.aura_debuff(&buff.name, export);
            }
        }
        if on_enemies {
            let mut src = scaled(&buff.mods, mult);
            src.extend(scaled(&extra, mult));
            merge_buff(&src, &mut state.debuffs, &buff.name);
        }
    }
    let main_is_totem = env.main_skill.as_ref().is_some_and(|m| m.flags.contains(SkillFlag::Totem));
    if main_is_totem
        && !(pflag("SelfAurasCannotAffectAllies") || pflag("SelfAuraSkillsCannotAffectAllies"))
    {
        main_skill_conditions.push(format!("AffectedBy{}", compact(&buff.name)));
        main_skill_conditions.push("AffectedByAura".into());
        let scale = effect(&["AuraEffect", "BuffEffect", "AuraBuffEffect"]).max(0.0);
        let src = totem_copies(extra.iter().chain(&buff.mods), scale);
        merge_buff(&src, &mut state.buffs, &format!("Totem {}", buff.name));
    }
    // An aura with an added debuff (`ExtraAuraDebuffEffect`) but no aura debuff of its own.
    let only_you = pflag("SelfAurasOnlyAffectYou")
        || skill_q.flag(cfg, &names(&["SelfAurasAffectYouAndLinkedTarget"]));
    let has_aura_debuff = skill.buffs.iter().any(|b| b.ty == "AuraDebuff");
    if env.mode_effective && !only_you && !has_aura_debuff {
        let extra_debuff = extra_effect_mods(env, &skill.cfg, "ExtraAuraDebuffEffect");
        if !extra_debuff.is_empty() {
            if let Some(exports) = &mut state.exports {
                let export = BuffExport {
                    effect_mult: effect(&["AuraEffect", "BuffEffect", "DebuffEffect"]),
                    mods: extra_debuff.clone(),
                    ..BuffExport::default()
                };
                exports.aura_debuff(&buff.name, export);
            }
            // PoB adds the mods without scaling them (it works out a multiplier and doesn't
            // use it).
            merge_buff(&extra_debuff, &mut state.debuffs, &buff.name);
        }
    }
}

/// A `Debuff` or `AuraDebuff` on the enemy (with the effective mode), scaled by debuff effect
/// (and aura effect for an aura's debuff, with the player's extra aura debuff mods), times its
/// stacks.
fn debuff(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    buff: &SkillBuff,
    conditions: &mut Vec<String>,
    enemy_conditions: &mut Vec<String>,
    state: &mut BuffState,
) {
    let cfg = Some(&skill.cfg);
    let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    let stacks = match buff.stack_var {
        Some(var) => {
            let n = skill_q.sum(ModType::Base, cfg, &names(&[&format!("Multiplier:{var}")]));
            buff.stack_limit.map_or(n, |limit| n.min(limit))
        }
        None => match skill.skill_data.get(&Key::StackCount) {
            Some(DataValue::Number(n)) => *n,
            _ => 1.0,
        },
    };
    if !env.mode_effective || stacks <= 0.0 {
        return;
    }
    let affected = format!("AffectedBy{}", compact(&buff.name));
    enemy_conditions.push(affected.clone());
    conditions.push(affected);
    let effect = |list: &[&str]| {
        let n = names(list);
        (1.0 + skill_q.sum(ModType::Inc, cfg, &n) / 100.0) * skill_q.more(cfg, &n)
    };
    let (mult, extra) = if buff.ty == "AuraDebuff" {
        let extra = extra_effect_mods(env, &skill.cfg, "ExtraAuraDebuffEffect");
        let only_you =
            ModQuery::new(&env.player.mod_db).flag(None, &names(&["SelfAurasOnlyAffectYou"]));
        // A stronger copy from the party tab replaces it.
        let mult = match only_you {
            true => 0.0,
            false => {
                let m = effect(&["AuraEffect", "BuffEffect", "DebuffEffect"]);
                if let Some(exports) = &mut state.exports {
                    let mut mods = buff.mods.clone();
                    mods.extend(extra.iter().cloned());
                    let export = BuffExport { effect_mult: m, mods, ..BuffExport::default() };
                    exports.aura_debuff(&buff.name, export);
                }
                if party_stronger(env, "AuraDebuff", &buff.name, m) { 0.0 } else { m }
            }
        };
        (mult, extra)
    } else {
        (effect(&["DebuffEffect"]), Vec::new())
    };
    let mut src = scaled(&buff.mods, mult * stacks);
    src.extend(scaled(&extra, mult * stacks));
    let has_stack_count = skill.skill_data.contains_key(&Key::StackCount);
    if has_stack_count || buff.stack_var.is_some() {
        // PoB names it with the buff's name as it is, spaces included.
        let name = format!("Multiplier:{}Stack", buff.name);
        src.push(Mod::new(name.as_str(), ModType::Base, stacks).with_source(&buff.name));
    }
    merge_buff(&src, &mut state.debuffs, &buff.name);
}

/// PoB's `determineCursePriority`: a curse's own priority, plus its gem's socket in the group
/// (at most the 8th), the group's item slot, and whether it comes from an aura or equipment.
fn curse_priority(
    name: &str,
    skill: Option<&ActiveSkill<'_>>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let table = tables.get("curse_priority.json");
    let prio = |k: &str| table.and_then(|t| t.get(k)).and_then(Value::as_f64);
    let group = skill.and_then(|s| s.group.as_ref());
    let source = group.and_then(|g| g.source.clone()).unwrap_or_default();
    let slot = group.and_then(|g| g.slot.clone()).unwrap_or_default();
    let socket = group
        .and_then(|g| g.gem_names.iter().position(|n| n.as_deref() == Some(name)))
        .map_or(1.0, |i| (i as f64 + 1.0).min(8.0));
    let base = prio(name).unwrap_or(0.0);
    let socket_priority = socket * prio("SocketPriorityBase").unwrap_or(0.0);
    // PoB's pattern " (Swap)" has a capture group, not brackets: it drops " Swap".
    let mut slot_priority = prio(&slot.replace(" Swap", "")).unwrap_or(0.0);
    let from_aura = skill.is_some_and(|s| s.skill_types.contains(SkillType::Aura));
    let source_priority = if from_aura {
        prio("CurseFromAura").unwrap_or(0.0)
    } else if !source.is_empty() {
        prio("CurseFromEquipment").unwrap_or(0.0)
    } else {
        0.0
    };
    // Curses from rings have one priority, whichever ring; only gems care about the ring.
    let ring = |k: &str| prio(k).is_some_and(|p| p == slot_priority);
    if !source.is_empty() && (ring("Ring 2") || ring("Ring 3")) {
        slot_priority = prio("Ring 1").unwrap_or(0.0);
    }
    base + socket_priority + slot_priority + source_priority
}

/// A `Curse` or `CurseBuff` the player applies, with the effective mode (marks always), unless
/// the enemy is hexproof (and the curse doesn't ignore that) or the config tab says the curse
/// is self-only (Balance of Terror). Scaled by curse effect on the enemy; a curse aura that only
/// affects the player has no effect.
fn curse(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    buff: &SkillBuff,
    tables: &BTreeMap<String, Value>,
    exports: &mut Option<BuffExports>,
) -> Option<Curse> {
    let types = |t: SkillType| skill.skill_types.contains(t);
    let mark = types(SkillType::Mark);
    let config_var = format!("balanceOfTerrorSelfCast{}", compact(&buff.name));
    let self_only = !matches!(
        env.config_input.get(&config_var),
        None | Some(pob_build::model::ConfigValue::Bool(false))
    );
    if self_only && !mark {
        return None;
    }
    let cfg = Some(&skill.cfg);
    let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    let player = ModQuery::new(&env.player.mod_db);
    let enemy = ModQuery::new(&env.enemy.mod_db);
    let pflag = |c: Option<&ModCfg>, n: &str| player.flag(c, &names(&[n]));
    let data = |k: Key| data_true(&skill.skill_data, k);
    let hexproof = enemy.flag(None, &names(&["Hexproof"]));
    let effective = env.mode_effective
        && (!hexproof
            || pflag(None, "CursesIgnoreHexproof")
            || data(Key::IgnoreHexLimit)
            || data(Key::IgnoreHexproof));
    if !(effective || mark) {
        return None;
    }
    let mut out = Curse {
        name: buff.name.clone(),
        priority: curse_priority(&buff.name, Some(skill), tables),
        is_mark: mark,
        ignore_hex_limit: (pflag(cfg, "CursesIgnoreHexLimit") || data(Key::IgnoreHexLimit))
            && !mark,
        socketed_hex_limit: pflag(cfg, "SocketedCursesAdditionalLimit"),
        ..Curse::default()
    };
    let on_self = names(&["CurseEffectOnSelf"]);
    let mut inc = skill_q.sum(ModType::Inc, cfg, &names(&["CurseEffect"]))
        + enemy.sum(ModType::Inc, None, &on_self);
    if types(SkillType::Aura) && !types(SkillType::RemoteMined) {
        inc += skill_q.sum(ModType::Inc, cfg, &names(&["AuraEffect"]));
    }
    let mut more = skill_q.more(cfg, &names(&["CurseEffect"]));
    // Without the enemy's own curse effect, which the party member applies itself.
    let party_mult = (1.0 + inc / 100.0) * more;
    if !mark {
        more *= enemy.more(None, &on_self);
    }
    let only_you = pflag(None, "SelfAurasOnlyAffectYou")
        || skill_q.flag(cfg, &names(&["SelfAurasAffectYouAndLinkedTarget"]));
    let mult = if only_you && types(SkillType::Aura) { 0.0 } else { (1.0 + inc / 100.0) * more };
    if buff.ty == "Curse" {
        out.mods = scaled(&buff.mods, mult);
        if let Some(exports) = exports {
            let export = BuffExport {
                effect_mult: if mark { mult } else { party_mult },
                is_mark: mark,
                mods: buff.mods.clone(),
            };
            exports.curses.insert(buff.name.clone(), export);
        }
    } else {
        // A curse that grants a buff: scaled by curse effect, then by buff effect on the player.
        let temp = scaled(&buff.mods, mult);
        let self_names = names(&["BuffEffectOnSelf"]);
        let buff_mult = (1.0 + player.sum(ModType::Inc, cfg, &self_names) / 100.0)
            * player.more(cfg, &self_names);
        out.buff_mods = scaled(&temp, buff_mult);
        if let Some(minion) = &env.minion {
            let mdb = ModQuery::new(&minion.actor.mod_db);
            let mult = (1.0 + mdb.sum(ModType::Inc, None, &self_names) / 100.0)
                * mdb.more(None, &self_names);
            out.minion_buff_mods = scaled(&temp, mult);
        }
    }
    Some(out)
}

/// PoB's "Check for extra curses", for the player and then the main skill's minion: Consecrated
/// Ground lowers curse effect on the actor, and `ExtraCurse` mods (curses from items and
/// passives) curse the actor itself or the enemy (into the player's or the minions' curses).
pub(crate) fn extra_curses(
    env: &mut Env<'_>,
    state: &mut BuffState,
    tables: &BTreeMap<String, Value>,
) {
    let Some(skill_data) = env.skill_data else { return };
    let ctx = ExtraCurseContext {
        skill_data,
        shared: env.shared_stat_map.expect("set by setup"),
        enemy_db: &env.enemy.mod_db,
        mode_combat: env.mode_combat,
        tables,
    };
    extra_curses_for(&ctx, &mut env.player, &mut state.curses);
    if let Some(minion) = env.minion.as_mut() {
        extra_curses_for(&ctx, &mut minion.actor, &mut state.minion_curses);
    }
    // The party tab's curses join when the curses take their slots (`party_curses`).
}

/// What [`extra_curses_for`] reads besides the actor.
struct ExtraCurseContext<'c> {
    skill_data: &'c pob_skills::SkillData,
    shared: &'c BTreeMap<String, pob_data::raw::RawStatMapEntry>,
    enemy_db: &'c pob_mods::ModDb,
    mode_combat: bool,
    tables: &'c BTreeMap<String, Value>,
}

/// One actor's part of [`extra_curses`]; curses on the enemy go to `dest`.
fn extra_curses_for(
    ctx: &ExtraCurseContext<'_>,
    actor: &mut crate::env::Actor,
    dest: &mut Vec<Curse>,
) {
    let tables = ctx.tables;
    if ctx.mode_combat
        && ModQuery::new(&actor.mod_db).flag(None, &names(&["Condition:OnConsecratedGround"]))
    {
        let inc = ModQuery::new(&actor.mod_db).sum(
            ModType::Inc,
            None,
            &names(&["ConsecratedGroundEffect"]),
        );
        let m = Mod::new("CurseEffectOnSelf", ModType::Inc, -50.0 * (1.0 + inc / 100.0))
            .with_source("Consecrated Ground");
        actor.mod_db.add_mod(m);
    }
    let grants: Vec<pob_mods::SkillGrant> = ModQuery::new(&actor.mod_db)
        .list(None, &names(&["ExtraCurse"]))
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::Skill(s) => Some(s),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let constants = &tables["misc.json"]["gameConstants"];
    for grant in grants {
        let Some(id) = grant.skill_id.as_deref() else { continue };
        let Some(skill) = ctx.skill_data.skills.get(id) else { continue };
        let inst = crate::skill_stats::SkillInstance {
            skill_id: id,
            skill,
            level: grant.level.unwrap_or(1),
            quality: 0.0,
            actor_level: None,
        };
        let gem_mods =
            crate::skill_stats::merge_skill_instance_mods_with(&inst, ctx.shared, constants, &[]);
        let curse_mods: Vec<Mod> = gem_mods
            .iter()
            .filter(|m| {
                m.tags.iter().any(|t| matches!(t, Tag::GlobalEffect { effect_type, .. } if effect_type == "Curse"))
            })
            .cloned()
            .collect();
        let player = ModQuery::new(&actor.mod_db);
        let enemy = ModQuery::new(ctx.enemy_db);
        if grant.apply_to_player {
            // Curses on the actor itself don't care about curse slots.
            if player.sum(ModType::Base, None, &names(&["AvoidCurse"])) >= 100.0 {
                continue;
            }
            let cfg = ModCfg { skill_name: Some(skill.name.clone()), ..ModCfg::default() };
            let mut gem_list = pob_mods::ModList::new();
            gem_list.add_list(gem_mods.iter().cloned());
            let gem_q = ModQuery::new(&gem_list);
            let on_self = names(&["CurseEffectOnSelf"]);
            let against = names(&["CurseEffectAgainstPlayer"]);
            let inc = player.sum(ModType::Inc, Some(&cfg), &on_self)
                + gem_q.sum(ModType::Inc, None, &against);
            let more = player.more(Some(&cfg), &on_self) * gem_q.more(None, &against);
            let mult = ((1.0 + inc / 100.0) * more).max(0.0);
            let name = skill.name.clone();
            actor.cond("Cursed", true);
            *actor.mod_db.multipliers.entry(Var::new("CurseOnSelf")).or_insert(0.0) += 1.0;
            actor.cond(&format!("AffectedBy{}", compact(&name)), true);
            actor.mod_db.scale_add_list(curse_mods, mult, false);
        } else if !enemy.flag(None, &names(&["Hexproof"]))
            || player.flag(None, &names(&["CursesIgnoreHexproof"]))
        {
            let on_self = names(&["CurseEffectOnSelf"]);
            let mult = (1.0 + enemy.sum(ModType::Inc, None, &on_self) / 100.0)
                * enemy.more(None, &on_self);
            dest.push(Curse {
                name: skill.name.clone(),
                priority: curse_priority(&skill.name, None, tables),
                mods: scaled(&curse_mods, mult),
                ..Curse::default()
            });
        }
    }
}

/// PoB's curse slots: each curse takes a free slot (up to its source's curse limit), or the
/// slot of a lower-priority curse; one mark at most. The sources are the player's curses, then
/// the minions'. Curses that ignore the limit come after, and curses counted against the
/// socketed curse limit up to that limit.
/// The party tab's curses (PoB's `allyCurses`), with priority 0, scaled by their effect (and
/// the enemy's curse effect on itself, but for marks), and the party's curse limit.
fn party_curses(env: &Env<'_>) -> (Vec<Curse>, f64) {
    let Some(list) = env.party.curses.get("Curse") else { return (Vec::new(), 0.0) };
    let on_self = ModQuery::new(&env.enemy.mod_db).more(None, &names(&["CurseEffectOnSelf"]));
    let curses = list
        .named
        .iter()
        .map(|(name, c)| {
            let mult = c.effect_mult / 100.0 * if c.is_mark { 1.0 } else { on_self };
            Curse {
                name: name.clone(),
                priority: 0.0,
                is_mark: c.is_mark,
                ignore_hex_limit: false,
                socketed_hex_limit: false,
                mods: scaled(&c.mods, mult),
                buff_mods: Vec::new(),
                minion_buff_mods: Vec::new(),
            }
        })
        .collect();
    (curses, env.party.curse_limit.unwrap_or(0.0))
}

fn curse_slots(env: &Env<'_>, sources: [(Vec<Curse>, f64); 3]) -> Vec<Curse> {
    let player = ModQuery::new(&env.player.mod_db);
    let main_cfg = env.main_skill.as_ref().map(|m| &m.cfg);
    let mut slots: Vec<Curse> = Vec::new();
    let mut mark_slotted = false;
    let limited = sources.iter().flat_map(|(curses, limit)| {
        let limit = limit.max(0.0) as usize;
        curses.iter().map(move |c| (c, limit))
    });
    for (curse, limit) in limited.filter(|(c, _)| !c.ignore_hex_limit && !c.socketed_hex_limit) {
        // A curse aura that only affects the player takes no slot.
        let mut skip = false;
        for skill in &env.active_skills {
            if skill.buffs.first().is_some_and(|b| b.name == curse.name)
                && skill.skill_types.contains(SkillType::Aura)
            {
                let q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
                skip = player.flag(None, &names(&["SelfAurasOnlyAffectYou"]))
                    || q.flag(main_cfg, &names(&["SelfAurasAffectYouAndLinkedTarget"]));
                break;
            }
        }
        let mut slot = None;
        for i in 0..limit {
            if curse.is_mark && mark_slotted {
                slot = None;
                break;
            }
            match slots.get(i) {
                None => {
                    slot = Some(i);
                    break;
                }
                Some(s) if s.name == curse.name => {
                    slot = (s.priority < curse.priority).then_some(i);
                    break;
                }
                Some(s) if s.priority < curse.priority => slot = Some(i),
                Some(_) => {}
            }
        }
        if let Some(i) = slot {
            if slots.get(i).is_some_and(|s| s.is_mark) {
                mark_slotted = false;
            }
            if !skip {
                if i < slots.len() {
                    slots[i] = curse.clone();
                } else {
                    slots.push(curse.clone());
                }
            }
            if curse.is_mark {
                mark_slotted = true;
            }
        }
    }
    let socketed_limit = player.sum(ModType::Base, None, &names(&["SocketedCursesHexLimitValue"]));
    for curse in sources.iter().flat_map(|(curses, _)| curses) {
        if curse.ignore_hex_limit {
            match slots.iter().position(|s| s.name == curse.name) {
                Some(i) => {
                    if slots[i].priority < curse.priority {
                        slots[i] = curse.clone();
                    }
                }
                None => slots.push(curse.clone()),
            }
        }
        if curse.socketed_hex_limit {
            let mut skip = false;
            for (i, slot) in slots.iter_mut().enumerate() {
                if slot.name == curse.name {
                    if slot.priority < curse.priority {
                        *slot = curse.clone();
                    }
                    skip = true;
                    break;
                }
                if (i + 1) as f64 >= socketed_limit {
                    skip = true;
                }
            }
            if !skip {
                slots.push(curse.clone());
            }
        }
    }
    slots
}

/// PoB's scaling of a totem's copy of an aura mod: whole numbers are rounded to 2 decimals and
/// truncated, other values are scaled as they are.
fn scale_totem_value(value: &mut ModValue, scale: f64) {
    let scale_number = |v: f64| {
        if v.floor() == v {
            (((v * scale) * 100.0 + 0.5).floor() / 100.0).trunc()
        } else {
            v * scale
        }
    };
    match value {
        ModValue::Number(v) => *v = scale_number(*v),
        ModValue::List(list) => {
            if let ListValue::Mod(payload) = list.as_mut()
                && let ModValue::Number(v) = &mut payload.inner.value
            {
                *v = scale_number(*v);
            }
        }
        _ => {}
    }
}

/// Applies what the loop collected: the guards that can be up together (every Vaal guard plus
/// one other, or Vaal Molten Shell alone), the player's buffs (each counting for `BuffOnSelf`
/// unless it isn't a buff) and the debuffs on the enemy.
pub(crate) fn apply_buffs(env: &mut Env<'_>, state: BuffState, curse_limit: f64) -> AllyBuffs {
    let BuffState {
        mut buffs,
        not_buffs,
        guards,
        debuffs,
        curses,
        minion_buffs,
        minion_conditions,
        minion_curses,
        minion_curse_limit,
        ..
    } = state;
    let (party_curses, party_limit) = party_curses(env);
    let cursed = curse_slots(
        env,
        [(curses, curse_limit), (minion_curses, minion_curse_limit), (party_curses, party_limit)],
    );
    let mut slots: Vec<(String, Vec<Mod>)> = Vec::new();
    let mut non_vaal = false;
    for (name, mods) in guards {
        if name == "Vaal Molten Shell" {
            slots.clear();
            non_vaal = false;
            slots.push((name, mods));
            break;
        } else if name.starts_with("Vaal") {
            slots.push((name, mods));
        } else if !non_vaal {
            slots.push((name, mods));
            non_vaal = true;
        }
    }
    if non_vaal {
        env.player.cond("AffectedByNonVaalGuardSkill", true);
    }
    for (name, mods) in slots {
        env.player.cond("AffectedByGuardSkill", true);
        env.player.cond(&format!("AffectedBy{}", compact(&name)), true);
        merge_buff(&mods, &mut buffs, &name);
    }
    env.buff_names = buffs.iter().map(|(name, _)| name.clone()).collect();
    env.debuff_names = debuffs
        .iter()
        .map(|(name, mods)| {
            // PoB's `debuffs[name]:Sum("BASE", nil, "Multiplier:<name>Stack")`.
            let mut list = pob_mods::ModList::new();
            list.add_list(mods.clone());
            let stacks = pob_mods::ModQuery::new(&list).sum(
                pob_types::ModType::Base,
                None,
                &crate::tools::names(&[&format!("Multiplier:{name}Stack")]),
            );
            (name.clone(), stacks)
        })
        .collect();
    env.curse_slot_names = cursed.iter().map(|c| c.name.clone()).collect();
    let main_cfg = env.main_skill.as_ref().map(|m| m.cfg.clone()).unwrap_or_default();
    // Kept for the ally life step, which sets other skills' minions up with them.
    let ally = AllyBuffs {
        buffs: buffs
            .iter()
            .map(|(_, mods)| {
                let mut list = pob_mods::ModList::new();
                list.add_list(mods.clone());
                list
            })
            .collect(),
        minion_buffs: minion_buffs.iter().map(|(_, mods)| mods.clone()).collect(),
    };
    for (name, mods) in buffs {
        // The buff's `MinionModifier`s go to the minion.
        if env.minion.is_some() {
            let mut list = pob_mods::ModList::new();
            list.add_list(mods.clone());
            crate::minion::add_minion_modifiers(env, &list, &main_cfg, false);
        }
        env.player.mod_db.add_list(mods);
        if !not_buffs.contains(&name) {
            add_multiplier(env, "BuffOnSelf", 1.0);
        }
    }
    if let Some(minion) = env.minion.as_mut() {
        for name in minion_conditions {
            minion.actor.cond(&name, true);
        }
        for (_, mods) in minion_buffs {
            minion.actor.mod_db.add_list(mods);
        }
    }
    for (_, mods) in debuffs {
        env.enemy.mod_db.add_list(mods);
    }
    // The curses in their slots.
    env.player.mod_db.multipliers.insert(Var::new("CurseOnEnemy"), cursed.len() as f64);
    for slot in cursed {
        env.enemy.cond("Cursed", true);
        if slot.is_mark {
            env.enemy.cond("Marked", true);
        }
        env.enemy.mod_db.add_list(slot.mods);
        env.player.mod_db.add_list(slot.buff_mods);
        if let Some(minion) = env.minion.as_mut() {
            minion.actor.mod_db.add_list(slot.minion_buff_mods);
        }
    }
    ally
}

/// The buff lists after they applied (PoB's `buffs` and `minionBuffs`), for the ally life step.
#[derive(Debug, Default)]
pub(crate) struct AllyBuffs {
    pub(crate) buffs: Vec<pob_mods::ModList>,
    pub(crate) minion_buffs: Vec<Vec<Mod>>,
}

fn add_multiplier(env: &mut Env<'_>, name: &str, value: f64) {
    *env.player.mod_db.multipliers.entry(Var::new(name)).or_insert(0.0) += value;
}

/// Hallowing Flame, and the extra auras the player has (`ExtraAura`: granted reserved life or
/// mana, Aul's Uprising, ...), scaled by the player's own buff and aura effect; each counts for
/// `BuffOnSelf`. A totem main skill gets a `Totem` copy of each (except speed and crits).
pub(crate) fn extra_auras(env: &mut Env<'_>) {
    let player = ModQuery::new(&env.player.mod_db);
    let main_cfg = env.main_skill.as_ref().map(|m| m.cfg.clone());
    if player.flag(main_cfg.as_ref(), &names(&["Condition:CanInflictHallowingFlame"])) {
        let magnitude =
            player.override_number(None, &names(&["HallowingFlameMagnitude"])).unwrap_or_else(
                || player.sum(ModType::Inc, None, &names(&["HallowingFlameMagnitude"])),
            );
        let value = (25.0 * (1.0 + magnitude / 100.0)).floor();
        let tags = [
            serde_json::json!({ "type": "GlobalEffect", "effectType": "Global", "unscalable": true }),
            serde_json::json!({ "type": "ActorCondition", "actor": "enemy", "var": "HallowingFlame" }),
            serde_json::json!({ "type": "Multiplier", "var": "HallowingFlame", "actor": "enemy" }),
        ];
        let mut inner = Mod::new("PhysicalDamageGainAsFire", ModType::Base, value)
            .with_source("Hallowing Flame");
        inner.tags =
            tags.into_iter().map(|t| serde_json::from_value(t).expect("a valid tag")).collect();
        let payload = pob_mods::ModPayload {
            inner: Box::new(inner),
            only_allies: false,
            from_allies: false,
            minion_type: None,
        };
        let value = ModValue::List(Box::new(ListValue::Mod(payload)));
        env.player.mod_db.add_mod(Mod::new("ExtraAura", ModType::List, value));
    }
    let player = ModQuery::new(&env.player.mod_db);
    let pflag = |n: &str| player.flag(None, &names(&[n]));
    let allies_cannot_affect = pflag("AlliesAurasCannotAffectSelf");
    let self_cannot_affect_allies = pflag("SelfAurasCannotAffectAllies");
    let main_is_totem = env.main_skill.as_ref().is_some_and(|m| m.flags.contains(SkillFlag::Totem));
    let auras: Vec<pob_mods::ModPayload> = player
        .list(None, &names(&["ExtraAura"]))
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::Mod(p) => Some(p),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let self_names = names(&["BuffEffectOnSelf", "AuraEffectOnSelf"]);
    let mut buff_count = 0.0;
    for aura in auras {
        let mut new_mods = Vec::new();
        let m = *aura.inner;
        if !aura.only_allies && !(aura.from_allies && allies_cannot_affect) {
            // Read again for each aura: an earlier one can change the effect.
            let player = ModQuery::new(&env.player.mod_db);
            let scale = (1.0 + player.sum(ModType::Inc, None, &self_names) / 100.0)
                * player.more(None, &self_names);
            new_mods.extend(scaled(std::slice::from_ref(&m), scale));
            buff_count += 1.0;
        }
        if aura.from_allies || !self_cannot_affect_allies {
            if let Some(minion) = env.minion.as_mut() {
                apply_extra_aura(&mut minion.actor.mod_db, &m);
            }
            if let Some(exports) = &mut env.buff_exports {
                exports.extra_auras.push(m.clone());
            }
            let blacklisted = matches!(m.name.as_str(), "Speed" | "CritMultiplier" | "CritChance");
            if main_is_totem && !blacklisted {
                let mut totem = m.clone();
                let name = m.name.as_str();
                totem.name = match name.strip_prefix("Condition:") {
                    Some(rest) => ModName::new(&format!("Condition:Totem{rest}")),
                    None => ModName::new(&format!("Totem{name}")),
                };
                new_mods.push(totem);
            }
        }
        env.player.mod_db.add_list(new_mods);
    }
    if buff_count > 0.0 {
        add_multiplier(env, "BuffOnSelf", buff_count);
    }
    // The Guardian's extra auras: on the player and the minion (on the Guardian itself unless
    // only for allies).
    if env.mode_buffs
        && let Some(db) = crate::minion::guardian_db(env)
    {
        let q = ModQuery::new(db);
        let affects_allies = !q.flag(None, &names(&["SelfAurasCannotAffectAllies"]));
        let auras: Vec<pob_mods::ModPayload> = q
            .list(None, &names(&["ExtraAura"]))
            .into_iter()
            .filter_map(|v| match v {
                ModValue::List(l) => match *l {
                    ListValue::Mod(p) => Some(p),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let guardian_is_minion = env.guardian_is_minion;
        for aura in auras {
            let m = *aura.inner;
            let player_takes = !ModQuery::new(&env.player.mod_db)
                .flag(None, &names(&["AlliesAurasCannotAffectSelf"]));
            if affects_allies && player_takes {
                apply_extra_aura(&mut env.player.mod_db, &m);
            }
            if let Some(minion) = env.minion.as_mut() {
                let takes = if guardian_is_minion {
                    !aura.only_allies
                } else {
                    affects_allies
                        && !minion.hostile
                        && !ModQuery::new(&minion.actor.mod_db)
                            .flag(None, &names(&["AlliesAurasCannotAffectSelf"]))
                };
                if takes {
                    apply_extra_aura(&mut minion.actor.mod_db, &m);
                }
            }
        }
    }
    // The party tab's extra auras: on the player and the minion, whatever they allow.
    let party = std::rc::Rc::clone(&env.party);
    if let Some(list) = party.auras.get("extraAura") {
        for m in list.named.values().flat_map(|b| &b.mods) {
            apply_extra_aura(&mut env.player.mod_db, m);
            if let Some(minion) = env.minion.as_mut() {
                apply_extra_aura(&mut minion.actor.mod_db, m);
            }
        }
    }
}

/// PoB's `applyExtraAura`: an extra aura's mod on an actor, scaled by its buff and aura effect
/// on itself.
fn apply_extra_aura(db: &mut pob_mods::ModDb, m: &Mod) {
    let self_names = names(&["BuffEffectOnSelf", "AuraEffectOnSelf"]);
    let q = ModQuery::new(&*db);
    let scale = (1.0 + q.sum(ModType::Inc, None, &self_names) / 100.0) * q.more(None, &self_names);
    db.scale_add_list(std::iter::once(m.clone()), scale, false);
}

/// The Dancing Dervish: with "weapons are disabled", the player is unarmed; otherwise its
/// weapon mods apply.
pub(crate) fn dancing_dervish(env: &mut Env<'_>) {
    let disabled = ModQuery::new(&env.player.mod_db).flag(None, &names(&["DisableWeapons"]));
    if disabled {
        env.weapons.weapon_data1 = crate::active_skill::WeaponData::unarmed(env.class_id);
        env.player.cond("Unarmed", true);
        if !env.gear.items.contains_key("Gloves") {
            env.player.cond("Unencumbered", true);
        }
    } else if let Some(list) = &env.gear.dervish_mods {
        let mods = list.mods.clone();
        env.player.mod_db.add_list(mods);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Q62: a minion skill's buff with less buff effect keeps its full values, and one with more
    /// effect is scaled up.
    #[test]
    fn minion_buffs_keep_the_larger_of_scaled_and_base() {
        let mods = vec![Mod::new("Damage", ModType::Inc, 20.0)];
        let value = |mult: f64| {
            let mut dest = Buffs::new();
            merge_minion_buff(&mods, mult, &mut dest, "Buff");
            assert_eq!(dest[0].1.len(), 1, "one mod: the merge keeps the larger");
            dest[0].1[0].value.as_number()
        };
        assert_eq!(value(0.5), Some(20.0));
        assert_eq!(value(1.5), Some(30.0));
    }
}
