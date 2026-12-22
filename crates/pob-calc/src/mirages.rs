//! Mirages: a port of Path of Building's `calcs.mirages` (`Modules/CalcMirages.lua`).
//!
//! Some skills are also used by mirages: copies of the player that use a copy of the skill.
//! After triggers and before offence, PoB calculates such a copy in a side calculation of the
//! same build (its `CALCULATOR` mode, without breakdowns), with the mirage's own modifiers
//! added and the copy marked `usedByMirage`:
//!
//! - **Mirage Archer** (support) and **Sacred Wisps**: the main skill is calculated as usual,
//!   and the mirages' damage is added to its combined DPS (`MirageDPS`, at the end of
//!   offence). The mirage's skill is the main skill.
//! - **Saviour's Reflection** and **Tawhoa's Chosen**: the mirage's calculation replaces the
//!   main skill's. The mirage uses the player's best skill of a kind (a one-handed sword attack
//!   that can crit; a melee or slam attack), found through the skill cache.
//! - **General's Cry**: no side calculation; the main skill itself gets the mirages' modifiers
//!   (one more hit per mirage, the cry's cooldown, exerted attacks) before its offence.
//!
//! PoB copies the skill with `calcs.copyActiveSkill`, which keeps the gem's own level and
//! quality, its supports and its group, but not what items add to the gem (levels, quality,
//! the socket's colour and slot; see docs/upstream-quirks.md, Q64). The copy keeps the copied
//! skill's actor: its mods' parent is the player of the calculation the skill came from (this
//! one, or the one that cached it; see Q66), not the side calculation's.

use std::collections::BTreeMap;

use pob_mods::{DataValue, Mod, ModCfg, ModList, ModQuery, ModStorage, ModValue};
use pob_types::{ModName, ModType, SkillDataKey as Key, SkillFlag, SkillType, Var};
use serde_json::Value;

use crate::active_skill::{
    ActiveSkill, Mirage, build_active_skill_mod_list, create_active_skill_for,
};
use crate::env::{CalcActor, CalcMode, Env};
use crate::skill_cache::{build_active_skill, cached, needs_build, skill_uuid};
use crate::tools::names;

/// Which mirage uses the main skill.
enum Kind {
    Archer,
    Saviour,
    Tawhoa,
    Wisps,
}

/// PoB's `calcs.mirages`. Returns whether the mirage's calculation replaced the main skill's
/// offence (Saviour's Reflection, Tawhoa's Chosen), so offence must not run.
pub(crate) fn mirages(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) -> bool {
    let Some(main) = env.main_skill.as_ref() else { return false };
    if used_by_mirage(main) || main.flags.contains(SkillFlag::Disable) {
        return false;
    }
    let name = main.effects[0].skill.name.as_str();
    let kind = if data_true(main, Key::TriggeredByMirageArcher) {
        Kind::Archer
    } else if name == "Reflection" {
        Kind::Saviour
    } else if name == "Tawhoa's Chosen" {
        Kind::Tawhoa
    } else if data_true(main, Key::TriggeredBySacredWisps) {
        Kind::Wisps
    } else {
        if data_true(main, Key::TriggeredByGeneralsCry) {
            generals_cry(env, tables);
        }
        return false;
    };
    match kind {
        Kind::Archer | Kind::Wisps => {
            let source = env.main_skill.clone().expect("checked above");
            follower(env, &source, kind, tables);
            false
        }
        Kind::Saviour => {
            saviour(env, tables);
            true
        }
        Kind::Tawhoa => {
            tawhoa(env, tables);
            true
        }
    }
}

fn used_by_mirage(skill: &ActiveSkill<'_>) -> bool {
    skill.cfg.skill_cond.get(&Var::new("usedByMirage")).copied().unwrap_or(false)
}

/// Lua's truth test of a skill data value.
fn data_true(skill: &ActiveSkill<'_>, key: Key) -> bool {
    !matches!(skill.skill_data.get(&key), None | Some(DataValue::Bool(false)))
}

fn data_num(skill: &ActiveSkill<'_>, key: Key) -> Option<f64> {
    match skill.skill_data.get(&key) {
        Some(DataValue::Number(n)) => Some(*n),
        _ => None,
    }
}

fn has_type(skill: &ActiveSkill<'_>, ty: SkillType) -> bool {
    skill.skill_types.contains(ty)
}

/// `skill.skillModList:Sum("BASE", cfg, name)`, the player's mods as parent.
fn skill_sum(env: &Env<'_>, list: &ModList, cfg: &ModCfg, name: &str) -> f64 {
    let actor = CalcActor::for_env(env);
    query(env, list, &actor).sum(ModType::Base, Some(cfg), &names(&[name]))
}

/// A query on a skill's mod list, with the player's mods as parent and the player as the
/// actor (for tags on the enemy).
fn query<'q>(env: &'q Env<'_>, list: &'q ModList, actor: &'q CalcActor<'q>) -> ModQuery<'q> {
    ModQuery::new(list).with_parent(&env.player.mod_db).with_actor(actor)
}

/// PoB's `calcLib.mod(skillModList, cfg, name)`.
fn skill_mod(env: &Env<'_>, skill: &ActiveSkill<'_>, name: &str) -> f64 {
    let actor = CalcActor::for_env(env);
    let q = query(env, &skill.mods, &actor);
    let n = names(&[name]);
    (1.0 + q.sum(ModType::Inc, Some(&skill.cfg), &n) / 100.0) * q.more(Some(&skill.cfg), &n)
}

/// Lua's `tostring` of a number: whole numbers without a decimal point.
fn lua_number(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 { format!("{}", x as i64) } else { format!("{x}") }
}

/// A mod with only a name, type, value and source (PoB's `NewMod` without flags: it passes
/// `mainSkill.ModFlags`, a field skills don't have).
fn plain(name: &str, ty: ModType, value: impl Into<ModValue>, source: &str) -> Mod {
    Mod::new(ModName::new(name), ty, value).with_source(source)
}

/// A side calculation's environment: the same build in PoB's `CALCULATOR` mode, with the copy
/// of `skill` (PoB's `calcs.copyActiveSkill`) as its main skill. The copy's mod list is built,
/// then marked as used by a mirage. `None` without a build to calculate.
fn copy_env<'a>(env: &Env<'a>, skill: &ActiveSkill<'a>) -> Option<(Env<'a>, ActiveSkill<'a>)> {
    let source = env.source?;
    let mut new_env = crate::setup::init_env_override(
        source.build,
        source.ctx,
        CalcMode::Calculator,
        &env.calc_override,
    );
    // The gem's own level and quality; nothing items add to the gem.
    let mut active = skill.effects[0].clone();
    if let Some(level) = active.src_level {
        active.level = level;
    }
    if let Some(quality) = active.src_quality {
        active.quality = quality;
    }
    active.socket_quality = 0.0;
    active.gem_property_mods.clear();
    active.slot_name = None;
    active.socket_color = None;
    active.socket_num = None;
    // The side calculation uses the `CALCULATOR` cache.
    new_env.skill_cache = std::rc::Rc::clone(&env.calculator_cache);
    new_env.calculator_cache = std::rc::Rc::clone(&env.calculator_cache);
    new_env.main_cache = Some(crate::skill_cache::main_cache(env));
    let mut copy = create_active_skill_for(active, &skill.support_list, &new_env.weapons);
    copy.group = skill.group.clone();
    // The copy keeps the copied skill's actor: this calculation's player, or the one of the
    // calculation that cached the skill.
    let actor_db =
        skill.actor_db.clone().unwrap_or_else(|| std::rc::Rc::new(env.player.mod_db.clone()));
    {
        let sctx = crate::setup::skill_context(&new_env, &actor_db, source.build, source.ctx);
        build_active_skill_mod_list(&sctx, &new_env.weapons, &mut copy);
    }
    // The mirage's own mods go above the skill's, so `More` rounds them apart.
    copy.mods.start_layer();
    copy.actor_db = Some(actor_db);
    copy.cfg.skill_cond.insert(Var::new("usedByMirage"), true);
    copy.flags.remove(SkillFlag::MultiPart);
    copy.flags.remove(SkillFlag::HaveMinion);
    new_env.limited_skills.insert(skill_uuid(&copy));
    let stored = env.main_skill.as_ref().and_then(|m| data_num(m, Key::StoredUses));
    match stored {
        Some(n) => copy.skill_data.insert(Key::MirageUses, DataValue::Number(n)),
        None => copy.skill_data.remove(&Key::MirageUses),
    };
    copy.skill_types.insert(SkillType::OtherThingUsesSkill);
    // PoB's skill config shares the skill's type table.
    copy.cfg.skill_types = Some(copy.skill_types);
    Some((new_env, copy))
}

/// Calculates the side environment with `copy` as its main skill. It isn't one of the
/// environment's skills, as in PoB.
fn run<'a>(new_env: &mut Env<'a>, copy: ActiveSkill<'a>, tables: &BTreeMap<String, Value>) {
    new_env.skill_actor_db = copy.actor_db.clone();
    new_env.main_skill = Some(copy);
    new_env.main_skill_index = None;
    crate::perform::perform(new_env, tables);
}

/// Mirage Archer and Sacred Wisps: mirages using the main skill alongside the player.
fn follower<'a>(
    env: &mut Env<'a>,
    source: &ActiveSkill<'a>,
    kind: Kind,
    tables: &BTreeMap<String, Value>,
) {
    let Some((mut new_env, mut copy)) = copy_env(env, source) else { return };
    let main_cfg = env.main_skill.as_ref().expect("a main skill").cfg.clone();
    let name = copy.effects[0].skill.name.clone();
    let (count, info, new_mods) = match kind {
        Kind::Archer => {
            let less_damage = skill_sum(env, &copy.mods, &copy.cfg, "MirageArcherLessDamage");
            let less_speed = skill_sum(env, &copy.mods, &copy.cfg, "MirageArcherLessAttackSpeed");
            let count = skill_sum(env, &copy.mods, &main_cfg, "MirageArcherMaxCount");
            let info = format!("{} Mirage Archers using {name}", lua_number(count));
            let mods = vec![
                plain("Damage", ModType::More, less_damage, "Mirage Archer"),
                plain("Speed", ModType::More, less_speed, "Mirage Archer"),
                plain("HasNoCost", ModType::Flag, true, "Used by mirage"),
            ];
            (count, info, mods)
        }
        _ => {
            let less_damage = skill_sum(env, &copy.mods, &main_cfg, "SacredWispsLessDamage");
            // The Summon Sacred Wisps skill gives the wisps' cast chance and count.
            let wisps =
                env.active_skills.iter().find(|s| s.effects[0].skill.name == "Summon Sacred Wisps");
            let (chance, max, summoned) = wisps.map_or((0.0, 0.0, 2.0), |s| {
                (
                    skill_sum(env, &s.mods, &main_cfg, "SacredWispsChance"),
                    skill_sum(env, &s.mods, &main_cfg, "SacredWispsMaxCount"),
                    2.0 + skill_sum(env, &s.mods, &s.cfg, "SacredWispsSummoned"),
                )
            });
            let info = format!(
                "{} Sacred Wisps using {name} ({} summoned per trigger)",
                lua_number(max),
                lua_number(summoned)
            );
            let mods = vec![
                plain("Damage", ModType::More, less_damage, "Used by Sacred Wisps"),
                plain("Speed", ModType::More, chance - 100.0, "Sacred Wisps cast chance"),
                plain("HasNoCost", ModType::Flag, true, "Used by Sacred Wisps"),
            ];
            (max, info, mods)
        }
    };
    copy.mods.add_list(new_mods);
    let skill_part_name = copy.skill_part_name.clone();
    run(&mut new_env, copy, tables);
    let main = env.main_skill.as_mut().expect("a main skill");
    if main.info_message.is_none() {
        main.info_message = Some(info);
    }
    let output = new_env.player.output;
    main.mirage = Some(Box::new(Mirage { name, count, skill_part_name, output }));
    main.flags.insert(match kind {
        Kind::Archer => SkillFlag::MirageArcher,
        _ => SkillFlag::Wisp,
    });
}

/// After a mirage's calculation replaced the main skill's: the copy becomes the main skill,
/// with the side calculation's outputs.
fn take_over<'a>(env: &mut Env<'a>, mut new_env: Env<'a>, info: String) {
    let mut main = new_env.main_skill.take().expect("the copy");
    main.info_message = Some(info);
    env.main_skill = Some(main);
    env.main_skill_index = None;
    env.player.output = std::mem::take(&mut new_env.player.output);
    env.player.hands = std::mem::take(&mut new_env.player.hands);
}

fn not_found(env: &mut Env<'_>, reason: &str) {
    if let Some(main) = env.main_skill.as_mut() {
        main.disable_reason = Some(reason.into());
        main.flags.insert(SkillFlag::Disable);
    }
}

/// Saviour's Reflection: mirage warriors using the player's best one-handed sword attack that
/// can crit.
fn saviour(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let main = env.main_skill.as_ref().expect("a main skill");
    let mut max = skill_sum(env, &main.mods, &main.cfg, "SaviourMirageWarriorMaxCount");
    let less_damage = skill_sum(env, &main.mods, &main.cfg, "SaviourMirageWarriorLessDamage");
    let main_index = env.main_skill_index;
    let sword = pob_types::ModFlags::Sword | pob_types::ModFlags::Weapon1H;
    let mut best: Option<(ActiveSkill<'_>, f64)> = None;
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        if used_by_mirage(skill)
            || Some(i) == main_index
            || !has_type(skill, SkillType::Attack)
            // PoB also names a skill type "Totem" here, which it doesn't define, so that part
            // of its check never holds (see docs/upstream-quirks.md, Q78).
            || has_type(skill, SkillType::SummonsTotem)
            || !skill.cfg.flags.contains(sword)
        {
            continue;
        }
        let uuid = skill_uuid(skill);
        if cached(env, &uuid).is_none() {
            build_active_skill(env, &uuid, &[]);
        }
        let Some(entry) = cached(env, &uuid) else { continue };
        if !entry.get("CritChance").is_some_and(|c| c > 0.0) {
            continue;
        }
        let dps = entry.get("TotalDPS").unwrap_or(0.0);
        if best.as_ref().is_none_or(|(_, b)| dps > *b)
            && let Some(skill) = entry.main_skill.clone()
        {
            best = Some((skill, dps));
        }
    }
    let Some((source, _)) = best else {
        not_found(env, "No Saviour active skill found");
        return;
    };
    let Some((mut new_env, mut copy)) = copy_env(env, &source) else { return };
    // Two of the same weapon (two Saviours) halve the warriors.
    let weapon = |slot: &str| env.gear.items.get(slot).map(|i| i.name.clone());
    if let (Some(a), Some(b)) = (weapon("Weapon 1"), weapon("Weapon 2"))
        && a == b
    {
        max /= 2.0;
    }
    copy.mods.add_list([
        plain("Damage", ModType::More, less_damage, "The Saviour"),
        plain("QuantityMultiplier", ModType::Base, max, "The Saviour Mirage Warriors"),
        plain("HasNoCost", ModType::Flag, true, "Used by mirage"),
    ]);
    let name = copy.effects[0].skill.name.clone();
    run(&mut new_env, copy, tables);
    take_over(env, new_env, format!("{} Mirage Warriors using {name}", lua_number(max)));
}

/// Tawhoa's Chosen: a mirage chieftain using the player's best melee or slam attack, at the
/// rate the chieftain's cooldown allows.
fn tawhoa(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let main_index = env.main_skill_index;
    let mut best: Option<(ActiveSkill<'_>, f64, Option<f64>)> = None;
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        let types = (has_type(skill, SkillType::Slam) || has_type(skill, SkillType::Melee))
            && has_type(skill, SkillType::Attack);
        // As above, PoB's "Totem" type doesn't exist (Q78).
        let excluded = has_type(skill, SkillType::Vaal) || has_type(skill, SkillType::SummonsTotem);
        if used_by_mirage(skill)
            || Some(i) == main_index
            || crate::triggers::is_triggered(skill)
            || skill.flags.contains(SkillFlag::Disable)
            || !types
            || excluded
        {
            continue;
        }
        let uuid = skill_uuid(skill);
        if needs_build(env, &uuid) {
            build_active_skill(env, &uuid, &[]);
        }
        let Some(entry) = cached(env, &uuid) else { continue };
        let dps = entry.get("TotalDPS").unwrap_or(0.0);
        if best.as_ref().is_none_or(|(_, b, _)| dps > *b)
            && let Some(skill) = entry.main_skill.clone()
        {
            best = Some((skill, dps, entry.get("Speed")));
        }
    }
    let Some((source, _, source_rate)) = best else {
        not_found(env, "No Tawhoa's Chosen active skill found");
        return;
    };
    let Some((mut new_env, mut copy)) = copy_env(env, &source) else { return };
    let main = env.main_skill.as_ref().expect("a main skill");
    let tick_rate = crate::tools::misc(tables, "ServerTickRate");
    let icdr = skill_mod(env, &copy, "CooldownRecovery");
    let ticks = |cd: f64| (cd / icdr * tick_rate).ceil() / tick_rate;
    let triggered_cd = data_num(&copy, Key::Cooldown).unwrap_or(0.0);
    let trigger_cd = data_num(main, Key::Cooldown).unwrap_or(0.0);
    let action_cooldown = ticks(triggered_cd).max(ticks(trigger_cd));
    let rate_cap = if action_cooldown != 0.0 { 1.0 / action_cooldown } else { f64::INFINITY };
    let source_rate = source_rate.unwrap_or(0.0);
    let rate = if source_rate != 0.0 {
        let uuid = skill_uuid(main);
        crate::triggers::lone_skill_rate(&uuid, triggered_cd, icdr, source_rate, trigger_cd, tables)
    } else {
        0.0
    };
    let more_damage = skill_sum(env, &main.mods, &main.cfg, "ChieftainMirageChieftainMoreDamage");
    copy.skill_data.insert(Key::TriggerRate, DataValue::Number(rate));
    copy.skill_data.insert(Key::Triggered, DataValue::Bool(true));
    copy.flags.insert(SkillFlag::Triggered);
    copy.mods.add_list([
        plain("HasNoCost", ModType::Flag, true, "Used by Tawhoa's Chosen"),
        plain("Damage", ModType::More, more_damage, "Tawhoa's Chosen"),
    ]);
    let name = copy.effects[0].skill.name.clone();
    run(&mut new_env, copy, tables);
    take_over(env, new_env, format!("Tawhoa's Chosen using {name}"));
    env.player.set("Speed", rate);
    env.player.set("TriggerRateCap", rate_cap);
    env.player.set("EffectiveSourceRate", source_rate);
    env.player.set("SkillTriggerRate", rate);
}

/// General's Cry: the mirage warriors use the main skill itself, so it gets their modifiers.
fn generals_cry(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let Some(main) = env.main_skill.as_ref() else { return };
    let uuid = skill_uuid(main);
    // Stops the calculation of the skill below from starting another.
    if env.limited_skills.contains(&uuid) {
        return;
    }
    let main_slot = main.group.as_ref().and_then(|g| g.slot.clone());
    edit_main(env, |m| {
        m.skill_types.insert(SkillType::Triggered);
        m.skill_types.insert(SkillType::OtherThingUsesSkill);
        m.cfg.skill_types = Some(m.skill_types);
        m.cfg.skill_cond.insert(Var::new("usedByMirage"), true);
    });
    if needs_build(env, &uuid) {
        build_active_skill(env, &uuid, std::slice::from_ref(&uuid));
    }
    let cached_time = cached(env, &uuid).and_then(|e| e.get("HitTime").or_else(|| e.get("Time")));
    // The General's Cry skill in the same slot.
    let Some(cry) = env.active_skills.iter().find(|s| {
        s.effects[0].skill.name == "General's Cry"
            && s.group.as_ref().and_then(|g| g.slot.clone()) == main_slot
    }) else {
        return;
    };
    let mut cooldown = crate::offence::skill_cooldown_of(env, cry, tables);
    let mut new_mods = Vec::new();
    let mut max = 0.0;
    let actor = CalcActor::for_env(env);
    let q = query(env, &cry.mods, &actor);
    for row in
        q.tabulate(Some(ModType::Base), Some(&cry.cfg), &names(&["GeneralsCryDoubleMaxCount"]))
    {
        new_mods.push(renamed(row.m, "QuantityMultiplier"));
        if let ModValue::Number(n) = row.m.value {
            max += n;
        }
    }
    let main = env.main_skill.as_ref().expect("checked above");
    let channel = has_type(main, SkillType::Channel);
    let spawn_time = crate::tools::round_dec(0.3 + 0.2 * max + if channel { 1.0 } else { 0.0 }, 2);
    if let Some(time) = cached_time {
        cooldown = cooldown.max(time);
    }
    new_mods.push(plain(
        "DPS",
        ModType::More,
        (1.0 / cooldown - 1.0) * 100.0,
        "General's Cry Cooldown",
    ));
    new_mods.push(plain("HasNoCost", ModType::Flag, true, "Used by mirage"));
    // Supported attacks count as exerted.
    let q = query(env, &main.mods, &actor);
    let exert = [
        (ModType::Inc, "ExertIncrease", "Damage"),
        (ModType::More, "ExertIncrease", "Damage"),
        (ModType::More, "ExertAttackIncrease", "Damage"),
        (ModType::More, "OverexertionExertAverageIncrease", "Damage"),
        (ModType::Base, "ExertDoubleDamageChance", "DoubleDamageChance"),
    ];
    for (ty, from, to) in exert {
        let rows: Vec<Mod> = q
            .tabulate(Some(ty), Some(&main.cfg), &names(&[from]))
            .iter()
            .map(|r| renamed(r.m, to))
            .collect();
        new_mods.extend(rows);
    }
    let name = main.effects[0].skill.name.clone();
    let info = format!("{} GC Mirages using {name}", lua_number(max));
    let info2 =
        format!("{}s for {} Mirages to finish Attacking", lua_number(spawn_time), lua_number(max));
    edit_main(env, |m| {
        if !channel {
            m.skill_data.insert(Key::HitTimeOverride, DataValue::Number(1.0));
        }
        m.mods.add_list(new_mods.iter().cloned());
        m.info_message = Some(info.clone());
        m.info_message2 = Some(info2.clone());
    });
}

/// A copy of a mod under another name, with its type, value, source and flags but no tags
/// (PoB's `NewMod(name, mod.type, mod.value, mod.source, mod.flags, mod.keywordFlags)`).
fn renamed(m: &Mod, name: &str) -> Mod {
    let mut out = Mod::new(ModName::new(name), m.ty.unwrap_or(ModType::Base), m.value.clone())
        .with_flags(m.flags)
        .with_keyword_flags(m.keyword_flags);
    out.source = m.source.clone();
    out
}

/// Changes the main skill and its entry among the skills (one table in PoB).
fn edit_main(env: &mut Env<'_>, f: impl Fn(&mut ActiveSkill<'_>)) {
    if let Some(m) = env.main_skill.as_mut() {
        f(m);
    }
    if let Some(m) = env.main_skill_index.and_then(|i| env.active_skills.get_mut(i)) {
        f(m);
    }
}
