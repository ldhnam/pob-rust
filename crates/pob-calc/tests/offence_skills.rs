//! The offence code checked against Path of Building for every active skill.
//!
//! The fixture `tests/fixtures/offence_skills.json.gz` makes each active skill (level 20, no
//! supports) the main skill of a new build, runs PoB's full calculation, and keeps the outputs
//! of the offence code ported so far. Here each skill is built the same way and calculated, and
//! every one of those outputs must match: present in both or in neither, with equal values.
//! Regenerate it with `cargo run -p pob-export -- export --only offence_skills`.
//!
//! Skills that use skill functions written in Lua (`initialFunc` and others) are counted
//! separately: the port doesn't run those functions yet.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{ConfigValue, LoadContext, load_build};
use pob_calc::active_skill::{
    SkillContext, SkillEffect, build_active_skill_mod_list, create_active_skill,
};
use pob_calc::env::OutputValue;
use pob_calc::{init_env, perform};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Numbers equal at 14 significant digits (and -0 equal to 0).
fn same_number(a: f64, b: f64) -> bool {
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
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
    let set = &build.config.sets[&build.config.active_config_set];
    let distance = |k: &str| match set.input.get(k).or_else(|| set.placeholder.get(k)) {
        Some(ConfigValue::Number(n)) => Some(*n),
        _ => None,
    };
    let skills = fixture["skills"].as_array().unwrap();
    // Every output key the fixture records for some skill.
    let mut keys: Vec<String> = skills
        .iter()
        .filter_map(|s| s["output"].as_object())
        .flat_map(|o| o.keys().cloned())
        .collect();
    keys.sort();
    keys.dedup();

    let (mut checked, mut with_funcs) = (0, 0);
    let mut failures = Vec::new();
    let mut func_failures = Vec::new();
    for pob in skills {
        if pob.get("error").is_some() {
            continue;
        }
        let id = pob["id"].as_str().unwrap();
        let mut env = init_env(&build, &ctx);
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
                skill_id: id.to_string(),
                skill: &skill_data.skills[id],
                level: 20,
                quality: 0.0,
                has_gem: game.gems.values().any(|g| g.granted_effect_id == id),
                src_level: Some(20),
                src_quality: Some(0.0),
                skill_part: None,
                skill_minion: None,
            };
            let mut skill = create_active_skill(effect, &[]);
            build_active_skill_mod_list(&sctx, &env.weapons, &mut skill);
            skill
        };
        env.main_skill = Some(skill);
        perform(&mut env, &game.tables);

        let mut diffs = Vec::new();
        for key in &keys {
            let ours = match env.player.output.get(key.as_str()) {
                Some(OutputValue::Num(n)) => Some(*n),
                _ => None,
            };
            let theirs = pob["output"][key].as_f64();
            let same = match (ours, theirs) {
                (Some(a), Some(b)) => same_number(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same {
                diffs.push(format!("{key} ours {ours:?} pob {theirs:?}"));
            }
        }
        let has_funcs = pob["funcs"].as_array().is_some_and(|f| !f.is_empty());
        checked += 1;
        if has_funcs {
            with_funcs += 1;
        }
        if !diffs.is_empty() {
            let line = format!("{id}: {}", diffs.join(", "));
            if has_funcs { func_failures.push(line) } else { failures.push(line) }
        }
    }
    for f in failures.iter().take(20) {
        eprintln!("{f}");
    }
    // Expected until skill functions are ported; shown so the gap stays visible.
    for f in &func_failures {
        eprintln!("(Lua skill function) {f}");
    }
    eprintln!(
        "{checked} skills checked; {} differ, plus {} of {with_funcs} with Lua skill functions",
        failures.len(),
        func_failures.len()
    );
    assert!(checked > 1000, "only {checked} skills checked");
    assert!(failures.is_empty(), "{} skills differ", failures.len());
}
