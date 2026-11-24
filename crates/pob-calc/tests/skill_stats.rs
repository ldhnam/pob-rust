//! Skill stats and their mods checked against Path of Building.
//!
//! The fixture `tests/fixtures/skill_stats.json.gz` holds, for every skill at level 1, level 20
//! and level 20 with 20% quality, PoB's instance stats (`calcLib.buildSkillInstanceStats`) and
//! merged mods (`calcs.mergeSkillInstanceMods`), the mods sorted (PoB's order changes per run).
//! Regenerate it with `cargo run -p pob-export -- export --only skill_stats`.

use std::io::Read;
use std::path::PathBuf;

use pob_calc::skill_stats::{SkillInstance, instance_stats, merge_skill_instance_mods};
use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use pob_mods::Mod;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Whether two mod lists hold the same mods in any order.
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

#[test]
fn skill_stats_match_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/skill_stats.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let constants = &game.tables["misc.json"]["gameConstants"];
    let cases = fixture["cases"].as_array().unwrap();
    let mut failures = Vec::new();
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let skill = &game.skills[id];
        let inst = SkillInstance {
            skill_id: id,
            skill,
            level: case["level"].as_u64().unwrap() as u32,
            quality: case["quality"].as_f64().unwrap(),
            actor_level: None,
        };
        let what = format!("{id} level {} quality {}", inst.level, inst.quality);
        let level = pob_skills::rules::validate_level(inst.level, skill, None);
        let stats = instance_stats(&SkillInstance { level, ..inst }, constants);
        let pob_stats = case["stats"].as_object().map(|o| o.len()).unwrap_or(0);
        let stats_ok = stats.len() == pob_stats
            && stats
                .iter()
                .all(|(k, v)| case["stats"][k].as_f64().is_some_and(|p| (p - v).abs() < 1e-9));
        if !stats_ok {
            failures.push(format!("{what}: stats ours {stats:?}\n      pob {}", case["stats"]));
            continue;
        }
        let ours = merge_skill_instance_mods(&inst, &game.skill_stat_map, constants);
        let theirs = mods_from_json(case["mods"].clone()).unwrap_or_default();
        if !same_set(&ours, &theirs) {
            failures.push(format!("{what}: mods\n      ours {ours:?}\n      pob  {theirs:?}"));
        }
    }
    for f in failures.iter().take(15) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} cases differ", failures.len(), cases.len());
}
