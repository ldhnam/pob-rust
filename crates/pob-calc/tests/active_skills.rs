//! Active skills checked against Path of Building.
//!
//! The fixture `tests/fixtures/active_skills.json.gz` builds every active skill at level 20
//! without supports in a new build (an unarmed Scion) with PoB's `calcs.createActiveSkill` and
//! `calcs.buildActiveSkillModList`, and records its types, flags, mod config, own mods, skill
//! data, buffs and minion. Regenerate it with
//! `cargo run -p pob-export -- export --only active_skills`.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{ConfigValue, LoadContext, load_build};
use pob_calc::active_skill::{
    SkillActor, SkillContext, SkillEffect, WeaponData, build_active_skill_mod_list,
    create_active_skill,
};
use pob_calc::init_env;
use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use pob_mods::{DataValue, Mod};
use pob_types::SkillFlag;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn same_set(a: &[Mod], b: &[Mod]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut left: Vec<&Mod> = b.iter().collect();
    for m in a {
        let Some(i) =
            left.iter().position(|x| same_mods(&Some(vec![m.clone()]), &Some(vec![(*x).clone()])))
        else {
            return false;
        };
        left.swap_remove(i);
    }
    true
}

fn strings(v: &Value) -> BTreeSet<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

#[test]
fn active_skills_match_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/active_skills.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let build = load_build("<PathOfBuilding><Build/></PathOfBuilding>", &ctx).unwrap();
    let env = init_env(&build, &ctx);
    let set = &build.config.sets[&build.config.active_config_set];
    let distance = |k: &str| match set.input.get(k).or_else(|| set.placeholder.get(k)) {
        Some(ConfigValue::Number(n)) => Some(*n),
        _ => None,
    };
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
        equipped: None,
    };
    let actor = SkillActor { weapon_data1: WeaponData::unarmed(0), ..SkillActor::default() };
    // Skills with names cleaned as PoB has them after loading.
    let skill_data = pob_skills::SkillData::from_game_data(&game);
    let mut failures = Vec::new();
    let skills = fixture["skills"].as_array().unwrap();
    for pob in skills {
        let id = pob["id"].as_str().unwrap();
        let effect = SkillEffect {
            has_gem: game.gems.values().any(|g| g.granted_effect_id == id),
            src_level: Some(20),
            src_quality: Some(0.0),
            ..SkillEffect::new(id, &skill_data.skills[id], 20, 0.0)
        };
        let mut skill = create_active_skill(effect, &[]);
        build_active_skill_mod_list(&sctx, &actor, &mut skill);
        let mut f = Vec::new();
        let types: BTreeSet<String> =
            skill.skill_types.iter().map(|t| t.name().to_string()).collect();
        if types != strings(&pob["skillTypes"]) {
            f.push(format!("types ours {:?} pob {}", skill.skill_types, pob["skillTypes"]));
        }
        let flags: BTreeSet<String> = skill.flags.iter().map(|f| f.name().to_string()).collect();
        if flags != strings(&pob["skillFlags"]) {
            f.push(format!("flags ours {:?} pob {}", skill.flags, pob["skillFlags"]));
        }
        if skill.disable_reason.as_deref() != pob["disableReason"].as_str() {
            f.push(format!("disable ours {:?} pob {}", skill.disable_reason, pob["disableReason"]));
        }
        if !skill.flags.contains(SkillFlag::Disable) {
            let num = |v: &Value| v.as_u64();
            if Some(skill.cfg.flags.bits()) != num(&pob["cfgFlags"]) {
                f.push(format!(
                    "cfg flags ours {} pob {}",
                    skill.cfg.flags.bits(),
                    pob["cfgFlags"]
                ));
            }
            if Some(skill.cfg.keyword_flags.bits()) != num(&pob["cfgKeywordFlags"]) {
                f.push(format!(
                    "cfg keyword flags ours {} pob {}",
                    skill.cfg.keyword_flags.bits(),
                    pob["cfgKeywordFlags"]
                ));
            }
            if skill.cfg.skill_name.as_deref() != pob["skillName"].as_str() {
                f.push(format!("skill name {:?}", skill.cfg.skill_name));
            }
            if skill.weapon1_flags.map(|w| w.bits()) != num(&pob["weapon1Flags"]) {
                f.push(format!(
                    "weapon1 flags ours {:?} pob {}",
                    skill.weapon1_flags, pob["weapon1Flags"]
                ));
            }
            let theirs = mods_from_json(pob["mods"].clone()).unwrap_or_default();
            if !same_set(&skill.mods.mods, &theirs) {
                f.push(format!(
                    "mods\n        ours {:?}\n        pob  {theirs:?}",
                    skill.mods.mods
                ));
            }
            let pob_data = pob["skillData"].as_object().cloned().unwrap_or_default();
            let ours: Vec<(String, Value)> = skill
                .skill_data
                .iter()
                .filter_map(|(k, v)| {
                    let j = match v {
                        DataValue::Number(n) => serde_json::json!(n),
                        DataValue::Bool(b) => serde_json::json!(b),
                        DataValue::Str(s) => serde_json::json!(s),
                        DataValue::ConqueredBy(_) => return None,
                    };
                    Some((k.name().to_string(), j))
                })
                .collect();
            let data_ok = ours.len() == pob_data.len()
                && ours.iter().all(|(k, v)| {
                    pob_data.get(k).is_some_and(|p| {
                        p.as_f64().zip(v.as_f64()).map_or(p == v, |(a, b)| (a - b).abs() < 1e-9)
                    })
                });
            if !data_ok {
                f.push(format!("skill data ours {ours:?}\n        pob {}", pob["skillData"]));
            }
            // Buffs are made in mod order, which follows PoB's run-dependent stat order (Q27):
            // match them by type and name.
            let pob_buffs = pob["buffs"].as_array().cloned().unwrap_or_default();
            if skill.buffs.len() != pob_buffs.len() {
                f.push(format!("{} buffs, pob {}", skill.buffs.len(), pob_buffs.len()));
            }
            for b in &skill.buffs {
                let p = pob_buffs
                    .iter()
                    .find(|p| p["type"] == b.ty.as_str() && p["name"] == b.name.as_str());
                let theirs = p.map(|p| mods_from_json(p["mods"].clone()).unwrap_or_default());
                if !theirs.as_ref().is_some_and(|t| same_set(&b.mods, t)) {
                    f.push(format!(
                        "buff {} {}: ours {:?}\n        pob {theirs:?}",
                        b.ty, b.name, b.mods
                    ));
                }
            }
            let minion = skill.minion.as_ref().map(|m| (m.ty.clone(), m.level));
            let pob_minion = pob["minion"].as_object().map(|m| {
                (m["type"].as_str().unwrap_or("").to_string(), m["level"].as_f64().unwrap_or(0.0))
            });
            if minion != pob_minion {
                f.push(format!("minion ours {minion:?} pob {pob_minion:?}"));
            }
        }
        if !f.is_empty() {
            failures.push(format!("{id}:\n    {}", f.join("\n    ")));
        }
    }
    for f in failures.iter().take(12) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} skills differ", failures.len(), skills.len());
}

/// Constriction, the result of a failed imbue, stops every other support from applying
/// (PoB 2.69.0's `calcs.createActiveSkill`).
#[test]
fn constriction_blocks_other_supports() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let skill_data = pob_skills::SkillData::from_game_data(&game);
    let effect = |id: &str| SkillEffect {
        has_gem: true,
        src_level: Some(1),
        src_quality: Some(0.0),
        ..SkillEffect::new(id, &skill_data.skills[id], 1, 0.0)
    };
    let ids = |skill: &pob_calc::active_skill::ActiveSkill<'_>| -> Vec<String> {
        skill.effects.iter().map(|e| e.skill_id.clone()).collect()
    };
    let melee_physical = effect("SupportMeleePhysicalDamage");
    let plain = create_active_skill(effect("Melee"), std::slice::from_ref(&melee_physical));
    assert_eq!(ids(&plain), ["Melee", "SupportMeleePhysicalDamage"]);
    let constricted =
        create_active_skill(effect("Melee"), &[melee_physical, effect("SupportConstriction")]);
    assert_eq!(ids(&constricted), ["Melee", "SupportConstriction"]);
}
