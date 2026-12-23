//! Whole-build loading checked against Path of Building.
//!
//! The fixture `tests/fixtures/build_load.json.gz` holds PoB's state after loading each
//! committed build file (the hand corpus, PoB-saved files and `tests/fixtures/load/`), taken just
//! before its first calculation. Regenerate it with
//! `cargo run -p pob-export -- export --only build_load`.
//!
//! Compared loosely:
//! - Jewel sockets: PoB marks every empty socket of the active spec with item 0; those are
//!   dropped before comparing.

mod common;

use common::{diff, fixture, loosen, norm, root};
use pob_build::model::{LoadContext, load_build};

#[test]
fn builds_load_like_pob() {
    let fixture = fixture("build_load");
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let builds = fixture["builds"].as_array().unwrap();
    for pob in builds {
        let name = pob["file"].as_str().unwrap();
        let xml = std::fs::read_to_string(root().join(name)).unwrap();
        let build = match load_build(&xml, &ctx) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        let mine = norm(&build.to_json());
        let mut theirs = norm(pob);
        loosen(&mut theirs);
        theirs.as_object_mut().unwrap().remove("file");
        // The config pass: player and enemy mods and the enemy level.
        let pass = &build.config_mods.mods;
        let config = theirs.as_object_mut().unwrap().remove("configMods").unwrap();
        for (what, ours, key) in [
            ("config mods", &pass.mods, "mods"),
            ("config enemy mods", &pass.enemy_mods, "enemyMods"),
        ] {
            let pob_mods =
                pob_modparser::mods_from_json(pob["configMods"][key].clone()).unwrap_or_default();
            if !pob_modparser::conformance::same_mods(&Some(ours.clone()), &Some(pob_mods.clone()))
            {
                failures
                    .push(format!("{name}: {what}\n      ours {ours:?}\n      pob  {pob_mods:?}"));
            }
        }
        if (pass.enemy_level - config["enemyLevel"].as_f64().unwrap_or(0.0)).abs() > 1e-9 {
            failures.push(format!(
                "{name}: enemy level {} vs {}",
                pass.enemy_level, config["enemyLevel"]
            ));
        }
        let mut d = Vec::new();
        diff("", &mine, &theirs, &mut d);
        if !d.is_empty() {
            failures.push(format!("{name}:\n    {}", d.join("\n    ")));
        }
    }
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} builds differ", failures.len(), builds.len());
}
