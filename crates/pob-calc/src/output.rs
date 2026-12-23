//! The last step of PoB's `calcs.buildOutput` (`Calcs.lua`), after `perform`: the full DPS of
//! the skills marked for it, and values the passive tree shows (extra points, increased life,
//! mana and defences from the tree). In the main calculation, every skill is also calculated as
//! the main skill (through [`crate::skill_cache`]) to warn about costs the build can't pay.

use std::collections::BTreeMap;

use pob_build::model::{Build, LoadContext};
use pob_mods::ModCfg;
use pob_types::{ModType, SkillDataKey};
use serde_json::Value;

use crate::env::{Actor, CalcMode, Env, OutputValue};
use crate::tools::{Q, names};

/// The whole calculation of a build, as PoB's `calcs.buildOutput` in `MAIN` mode does it: setup,
/// `perform`, then the outputs added after it. The player's and enemy's outputs are in the
/// returned environment.
pub fn calculate<'c>(build: &'c Build, ctx: &'c LoadContext<'_>) -> Env<'c> {
    calculate_mode(build, ctx, CalcMode::Main)
}

/// [`calculate`] for one of PoB's calculations: the main one, or the Calcs tab's.
pub fn calculate_mode<'c>(build: &'c Build, ctx: &'c LoadContext<'_>, mode: CalcMode) -> Env<'c> {
    let mut env = crate::setup::init_env_mode(build, ctx, mode);
    crate::perform::perform(&mut env, &ctx.game.tables);
    build_output(&mut env);
    env
}

/// PoB's `calcs.getMiscCalculator`: calculations of the build with an override (a node added,
/// an item swapped in, ...) in the `CALCULATOR` mode, which node power, the tree's tooltips
/// and item comparisons compare with the build's. No breakdowns and no `buildOutput` extras;
/// the full DPS only when the build has skills counted in it.
///
/// Its calculations share one `CALCULATOR` skill cache, which lasts as long as the calculator
/// (PoB's lasts until the build's outputs are rebuilt), as PoB's do: the few reads in that mode
/// that don't calculate again (Saviour's Reflection's choice of skill) see what earlier
/// calculations left.
pub struct MiscCalculator<'c> {
    pub(crate) build: &'c Build,
    pub(crate) ctx: &'c LoadContext<'c>,
    used_full_dps: bool,
    cache: crate::skill_cache::SharedCache<'c>,
    /// The skills as calculated without an override (PoB's `MAIN` cache).
    main_cache: crate::skill_cache::SharedCache<'c>,
    /// The first pass: the build without an override (PoB's `calcBase`), with its full DPS.
    pub base: Env<'c>,
}

impl<'c> MiscCalculator<'c> {
    /// Sets the calculator up with PoB's first pass: the build calculated without an override,
    /// and whether it counts any skill in its full DPS.
    pub fn new(build: &'c Build, ctx: &'c LoadContext<'c>) -> MiscCalculator<'c> {
        let cache = crate::skill_cache::SharedCache::default();
        let mut env = crate::setup::init_env_override(
            build,
            ctx,
            CalcMode::Calculator,
            &std::rc::Rc::default(),
        );
        env.skill_cache = std::rc::Rc::clone(&cache);
        env.calculator_cache = std::rc::Rc::clone(&cache);
        crate::perform::perform(&mut env, &ctx.game.tables);
        let full = crate::full_dps::full_dps(&env);
        let used_full_dps = !full.skills.is_empty();
        if used_full_dps {
            env.player.set("FullDPS", full.combined);
            env.player.set("FullDotDPS", full.total_dot);
            env.full_dps = full;
        }
        // The unchanged build's skills, before calculations with overrides replace them.
        let main_cache = std::rc::Rc::new(std::cell::RefCell::new(cache.borrow().clone()));
        MiscCalculator { build, ctx, used_full_dps, cache, main_cache, base: env }
    }

    /// The build calculated with `calc_override`; `use_full_dps` (PoB's `useFullDPS ~=
    /// false`) adds the full DPS outputs.
    pub fn calc(&self, calc_override: crate::env::CalcOverride, use_full_dps: bool) -> Env<'c> {
        self.calc_build(self.build, calc_override, use_full_dps)
    }

    /// [`Self::calc`] for a changed copy of the build. PoB has no override for a gem switched
    /// off or a config option: it changes the build itself, calculates, and changes it back.
    /// `changed` must live as long as the build, as the calculator's skill cache can keep what
    /// was calculated from it.
    pub fn calc_build(
        &self,
        changed: &'c Build,
        mut calc_override: crate::env::CalcOverride,
        use_full_dps: bool,
    ) -> Env<'c> {
        // The socket groups stay the build's (PoB makes them in its main calculation only).
        if calc_override.base_groups.is_none() {
            calc_override.base_groups = Some(std::rc::Rc::clone(&self.base.granted_groups));
        }
        let ov = std::rc::Rc::new(calc_override);
        let mut env = crate::setup::init_env_override(changed, self.ctx, CalcMode::Calculator, &ov);
        env.skill_cache = std::rc::Rc::clone(&self.cache);
        env.calculator_cache = std::rc::Rc::clone(&self.cache);
        env.main_cache = Some(std::rc::Rc::clone(&self.main_cache));
        crate::perform::perform(&mut env, &self.ctx.game.tables);
        if use_full_dps && self.used_full_dps {
            let full = crate::full_dps::full_dps(&env);
            env.player.set("FullDPS", full.combined);
            env.player.set("FullDotDPS", full.total_dot);
            env.full_dps = full;
        }
        env
    }

    /// The first pass of a calculator for a changed build (PoB's `getMiscCalculator` once more).
    /// Unlike in [`Self::calc_build`], whether there is a full DPS depends on the changed build: a
    /// socket group that is added can bring one.
    pub(crate) fn calc_fresh(
        &self,
        changed: &'c Build,
        calc_override: crate::env::CalcOverride,
        use_full_dps: bool,
    ) -> Env<'c> {
        let mut env = self.calc_build(changed, calc_override, false);
        if use_full_dps {
            let full = crate::full_dps::full_dps(&env);
            if !full.skills.is_empty() {
                env.player.set("FullDPS", full.combined);
                env.player.set("FullDotDPS", full.total_dot);
                env.full_dps = full;
            }
        }
        env
    }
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
    use crate::skill_cache::{build_active_skill, cached, skill_uuid};
    let main_name = env.main_skill.as_ref().map(|s| s.effects[0].skill.name.clone());
    let protects = Q::player(env).flag("EnergyShieldProtectsMana");
    let mut flags: Vec<String> = Vec::new();
    let mut lists: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut any_cached = false;
    for i in 0..env.active_skills.len() {
        // Each skill calculated as the main skill (the main one is cached by its own
        // calculation).
        let skill = &env.active_skills[i];
        let uuid = skill_uuid(skill);
        let name = skill.effects[0].skill.name.clone();
        if cached(env, &uuid).is_none() {
            build_active_skill(env, &uuid, &[]);
        }
        let Some(entry) = cached(env, &uuid) else { continue };
        any_cached = true;
        for (pool, cost) in [
            ("LifeUnreserved", "LifeCost"),
            ("ManaUnreserved", "ManaCost"),
            ("Rage", "RageCost"),
            ("EnergyShield", "ESCost"),
        ] {
            let Some(cost_value) = entry.get(cost) else { continue };
            let shield =
                if protects && cost == "ManaCost" { env.player.out("EnergyShield") } else { 0.0 };
            let total = shield + env.player.out(pool);
            if total >= cost_value {
                continue;
            }
            // A skill that also reserves from the pool: is there room for the cost before
            // the reservation?
            let raw_pool = pool.strip_suffix("Unreserved").unwrap_or(pool);
            let reserved = entry.main_skill.as_ref().and_then(|s| {
                let key = SkillDataKey::from_name(&format!("{raw_pool}ReservedPercent"))?;
                match s.skill_data.get(&key) {
                    Some(pob_mods::DataValue::Number(n)) => Some(*n),
                    _ => None,
                }
            });
            let short = reserved
                .is_none_or(|r| total + (env.player.out(raw_pool) * r / 100.0).ceil() < cost_value);
            if short {
                if main_name.as_deref() == Some(name.as_str()) {
                    flags.push(format!("{cost}Warning"));
                }
                lists.entry(format!("{cost}WarningList")).or_default().push(name.clone());
            }
        }
        for (pool, cost) in [
            ("LifeUnreservedPercent", "LifePercentCost"),
            ("ManaUnreservedPercent", "ManaPercentCost"),
        ] {
            if let Some(cost_value) = entry.get(cost)
                && env.player.get(pool).unwrap_or(0.0) < cost_value
            {
                lists
                    .entry(format!("{cost}PercentCostWarningList"))
                    .or_default()
                    .push(name.clone());
            }
        }
    }
    // PoB's `Flag` gives nil, not false, without the mod, so the output only exists when set.
    if any_cached && protects {
        env.player.set_bool("EnergyShieldProtectsMana", true);
    }
    for w in flags {
        env.player.set_bool(&w, true);
    }
    env.cost_warning_lists = lists;
}

/// The outputs `calcs.buildOutput` adds once `perform` has run: in `MAIN` mode the cost
/// warnings and the passive tree's values, in the Calcs tab's calculation the lists of buffs.
pub fn build_output(env: &mut Env<'_>) {
    // The skills marked "Include in Full DPS", added up (`calcs.calcFullDPS`).
    let full = crate::full_dps::full_dps(env);
    env.player.set("FullDPS", full.combined);
    env.player.set("FullDotDPS", full.total_dot);
    env.full_dps = full;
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
