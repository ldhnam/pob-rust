//! The offence code checked against Path of Building for every active skill.
//!
//! The fixture `tests/fixtures/offence_skills.json.gz` makes each active skill (level 20, no
//! supports) the main skill of a new build, runs PoB's full calculation, and keeps the outputs
//! of the offence code ported so far. Here each skill is built the same way and calculated, and
//! every one of those outputs must match: present in both or in neither, with equal values.
//! Regenerate it with `cargo run -p pob-export -- export --only offence_skills`.
//!
//! A second fixture, `tests/fixtures/offence_supports.json.gz`, does the same for every support
//! gem on an active skill it supports (`--only offence_supports`).
//!
//! For a skill that summons a minion, both fixtures also keep the same outputs of the minion
//! (calculated for its main skill), and those must match too.
//!
//! Some skills differ for a reason outside the code ported so far: trigger rates and hit times
//! set by PoB's `calcs.triggers`. The fixture marks them, and their differences are counted
//! apart instead of failing the test.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{ConfigValue, LoadContext, load_build};
use pob_calc::active_skill::{
    SkillContext, SkillEffect, build_active_skill_mod_list, create_active_skill_for,
};
use pob_calc::env::OutputValue;
use pob_calc::skill_cache::SharedCache;
use pob_calc::{init_env, perform};
use serde_json::Value;

/// Why a skill may differ for now, from the fixture's markers, or `None` when it must match.
fn known_gap(pob: &Value, _env: &pob_calc::Env<'_>) -> Option<&'static str> {
    (pob["triggers"].as_bool() == Some(true)).then_some("calcs.triggers")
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
    build: &'g pob_build::model::Build,
    skill_data: &'g pob_skills::SkillData,
    id: &str,
    player_mods: &[pob_mods::Mod],
) -> pob_calc::Env<'g> {
    calc_supported_skill(game, ctx, build, skill_data, id, &[], player_mods, None)
}

/// [`calc_skill`] with supports (each at level 20), and the skill cache the fixture's PoB
/// session has built up so far (see [`calc_skill_part`]).
#[allow(clippy::too_many_arguments)]
fn calc_supported_skill<'g>(
    game: &'g pob_data::GameData,
    ctx: &'g LoadContext<'g>,
    build: &'g pob_build::model::Build,
    skill_data: &'g pob_skills::SkillData,
    id: &str,
    supports: &[&str],
    player_mods: &[pob_mods::Mod],
    cache: Option<&SharedCache<'g>>,
) -> pob_calc::Env<'g> {
    calc_skill_part(game, ctx, build, skill_data, id, supports, None, player_mods, cache)
}

/// [`calc_supported_skill`] with a skill part (PoB's `srcInstance.skillPart`).
///
/// The exporter calculates its cases one after another in one PoB session, whose skill cache
/// (`GlobalCache`) is only emptied when a build is made: a case can read what an earlier one
/// cached (e.g. a skill's second part reads the first part's outputs). `cache` shares one
/// cache across cases the same way.
#[allow(clippy::too_many_arguments)]
fn calc_skill_part<'g>(
    game: &'g pob_data::GameData,
    ctx: &'g LoadContext<'g>,
    build: &'g pob_build::model::Build,
    skill_data: &'g pob_skills::SkillData,
    id: &str,
    supports: &[&str],
    part: Option<usize>,
    player_mods: &[pob_mods::Mod],
    cache: Option<&SharedCache<'g>>,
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
            player_db: &env.player.mod_db,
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
            minions: &game.monsters,
            spectres: &build.spectres,
            misc: &game.tables["misc.json"],
            iron_mass: false,
            items: Some(&build.items),
        };
        // Like the exporter's `effectFor`: level 20, from the skill's gem when it has one (the
        // gem with the lowest id, as the exporter picks it).
        let effect_for = |id: &str| {
            let gem = skill_data.gems.values().find(|g| g.granted_effect_id == id);
            SkillEffect {
                has_gem: gem.is_some(),
                src_level: Some(20),
                src_quality: Some(0.0),
                gem: gem.map(|g| pob_mods::GemInfo {
                    name: g.name.clone(),
                    tags: g.tags.iter().filter(|(_, on)| **on).map(|(t, _)| t.clone()).collect(),
                }),
                ..SkillEffect::new(id, &skill_data.skills[id], 20, 0.0)
            }
        };
        let support_effects: Vec<SkillEffect<'_>> =
            supports.iter().map(|s| effect_for(s)).collect();
        let active = SkillEffect { skill_part: part, ..effect_for(id) };
        let mut skill = create_active_skill_for(active, &support_effects, &env.weapons);
        build_active_skill_mod_list(&sctx, &env.weapons, &mut skill);
        skill
    };
    // Like the exporter: the skill is the main skill and the only active skill.
    env.active_skills = vec![skill.clone()];
    env.main_skill_index = Some(0);
    env.main_skill = Some(skill);
    if let Some(cache) = cache {
        env.skill_cache = std::rc::Rc::clone(cache);
    }
    perform(&mut env, &game.tables);
    env
}

/// A gzipped JSON fixture from `tests/fixtures`.
fn load_fixture(name: &str) -> Value {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures").join(name)).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Every key the fixture records under `field` (`output` or `minionOutput`) for some case.
fn output_keys(cases: &[Value], field: &str) -> Vec<String> {
    let mut keys: Vec<String> =
        cases.iter().filter_map(|s| s[field].as_object()).flat_map(|o| o.keys().cloned()).collect();
    keys.sort();
    keys.dedup();
    keys
}

/// The player's and the minion's outputs that differ from PoB's (the minion's prefixed with
/// "minion "). `keys` are the player's and the minion's output keys.
fn case_diffs(
    env: &pob_calc::Env<'_>,
    pob: &Value,
    keys: &(Vec<String>, Vec<String>),
) -> Vec<String> {
    let mut diffs = output_diffs(&env.player, &pob["output"], &keys.0);
    if pob["minionOutput"].is_object() {
        match &env.minion {
            Some(m) => diffs.extend(
                output_diffs(&m.actor, &pob["minionOutput"], &keys.1)
                    .into_iter()
                    .map(|d| format!("minion {d}")),
            ),
            None => diffs.push("no minion".into()),
        }
    } else if env.minion.is_some() {
        diffs.push("a minion PoB doesn't have".into());
    }
    diffs
}

/// The outputs among `keys` that differ from PoB's: present in one only, or unequal.
fn output_diffs(actor: &pob_calc::env::Actor, pob: &Value, keys: &[String]) -> Vec<String> {
    let mut diffs = Vec::new();
    for key in keys {
        // "MainHand.<key>" and "OffHand.<key>" are an attack's per-hand values.
        let ours = match key.split_once('.') {
            Some(("MainHand", k)) => actor.hands[0].get(k),
            Some(("OffHand", k)) => actor.hands[1].get(k),
            _ => actor.output.get(key.as_str()),
        };
        let theirs = &pob[key];
        // The exporter writes infinity as "inf" / "-inf".
        let theirs_num = match theirs.as_str() {
            Some("inf") => Some(f64::INFINITY),
            Some("-inf") => Some(f64::NEG_INFINITY),
            _ => theirs.as_f64(),
        };
        let same = match ours {
            Some(OutputValue::Num(a)) => theirs_num.is_some_and(|b| same_number(*a, b)),
            Some(OutputValue::Bool(a)) => theirs.as_bool() == Some(*a),
            // The exporter keeps numbers and booleans only.
            Some(OutputValue::Str(_)) => theirs.is_null(),
            None => theirs.is_null(),
        };
        if !same {
            diffs.push(format!("{key} ours {ours:?} pob {theirs}"));
        }
    }
    diffs
}

#[test]
fn offence_matches_pob_for_every_skill() {
    let fixture = load_fixture("offence_skills.json.gz");
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let build = load_build("<PathOfBuilding><Build/></PathOfBuilding>", &ctx).unwrap();
    let skill_data = pob_skills::SkillData::from_game_data(&game);
    let skills = fixture["skills"].as_array().unwrap();
    let keys = (output_keys(skills, "output"), output_keys(skills, "minionOutput"));
    // One PoB session for every case (see `calc_skill_part`).
    let cache = SharedCache::default();

    let mut checked = 0;
    let mut failures = Vec::new();
    // Differences with a known reason: reason → skill lines.
    let mut gaps: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    for pob in skills {
        if pob.get("error").is_some() {
            continue;
        }
        let id = pob["id"].as_str().unwrap();
        let env =
            calc_supported_skill(&game, &ctx, &build, &skill_data, id, &[], &[], Some(&cache));
        let diffs = case_diffs(&env, pob, &keys);
        checked += 1;
        if !diffs.is_empty() {
            let line = format!("{id}: {}", diffs.join(", "));
            match known_gap(pob, &env) {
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

/// Supports that differ for a reason the fixture doesn't mark, each with that reason.
const KNOWN_SUPPORT_GAPS: &[(&str, &str)] = &[
    // Mirage Archer's damage comes from PoB's `calcs.mirages`.
    ("SupportMirageArcher", "calcs.mirages"),
];

/// Every Lua function the fixture finds in PoB's skill data (`funcs`: `initialFunc`,
/// `preDamageFunc`, ...) has a Rust port.
#[test]
fn every_skill_function_is_ported() {
    use pob_calc::offence::skill_funcs::{SkillFunc, has_skill_func};
    let fixture = load_fixture("offence_skills.json.gz");
    let mut count = 0;
    for pob in fixture["skills"].as_array().unwrap() {
        let id = pob["id"].as_str().unwrap();
        for f in pob["funcs"].as_array().into_iter().flatten() {
            let func = match f.as_str().unwrap() {
                "initialFunc" => SkillFunc::Initial,
                "preSkillTypeFunc" => SkillFunc::PreSkillType,
                "preDamageFunc" => SkillFunc::PreDamage,
                "postCritFunc" => SkillFunc::PostCrit,
                "preDotFunc" => SkillFunc::PreDot,
                "explosiveArrowFunc" => SkillFunc::ExplosiveArrow,
                other => panic!("{id}: unknown skill function {other}"),
            };
            assert!(has_skill_func(id, func), "{id}: {f} is not ported");
            count += 1;
        }
    }
    assert!(count > 130, "only {count} skill functions in the fixture");
}

/// Every support gem on an active skill it supports (the fixture
/// `tests/fixtures/offence_supports.json.gz`, from `pob-export export --only offence_supports`):
/// the same outputs must match, with the same known reasons counted apart.
#[test]
fn offence_matches_pob_for_every_support() {
    let fixture = load_fixture("offence_supports.json.gz");
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let build = load_build("<PathOfBuilding><Build/></PathOfBuilding>", &ctx).unwrap();
    let skill_data = pob_skills::SkillData::from_game_data(&game);
    let cases = fixture["cases"].as_array().unwrap();
    let keys = (output_keys(cases, "output"), output_keys(cases, "minionOutput"));
    // One PoB session for every case (see `calc_skill_part`).
    let cache = SharedCache::default();
    let mut checked = 0;
    let mut failures = Vec::new();
    let mut gaps: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    for pob in cases {
        // PoB itself fails on a few trigger supports.
        if pob.get("error").is_some() {
            continue;
        }
        let support = pob["support"].as_str().unwrap();
        let active = pob["active"].as_str().unwrap();
        let env = calc_supported_skill(
            &game,
            &ctx,
            &build,
            &skill_data,
            active,
            &[support],
            &[],
            Some(&cache),
        );
        let diffs = case_diffs(&env, pob, &keys);
        checked += 1;
        if !diffs.is_empty() {
            let line = format!("{support} on {active}: {}", diffs.join(", "));
            let listed = KNOWN_SUPPORT_GAPS.iter().find(|(id, _)| *id == support);
            match known_gap(pob, &env).or(listed.map(|(_, reason)| *reason)) {
                Some(reason) => gaps.entry(reason).or_default().push(line),
                None => failures.push(line),
            }
        }
    }
    for f in failures.iter().take(20) {
        eprintln!("{f}");
    }
    for (reason, lines) in &gaps {
        eprintln!("{} supports differ because of {reason}, e.g. {}", lines.len(), lines[0]);
    }
    eprintln!("{checked} supports checked; {} differ without a known reason", failures.len());
    assert!(checked > 250, "only {checked} supports checked");
    assert!(failures.is_empty(), "{} supports differ", failures.len());
}

/// Skill parts that differ for a reason the fixture doesn't mark, each with that reason.
/// None at the moment.
const KNOWN_PART_GAPS: &[(&str, usize, &str)] = &[];

/// Every active skill with a Lua skill function, in each of its skill parts, holding a weapon it
/// can use (the fixture `tests/fixtures/offence_parts.json.gz`, from
/// `pob-export export --only offence_parts`, which also holds the weapon builds): the same
/// outputs must match, with the same known reasons counted apart.
#[test]
fn offence_matches_pob_for_every_skill_part() {
    let fixture = load_fixture("offence_parts.json.gz");
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let skill_data = pob_skills::SkillData::from_game_data(&game);
    let bases: Vec<pob_build::model::Build> = fixture["bases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| load_build(b["xml"].as_str().unwrap(), &ctx).unwrap())
        .collect();
    let caches: Vec<SharedCache<'_>> = bases.iter().map(|_| SharedCache::default()).collect();
    let cases = fixture["cases"].as_array().unwrap();
    let keys = (output_keys(cases, "output"), output_keys(cases, "minionOutput"));
    let mut checked = 0;
    let mut failures = Vec::new();
    let mut gaps: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    for pob in cases {
        // PoB itself fails on a few skills (minion skills without their summoner, Frozen
        // Sweep without Frozen Legion).
        if pob.get("error").is_some() {
            continue;
        }
        let id = pob["id"].as_str().unwrap();
        let part = pob["part"].as_u64().unwrap() as usize;
        // The fixture's base numbers count from 1, like Lua.
        let base = pob["base"].as_u64().unwrap() as usize - 1;
        let build = &bases[base];
        // Each base is a new build in PoB, which empties the cache.
        let cache = &caches[base];
        let env =
            calc_skill_part(&game, &ctx, build, &skill_data, id, &[], Some(part), &[], Some(cache));
        // This fixture has no minion outputs.
        let diffs = output_diffs(&env.player, &pob["output"], &keys.0);
        checked += 1;
        if !diffs.is_empty() {
            let line = format!("{id} part {part}: {}", diffs.join(", "));
            let listed = KNOWN_PART_GAPS.iter().find(|(i, p, _)| *i == id && *p == part);
            match known_gap(pob, &env).or(listed.map(|(_, _, reason)| *reason)) {
                Some(reason) => gaps.entry(reason).or_default().push(line),
                None => failures.push(line),
            }
        }
    }
    for f in failures.iter().take(20) {
        eprintln!("{f}");
    }
    for (reason, lines) in &gaps {
        eprintln!("{} skill parts differ because of {reason}, e.g. {}", lines.len(), lines[0]);
    }
    eprintln!("{checked} skill parts checked; {} differ without a known reason", failures.len());
    assert!(checked > 200, "only {checked} skill parts checked");
    assert!(failures.is_empty(), "{} skill parts differ", failures.len());
}

/// PoB's `runSkillFunc` passes the outputs it captured when `calcs.offence` started, so a
/// `postCritFunc` gets the main output even inside an attack's per-hand pass: Kinetic
/// Fusillade (a wand attack) reads the main output's duration modifier and writes its maximum
/// attack rate there, never per hand (see docs/upstream-quirks.md, Q50).
#[test]
fn post_crit_functions_get_the_main_output() {
    let fixture = load_fixture("offence_parts.json.gz");
    let pob = fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "KineticFusillade" && c["part"] == 1)
        .expect("Kinetic Fusillade is in the fixture");
    assert!(pob["disabled"].is_null(), "Kinetic Fusillade has its wand");
    assert!(pob["output"]["KineticFusilladeMaxEffectiveAPS"].as_f64().is_some());
    assert!(pob["output"]["MainHand.KineticFusilladeMaxEffectiveAPS"].is_null());
    assert!(pob["output"]["MainHand.Speed"].as_f64().is_some());

    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let skill_data = pob_skills::SkillData::from_game_data(&game);
    let base = &fixture["bases"][pob["base"].as_u64().unwrap() as usize - 1]["xml"];
    let build = load_build(base.as_str().unwrap(), &ctx).unwrap();
    let id = "KineticFusillade";
    let env = calc_skill_part(&game, &ctx, &build, &skill_data, id, &[], Some(1), &[], None);
    assert!(env.player.output.contains_key("KineticFusilladeMaxEffectiveAPS"));
    assert!(!env.player.hands[0].contains_key("KineticFusilladeMaxEffectiveAPS"));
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
