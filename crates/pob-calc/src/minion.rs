//! The main skill's minion (Path of Building's `env.minion`).
//!
//! PoB sets a minion up at the start of `calcs.perform`: its skills from the monster data
//! (`calcs.createMinionSkills`, supported by the summoning skill's supports) and its mod database
//! (`initMinionModDB`: base life and defences from the monster tables, monster constants, the
//! monster's mods, items it uses). Then `perform` calculates it next to the player with the same
//! functions. The other skills that summon minions get their minions' skills too (for their
//! buffs and auras), but no mod database.
//!
//! Our calculation code reads the player as `env.player`. To calculate the minion with it,
//! [`with_minion`] puts the minion into the player's place for a while (its weapons, items and,
//! when asked, its skills too) and keeps the player as its parent (`env.parent`, which mods with
//! `actor = "parent"` read), then swaps everything back. A hostile minion fights for the enemy:
//! the enemy is its parent and the player takes the enemy's place.

use std::collections::BTreeMap;
use std::rc::Rc;

use pob_build::model::ConfigValue;
use pob_data::raw::{RawModOrGroup, RawMonster};
use pob_mods::{DataValue, ListValue, Mod, ModDb, ModQuery, ModStorage, ModValue, Tag};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType, SkillDataKey as Key, SkillFlag, Var};
use serde_json::{Value, json};

use crate::active_skill::{
    ActiveSkill, SkillActor, SkillContext, SkillEffect, build_active_skill_mod_list,
    create_minion_skill,
};
use crate::env::{Actor, Env};
use pob_items::ParsedItem;

/// The main skill's minion while it is set aside (outside [`with_minion`]).
#[derive(Debug, Clone)]
pub struct Minion<'a> {
    /// Its mod database and outputs (PoB's `minion.modDB` and `output.Minion`).
    pub actor: Actor,
    pub ty: String,
    pub level: f64,
    pub hostile: bool,
    pub data: &'a RawMonster,
    /// Its skills (PoB's `minion.activeSkillList`), and which is its main skill.
    pub skills: Vec<ActiveSkill<'a>>,
    pub main_skill_index: Option<usize>,
    /// Its main skill as offence calculates it (a copy, like the player's `main_skill`).
    pub main_skill: Option<ActiveSkill<'a>>,
    /// Its weapons.
    pub weapons: SkillActor,
    /// Its items (PoB's `minion.itemList`): none unless it uses some of the player's. The rest
    /// of the player's item setup (`env.itemModDB`, the flasks) is the environment's and stays.
    pub items: Rc<crate::items::ItemList>,
}

/// A mod with `Base` as source.
fn base(name: &str, ty: ModType, value: impl Into<ModValue>) -> Mod {
    Mod::new(ModName::new(name), ty, value).with_source("Base")
}

fn tag(v: Value) -> Tag {
    serde_json::from_value(v).expect("a valid tag")
}

/// The number in a level table of `misc.json` (1-based levels).
fn level_table(tables: &BTreeMap<String, Value>, table: &str, level: f64) -> f64 {
    tables["misc.json"][table][(level as usize).saturating_sub(1)].as_f64().unwrap_or(0.0)
}

/// The start of `perform` for the main skill's minion: its skills, main skill and mod
/// database. Does nothing when the main skill has no minion.
pub(crate) fn setup_minion<'a>(env: &mut Env<'a>, tables: &BTreeMap<String, Value>) {
    let Some(main) = env.main_skill.as_ref() else { return };
    let Some(spec) = main.minion.clone() else { return };
    let Some(data) = env.monsters.and_then(|m| m.get(&spec.ty)) else { return };
    let Some((skills, weapons)) = create_minion_skills(env, main, tables) else { return };
    let main_skill_index = minion_main_index(main, &skills);
    // The summoning skill's part is its minion's main skill (PoB's `skillPartName`).
    let part = main_skill_index.map(|i| skills[i].effects[0].skill.name.clone());
    if let Some(m) = env.main_skill_index.and_then(|i| env.active_skills.get_mut(i)) {
        m.skill_part_name.clone_from(&part);
    }
    let main = env.main_skill.as_mut().expect("checked above");
    main.skill_part_name = part;
    let main = env.main_skill.as_ref().expect("checked above");
    let mut minion = Minion {
        actor: Actor { level: spec.level as u32, ..Actor::default() },
        ty: spec.ty.clone(),
        level: spec.level,
        hostile: spec.hostile,
        data,
        main_skill: main_skill_index.map(|i| skills[i].clone()),
        skills,
        main_skill_index,
        weapons,
        items: Rc::default(),
    };
    init_minion_mod_db(env, main, &mut minion, &spec, tables);
    env.minion = Some(minion);
}

/// A minion of another skill set up for its life alone (PoB's `initMinionModDB` in the ally
/// life step): its mod database, with the skill's `MinionModifier`s (the player as parent), the
/// buffs' (`buffs`, each list alone) and the minion buffs (`minion_buffs`), and the keystones
/// its mods name. Its skills and weapons aren't needed.
pub(crate) fn life_pool_minion<'a>(
    env: &Env<'a>,
    index: usize,
    buffs: &[pob_mods::ModList],
    minion_buffs: &[Vec<Mod>],
    tables: &BTreeMap<String, Value>,
) -> Option<Minion<'a>> {
    let summon = &env.active_skills[index];
    let spec = summon.minion.clone()?;
    let data = env.monsters?.get(&spec.ty)?;
    let mut minion = Minion {
        actor: Actor { level: spec.level as u32, ..Actor::default() },
        ty: spec.ty.clone(),
        level: spec.level,
        hostile: spec.hostile,
        data,
        main_skill: None,
        skills: Vec::new(),
        main_skill_index: None,
        weapons: SkillActor::default(),
        items: Rc::default(),
    };
    init_minion_mod_db(env, summon, &mut minion, &spec, tables);
    let matching = |list: &pob_mods::ModList, with_player: bool| -> Vec<Mod> {
        let query = if with_player {
            ModQuery::new(list).with_parent(&env.player.mod_db)
        } else {
            ModQuery::new(list)
        };
        minion_modifiers(&query, &summon.cfg, &minion.ty)
    };
    let mut mods = matching(&summon.mods, true);
    for list in buffs {
        mods.extend(matching(list, false));
    }
    let db = &mut minion.actor.mod_db;
    db.add_list(mods);
    for list in minion_buffs {
        db.add_list(list.iter().cloned());
    }
    let names: Vec<String> = ModQuery::new(&*db)
        .list(None, &[ModName::new("Keystone")])
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::Str(name) => Some(name),
                _ => None,
            },
            _ => None,
        })
        .collect();
    for name in names {
        if let Some(keystone) = env.keystones.get(&name) {
            db.add_list(keystone.iter().cloned());
        }
    }
    Some(minion)
}

/// The minion skills of the other skills that summon minions (PoB builds them for every such
/// skill at the start of `perform`): their buffs, auras and curses still apply. Those minions
/// have empty mod databases.
pub(crate) fn other_minion_skills(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        if Some(i) == env.main_skill_index || skill.minion.is_none() {
            continue;
        }
        if let Some((skills, _)) = create_minion_skills(env, skill, tables) {
            let part =
                minion_main_index(skill, &skills).map(|m| skills[m].effects[0].skill.name.clone());
            env.active_skills[i].skill_part_name = part;
            env.active_skills[i].minion_skills = skills;
        }
    }
}

/// Which of its minion's skills a summoning skill uses as the minion's main one (PoB's
/// `skillMinionSkill`, kept between 1 and the number of skills).
fn minion_main_index(summon: &ActiveSkill<'_>, skills: &[ActiveSkill<'_>]) -> Option<usize> {
    let pick = summon.effects[0].skill_minion_skill.unwrap_or(1.0) as usize;
    (!skills.is_empty()).then(|| pick.clamp(1, skills.len()) - 1)
}

/// PoB's `calcs.createMinionSkills`: the skills of the minion `summon` summons, and the
/// minion's weapons.
fn create_minion_skills<'a>(
    env: &Env<'a>,
    summon: &ActiveSkill<'a>,
    tables: &BTreeMap<String, Value>,
) -> Option<(Vec<ActiveSkill<'a>>, SkillActor)> {
    let main = summon;
    let spec = main.minion.as_ref()?;
    let (Some(monsters), Some(skill_data)) = (env.monsters, env.skill_data) else { return None };
    let data = monsters.get(&spec.ty)?;
    let weapons = SkillActor {
        weapon_data1: spec.weapon_data1.clone(),
        weapon_data2: spec.weapon_data2.clone(),
        weapon1_type: spec.weapon_data1.ty.clone(),
        weapon2_type: spec.weapon_data2.ty.clone(),
        minion_level: Some(spec.level as u32),
        minion_damage_fixup: data.damage_fixup,
        ..SkillActor::default()
    };
    // The minion's skills: the monster's, plus `ExtraMinionSkill`s, or Default Attack.
    let mut ids: Vec<String> =
        data.skill_list.iter().filter(|id| skill_data.skills.contains_key(*id)).cloned().collect();
    let extra = ModQuery::new(&main.mods)
        .with_parent(&env.player.mod_db)
        .list(Some(&main.cfg), &[ModName::new("ExtraMinionSkill")]);
    for value in extra {
        if let ModValue::List(list) = value
            && let ListValue::Skill(grant) = *list
            && let Some(id) = grant.skill_id
        {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        ids.push("Melee".into());
    }
    let spectre = main.flags.contains(SkillFlag::Spectre);
    let effectiveness = match main.skill_data.get(&Key::MinionDamageEffectiveness) {
        Some(DataValue::Number(n)) => *n,
        _ => 0.0,
    };
    let empty_db = ModDb::new();
    let distance = |k: &str| match env.config_input.get(k).or(env.config_placeholder.get(k)) {
        Some(ConfigValue::Number(n)) => Some(*n),
        _ => None,
    };
    let sctx = SkillContext {
        // PoB builds the minion's skills before its mod database is filled.
        mod_db: &empty_db,
        player_db: &env.player.mod_db,
        enemy_db: &env.enemy.mod_db,
        enemy_level: env.enemy_level,
        mode_buffs: env.mode_buffs,
        mode_combat: env.mode_combat,
        mode_effective: env.mode_effective,
        melee_distance: distance("meleeDistance"),
        projectile_distance: distance("projectileDistance"),
        character_level: env.player.level,
        shared_stat_map: env.shared_stat_map.expect("set by setup"),
        game_constants: &tables["misc.json"]["gameConstants"],
        minions: monsters,
        spectres: &[],
        misc: &tables["misc.json"],
        iron_mass: env.gear.iron_mass_mods.is_some(),
        // Minion skills don't summon minions of their own.
        items: None,
        equipped: None,
    };
    let mut skills = Vec::new();
    for id in &ids {
        let Some(raw) = skill_data.skills.get(id) else { continue };
        // The highest level the minion's level allows.
        let mut level = 1;
        if raw.levels.len() > 1 {
            for l in &raw.levels {
                if l.level_requirement.is_some_and(|r| f64::from(r) > spec.level) {
                    break;
                }
                level = l.level;
            }
        }
        let effect = SkillEffect::new(id, raw, level, 0.0);
        let mut skill = create_minion_skill(effect, &weapons, main);
        build_active_skill_mod_list(&sctx, &weapons, &mut skill);
        skill.flags.extend([SkillFlag::Minion, SkillFlag::MinionSkill, SkillFlag::HaveMinion]);
        if spectre {
            skill.flags.insert(SkillFlag::Spectre);
        }
        skill
            .skill_data
            .insert(Key::DamageEffectiveness, DataValue::Number(1.0 + effectiveness / 100.0));
        skills.push(skill);
    }
    Some((skills, weapons))
}

/// PoB's `initMinionModDB`: the minion's base mods.
fn init_minion_mod_db(
    env: &Env<'_>,
    summon: &ActiveSkill<'_>,
    minion: &mut Minion<'_>,
    spec: &crate::active_skill::SkillMinion,
    tables: &BTreeMap<String, Value>,
) {
    let data = minion.data;
    let level = minion.level;
    let mut db = ModDb::new();
    db.multipliers.insert(Var::new("Level"), level);
    crate::setup::init_mod_db(env, &mut db, &crate::setup::Constants::new(tables));
    let map_life = || {
        tables["misc.json"]["mapLevelLifeMult"]
            .get(env.enemy_level.to_string())
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
    };
    let mut life = level_table(tables, spec.life_table, level) * data.life.unwrap_or(0.0);
    if minion.hostile {
        life *= map_life();
    }
    db.add_mod(base("Life", ModType::Base, life.floor()));
    if let Some(es) = data.energy_shield {
        let es_table = if minion.hostile || spec.is_spectre {
            spec.life_table
        } else {
            "monsterAllyLifeTable"
        };
        let ratio =
            tables["misc.json"]["gameConstants"]["EnergyShieldRatioOfLife"].as_f64().unwrap_or(0.0);
        let mut value = (level_table(tables, es_table, level) * data.life.unwrap_or(0.0)).floor()
            * (es * ratio / 100.0);
        if minion.hostile {
            value *= map_life();
        }
        db.add_mod(base("EnergyShield", ModType::Base, value.floor()));
    }
    let round = |x: f64| (x + 0.5).floor();
    let armour = level_table(tables, "monsterArmourTable", level) * data.armour.unwrap_or(1.0);
    db.add_mod(base("Armour", ModType::Base, round(armour)));
    let evasion = level_table(tables, "monsterEvasionTable", level) * data.evasion.unwrap_or(1.0);
    db.add_mod(base("Evasion", ModType::Base, round(evasion)));
    let player = crate::tools::Q::player(env);
    if player.flag("MinionAccuracyEqualsAccuracy") {
        // PoB's `calcLib.val(modDB, name)`.
        let val = |name: &str| {
            let b = player.sum(ModType::Base, &[name]);
            if b == 0.0 {
                0.0
            } else {
                b * (1.0 + player.sum(ModType::Inc, &[name]) / 100.0) * player.more(name)
            }
        };
        let per_dex = player.override_number("DexAccBonusOverride").unwrap_or_else(|| {
            tables["data_misc.json"]["AccuracyPerDexBase"].as_f64().unwrap_or(0.0)
        });
        let accuracy = val("Accuracy") + val("Dex") * per_dex;
        db.add_mod(
            Mod::new(ModName::new("Accuracy"), ModType::Base, accuracy).with_source("Player"),
        );
    } else {
        db.add_mod(
            Mod::new(ModName::new("CannotBeEvaded"), ModType::Flag, true)
                .with_source("Minion Attacks always hit"),
        );
    }
    let constant = |key: &str| tables["misc.json"]["monsterConstants"][key].as_f64().unwrap_or(0.0);
    let mult = |var: &str| tag(json!({ "type": "Multiplier", "var": var }));
    db.add_mod(base(
        "CritMultiplier",
        ModType::Base,
        constant("base_critical_strike_multiplier") - 100.0,
    ));
    db.add_mod(
        base("DotMultiplier", ModType::Base, constant("critical_ailment_dot_multiplier_+"))
            .with_tag(tag(json!({ "type": "Condition", "var": "CriticalStrike" }))),
    );
    for (name, resist) in [
        ("FireResist", data.fire_resist),
        ("ColdResist", data.cold_resist),
        ("LightningResist", data.lightning_resist),
        ("ChaosResist", data.chaos_resist),
    ] {
        db.add_mod(base(name, ModType::Base, resist.unwrap_or(0.0)));
    }
    db.add_mod(
        base("CritChance", ModType::Inc, constant("critical_strike_chance_+%_per_power_charge"))
            .with_tag(mult("PowerCharge")),
    );
    db.add_mod(
        base("Speed", ModType::Inc, constant("base_attack_speed_+%_per_frenzy_charge"))
            .with_flags(ModFlags::Attack)
            .with_tag(mult("FrenzyCharge")),
    );
    db.add_mod(
        base("Speed", ModType::Inc, constant("base_cast_speed_+%_per_frenzy_charge"))
            .with_flags(ModFlags::Cast)
            .with_tag(mult("FrenzyCharge")),
    );
    db.add_mod(
        base(
            "Damage",
            ModType::More,
            constant("object_inherent_damage_+%_final_per_frenzy_charge"),
        )
        .with_tag(mult("FrenzyCharge")),
    );
    db.add_mod(
        base(
            "PhysicalDamageReduction",
            ModType::Base,
            constant("physical_damage_reduction_%_per_endurance_charge"),
        )
        .with_tag(mult("EnduranceCharge")),
    );
    db.add_mod(
        base(
            "ElementalDamageReduction",
            ModType::Base,
            constant("elemental_damage_reduction_%_per_endurance_charge_if_player_minion"),
        )
        .with_tag(mult("EnduranceCharge")),
    );
    db.add_mod(base("ProjectileCount", ModType::Base, 1.0));
    db.add_mod(base("MaximumFortification", ModType::Base, constant("base_max_fortification")));
    db.add_mod(
        base("Damage", ModType::More, 200.0)
            .with_keyword_flags(KeywordFlags::Bleed)
            .with_tag(tag(json!({ "type": "ActorCondition", "actor": "enemy", "var": "Moving" }))),
    );
    // The monster's own mods (source `Minion:<name>`, as PoB's data loading sets it).
    for raw in &data.mod_list {
        let mods: Vec<&pob_data::raw::RawMod> = match raw {
            RawModOrGroup::Mod(m) => vec![m],
            RawModOrGroup::Group(g) => g.mods.iter().collect(),
        };
        for m in mods {
            let mut v = serde_json::to_value(m).unwrap_or(Value::Null);
            if let Some(o) = v.as_object_mut() {
                o.retain(|_, x| !x.is_null());
                o.insert("source".into(), json!(format!("Minion:{}", data.name)));
            }
            if let Ok(m) = serde_json::from_value::<Mod>(v) {
                db.add_mod(m);
            }
        }
    }
    let main = summon;
    db.add_list(main.extra_skill_mods.iter().cloned());
    if let Some(aegis) = &env.gear.aegis_mods {
        if let Some(item) = &env.gear.aegis_item {
            Rc::make_mut(&mut minion.items).insert("Weapon 3".into(), item.clone());
        }
        db.add_list(aegis.iter().cloned());
    }
    if let Some(iron_mass) = &env.gear.iron_mass_mods
        && minion.ty == "RaisedSkeleton"
    {
        db.add_list(iron_mass.iter().cloned());
    }
    // Minions that use the player's bow and quiver (Mirror Arrow, Blink Arrow) or main hand
    // weapon get those items' mods.
    let skill_flag =
        |k: Key| !matches!(main.skill_data.get(&k), None | Some(DataValue::Bool(false)));
    let items = &env.gear.items;
    if skill_flag(Key::MinionUseBowAndQuiver) {
        if env.weapons.weapon_data1.ty.as_deref() == Some("Bow")
            && let Some(bow) = items.get("Weapon 1")
        {
            db.add_list(crate::items::src_list(bow, Some(1)));
        }
        if let Some(quiver) = items.get("Weapon 2")
            && crate::items::item_type(quiver) == "Quiver"
        {
            let scale = player.sum(ModType::Base, &["WidowHailMultiplier"]).max(1.0);
            db.scale_add_list(crate::items::src_list(quiver, None), scale, false);
        }
        if player.flag("BlinkAndMirrorUseGloves")
            && let Some(gloves) = items.get("Gloves")
        {
            db.add_list(crate::items::src_list(gloves, None));
        }
    }
    if skill_flag(Key::MinionUseMainHandWeapon)
        && let Some(weapon) = items.get("Weapon 1")
    {
        db.add_list(crate::items::src_list(weapon, Some(1)));
    }
    for (name, item, mods) in minion_items(spec, items) {
        db.add_list(mods);
        Rc::make_mut(&mut minion.items).insert(name, item.clone());
    }
    minion.actor.items = Some(Rc::clone(&minion.items));
    let strength = player.sum(ModType::Base, &["StrengthAddedToMinions"]);
    if strength > 0.0 {
        let s = player.sum(ModType::Base, &["Str"]);
        let s = if s == 0.0 {
            0.0
        } else {
            s * (1.0 + player.sum(ModType::Inc, &["Str"]) / 100.0) * player.more("Str")
        };
        db.add_mod(
            Mod::new(ModName::new("Str"), ModType::Base, round(s * strength / 100.0))
                .with_source("Player"),
        );
    }
    minion.actor.mod_db = db;
}

/// PoB's `addMinionItems`: the items of the slots a minion uses, from its own item set or the
/// player's `items`, each with its slot name and its mods.
fn minion_items<'i>(
    spec: &'i crate::active_skill::SkillMinion,
    items: &'i BTreeMap<String, ParsedItem>,
) -> Vec<(String, &'i ParsedItem, Vec<Mod>)> {
    let mut out = Vec::new();
    for slot in &spec.uses {
        let found = match &spec.set_items {
            Some(set_items) => set_items
                .get_key_value(slot)
                .or_else(|| set_items.get_key_value(&format!("{slot} Swap"))),
            None => items.get_key_value(slot),
        };
        if let Some((name, item)) = found {
            let mods = crate::items::src_list(item, crate::items::slot_num(slot));
            out.push((name.clone(), item, mods));
        }
    }
    out
}

/// Finds PoB's active Guardian: the Animated Guardian of the first skill that summons one and
/// isn't disabled, or the main skill's. When it isn't the main skill's minion, its mods are its
/// items' (PoB gives it an empty mod database, then `addMinionItems`).
pub(crate) fn find_guardian(env: &mut Env<'_>) {
    let mut found: Option<usize> = None;
    for (i, skill) in env.active_skills.iter().enumerate() {
        let guardian = skill.minion.as_ref().is_some_and(|m| m.ty == "AnimatedArmour")
            && !skill.flags.contains(SkillFlag::Disable);
        if guardian && (found.is_none() || Some(i) == env.main_skill_index) {
            found = Some(i);
        }
    }
    env.guardian_db = None;
    env.guardian_is_minion = false;
    let Some(i) = found else { return };
    if Some(i) == env.main_skill_index && env.minion.is_some() {
        env.guardian_is_minion = true;
        return;
    }
    let Some(spec) = &env.active_skills[i].minion else { return };
    let mut db = ModDb::new();
    for (_, _, mods) in minion_items(spec, &env.gear.items) {
        db.add_list(mods);
    }
    env.guardian_db = Some(db);
}

/// The Guardian's mods: the main skill's minion's when it is the Guardian.
pub(crate) fn guardian_db<'e>(env: &'e Env<'_>) -> Option<&'e ModDb> {
    if env.guardian_is_minion {
        env.minion.as_ref().map(|m| &m.actor.mod_db)
    } else {
        env.guardian_db.as_ref()
    }
}

/// PoB's `addMinionModifiers`: the `MinionModifier` mods of a list (for this minion's type, or
/// any) added to the minion. With `with_player`, the list's parent is the player's mods (a
/// skill's mod list); a buff's list is read alone.
pub(crate) fn add_minion_modifiers(
    env: &mut Env<'_>,
    list: &pob_mods::ModList,
    cfg: &pob_mods::ModCfg,
    with_player: bool,
) {
    let Some(minion) = env.minion.as_ref() else { return };
    let query = if with_player {
        ModQuery::new(list).with_parent(&env.player.mod_db)
    } else {
        ModQuery::new(list)
    };
    let mods = minion_modifiers(&query, cfg, &minion.ty);
    if let Some(minion) = env.minion.as_mut() {
        minion.actor.mod_db.add_list(mods);
    }
}

/// The `MinionModifier` mods a query lists for a minion of type `ty` (or for any minion).
fn minion_modifiers(query: &ModQuery<'_>, cfg: &pob_mods::ModCfg, ty: &str) -> Vec<Mod> {
    query
        .list(Some(cfg), &[ModName::new("MinionModifier")])
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::Mod(p) if p.minion_type.as_ref().is_none_or(|t| t == ty) => {
                    Some(*p.inner)
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Runs `f` with the minion in the player's place: `env.player` is the minion and
/// `env.parent` the player, with the minion's weapons and items, and, with `skills`, its skills
/// and main skill too. Returns `None` (without running `f`) when there is no minion.
pub(crate) fn with_minion<'a, R>(
    env: &mut Env<'a>,
    skills: bool,
    f: impl FnOnce(&mut Env<'a>) -> R,
) -> Option<R> {
    let mut minion = env.minion.take()?;
    let hostile = minion.hostile;
    // `std::mem::take` moves a value out and leaves its default.
    let player = std::mem::replace(&mut env.player, std::mem::take(&mut minion.actor));
    if hostile {
        // A hostile minion fights for the enemy (PoB's `minion.parent = env.enemy`,
        // `minion.enemy = env.player`): the player takes the enemy's place, the enemy the
        // parent's.
        let enemy = std::mem::replace(&mut env.enemy, player);
        env.parent = Some(Box::new(enemy));
    } else {
        env.parent = Some(Box::new(player));
    }
    swap_parts(env, &mut minion, skills);
    // After the swap the minion holds the player's weapons. A hostile minion's parent is the
    // enemy, which has none.
    env.parent_weapon1 = (!hostile).then(|| minion.weapons.weapon_data1.clone());
    let result = f(env);
    env.parent_weapon1 = None;
    swap_parts(env, &mut minion, skills);
    let parent = *env.parent.take().expect("set above");
    let player = if hostile { std::mem::replace(&mut env.enemy, parent) } else { parent };
    minion.actor = std::mem::replace(&mut env.player, player);
    env.minion = Some(minion);
    Some(result)
}

/// Swaps the minion's weapons, items and (with `skills`) skills with the player's; doing it
/// twice puts everything back.
fn swap_parts<'a>(env: &mut Env<'a>, minion: &mut Minion<'a>, skills: bool) {
    // `std::mem::swap` exchanges two values in place.
    std::mem::swap(&mut env.weapons, &mut minion.weapons);
    std::mem::swap(&mut env.gear.items, &mut minion.items);
    if skills {
        std::mem::swap(&mut env.active_skills, &mut minion.skills);
        std::mem::swap(&mut env.main_skill, &mut minion.main_skill);
        std::mem::swap(&mut env.main_skill_index, &mut minion.main_skill_index);
    }
}
