//! The last step of PoB's `calcs.buildOutput` (`Calcs.lua`), after `perform`: the full DPS of
//! the skills marked for it, and values the passive tree shows (extra points, increased life,
//! mana and defences from the tree).

use pob_build::model::{Build, LoadContext};
use pob_mods::ModCfg;
use pob_types::ModType;
use serde_json::Value;

use crate::env::{Actor, CalcMode, Env, OutputValue};
use crate::tools::{Q, names};

/// The whole calculation of a build, as PoB's `calcs.buildOutput` in `MAIN` mode does it: setup,
/// `perform`, then the outputs added after it. The player's and enemy's outputs are in the
/// returned environment.
pub fn calculate<'c>(build: &Build, ctx: &'c LoadContext<'_>) -> Env<'c> {
    calculate_mode(build, ctx, CalcMode::Main)
}

/// [`calculate`] for one of PoB's calculations: the main one, or the Calcs tab's.
pub fn calculate_mode<'c>(build: &Build, ctx: &'c LoadContext<'_>, mode: CalcMode) -> Env<'c> {
    let mut env = crate::setup::init_env_mode(build, ctx, mode);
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

/// The flags that put a state into the Calcs tab's "Combat Buffs" list, with its name there.
const COMBAT_STATES: &[(&str, &str)] = &[
    ("Fortify", "Fortify"),
    ("Onslaught", "Onslaught"),
    ("UnholyMight", "Unholy Might"),
    ("ChaoticMight", "Chaotic Might"),
    ("Tailwind", "Tailwind"),
    ("Adrenaline", "Adrenaline"),
    ("AlchemistsGenius", "Alchemist's Genius"),
    ("HerEmbrace", "Her Embrace"),
    ("AccelerationShrine", "Acceleration Shrine"),
    ("BrutalShrine", "Brutal Shrine"),
    ("DiamondShrine", "Diamond Shrine"),
    ("DivineShrine", "Divine Shrine"),
    ("EchoingShrine", "Echoing Shrine"),
    ("GloomShrine", "Gloom Shrine"),
    ("GreaterFreezingShrine", "Greater Freezing Shrine"),
    ("GreaterShockingShrine", "Greater Shocking Shrine"),
    ("GreaterSkeletalShrine", "Greater Skeletal Shrine"),
    ("ImpenetrableShrine", "Impenetrable Shrine"),
    ("MassiveShrine", "Massive Shrine"),
    ("ReplenishingShrine", "Replenishing Shrine"),
    ("ResistanceShrine", "Resistance Shrine"),
    ("ResonatingShrine", "Resonating Shrine"),
    ("LesserAccelerationShrine", "Lesser Acceleration Shrine"),
    ("LesserBrutalShrine", "Lesser Brutal Shrine"),
    ("LesserImpenetrableShrine", "Lesser Impenetrable Shrine"),
    ("LesserMassiveShrine", "Lesser Massive Shrine"),
    ("LesserReplenishingShrine", "Lesser Replenishing Shrine"),
    ("LesserResistanceShrine", "Lesser Resistance Shrine"),
    ("BloodShrineOfRats", "Blood Shrine of Rats"),
    ("BloodShrineOfLocusts", "Blood Shrine of Locusts"),
    ("BloodShrineOfToads", "Blood Shrine of Toads"),
    ("BloodShrineOfCrows", "Blood Shrine of Crows"),
    ("BloodShrineOfBats", "Blood Shrine of Bats"),
    // Elusive comes after the buff names are collected in PoB, but goes in the same list.
    ("Elusive", "Elusive"),
];

/// The Calcs tab's lists (the `CALCS` branch of `calcs.buildOutput`): `BuffList` (buffs on
/// the player), `CombatList` (charges and combat states) and `CurseList` (debuffs and curses
/// on the enemy), each joined with ", ".
///
/// PoB checks a few charges against the main calculation's usage table (`multipliersUsed`);
/// this calculation's own is used here.
fn calcs_lists(env: &mut Env<'_>) {
    let p = &env.player;
    let mut combat = Vec::new();
    for (key, name) in [
        ("PowerCharges", "Power Charges"),
        ("AbsorptionCharges", "Absorption Charges"),
        ("FrenzyCharges", "Frenzy Charges"),
        ("AfflictionCharges", "Affliction Charges"),
        ("EnduranceCharges", "Endurance Charges"),
        ("BrutalCharges", "Brutal Charges"),
        ("BrineCharges", "Brine Charges"),
        ("SiphoningCharges", "Siphoning Charges"),
        ("ChallengerCharges", "Challenger Charges"),
        ("BlitzCharges", "Blitz Charges"),
    ] {
        if p.out(key) > 0.0 {
            // Lua's `%d` drops the fraction.
            combat.push(format!("{} {name}", p.out(key).trunc() as i64));
        }
    }
    let used = crate::config_view::usage(env);
    let used_count = |mult: &str, key: &str, name: &str, list: &mut Vec<String>| {
        if used.multipliers.contains(mult) {
            list.push(format!("{} {name}", p.out(key).trunc() as i64));
        }
    };
    used_count("InspirationCharge", "InspirationCharges", "Inspiration Charges", &mut combat);
    for (key, name) in [("GhostShrouds", "Ghost Shrouds"), ("CrabBarriers", "Crab Barriers")] {
        if p.out(key) > 0.0 {
            combat.push(format!("{} {name}", p.out(key).trunc() as i64));
        }
    }
    used_count("BloodCharge", "BloodCharges", "Blood Charges", &mut combat);
    used_count("SpiritCharge", "SpiritCharges", "Spirit Charges", &mut combat);
    used_count("SpiritInfusion", "SpiritInfusions", "Spirit Infusions", &mut combat);
    if let Some(skill) = &env.main_skill {
        let q = pob_mods::ModQuery::new(&skill.mods).with_parent(&p.mod_db);
        if q.flag(Some(&skill.cfg), &names(&["Cruelty"])) {
            combat.push("Cruelty".into());
        }
    }
    let player = Q::player(env);
    for (flag, name) in COMBAT_STATES {
        if player.flag(flag) {
            combat.push((*name).to_string());
        }
    }
    let mut buffs = env.buff_names.clone();
    buffs.sort();
    // Debuffs sorted by name, with their stacks; then the curses in slot order.
    let mut debuffs = env.debuff_names.clone();
    debuffs.sort_by(|a, b| a.0.cmp(&b.0));
    let mut curses: Vec<String> = debuffs
        .into_iter()
        .map(|(name, stacks)| {
            if stacks > 0.0 {
                let s = if stacks > 1.0 { "s" } else { "" };
                format!("{name} ({} stack{s})", pob_modparser::lua_rt::fmt_num(stacks))
            } else {
                name
            }
        })
        .collect();
    curses.extend(env.curse_slot_names.iter().cloned());
    env.player.set_str("BuffList", &buffs.join(", "));
    env.player.set_str("CombatList", &combat.join(", "));
    env.player.set_str("CurseList", &curses.join(", "));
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

/// The outputs `calcs.buildOutput` adds once `perform` has run: in `MAIN` mode the cost
/// warnings and the passive tree's values, in the Calcs tab's calculation the lists of buffs.
pub fn build_output(env: &mut Env<'_>) {
    // TODO: PoB's `calcs.calcFullDPS` adds up the socket groups marked "include in full DPS"
    // (T7.5). Without such a group, both are 0.
    env.player.set("FullDPS", 0.0);
    env.player.set("FullDotDPS", 0.0);
    if env.mode == CalcMode::Calcs {
        calcs_lists(env);
        return;
    }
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
