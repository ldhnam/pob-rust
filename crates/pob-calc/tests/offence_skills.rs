//! The offence code checked against Path of Building for every active skill.
//!
//! The fixture `tests/fixtures/offence_skills.json.gz` makes each active skill (level 20, no
//! supports) the main skill of a new build, runs PoB's full calculation, and keeps the outputs
//! of the offence code ported so far. Here each skill is built the same way and calculated, and
//! every one of those outputs must match: present in both or in neither, with equal values.
//! Regenerate it with `cargo run -p pob-export -- export --only offence_skills`.
//!
//! Some skills differ for reasons outside the offence code ported so far. The fixture marks them,
//! and their differences are counted by reason instead of failing the test:
//! - skill functions written in Lua (`initialFunc` and others), not run yet;
//! - trigger rates and hit times set by PoB's `calcs.triggers`, not ported yet;
//! - buffs, auras and curses, which apply in `perform` (not ported yet);
//! - minions, whose auras reach the player (e.g. Summon Elemental Relic's Anger).

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{ConfigValue, LoadContext, load_build};
use pob_calc::active_skill::{
    SkillContext, SkillEffect, build_active_skill_mod_list, create_active_skill,
};
use pob_calc::env::OutputValue;
use pob_calc::{init_env, perform};
use serde_json::Value;

/// Why a skill may differ for now, from the fixture's markers, or `None` when it must match.
fn known_gap(pob: &Value) -> Option<&'static str> {
    if pob["funcs"].as_array().is_some_and(|f| !f.is_empty()) {
        Some("Lua skill functions")
    } else if pob["triggers"].as_bool() == Some(true) {
        Some("calcs.triggers")
    } else if pob["buffs"].as_bool() == Some(true) {
        Some("buffs, auras and curses in perform")
    } else if pob["minion"].as_bool() == Some(true) {
        Some("minions and their auras")
    } else {
        None
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Numbers equal at 14 significant digits (and -0 equal to 0).
fn same_number(a: f64, b: f64) -> bool {
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

/// Calculates a new build whose main skill is `id` (level 20, no supports), with extra
/// player mods, the way the fixture does.
fn calc_skill<'g>(
    game: &'g pob_data::GameData,
    ctx: &'g LoadContext<'g>,
    build: &pob_build::model::Build,
    skill_data: &'g pob_skills::SkillData,
    id: &str,
    player_mods: &[pob_mods::Mod],
) -> pob_calc::Env<'g> {
    let set = &build.config.sets[&build.config.active_config_set];
    let distance = |k: &str| match set.input.get(k).or_else(|| set.placeholder.get(k)) {
        Some(ConfigValue::Number(n)) => Some(*n),
        _ => None,
    };
    let mut env = init_env(build, ctx);
    for m in player_mods {
        pob_mods::ModStorage::add_mod(&mut env.player.mod_db, m.clone());
    }
    let skill = {
        let sctx = SkillContext {
            mod_db: &env.player.mod_db,
            enemy_db: &env.enemy.mod_db,
            enemy_level: env.enemy_level,
            mode_buffs: env.mode_buffs,
            mode_combat: env.mode_combat,
            mode_effective: env.mode_effective,
            melee_distance: distance("meleeDistance"),
            projectile_distance: distance("projectileDistance"),
            character_level: build.level,
            shared_stat_map: &game.skill_stat_map,
            game_constants: &game.tables["misc.json"]["gameConstants"],
            minions: &game.minions,
            spectres: &build.spectres,
        };
        let effect = SkillEffect {
            has_gem: game.gems.values().any(|g| g.granted_effect_id == id),
            src_level: Some(20),
            src_quality: Some(0.0),
            ..SkillEffect::new(id, &skill_data.skills[id], 20, 0.0)
        };
        let mut skill = create_active_skill(effect, &[]);
        build_active_skill_mod_list(&sctx, &env.weapons, &mut skill);
        skill
    };
    // Like the exporter: the skill is the main skill and the only active skill.
    env.active_skills = vec![skill.clone()];
    env.main_skill_index = Some(0);
    env.main_skill = Some(skill);
    perform(&mut env, &game.tables);
    env
}

#[test]
fn offence_matches_pob_for_every_skill() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/offence_skills.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let build = load_build("<PathOfBuilding><Build/></PathOfBuilding>", &ctx).unwrap();
    let skill_data = pob_skills::SkillData::from_game_data(&game);
    let skills = fixture["skills"].as_array().unwrap();
    // Every output key the fixture records for some skill.
    let mut keys: Vec<String> = skills
        .iter()
        .filter_map(|s| s["output"].as_object())
        .flat_map(|o| o.keys().cloned())
        .collect();
    keys.sort();
    keys.dedup();

    let mut checked = 0;
    let mut failures = Vec::new();
    // Differences with a known reason: reason → skill lines.
    let mut gaps: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    for pob in skills {
        if pob.get("error").is_some() {
            continue;
        }
        let id = pob["id"].as_str().unwrap();
        let env = calc_skill(&game, &ctx, &build, &skill_data, id, &[]);

        let mut diffs = Vec::new();
        for key in &keys {
            // "MainHand.<key>" and "OffHand.<key>" are an attack's per-hand values.
            let ours = match key.split_once('.') {
                Some(("MainHand", k)) => env.player.hands[0].get(k),
                Some(("OffHand", k)) => env.player.hands[1].get(k),
                _ => env.player.output.get(key.as_str()),
            };
            let theirs = &pob["output"][key];
            // The exporter writes infinity as "inf" / "-inf".
            let theirs_num = match theirs.as_str() {
                Some("inf") => Some(f64::INFINITY),
                Some("-inf") => Some(f64::NEG_INFINITY),
                _ => theirs.as_f64(),
            };
            let same = match ours {
                Some(OutputValue::Num(a)) => theirs_num.is_some_and(|b| same_number(*a, b)),
                Some(OutputValue::Bool(a)) => theirs.as_bool() == Some(*a),
                Some(OutputValue::Str(a)) => theirs.as_str() == Some(a.as_str()),
                None => theirs.is_null(),
            };
            if !same {
                diffs.push(format!("{key} ours {ours:?} pob {theirs}"));
            }
        }
        checked += 1;
        if !diffs.is_empty() {
            let line = format!("{id}: {}", diffs.join(", "));
            match known_gap(pob) {
                Some(reason) => gaps.entry(reason).or_default().push(line),
                None => failures.push(line),
            }
        }
    }
    for f in failures.iter().take(20) {
        eprintln!("{f}");
    }
    // Expected until those parts are ported; shown so the gaps stay visible.
    for (reason, lines) in &gaps {
        eprintln!("{} skills differ because of {reason}, e.g. {}", lines.len(), lines[0]);
    }
    eprintln!("{checked} skills checked; {} differ without a known reason", failures.len());
    assert!(checked > 1000, "only {checked} skills checked");
    assert!(failures.is_empty(), "{} skills differ", failures.len());
}

/// PoB reads "more accuracy" with `More("MORE", cfg, ...)`: the string "MORE" is the config, so
/// a more-accuracy mod limited to attacks never applies, even to an attack
/// (see docs/upstream-quirks.md, Q42).
#[test]
fn more_accuracy_ignores_the_skill_config() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let build = load_build("<PathOfBuilding><Build/></PathOfBuilding>", &ctx).unwrap();
    let accuracy = |more: Option<pob_types::ModFlags>| {
        let mut env = init_env(&build, &ctx);
        if let Some(flags) = more {
            let m = pob_mods::Mod::new(
                pob_types::ModName::new("Accuracy"),
                pob_types::ModType::More,
                50.0,
            )
            .with_flags(flags);
            pob_mods::ModStorage::add_mod(&mut env.player.mod_db, m);
        }
        perform(&mut env, &game.tables);
        // Default Attack is an attack, so accuracy is per hand.
        match env.player.hands[0].get("Accuracy") {
            Some(OutputValue::Num(n)) => *n,
            other => panic!("no main hand accuracy: {other:?}"),
        }
    };
    let plain = accuracy(None);
    // A mod without flags applies; the same mod for attacks only doesn't.
    assert_eq!(accuracy(Some(pob_types::ModFlags::empty())), (plain * 1.5).floor());
    assert_eq!(accuracy(Some(pob_types::ModFlags::Attack)), plain);
}

/// Runs a new build (main skill Default Attack, an attack) with extra player and enemy mods,
/// and returns a main hand output.
fn default_attack_output(player: &[pob_mods::Mod], enemy: &[pob_mods::Mod], key: &str) -> f64 {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let build = load_build("<PathOfBuilding><Build/></PathOfBuilding>", &ctx).unwrap();
    let mut env = init_env(&build, &ctx);
    for m in player {
        pob_mods::ModStorage::add_mod(&mut env.player.mod_db, m.clone());
    }
    for m in enemy {
        pob_mods::ModStorage::add_mod(&mut env.enemy.mod_db, m.clone());
    }
    perform(&mut env, &game.tables);
    match env.player.hands[0].get(key) {
        Some(OutputValue::Num(n)) => *n,
        other => panic!("no main hand {key}: {other:?}"),
    }
}

fn base_mod(name: &str, value: f64) -> pob_mods::Mod {
    pob_mods::Mod::new(pob_types::ModName::new(name), pob_types::ModType::Base, value)
}

/// PoB writes the triple damage chance as `Sum(...) or 0 + (enemy chance) + (chance on crit)`,
/// which Lua reads as `Sum(...) or (...)`: only the skill's own chance counts
/// (see docs/upstream-quirks.md, Q43).
#[test]
fn triple_damage_ignores_crit_and_enemy_chances() {
    let triple = |player: &[pob_mods::Mod], enemy: &[pob_mods::Mod]| {
        default_attack_output(player, enemy, "TripleDamageChance")
    };
    let on_crit = [base_mod("TripleDamageChanceOnCrit", 100.0), base_mod("CritChance", 50.0)];
    assert_eq!(triple(&on_crit, &[base_mod("SelfTripleDamageChance", 50.0)]), 0.0);
    assert_eq!(triple(&[base_mod("TripleDamageChance", 10.0)], &[]), 10.0);
}

/// PoB reads the enemy's resistance against hits with `dotCfg`, which is not defined yet at
/// that point, so enemy resistance mods limited to a kind of skill never count against hits
/// (see docs/upstream-quirks.md, Q44).
#[test]
fn hit_resistance_ignores_the_skill_config() {
    let fire = [base_mod("FireMin", 10.0), base_mod("FireMax", 20.0)];
    let hit = |enemy: &[pob_mods::Mod]| default_attack_output(&fire, enemy, "FireHitAverage");
    let plain = hit(&[]);
    let resist = base_mod("FireResist", 50.0);
    assert!(hit(std::slice::from_ref(&resist)) < plain);
    assert_eq!(hit(&[resist.with_flags(pob_types::ModFlags::Attack)]), plain);
}

/// PoB adds Forbidden Rite's self damage (`FRDamageTaken`, from its Lua skill function) to
/// `SelfHitDamage` with `ipairs` over a table that only has a named key, so it is never added
/// (see docs/upstream-quirks.md, Q48). The fixture is PoB's own result.
#[test]
fn forbidden_rite_self_damage_is_never_added() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/offence_skills.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let skill = fixture["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "ForbiddenRite")
        .expect("Forbidden Rite is in the fixture");
    assert!(skill["output"]["FRDamageTaken"].as_f64().is_some_and(|d| d > 0.0));
    assert!(skill["output"]["SelfHitDamage"].is_null());
}

/// The older Perfect Agony copies crit multiplier mods as damage over time multiplier for
/// ailments. For a non-attack, PoB passes a nil hand condition before the mod's own tags, and
/// the nil ends the tag list, so the copy keeps none of them: a crit multiplier for Fireball
/// only still counts for its ignites, whose config has no skill id
/// (see docs/upstream-quirks.md, Q45; checked against PoB: 2 with and without the tag).
#[test]
fn perfect_agony_drops_the_tags_of_spell_mods() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let build = load_build("<PathOfBuilding><Build/></PathOfBuilding>", &ctx).unwrap();
    let skill_data = pob_skills::SkillData::from_game_data(&game);
    let crit_dot_multi = |multiplier: pob_mods::Mod| {
        let mods = [base_mod("CritMultiplierAppliesToDegen", 30.0), multiplier];
        let env = calc_skill(&game, &ctx, &build, &skill_data, "Fireball", &mods);
        match env.player.output.get("CritIgniteDotMulti") {
            Some(OutputValue::Num(n)) => *n,
            other => panic!("no crit ignite multiplier: {other:?}"),
        }
    };
    let tag = pob_mods::Tag::SkillId { skill_id: "Fireball".into() };
    assert_eq!(crit_dot_multi(base_mod("CritMultiplier", 100.0)), 2.0);
    assert_eq!(crit_dot_multi(base_mod("CritMultiplier", 100.0).with_tag(tag)), 2.0);
}
