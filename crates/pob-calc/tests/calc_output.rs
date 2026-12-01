//! The calc output checked against Path of Building.
//!
//! The fixture `tests/fixtures/calc_output.json.gz` holds PoB's player and enemy output tables,
//! the player's conditions and the main skill after a full calculation of a new build and of
//! every committed build. Regenerate it with `cargo run -p pob-export -- export --only
//! calc_output`.
//!
//! The port doesn't merge tree nodes, items or socket groups into the calculation yet, so only
//! builds without them are compared, on the outputs ported so far.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{Build, LoadContext, load_build};
use pob_calc::env::OutputValue;
use pob_calc::{init_env, perform};
use serde_json::Value;

/// The outputs `perform` computes so far.
const FIELDS: &[&str] = &[
    "Str",
    "Dex",
    "Int",
    "LowestAttribute",
    "TotalAttr",
    "Devotion",
    "Life",
    "Mana",
    "LowLifePercentage",
    "FullLifePercentage",
    "LowestOfMaximumLifeAndMaximumMana",
    "MaximumLifeManaDifference",
    "WarcryPower",
    "LootQuantityNormalEnemies",
    "LootRarityMagicEnemies",
    "LifeReserved",
    "LifeReservedPercent",
    "LifeUnreserved",
    "LifeUnreservedPercent",
    "LifeUncancellableReservation",
    "LifeCancellableReservation",
    "ManaReserved",
    "ManaReservedPercent",
    "ManaUnreserved",
    "ManaUnreservedPercent",
    "ManaUncancellableReservation",
    "ManaCancellableReservation",
];

/// The charge outputs, for the player and the enemy.
const CHARGE_FIELDS: &[&str] = &[
    "PowerChargesMin",
    "PowerChargesMax",
    "PowerChargesDuration",
    "FrenzyChargesMin",
    "FrenzyChargesMax",
    "FrenzyChargesDuration",
    "EnduranceChargesMin",
    "EnduranceChargesMax",
    "EnduranceChargesDuration",
    "SiphoningChargesMax",
    "ChallengerChargesMax",
    "BlitzChargesMax",
    "InspirationChargesMax",
    "CrabBarriersMax",
    "BrutalChargesMin",
    "BrutalChargesMax",
    "BrineChargesMax",
    "AbsorptionChargesMin",
    "AbsorptionChargesMax",
    "AfflictionChargesMin",
    "AfflictionChargesMax",
    "BloodChargesMax",
    "SpiritChargesMax",
    "SpiritInfusionsMax",
    "PowerCharges",
    "FrenzyCharges",
    "EnduranceCharges",
    "SiphoningCharges",
    "ChallengerCharges",
    "BlitzCharges",
    "InspirationCharges",
    "GhostShrouds",
    "BrutalCharges",
    "BrineCharges",
    "AbsorptionCharges",
    "AfflictionCharges",
    "BloodCharges",
    "SpiritCharges",
    "SpiritInfusions",
    "CrabBarriers",
    "RemovablePowerCharges",
    "RemovableFrenzyCharges",
    "RemovableEnduranceCharges",
    "TotalCharges",
    "RemovableTotalCharges",
];

/// Numbers equal at 14 significant digits, as PoB's outputs are compared everywhere.
fn same_number(a: f64, b: f64) -> bool {
    // `==` first, so -0 equals 0 (JSON writes Lua's -0 as 0).
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Whether the build has nothing the port doesn't calculate yet: no passives beyond the class
/// start, no items and no socket groups.
fn supported(build: &Build) -> bool {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let no_nodes = spec.is_none_or(|s| s.spec.alloc.len() <= 1);
    let no_groups = build.skills.sets.iter().all(|s| s.groups.is_empty());
    no_nodes && build.items.items.is_empty() && no_groups
}

#[test]
fn calc_output_matches_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/calc_output.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);

    let mut checked = 0;
    let mut failures = Vec::new();
    for pob in fixture["builds"].as_array().unwrap() {
        let name = pob["file"].as_str().unwrap();
        let xml = if name == "<new build>" {
            "<PathOfBuilding><Build/></PathOfBuilding>".to_string()
        } else {
            std::fs::read_to_string(root().join(name)).unwrap()
        };
        let build = load_build(&xml, &ctx).unwrap();
        if !supported(&build) {
            continue;
        }
        checked += 1;
        let mut env = init_env(&build, &ctx);
        perform(&mut env, &game.tables);

        let main = env.main_skill.as_ref().map(|s| s.effects[0].skill_id.as_str());
        if main != pob["mainSkill"].as_str() {
            failures.push(format!("{name}: main skill ours {main:?} pob {}", pob["mainSkill"]));
        }
        let player_fields = FIELDS.iter().chain(CHARGE_FIELDS);
        let fields = player_fields.map(|f| ("player", &env.player, *f));
        let enemy_fields = CHARGE_FIELDS.iter().map(|f| ("enemy", &env.enemy, *f));
        for (side, actor, field) in fields.chain(enemy_fields) {
            if !actor.output.contains_key(field) {
                failures.push(format!("{name}: {side} {field} missing"));
            }
        }
        // How much of PoB's output the port covers so far (shown with `--nocapture`).
        let count = |side: &str| pob[side].as_object().map_or(0, |o| o.len());
        eprintln!(
            "{name}: {} of {} player outputs, {} of {} enemy outputs",
            env.player.output.len(),
            count("player"),
            env.enemy.output.len(),
            count("enemy")
        );
        // `POB_CALC_MISSING=1` lists the outputs PoB has and the port doesn't compute yet.
        if std::env::var_os("POB_CALC_MISSING").is_some() {
            let missing: Vec<&String> = pob["player"]
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys())
                .filter(|k| !env.player.output.contains_key(k.as_str()))
                .collect();
            eprintln!("{name}: missing {missing:?}");
        }
        // Every output the port computes must equal PoB's.
        for (side, actor) in [("player", &env.player), ("enemy", &env.enemy)] {
            for (field, ours) in &actor.output {
                let theirs = &pob[side][field];
                let same = match ours {
                    OutputValue::Num(a) => theirs.as_f64().is_some_and(|b| same_number(*a, b)),
                    OutputValue::Bool(a) => theirs.as_bool() == Some(*a),
                };
                if !same {
                    failures.push(format!("{name}: {side} {field} ours {ours:?} pob {theirs}"));
                }
            }
        }
        let ours: BTreeSet<String> = env
            .player
            .mod_db
            .conditions
            .iter()
            .filter(|(_, v)| **v)
            .map(|(k, _)| k.as_str().to_string())
            .collect();
        let theirs: BTreeSet<String> = pob["conditions"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, v)| v.as_bool() == Some(true))
            .map(|(k, _)| k.clone())
            .collect();
        if ours != theirs {
            let missing: Vec<_> = theirs.difference(&ours).collect();
            let extra: Vec<_> = ours.difference(&theirs).collect();
            failures.push(format!("{name}: conditions missing {missing:?} extra {extra:?}"));
        }
    }
    assert!(checked >= 3, "only {checked} builds checked");
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}
