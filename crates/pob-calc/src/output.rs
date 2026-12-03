//! The last step of PoB's `calcs.buildOutput` (`Calcs.lua`), after `perform`: the full DPS of
//! the skills marked for it, and values the passive tree shows (extra points, increased life,
//! mana and defences from the tree).

use pob_build::model::{Build, LoadContext};
use pob_mods::ModCfg;
use pob_types::ModType;
use serde_json::Value;

use crate::env::{Actor, Env, OutputValue};
use crate::tools::{Q, names};

/// The whole calculation of a build, as PoB's `calcs.buildOutput` in `MAIN` mode does it: setup,
/// `perform`, then the outputs added after it. The player's and enemy's outputs are in the
/// returned environment.
pub fn calculate<'c>(build: &Build, ctx: &'c LoadContext<'_>) -> Env<'c> {
    let mut env = crate::setup::init_env(build, ctx);
    crate::perform::perform(&mut env, &ctx.game.tables);
    build_output(&mut env);
    env
}

/// An actor's output table as JSON, by output name: numbers, booleans and strings, with
/// infinities written as `"inf"` and `"-inf"` (as the oracle's JSON does) and NaN as null.
pub fn output_json(actor: &Actor) -> Value {
    let map = actor
        .output
        .iter()
        .map(|(k, v)| {
            let value = match v {
                OutputValue::Num(n) if n.is_nan() => Value::Null,
                OutputValue::Num(n) if n.is_infinite() => {
                    Value::String(if *n > 0.0 { "inf" } else { "-inf" }.into())
                }
                OutputValue::Num(n) => serde_json::json!(n),
                OutputValue::Bool(b) => Value::Bool(*b),
                OutputValue::Str(s) => Value::String(s.clone()),
            };
            (k.clone(), value)
        })
        .collect();
    Value::Object(map)
}

/// The cost warnings for the main skill: `<Cost>Warning` when the pool it pays from (after
/// reservation; mana with energy shield when energy shield protects mana) can't pay its cost.
/// A skill that also reserves from the pool is only flagged when even the reserved part
/// wouldn't cover the cost.
///
/// PoB calculates every active skill as the main skill for this, and also lists the other
/// skills that can't be paid for; only the main skill's warnings are outputs it keeps as
/// numbers or flags. TODO: the lists (`<Cost>WarningList`), with every skill calculated
/// (T7.5).
fn cost_warnings(env: &mut Env<'_>) {
    let Some(skill) = &env.main_skill else { return };
    let protects = Q::player(env).flag("EnergyShieldProtectsMana");
    let mut warnings = Vec::new();
    for (pool, cost) in [
        ("LifeUnreserved", "LifeCost"),
        ("ManaUnreserved", "ManaCost"),
        ("Rage", "RageCost"),
        ("EnergyShield", "ESCost"),
    ] {
        let Some(cost_value) = env.player.get(cost) else { continue };
        let shield =
            if protects && cost == "ManaCost" { env.player.out("EnergyShield") } else { 0.0 };
        let total = shield + env.player.out(pool);
        if total >= cost_value {
            continue;
        }
        let raw_pool = pool.strip_suffix("Unreserved").unwrap_or(pool);
        let reserved = match skill.skill_data.get(&format!("{raw_pool}ReservedPercent")) {
            Some(pob_mods::DataValue::Number(n)) => Some(*n),
            _ => None,
        };
        let short = reserved
            .is_none_or(|r| total + (env.player.out(raw_pool) * r / 100.0).ceil() < cost_value);
        if short {
            warnings.push(format!("{cost}Warning"));
        }
    }
    if protects {
        env.player.set_bool("EnergyShieldProtectsMana", true);
    }
    for w in warnings {
        env.player.set_bool(&w, true);
    }
}

/// The outputs `calcs.buildOutput` adds in `MAIN` mode once `perform` has run.
pub fn build_output(env: &mut Env<'_>) {
    // TODO: PoB's `calcs.calcFullDPS` adds up the socket groups marked "include in full DPS"
    // (T7.5). Without such a group, both are 0.
    env.player.set("FullDPS", 0.0);
    env.player.set("FullDotDPS", 0.0);
    cost_warnings(env);
    let player = Q::player(env);
    let extra_points = player.sum(ModType::Base, &["ExtraPoints"]);
    // Increased stats from the passive tree only.
    let tree = ModCfg { source: Some("Tree".into()), ..ModCfg::default() };
    let inc = |list: &[&str]| player.q().sum(ModType::Inc, Some(&tree), &names(list));
    let values = [
        ("ExtraPoints", extra_points),
        ("Spec:LifeInc", inc(&["Life"])),
        ("Spec:ManaInc", inc(&["Mana"])),
        ("Spec:ArmourInc", inc(&["Armour", "ArmourAndEvasion"])),
        ("Spec:EvasionInc", inc(&["Evasion", "ArmourAndEvasion"])),
        ("Spec:EnergyShieldInc", inc(&["EnergyShield"])),
    ];
    for (k, v) in values {
        env.player.set(k, v);
    }
}
