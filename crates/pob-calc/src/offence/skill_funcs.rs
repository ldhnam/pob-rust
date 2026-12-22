//! The skill functions in PoB's skill data (`Data/Skills/*.lua`), ported by hand.
//!
//! Some skills carry small Lua functions that PoB's `calcs.offence` runs at fixed points:
//! - `initialFunc`, at the start (Cyclone's melee range, Blood Sacrament's stages);
//! - `preSkillTypeFunc`, before the skill type stats (Bane's curse count, Rage Vortex);
//! - `preDamageFunc`, after the costs and before the damage passes: most of them set how often
//!   the skill hits (`hitTimeOverride`, `hitTimeMultiplier`), a DPS multiplier
//!   (`dpsMultiplier`), added damage from life or mana, or extra mods;
//! - `postCritFunc`, in each damage pass after crits (Kinetic Fusillade, Lightning Tendrils);
//! - Explosive Arrow's `explosiveArrowFunc`, in each damage pass before crits (its fuses);
//! - `preDotFunc`, before the skill's own damage over time (no skill has one now).
//!
//! PoB looks a function up on the active skill's granted effect; here [`lookup`] maps the skill
//! id to its port, so skills that share a function (the transfigured versions, Vaal versions)
//! share the Rust function too. They write the same outputs and skill data as PoB's; the text of
//! PoB's breakdowns is left out, apart from the outputs some breakdown blocks set.
//!
//! This is a child module of [`super`] (`offence.rs`), so it can use that file's private
//! helpers (`SkillQ`, `data_num`, ...).

use std::collections::BTreeMap;

use pob_mods::{DataValue, ListValue, Mod, ModQuery, ModStorage, ModValue, Tag};
use pob_types::{
    KeywordFlags, ModFlags, ModName, ModType, SkillDataKey as Key, SkillFlag, SkillType, Var,
};
use serde_json::Value;

use super::damage::pget;
use super::{ActiveSkill, PassTarget, SkillQ, data_num, skill_duration};
use crate::env::{CalcActor, Env};
use crate::tools::{Q, floor_dec, misc, names, round};

/// The points in `calcs.offence` where PoB runs a skill's Lua function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillFunc {
    /// `initialFunc`, at the start of offence.
    Initial,
    /// `preSkillTypeFunc`, before the skill type stats.
    PreSkillType,
    /// `preDamageFunc`, before the damage passes.
    PreDamage,
    /// `postCritFunc`, in each damage pass after crits.
    PostCrit,
    /// Explosive Arrow's `explosiveArrowFunc`, in each damage pass before crits.
    ExplosiveArrow,
    /// `preDotFunc`, before the skill's own damage over time. No skill has one in the data
    /// PoB ships now.
    PreDot,
}

/// A ported skill function. The pass target is where a function inside a damage pass reads and
/// writes its pass's own outputs (`PassTarget::Main` for the functions before the passes).
type Func = fn(&mut Env<'_>, &mut ActiveSkill<'_>, PassTarget, &BTreeMap<String, Value>);

/// Whether the skill with this granted effect id has a function at this point (PoB's
/// `grantedEffect[name] ~= nil`).
pub fn has_skill_func(skill_id: &str, func: SkillFunc) -> bool {
    lookup(skill_id, func).is_some()
}

/// Runs the main skill's function for this point, if it has one (PoB's `runSkillFunc`). PoB
/// looks only at the active effect, never at the supports.
pub(super) fn run(
    func: SkillFunc,
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    target: PassTarget,
    tables: &BTreeMap<String, Value>,
) {
    if let Some(f) = lookup(&skill.effects[0].skill_id, func) {
        f(env, skill, target, tables);
    }
}

/// The port of each skill's function, by granted effect id.
fn lookup(skill_id: &str, func: SkillFunc) -> Option<Func> {
    use SkillFunc::*;
    // A closure that captures nothing converts to a plain function pointer (`Func`), so the
    // shared functions can take extra arguments (the mod source, a stage name) this way.
    let f: Func = match (func, skill_id) {
        (Initial, "Cyclone" | "VaalCyclone") => |e, s, _, _| cyclone(e, s, "Skill:Cyclone"),
        (Initial, "CycloneAltX") => |e, s, _, _| cyclone(e, s, "Skill:CycloneAltX"),
        (Initial, "BloodSacramentUnique") => blood_sacrament,
        (PreSkillType, "Bane" | "BaneAltX") => bane,
        (PreSkillType, "RageVortex") => rage_vortex,
        (PostCrit, "KineticFusillade" | "KineticFusilladeAltX") => kinetic_fusillade_post_crit,
        (PostCrit, "LightningTendrilsAltX") => lightning_tendrils_post_crit,
        (ExplosiveArrow, "ExplosiveArrow") => explosive_arrow,
        (PreDamage, id) => return pre_damage(id),
        _ => return None,
    };
    Some(f)
}

/// The `preDamageFunc` ports.
fn pre_damage(skill_id: &str) -> Option<Func> {
    let f: Func = match skill_id {
        "Barrage" | "BarrageAltX" | "BlastRain" | "VaalLightningArrow" => projectiles_part_2,
        "BladeBlast" | "BladeBlastAltX" => blade_blast,
        "BladeFlurry" | "BladeFlurryAltX" => blade_flurry,
        "BladeVortex" => blade_vortex,
        "VaalBladeVortex" => vaal_blade_vortex,
        "BladefallAltZ" => bladefall_volleys,
        "ChargedDash" => |e, s, _, _| charged_dash(e, s, "Skill:ChargedDash"),
        "ChargedDashAltX" => |e, s, _, _| charged_dash(e, s, "Skill:ChargedDashAltX"),
        "Cremation" | "CremationAltX" => |e, s, _, _| {
            if s.skill_part == Some(1) {
                cremation(e, s);
            }
        },
        "CremationAltY" => |e, s, _, _| cremation(e, s),
        "ExplosiveTrap" | "ExplosiveTrapAltX" => explosive_trap,
        "FlamethrowerTrap" => flamethrower_trap,
        "FlamethrowerTrapAltX" => flamethrower_trap_alt_x,
        "LancingSteel" => |e, s, _, _| lancing_steel(e, s, "Skill:LancingSteel"),
        "LancingSteelAltX" => |e, s, _, _| lancing_steel(e, s, "Skill:LancingSteelAltX"),
        "StormRain" | "StormRainAltX" | "StormRainAltY" => storm_rain,
        "ScourgeArrow" => scourge_arrow,
        "SeismicTrap" => |e, s, _, t| pulsing_trap(e, s, t, PulseTrap::Seismic),
        "SeismicTrapAltX" => seismic_trap_alt_x,
        "LightningSpireTrap" => |e, s, _, t| pulsing_trap(e, s, t, PulseTrap::Spire),
        "LightningSpireTrapAltX" => |e, s, _, t| pulsing_trap(e, s, t, PulseTrap::SpireAltX),
        "LightningSpireTrapAltY" => |e, s, _, t| pulsing_trap(e, s, t, PulseTrap::SpireAltY),
        "ShrapnelBallista" | "ShrapnelBallistaAltX" => shrapnel_ballista,
        "ToxicRain" | "ToxicRainAltX" | "ToxicRainAltY" => toxic_rain,
        "TornadoShot" => tornado_shot,
        "PoisonousConcoction" | "PoisonousConcoctionAltX" => poisonous_concoction,
        "Tornado" => |_, s, _, _| set(s, Key::HitTimeOverride, num(s, Key::DamageInterval)),
        "TornadoAltY" => tornado_alt_y,
        "BrandSupport"
        | "ArmageddonBrand"
        | "ArmageddonBrandAltY"
        | "PenanceBrandAltX"
        | "PenanceBrandAltY"
        | "StormBrand"
        | "StormBrandAltX" => brand_activation,
        "BallLightning" => ball_lightning,
        "BallLightningAltX" => ball_lightning_alt_x,
        "BallLightningAltY" => ball_lightning_alt_y,
        "BlazingSalvo" => |e, s, _, _| times_projectiles(e, s, &[2]),
        "Bodyswap" | "BodyswapAltX" => bodyswap,
        "DarkPact" => dark_pact,
        "DarkPactAltX" => dark_pact_alt_x,
        "DivineIre" => |e, s, _, _| divine_ire(e, s, "Multiplier:DivineIreStage", true),
        "DivineIreAltX" => {
            |e, s, _, _| divine_ire(e, s, "Multiplier:DivineIreofHolyLightningStage", true)
        }
        "DivineIreAltY" => {
            |e, s, _, _| divine_ire(e, s, "Multiplier:DivineIreofDisintegrationStage", false)
        }
        "EyeOfWinter" => |e, s, _, _| eye_of_winter(e, s, "Skill:EyeOfWinter"),
        "EyeOfWinterAltX" => |e, s, _, _| eye_of_winter(e, s, "Skill:EyeOfWinterAltX"),
        "EyeOfWinterAltY" => |e, s, _, _| eye_of_winter(e, s, "Skill:EyeOfWinterAltY"),
        "Flameblast" => |e, s, _, _| flameblast(e, s, "Multiplier:FlameblastStage"),
        "FlameblastAltX" => |e, s, _, _| flameblast(e, s, "Multiplier:FlameblastofCelerityStage"),
        "FlameblastAltY" => {
            |e, s, _, _| flameblast(e, s, "Multiplier:FlameblastofContractionStage")
        }
        "ForbiddenRite" => |e, s, _, _| forbidden_rite(e, s, true),
        "ForbiddenRiteAltX" => |e, s, _, _| forbidden_rite(e, s, false),
        "FreezingPulse" => freezing_pulse,
        "FrostBombAltY" => frost_bomb_alt_y,
        "GalvanicField" | "GalvanicFieldAltX" => {
            |_, s, _, _| set(s, Key::HitTimeOverride, num(s, Key::RepeatFrequency))
        }
        "Hydrosphere" => hydrosphere,
        "HeraldOfThunder" => |e, s, _, _| repeat_frequency(e, s, "HeraldStormFrequency"),
        "IceSpear" | "IceSpearAltX" => |e, s, _, _| times_projectiles(e, s, &[3, 4]),
        "Incinerate" => |e, s, _, _| incinerate(e, s, "Multiplier:IncinerateStage"),
        "IncinerateAltX" => |e, s, _, _| incinerate(e, s, "Multiplier:IncinerateofExpanseStage"),
        "IncinerateAltY" => |e, s, _, _| incinerate(e, s, "Multiplier:IncinerateofVentingStage"),
        "KineticFusillade" => |e, s, _, _| kinetic_fusillade(e, s, "Skill:KineticFusillade"),
        "KineticFusilladeAltX" => {
            |e, s, _, _| kinetic_fusillade(e, s, "Skill:KineticFusilladeAltX")
        }
        "LightningTendrilsAltX" => lightning_tendrils,
        "Manabond" => manabond,
        "OrbOfStorms" => orb_of_storms,
        "PenanceBrand" => penance_brand,
        "RighteousFire" => righteous_fire,
        "RighteousFireAltX" => righteous_fire_alt_x,
        "VaalRighteousFire" => vaal_righteous_fire,
        "Spark" | "SparkAltX" | "SparkAltY" => spark,
        "StormBurst" => storm_burst,
        "StormBurstAltX" => storm_burst_alt_x,
        "VoidSphere" | "VoidSphereAltX" => {
            |e, s, _, _| repeat_frequency(e, s, "VoidSphereFrequency")
        }
        "VoltaxicBurst" => {
            |e, s, _, _| per_100ms_damage(e, s, "VoltaxicDurationIncDamage", "Skill:VoltaxicBurst")
        }
        // Without a cooldown this sets nothing (PoB assigns nil).
        "Vortex" | "VortexAltX" | "LightningBolt" => |e, s, _, _| match e.player.get("Cooldown") {
            Some(cooldown) => set(s, Key::HitTimeOverride, cooldown),
            None => {
                s.skill_data.remove(&Key::HitTimeOverride);
            }
        },
        "WaveOfConviction" => |e, s, _, t| wave_of_conviction(e, s, t, "Skill:WaveOfConviction"),
        "WaveOfConvictionAltY" => {
            |e, s, _, t| wave_of_conviction(e, s, t, "Skill:WaveOfConvictionAltY")
        }
        "WinterOrb" => winter_orb,
        "WintertideBrand" => wintertide_brand,
        "Earthquake" => {
            |e, s, _, _| per_100ms_damage(e, s, "EarthquakeDurationIncDamage", "Skill:Earthquake")
        }
        "FrozenSweep" => |e, s, _, t| frozen_sweep(e, s, t, "Frozen Legion"),
        "FrozenSweepAltX" => |e, s, _, t| frozen_sweep(e, s, t, "Frozen Legion of Rallying"),
        "HeraldOfAsh" => herald_of_ash,
        "InfernalBlow" => |e, s, _, _| infernal_blow(e, s, "Skill:InfernalBlow"),
        "InfernalBlowAltX" => |e, s, _, _| infernal_blow(e, s, "Skill:InfernalBlowAltX"),
        "MoltenShell" => |_, s, _, _| molten_shell(s, Key::MoltenShellDamageMitigated),
        "VaalMoltenShell" => |_, s, _, _| molten_shell(s, Key::VaalMoltenShellDamageMitigated),
        "MoltenStrike" => |e, s, _, _| molten_strike(e, s, false),
        "MoltenStrikeAltX" => |e, s, _, _| molten_strike(e, s, true),
        "Perforate" | "PerforateAltX" | "PerforateAltY" => |_, s, _, _| {
            set(s, Key::DpsMultiplier, opt(s, Key::DpsMultiplier).unwrap_or(1.0).max(1.0))
        },
        "StaticStrike" => |e, s, _, _| {
            if s.skill_part == Some(2) {
                repeat_frequency(e, s, "StaticStrikeFrequency");
            }
        },
        // Minion skills that go off once per summon: the summoning skill's summon speed (PoB's
        // `summonSpeed or 1`).
        "GAZombieCorpseGroundImpact" | "MinionInstability" => {
            |_, s, _, _| set(s, Key::HitTimeOverride, 1.0 / s.summon_speed.unwrap_or(1.0))
        }
        "DeathWish" => |e, s, _, _| {
            if s.skill_part == Some(2) {
                let bonus = e.player.out("Life") * num(s, Key::SelfFireExplosionLifeMultiplier);
                set(s, Key::FireBonusMin, bonus);
                set(s, Key::FireBonusMax, bonus);
            }
        },
        "HeraldOfTheBreach" => |e, s, _, _| repeat_frequency(e, s, "PulseFrequencyPerPressure"),
        "EnemyExplode" => enemy_explode,
        "AzmeriHydraBarrage" => {
            |e, s, _, _| set(s, Key::DpsMultiplier, e.player.out("ProjectileCount"))
        }
        "AvengingFlame" => avenging_flame,
        _ => return None,
    };
    Some(f)
}

// Helpers shared by the functions.

/// A skill data number (PoB's `skillData[key]`), `None` when unset.
fn opt(s: &ActiveSkill<'_>, key: Key) -> Option<f64> {
    data_num(&s.skill_data, key)
}

/// A skill data number PoB's function expects to be set. Lua would fail on a missing one; it
/// counts as 0 here.
fn num(s: &ActiveSkill<'_>, key: Key) -> f64 {
    opt(s, key).unwrap_or(0.0)
}

/// Sets a skill data number.
fn set(s: &mut ActiveSkill<'_>, key: Key, value: f64) {
    s.skill_data.insert(key, DataValue::Number(value));
}

/// `skillData.dpsMultiplier = (skillData.dpsMultiplier or 1) * m`.
fn times_dps(s: &mut ActiveSkill<'_>, m: f64) {
    set(s, Key::DpsMultiplier, opt(s, Key::DpsMultiplier).unwrap_or(1.0) * m);
}

/// The ending many functions share: a DPS multiplier other than 1 multiplies both the skill's
/// `dpsMultiplier` and the `SkillDPSMultiplier` output.
fn apply_dps_multiplier(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, m: f64) {
    if m != 1.0 {
        times_dps(s, m);
        let shown = env.player.get("SkillDPSMultiplier").unwrap_or(1.0) * m;
        env.player.set("SkillDPSMultiplier", shown);
    }
}

/// A mod for the skill's mod list (PoB's `skillModList:NewMod(name, type, value, source)`).
fn skill_mod(name: &str, ty: ModType, value: f64, source: &str) -> Mod {
    Mod::new(ModName::new(name), ty, value).with_source(source)
}

/// A mod tag from its JSON form, as PoB writes it in Lua.
fn tag(json: serde_json::Value) -> Tag {
    serde_json::from_value(json).expect("a valid tag")
}

/// PoB's `{ type = "DistanceRamp", ramp = ... }`.
fn distance_ramp(ramp: [[f64; 2]; 2]) -> Tag {
    tag(serde_json::json!({ "type": "DistanceRamp", "ramp": ramp }))
}

/// The skill's enemy radius (`Override(skillCfg, "EnemyRadius") or Sum("BASE", ...)`).
fn enemy_radius(q: &SkillQ<'_>, s: &ActiveSkill<'_>) -> f64 {
    let cfg = Some(&s.cfg);
    q.override_number(cfg, "EnemyRadius")
        .unwrap_or_else(|| q.sum(ModType::Base, cfg, &["EnemyRadius"]))
}

/// The chance that an area landing at random within `spread` reaches the enemy (the
/// `hitChance` the trap functions define; not the attack hit chance). The `- 1` is PoB's: game
/// coordinates are whole numbers, and areas that only touch don't hit.
fn area_hit_chance(enemy_radius: f64, area_radius: f64, spread_radius: f64) -> f64 {
    let reach = area_radius + enemy_radius - 1.0;
    (reach * reach / (spread_radius * spread_radius)).min(1.0)
}

/// `skillData.hitTimeOverride = repeatFrequency / (1 + Sum("INC", skillCfg, stat) / 100)`.
fn repeat_frequency(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, stat: &str) {
    let inc = SkillQ::new(env, &s.mods).sum(ModType::Inc, Some(&s.cfg), &[stat]);
    set(s, Key::HitTimeOverride, num(s, Key::RepeatFrequency) / (1.0 + inc / 100.0));
}

/// A brand's activation time: its repeat frequency over increased cast speed and activation
/// frequency, and more activation frequency.
fn brand_hit_time(env: &Env<'_>, s: &ActiveSkill<'_>, repeat: f64) -> f64 {
    let q = SkillQ::new(env, &s.mods);
    let cfg = Some(&s.cfg);
    repeat
        / (1.0 + q.sum(ModType::Inc, cfg, &["Speed", "BrandActivationFrequency"]) / 100.0)
        / q.more(cfg, &["BrandActivationFrequency"])
}

/// The life, energy shield or chaos resistance the skill's self damage and life-based damage
/// use: the totem's for a totem skill, else the player's.
fn own_or_totem(env: &Env<'_>, s: &ActiveSkill<'_>, player_key: &str, totem_key: &str) -> f64 {
    if s.flags.contains(SkillFlag::Totem) {
        env.player.out(totem_key)
    } else {
        env.player.out(player_key)
    }
}

// `initialFunc`

/// Cyclone: its area grows with melee range, so the weapon's range (or the unarmed range)
/// becomes `Multiplier:AdditionalMeleeRange`.
fn cyclone(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, source: &str) {
    let range = {
        let q = SkillQ::new(env, &s.mods);
        let w1 = &env.weapons.weapon_data1;
        let w2 = &env.weapons.weapon_data2;
        let bonus = |w: &crate::active_skill::WeaponData, main: bool| {
            let cfg = super::weapon_cfg(s, main);
            q.sum(ModType::Base, cfg.as_ref(), &["MeleeWeaponRange"])
                + 10.0 * q.sum(ModType::Base, cfg.as_ref(), &["MeleeWeaponRangeMetre"])
                + w.values.get("rangeBonus").copied().unwrap_or(0.0)
        };
        if s.flags.contains(SkillFlag::Weapon1Attack) && w1.values.contains_key("range") {
            let first = bonus(w1, true);
            if s.flags.contains(SkillFlag::Weapon2Attack) && w2.values.contains_key("range") {
                (first + bonus(w2, false)) / 2.0
            } else {
                first
            }
        } else {
            let cfg = Some(&s.cfg);
            q.sum(ModType::Base, cfg, &["UnarmedRange"])
                + 10.0 * q.sum(ModType::Base, cfg, &["UnarmedRangeMetre"])
        }
    };
    s.mods.add_mod(skill_mod("Multiplier:AdditionalMeleeRange", ModType::Base, range, source));
}

/// Blood Sacrament: life reserved per stage, unless all life is reserved already.
fn blood_sacrament(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if env.player.out("LifeReservedPercent") >= 100.0 {
        return;
    }
    let percent = opt(s, Key::LifeReservedPercent).unwrap_or(3.0);
    let flat = opt(s, Key::LifeReservedBase).unwrap_or(f64::INFINITY);
    s.mods.add_mod(skill_mod(
        "Multiplier:ChannelledLifeReservedPercentPerStage",
        ModType::Base,
        percent,
        "Blood Sacrament",
    ));
    s.mods.add_mod(skill_mod(
        "Multiplier:ChannelledLifeReservedPerStage",
        ModType::Base,
        flat,
        "Blood Sacrament",
    ));
}

// `preSkillTypeFunc`

/// Bane: counts the curses it applies (the skills in its socket group with the
/// `AppliedByBane` condition), up to the enemy's curse limit.
fn bane(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, _: PassTarget, _: &BTreeMap<String, Value>) {
    let mut count = 0.0;
    let limit = env.player.get("EnemyCurseLimit");
    let actor = CalcActor::for_env(env);
    let same_group = |other: &ActiveSkill<'_>| {
        // PoB compares the socket group tables; two skills without a group compare equal.
        other.group.as_ref().map(|g| g.index) == s.group.as_ref().map(|g| g.index)
    };
    for other in &env.active_skills {
        let applied = ModQuery::new(&other.mods)
            .with_parent(&env.player.mod_db)
            .with_actor(&actor)
            .get_condition(Var::new("AppliedByBane"), None, false);
        if same_group(other) && applied {
            count += 1.0;
            if Some(count) == limit {
                break;
            }
        }
    }
    s.mods.add_mod(skill_mod("Multiplier:CurseApplied", ModType::Base, count, "Base"));
}

/// Rage Vortex: the rage it sacrifices, a share of maximum rage (or the config's count).
fn rage_vortex(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if s.skill_part != Some(2) {
        return;
    }
    let stacks = {
        let q = SkillQ::new(env, &s.mods);
        let cfg = Some(&s.cfg);
        let max_rage = q.sum(ModType::Base, cfg, &["MaximumRage"]);
        let percent = num(s, Key::MaxRageVortexSacrificePercentage) / 100.0;
        let config = q.sum(ModType::Base, cfg, &["Multiplier:RageSacrificedStacks"]);
        let max_sacrificed = (percent * max_rage).floor();
        (if config > 0.0 { config } else { max_sacrificed }).min(max_sacrificed)
    };
    s.mods.add_mod(skill_mod(
        "Multiplier:RageSacrificed",
        ModType::Base,
        stacks,
        "Skill:RageVortex",
    ));
}

// `preDamageFunc`

/// Barrage, Blast Rain, Vaal Lightning Arrow: the "all projectiles" part hits once per
/// projectile.
fn projectiles_part_2(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if s.skill_part == Some(2) {
        set(s, Key::DpsMultiplier, env.player.out("ProjectileCount"));
    }
}

/// Ice Spear, Blazing Salvo: some parts multiply the DPS by the projectile count.
fn times_projectiles(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, parts: &[usize]) {
    if s.skill_part.is_some_and(|p| parts.contains(&p)) {
        times_dps(s, env.player.out("ProjectileCount"));
    }
}

/// Blade Blast: its base DPS multiplier, and one detonation a second for the second part.
fn blade_blast(
    _: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    times_dps(s, num(s, Key::DpsBaseMultiplier));
    if s.skill_part == Some(2) {
        set(s, Key::HitTimeOverride, 1.0);
    }
}

/// Blade Flurry: the release hits once per stage, each stage stronger.
fn blade_flurry(
    _: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let stages = num(s, Key::NumStages);
    if s.skill_part == Some(2) && stages > 0.0 {
        let mut multi = 0.0;
        let mut i = 1.0;
        // PoB's `for i = 1, numStages`.
        while i <= stages {
            multi += 0.8 + 0.2 * i;
            i += 1.0;
        }
        multi /= 0.8 + 0.2 * stages;
        set(s, Key::DpsMultiplier, multi / stages + 1.0);
    }
}

/// Blade Vortex: each blade hits more often.
fn blade_vortex(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let blades = SkillQ::new(env, &s.mods).sum(
        ModType::Base,
        Some(&s.cfg),
        &["Multiplier:BladeVortexBlade"],
    );
    let time = num(s, Key::HitFrequency) / (1.0 + blades * num(s, Key::HitFrequencyPerBlade));
    set(s, Key::HitTimeOverride, time);
}

fn vaal_blade_vortex(
    _: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let per_blade = opt(s, Key::HitFrequencyPerBlade).unwrap_or(0.0);
    let time = num(s, Key::HitFrequency) / (1.0 + num(s, Key::VaalBladeVortexBlade) * per_blade);
    set(s, Key::HitTimeOverride, time);
}

/// Bladefall of Volleys: its volley frequency.
fn bladefall_volleys(
    _: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let time = num(s, Key::HitFrequency) / (1.0 + num(s, Key::IncVolleyFrequency) / 100.0);
    set(s, Key::HitTimeOverride, time);
}

/// Charged Dash: the final wave's damage. PoB tags the mod `{ type = "Release Damage" }`, a tag
/// type its `EvalMod` doesn't know, so the tag does nothing and is left out.
fn charged_dash(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, source: &str) {
    if s.skill_part != Some(3) {
        return;
    }
    let more = SkillQ::new(env, &s.mods).sum(
        ModType::Inc,
        Some(&s.cfg),
        &["chargedDashFinalDamageModifier"],
    );
    s.mods.add_mod(skill_mod("Damage", ModType::More, more, source).with_flags(ModFlags::Attack));
}

/// Cremation: how often the corpses fire.
fn cremation(_: &mut Env<'_>, s: &mut ActiveSkill<'_>) {
    let inc = opt(s, Key::CremationFireRateIncrease).unwrap_or(0.0);
    set(s, Key::HitTimeOverride, num(s, Key::CremationFireRate) / (1.0 + inc));
}

/// The base radii of Explosive Trap's smaller explosions, with how many of the possible base
/// radii (one per percent of the margin) end up at each modified radius. The base radius varies
/// by up to `margin` percent.
pub(super) fn tertiary_radius_occurrences(
    base: f64,
    margin: f64,
    area_mod: f64,
    radius_mod: f64,
) -> BTreeMap<i64, f64> {
    let m = margin / 100.0;
    let mut base_radii: BTreeMap<i64, f64> = BTreeMap::new();
    let mut deviation = 1.0 - m;
    // PoB's `for deviation = 1 - margin, 1 + margin + 0.01, 0.01`.
    while deviation <= 1.0 + m + 0.01 {
        *base_radii.entry((base * deviation).floor() as i64).or_default() += 1.0;
        deviation += 0.01;
    }
    let mut out: BTreeMap<i64, f64> = BTreeMap::new();
    for (r, n) in base_radii {
        *out.entry(super::radius(r as f64, area_mod, radius_mod) as i64).or_default() += n;
    }
    out
}

/// Explosive Trap: the chance that each smaller explosion reaches the enemy, and the DPS of the
/// parts with smaller explosions.
fn explosive_trap(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let (overlap, small) = {
        let q = SkillQ::new(env, &s.mods);
        let cfg = Some(&s.cfg);
        let enemy = enemy_radius(&q, s);
        let full = env.player.out("AreaOfEffectRadiusSecondary");
        let margin = num(s, Key::RadiusTertiaryBaseMargin);
        let width = margin * 2.0 + 1.0;
        let base = num(s, Key::RadiusTertiary) + opt(s, Key::RadiusExtra).unwrap_or(0.0);
        let radii = tertiary_radius_occurrences(
            base,
            margin,
            env.player.out("AreaOfEffectModTertiary"),
            q.modv(cfg, &["AreaOfEffectRadius"]),
        );
        let mut overlap = 0.0;
        for (r, n) in radii {
            overlap += area_hit_chance(enemy, r as f64, full) * n / width;
        }
        (overlap, q.sum(ModType::Base, cfg, &["SmallExplosions"]))
    };
    env.player.set("OverlapChance", overlap * 100.0);
    env.player.set("SmallExplosionsPerTrap", small);
    let m = match s.skill_part {
        Some(2) => 1.0 + small * overlap,
        Some(3) => 1.0 + small,
        _ => 1.0,
    };
    apply_dps_multiplier(env, s, m);
}

/// Flamethrower Trap: traps out at once, and its tick rate.
fn flamethrower_trap(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let traps = env.player.out("Duration") / env.player.out("TrapCooldown");
    env.player.set("AverageActiveTraps", traps);
    let tick = if matches!(s.skill_part, Some(2 | 4)) { 0.3 } else { 0.1 };
    set(s, Key::HitTimeOverride, tick);
    if matches!(s.skill_part, Some(3 | 4)) {
        times_dps(s, traps);
    }
}

fn flamethrower_trap_alt_x(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let traps = env.player.out("Duration") / env.player.out("TrapCooldown");
    env.player.set("AverageActiveTraps", traps);
    set(s, Key::HitTimeOverride, 0.1);
    times_dps(s, traps);
}

/// Lancing Steel: every projectile hits, the later ones for less.
fn lancing_steel(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, source: &str) {
    if s.skill_part != Some(2) {
        return;
    }
    let count = env.player.out("ProjectileCount");
    let reduced = (count - 1.0) / count;
    let subsequent =
        SkillQ::new(env, &s.mods).more(Some(&s.cfg), &["LancingSteelSubsequentDamage"]);
    let more = (subsequent - 1.0) * 100.0 * reduced;
    set(s, Key::DpsMultiplier, count);
    s.mods.add_mod(skill_mod("Damage", ModType::More, more, source));
}

/// Storm Rain and its transfigured versions: the beams' frequency and how many beams hit.
fn storm_rain(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if s.skill_part != Some(2) {
        return;
    }
    let (inc, allowed) = {
        let q = SkillQ::new(env, &s.mods);
        let cfg = Some(&s.cfg);
        (
            q.sum(ModType::Inc, cfg, &["StormRainBeamFrequency"]),
            q.sum(ModType::Base, cfg, &["StormRainAllowedStormArrows"]),
        )
    };
    set(s, Key::HitTimeOverride, num(s, Key::HitFrequency) / (1.0 + inc / 100.0));
    let m = match s.effects[0].skill_id.as_str() {
        "StormRainAltX" => opt(s, Key::ActiveArrowMultiplier).unwrap_or(1.0).min(allowed),
        // Two arrows at most, each firing at the other: two beams per tick.
        "StormRainAltY" => allowed,
        _ => opt(s, Key::BeamOverlapMultiplier).unwrap_or(1.0),
    };
    set(s, Key::DpsMultiplier, m);
}

/// Scourge Arrow: the first stage takes half the time of the others. PoB passes `cfg`, a name
/// its skill data file never defines, so the query has no config.
fn scourge_arrow(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let stages =
        SkillQ::new(env, &s.mods).sum(ModType::Base, None, &["Multiplier:ScourgeArrowStage"]);
    set(s, Key::HitTimeMultiplier, (stages - 0.5).max(0.5));
}

/// The traps that pulse waves at random spots in their area.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PulseTrap {
    Seismic,
    Spire,
    SpireAltX,
    SpireAltY,
}

/// Seismic Trap and Lightning Spire Trap: pulse rate, pulses per trap, traps out at once, the
/// chance a wave reaches the enemy, and the DPS of each part.
fn pulsing_trap(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
    kind: PulseTrap,
) {
    // Lightning Spire Trap's targeting area isn't changed by area of effect mods.
    if kind != PulseTrap::Seismic {
        env.player.set("AreaOfEffectRadius", num(s, Key::Radius));
    }
    let base_interval = num(s, Key::RepeatInterval);
    let mut out: Vec<(&str, f64)> = Vec::new();
    let (pulse_rate, traps, overlap, max_waves) = {
        let q = SkillQ::new(env, &s.mods);
        let cfg = Some(&s.cfg);
        let pulse_rate = match kind {
            PulseTrap::Seismic | PulseTrap::Spire => {
                let list: &[&str] = if kind == PulseTrap::Seismic {
                    &["TrapThrowingSpeed", "SeismicPulseFrequency"]
                } else {
                    &["TrapThrowingSpeed"]
                };
                let inc = 1.0 + q.sum(ModType::Inc, cfg, list) / 100.0;
                let rate = inc * q.more(cfg, list) / base_interval;
                out.push(("WavePulseRate", rate));
                rate
            }
            PulseTrap::SpireAltX | PulseTrap::SpireAltY => 1.0 / base_interval,
        };
        let inc_duration = 1.0 + q.sum(ModType::Inc, cfg, &["Duration"]) / 100.0;
        let more_duration = q.more(cfg, &["Duration"]);
        let duration = num(s, Key::Duration) * inc_duration * more_duration;
        let pulses = (duration * pulse_rate).floor();
        out.push(("PulsesPerTrap", pulses));
        let effective_duration = pulses / pulse_rate;
        let traps = if kind == PulseTrap::SpireAltX {
            let action_speed = 1.0 + q.sum(ModType::Inc, cfg, &["ActionSpeed"]) / 100.0;
            let base_speed = 1.0 / q.sum(ModType::Base, cfg, &["TrapThrowingTime"]);
            let throw_speed = (base_speed * q.modv(cfg, &["TrapThrowingSpeed"]) * action_speed)
                .min(misc(tables, "ServerTickRate"));
            effective_duration / (1.0 / throw_speed)
        } else {
            effective_duration / env.player.out("TrapCooldown")
        };
        out.push(("AverageActiveTraps", traps));
        let enemy = enemy_radius(&q, s);
        let overlap = area_hit_chance(
            enemy,
            env.player.out("AreaOfEffectRadiusSecondary"),
            env.player.out("AreaOfEffectRadius"),
        );
        out.push(("OverlapChance", overlap * 100.0));
        (pulse_rate, traps, overlap, q.sum(ModType::Base, cfg, &["MaximumWaves"]))
    };
    set(s, Key::HitTimeOverride, 1.0 / pulse_rate);
    for (k, v) in out {
        env.player.set(k, v);
    }
    let m = match s.skill_part {
        Some(2) => max_waves * overlap,
        Some(3) => max_waves,
        Some(4) => traps,
        Some(5) => traps * max_waves * overlap,
        Some(6) => traps * max_waves,
        _ => 1.0,
    };
    apply_dps_multiplier(env, s, m);
}

/// Seismic Trap of Swells: the chance a wave reaches the enemy, without pulses.
fn seismic_trap_alt_x(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let (overlap, max_waves) = {
        let q = SkillQ::new(env, &s.mods);
        let overlap = area_hit_chance(
            enemy_radius(&q, s),
            env.player.out("AreaOfEffectRadiusSecondary"),
            env.player.out("AreaOfEffectRadius"),
        );
        (overlap, q.sum(ModType::Base, Some(&s.cfg), &["MaximumWaves"]))
    };
    env.player.set("OverlapChance", overlap * 100.0);
    let m = match s.skill_part {
        Some(2) => max_waves * overlap,
        Some(3) => max_waves,
        _ => 1.0,
    };
    apply_dps_multiplier(env, s, m);
}

/// Shrapnel Ballista: overlapping projectiles, and returning split projectiles.
fn shrapnel_ballista(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let count = env.player.out("ProjectileCount");
    if !SkillQ::new(env, &s.mods).flag(None, "SequentialProjectiles") {
        let overlap = opt(s, Key::ShrapnelBallistaProjectileOverlap)
            .unwrap_or(if s.skill_types.contains(SkillType::Rain) { count } else { 1.0 });
        times_dps(s, overlap.min(count));
    }
    let split = env.player.get("SplitCount").unwrap_or(0.0);
    if split > 0.0 {
        let returning =
            tag(serde_json::json!({ "type": "Condition", "var": "ReturningProjectile" }));
        s.mods.add_mod(
            skill_mod("DPS", ModType::More, split * 100.0, "Split Return").with_tag(returning),
        );
    }
}

/// Toxic Rain: overlapping pods.
fn toxic_rain(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let overlap = opt(s, Key::PodOverlapMultiplier).unwrap_or(1.0);
    set(s, Key::DpsMultiplier, overlap.min(env.player.out("ProjectileCount")));
}

/// Tornado Shot: the secondary projectiles that hit.
fn tornado_shot(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if s.skill_part != Some(2) || env.player.get("ReturnChance").unwrap_or(0.0) != 0.0 {
        return;
    }
    let split = env.player.get("SplitCount").unwrap_or(0.0);
    let (barrage, secondary) = {
        let q = SkillQ::new(env, &s.mods);
        let barrage = q.flag(None, "SequentialProjectiles")
            && !q.flag(None, "OneShotProj")
            && !q.flag(None, "NoAdditionalProjectiles")
            && !q.flag(None, "SingleProjectile")
            && !q.flag(None, "TriggeredBySnipe");
        (barrage, q.sum(ModType::Base, Some(&s.cfg), &["tornadoShotSecondaryProjectiles"]))
    };
    // With Barrage only one projectile flies at a time, but it can still split, and it still
    // releases at least one secondary projectile.
    let average = if barrage { 1.0 + split } else { env.player.out("ProjectileCount") + split };
    // 20% per secondary projectile unless the config says otherwise.
    let chance =
        (opt(s, Key::TornadoShotSecondaryHitChance).unwrap_or(20.0 * secondary) / 100.0).min(1.0);
    times_dps(s, 1.0 + chance * average);
}

/// Poisonous Concoction: added chaos damage from the life flask's recovery.
fn poisonous_concoction(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let multiplier =
        SkillQ::new(env, &s.mods).sum(ModType::Base, Some(&s.cfg), &["ChaosPerLifeFlaskPercent"]);
    let added = env.player.get("LifeFlaskRecovery").unwrap_or(0.0) * (multiplier / 100.0);
    for name in ["ChaosMin", "ChaosMax"] {
        s.mods.add_mod(skill_mod(name, ModType::Base, added, "Life Flask charges consumed"));
    }
}

/// Tornado of Elemental Turbulence: hits per stage.
fn tornado_alt_y(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    set(s, Key::HitTimeOverride, num(s, Key::DamageInterval));
    let stages = SkillQ::new(env, &s.mods).sum(
        ModType::Base,
        Some(&s.cfg),
        &["Multiplier:TornadoofElementalTurbulenceStage"],
    );
    times_dps(s, stages);
}

/// Brands: their activation frequency.
fn brand_activation(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let time = brand_hit_time(env, s, num(s, Key::RepeatFrequency));
    set(s, Key::HitTimeOverride, time);
}

/// Penance Brand: it releases its energy at maximum energy.
fn penance_brand(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let energy = SkillQ::new(env, &s.mods).sum(
        ModType::Base,
        Some(&s.cfg),
        &["Multiplier:PenanceBrandMaxEnergy"],
    );
    let time = brand_hit_time(env, s, num(s, Key::RepeatFrequency) * energy);
    set(s, Key::HitTimeOverride, time);
}

/// Ball Lightning: the bolt strikes that reach the enemy as the ball flies past.
fn ball_lightning(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    tables: &BTreeMap<String, Value>,
) {
    let m = match s.skill_part {
        // As if each ball strikes once.
        Some(1) => 1.0,
        Some(2) => {
            let q = SkillQ::new(env, &s.mods);
            let cfg = Some(&s.cfg);
            // The strike interval is not a cooldown, so cooldown recovery doesn't change it.
            let secs_per_strike = num(s, Key::StrikeInterval);
            // The first strike comes at the end of the first interval.
            let max_strikes = (num(s, Key::Duration) / secs_per_strike).floor();
            let inc = 1.0 + q.sum(ModType::Inc, cfg, &["ProjectileSpeed"]) / 100.0;
            let more = q.more(cfg, &["ProjectileSpeed"]);
            let dist_per_sec = num(s, Key::ProjectileSpeed) * (inc * more);
            let dist_per_strike = dist_per_sec * secs_per_strike;
            let base_strike_radius = env.player.out("AreaOfEffectRadius");
            // A bolt hits when its area overlaps any part of the enemy.
            let strike_radius = base_strike_radius + enemy_radius(&q, s);
            let cast_dist = if let Some(d) = s.cfg.skill_dist {
                d
            } else if s.flags.contains(SkillFlag::Triggered) {
                // Triggered by Cyclone: about half a strike radius away on average.
                (base_strike_radius / 2.0).floor()
            } else {
                // Hand casters at the best distance for normal strikes.
                base_strike_radius
            };
            let first = ((cast_dist - strike_radius) / dist_per_strike).ceil().max(1.0);
            let last = ((misc(tables, "ProjectileDistanceCap")).min(cast_dist + strike_radius)
                / dist_per_strike)
                .floor();
            let strikes = max_strikes.min(last + 1.0 - first).max(0.0);
            // Set in PoB's breakdown block, which runs when breakdowns are built.
            if env.build_breakdown {
                env.player.set("NormalHitsPerCast", strikes);
            }
            strikes
        }
        // Neither part: PoB starts the multiplier at 0.
        _ => 0.0,
    };
    apply_dps_multiplier(env, s, m);
}

/// Ball Lightning of Static: every strike of a ball hits.
fn ball_lightning_alt_x(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if matches!(s.skill_part, Some(2 | 3)) {
        let strikes = (num(s, Key::Duration) / num(s, Key::StrikeInterval)).floor();
        apply_dps_multiplier(env, s, strikes);
        env.player.set("NormalHitsPerCast", strikes);
    }
}

/// Ball Lightning of Orbiting: every strike of a ball hits.
fn ball_lightning_alt_y(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let strikes = (num(s, Key::Duration) / num(s, Key::StrikeInterval)).floor();
    times_dps(s, strikes);
    env.player.set("NormalHitsPerCast", strikes);
    let shown = env.player.get("SkillDPSMultiplier").unwrap_or(1.0) * strikes;
    env.player.set("SkillDPSMultiplier", shown);
}

/// Bodyswap: the corpse explosion from the caster's (or totem's) life.
fn bodyswap(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if s.skill_part == Some(1) {
        let life = own_or_totem(env, s, "Life", "TotemLife");
        let bonus = life * num(s, Key::SelfFireExplosionLifeMultiplier);
        set(s, Key::FireBonusMin, bonus);
        set(s, Key::FireBonusMax, bonus);
    }
}

/// Dark Pact: added chaos damage from the caster's or the skeleton's life.
fn dark_pact(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let life = if s.skill_part == Some(1) {
        own_or_totem(env, s, "Life", "TotemLife")
    } else {
        opt(s, Key::SkeletonLife).unwrap_or(0.0)
    };
    let added = life * num(s, Key::LifeDealtAsChaos) / 100.0;
    set(s, Key::ChaosMin, num(s, Key::ChaosMin) + added);
    set(s, Key::ChaosMax, num(s, Key::ChaosMax) + added);
}

/// Dark Pact of Trarthus: added chaos damage from sacrificed life, spread over the casts until
/// ruin for the first part.
fn dark_pact_alt_x(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let life = own_or_totem(env, s, "Life", "TotemLife");
    let added = life * num(s, Key::PercentageLifeSacrificed) / 100.0
        * (num(s, Key::PercentageSacrificedDealtAsChaos) / 100.0);
    let per_cast = if s.skill_part == Some(2) {
        added.floor()
    } else {
        let ruin = opt(s, Key::AdditionalRuinChance).unwrap_or(0.0).min(100.0);
        let casts_till_ruin = 7.0 / (1.0 + ruin / 100.0);
        (added / casts_till_ruin).floor()
    };
    set(s, Key::ChaosMin, num(s, Key::ChaosMin) + per_cast);
    set(s, Key::ChaosMax, num(s, Key::ChaosMax) + per_cast);
}

/// Divine Ire: the release takes as long as the stages channelled.
fn divine_ire(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, stage: &str, release_part_only: bool) {
    if !release_part_only || s.skill_part == Some(2) {
        let stages = SkillQ::new(env, &s.mods).sum(ModType::Base, Some(&s.cfg), &[stage]);
        set(s, Key::HitTimeMultiplier, stages);
    }
}

/// Eye of Winter: more damage as the projectile travels.
fn eye_of_winter(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, source: &str) {
    let ramp = SkillQ::new(env, &s.mods).sum(ModType::Base, Some(&s.cfg), &["EyeOfWinterRamp"]);
    let speed = env.player.out("ProjectileSpeedMod");
    s.mods.add_mod(
        skill_mod("Damage", ModType::More, ramp, source)
            .with_tag(distance_ramp([[0.0, 0.0], [60.0 * speed, 1.0]])),
    );
}

/// Flameblast: the release takes as long as the stages channelled past the minimum.
fn flameblast(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, stage: &str) {
    let q = SkillQ::new(env, &s.mods);
    let cfg = Some(&s.cfg);
    let stages = q.sum(ModType::Base, cfg, &[stage])
        - q.sum(ModType::Base, cfg, &["Multiplier:FlameblastMinimumStage"]);
    set(s, Key::HitTimeMultiplier, stages.max(1.0));
}

/// Forbidden Rite: added chaos damage from life and energy shield, and the self damage per
/// cast (`FRDamageTaken`; see docs/upstream-quirks.md, Q48, for why it never counts as a self
/// hit). The transfigured version uses energy shield only.
fn forbidden_rite(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, uses_life: bool) {
    let taken =
        ["DamageTaken", "ChaosDamageTaken", "DamageTakenWhenHit", "ChaosDamageTakenWhenHit"];
    let (flat, chaos_taken) = {
        let q = SkillQ::new(env, &s.mods);
        let flat = q.sum(ModType::Base, None, &taken);
        let inc = q.sum(ModType::Inc, None, &taken);
        let more = q.more(None, &taken);
        (flat, ((1.0 + inc / 100.0) * more).max(0.0))
    };
    let chaos_flat = floor_dec(round(flat * chaos_taken), 0);
    let life = if uses_life { own_or_totem(env, s, "Life", "TotemLife") } else { 0.0 };
    let es = own_or_totem(env, s, "EnergyShield", "TotemEnergyShield");
    let resist = own_or_totem(env, s, "ChaosResist", "TotemChaosResist");
    let mut added = es * num(s, Key::EnergyShieldDealtAsChaos);
    let mut self_damage = chaos_flat;
    let self_hit = |pool: f64, share: f64| {
        (round(pool * share) * (100.0 - resist) / 100.0 * chaos_taken).floor()
    };
    if uses_life {
        added += life * num(s, Key::LifeDealtAsChaos);
        self_damage += self_hit(life, num(s, Key::SelfDamageTakenLife));
    }
    self_damage += self_hit(es, num(s, Key::SelfDamageTakenES));
    set(s, Key::ChaosMin, num(s, Key::ChaosMin) + added);
    set(s, Key::ChaosMax, num(s, Key::ChaosMax) + added);
    if s.skill_part == Some(2) {
        times_dps(s, env.player.out("ProjectileCount") + 1.0);
    }
    env.player.set("FRDamageTaken", self_damage);
}

/// Freezing Pulse: less damage and freeze chance as it travels.
fn freezing_pulse(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let speed = env.player.out("ProjectileSpeedMod");
    let source = "Skill:FreezingPulse";
    s.mods.add_mod(
        skill_mod("Damage", ModType::More, -50.0, source)
            .with_tag(distance_ramp([[0.0, 0.0], [60.0 * speed, 1.0]])),
    );
    s.mods.add_mod(
        skill_mod("EnemyFreezeChance", ModType::Base, 25.0, source)
            .with_tag(distance_ramp([[0.0, 1.0], [15.0 * speed, 0.0]])),
    );
}

/// Frost Bomb of Forthcoming: its duration in tenths of a second.
fn frost_bomb_alt_y(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let tenths = (num(s, Key::Duration) * env.player.out("DurationMod") * 10.0).floor();
    s.mods.add_mod(skill_mod(
        "Multiplier:100msFrostBombDuration",
        ModType::Base,
        tenths,
        "Skill:FrostBombAltY",
    ));
}

/// Hydrosphere: its pulse frequency.
fn hydrosphere(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if matches!(s.skill_part, Some(1..=3)) {
        repeat_frequency(env, s, "HydroSphereFrequency");
    }
}

/// Incinerate: the release takes as long as the stages channelled; the first stage takes
/// 0.5825 of the time of the others.
fn incinerate(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, stage: &str) {
    if s.skill_part != Some(2) {
        return;
    }
    let q = SkillQ::new(env, &s.mods);
    let cfg = Some(&s.cfg);
    let stages = q.sum(ModType::Base, cfg, &[stage])
        - q.sum(ModType::Base, cfg, &["Multiplier:IncinerateMinimumStage"])
        - 0.4175;
    set(s, Key::HitTimeMultiplier, stages.max(0.5825));
}

/// Kinetic Fusillade: every projectile fires, each later one for more damage.
fn kinetic_fusillade(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, source: &str) {
    if s.skill_part != Some(1) {
        return;
    }
    let count = env.player.out("ProjectileCount");
    set(s, Key::DpsMultiplier, count);
    let per_projectile = opt(s, Key::DamagePerProjectile).unwrap_or(0.0);
    if per_projectile != 0.0 && count > 1.0 {
        // The average of 0, X, 2X, ... (n - 1)X.
        let average = per_projectile * (count - 1.0) / 2.0;
        s.mods.add_mod(skill_mod("Damage", ModType::More, average, source));
        env.player.set("KineticFusilladeAvgMoreMult", average);
    }
}

/// Lightning Tendrils of Escalation: each part's share of the pulses.
fn lightning_tendrils(
    _: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let interval = num(s, Key::PulseInterval);
    let (more, source, part) = match s.skill_part {
        Some(2) => (-(1.0 / interval) * 100.0, "Normal pulse", 2),
        Some(3) => (-(interval - 1.0) / interval * 100.0, "Stronger pulse", 3),
        _ => return,
    };
    let part = tag(serde_json::json!({ "type": "SkillPart", "skillPart": part }));
    s.mods.add_mod(skill_mod("DPS", ModType::More, more, source).with_tag(part));
}

/// Manabond: added lightning damage from missing unreserved mana.
fn manabond(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let missing = opt(s, Key::ManabondMissingUnreservedManaPercentage).unwrap_or(100.0);
    let added = (num(s, Key::ManabondMissingManaGainPercent) / 100.0
        * (missing / 100.0)
        * env.player.get("ManaUnreserved").unwrap_or(0.0))
    .floor();
    let source = "Manabond gain % missing unreserved mana as base lightning damage";
    for name in ["LightningMin", "LightningMax"] {
        s.mods.add_mod(skill_mod(name, ModType::Base, added, source));
    }
}

/// Orb of Storms: its strike frequency scales with cast speed.
fn orb_of_storms(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let speed = SkillQ::new(env, &s.mods).modv(Some(&s.cfg), &["Speed"]);
    set(s, Key::HitTimeOverride, num(s, Key::HitFrequency) / speed);
}

/// Righteous Fire: its burning from life and energy shield.
fn righteous_fire(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let p = &env.player;
    let dot = if s.flags.contains(SkillFlag::Totem) && p.out("TotemLife") > 1.0 {
        p.out("TotemLife") * num(s, Key::RFLifeMultiplier)
            + p.out("TotemEnergyShield") * num(s, Key::RFESMultiplier)
    } else if p.out("LifeUnreserved") > 1.0 {
        p.out("Life") * num(s, Key::RFLifeMultiplier)
            + p.out("EnergyShield") * num(s, Key::RFESMultiplier)
    } else {
        return;
    };
    set(s, Key::FireDot, dot);
}

/// Righteous Fire of Arcane Devotion: its burning from mana.
fn righteous_fire_alt_x(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if env.player.out("LifeUnreserved") > 1.0 {
        set(s, Key::FireDot, env.player.out("Mana") * num(s, Key::RFManaMultiplier));
    }
}

fn vaal_righteous_fire(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let p = &env.player;
    let pool = if s.flags.contains(SkillFlag::Totem) {
        p.out("TotemLife")
    } else {
        p.out("Life") + p.out("EnergyShield")
    };
    set(s, Key::FireDot, pool * num(s, Key::PercentSacrificed) * num(s, Key::RFMultiplier));
}

/// Spark: the projectiles that hit again over their duration.
fn spark(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, _: PassTarget, _: &BTreeMap<String, Value>) {
    if s.skill_part == Some(2) {
        times_dps(s, 1.0 + (env.player.out("Duration") / 0.66).floor());
        env.player.set("SkillDPSMultiplier", num(s, Key::DpsMultiplier));
    }
}

/// Storm Burst: one tick per jump of the orb, or the damage of the remaining duration.
fn storm_burst(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    match s.skill_part {
        Some(2) => {
            let duration = num(s, Key::Duration) * env.player.out("DurationMod");
            // Times ten to avoid float error; one more tick when the orb spawns.
            let jump_period = num(s, Key::RepeatFrequency) * 10.0;
            times_dps(s, 1.0 + (duration * 10.0 / jump_period).floor());
        }
        Some(3) => storm_burst_remaining(env, s),
        _ => {}
    }
}

fn storm_burst_alt_x(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if s.skill_part == Some(2) {
        storm_burst_remaining(env, s);
    }
}

/// Storm Burst's more damage for the jumps left; only past 0.8 seconds of duration.
fn storm_burst_remaining(env: &mut Env<'_>, s: &mut ActiveSkill<'_>) {
    let jumps = ((num(s, Key::Duration) * env.player.out("DurationMod") + 0.001)
        / num(s, Key::RepeatFrequency))
    .floor();
    let more = (num(s, Key::RemainingDurationDamage) * jumps - 100.0).max(0.0);
    s.mods.add_mod(skill_mod("Damage", ModType::More, more, "Skill:StormBurst"));
}

/// Earthquake and Voltaxic Burst: increased damage per tenth of a second of duration.
fn per_100ms_damage(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, stat: &str, source: &str) {
    let tenths = (num(s, Key::Duration) * env.player.out("DurationMod") * 10.0).floor();
    let inc = SkillQ::new(env, &s.mods).sum(ModType::Inc, Some(&s.cfg), &[stat]);
    s.mods.add_mod(skill_mod("Damage", ModType::Inc, inc * tenths, source));
}

/// Wave of Conviction: damage over time multiplier per tenth of a second of duration expired.
fn wave_of_conviction(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
    source: &str,
) {
    let Some(duration) = opt(s, Key::Duration) else { return };
    let tick = misc(tables, "ServerTickRate");
    let tenths = ((duration * tick).ceil() / tick * env.player.out("DurationMod") * 10.0).floor();
    let per = SkillQ::new(env, &s.mods).sum(
        ModType::Inc,
        Some(&s.cfg),
        &["WaveOfConvictionDurationDotMulti"],
    );
    let expired = tag(serde_json::json!({ "type": "Multiplier", "var": "WoCDurationExpired" }));
    s.mods.add_mod(
        skill_mod("DotMultiplier", ModType::Base, per * tenths / 100.0, source).with_tag(expired),
    );
}

/// Winter Orb: its hit rate.
fn winter_orb(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let (rate, more) = {
        let q = SkillQ::new(env, &s.mods);
        let cfg = Some(&s.cfg);
        (1.0 + q.sum(ModType::Inc, cfg, &["HitRate", "Speed"]) / 100.0, q.more(cfg, &["HitRate"]))
    };
    set(s, Key::HitTimeOverride, num(s, Key::RepeatFrequency) / rate / more);
}

/// Wintertide Brand: its activation frequency and, for the attached part, the average damage
/// of its stacking debuff over the brand's duration plus the strongest Wintertide's End.
fn wintertide_brand(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    tables: &BTreeMap<String, Value>,
) {
    let attached = s.skill_part == Some(1);
    s.skill_data.insert(Key::CountsAttachedBrandsInDamage, DataValue::Bool(attached));
    let hit_time = brand_hit_time(env, s, num(s, Key::RepeatFrequency));
    set(s, Key::HitTimeOverride, hit_time);
    if !attached {
        return;
    }
    let more = {
        let q = SkillQ::new(env, &s.mods);
        let cfg = Some(&s.cfg);
        let skill_max_stages = q.sum(ModType::Base, cfg, &["Multiplier:WintertideBrandMaxStages"]);
        let enemy = Q::enemy(env);
        let faster = (1.0
            + enemy.q().sum(ModType::Inc, cfg, &names(&["BuffExpireFaster"])) / 100.0)
            * enemy.q().more(cfg, &names(&["BuffExpireFaster"]));
        let debuff_mult = 1.0 / misc(tables, "BuffExpirationSlowCap").max(faster);
        // PoB's `calcSkillDuration(..., {})`: an empty environment, so not shortened for
        // debuffs there.
        let mut list = vec!["Duration", "PrimaryDuration"];
        if super::data_true(&s.skill_data, Key::MineDurationAppliesToSkill) {
            list.push("MineDuration");
        }
        let base = opt(s, Key::Duration).unwrap_or(0.0)
            + q.sum(ModType::Base, cfg, &["Duration", "PrimaryDuration"]);
        let duration = base * q.modv(cfg, &list).max(0.0) * debuff_mult;
        let max_stages = (duration / hit_time).floor().min(skill_max_stages);
        let time_to_max = max_stages * hit_time;
        let time_at_max = (duration - time_to_max).max(0.0);
        let per_stage = q.sum(ModType::Base, cfg, &["Multiplier:WintertideBrandDamagePerStage"]);
        // Each activation adds a stage: the average over the brand's duration.
        let average_stages = (max_stages * (max_stages - 1.0) / 2.0 * hit_time
            + max_stages * time_at_max)
            / duration;
        let average_more = average_stages * per_stage;
        let end_base = opt(s, Key::DurationTertiary).unwrap_or(0.0)
            + q.sum(ModType::Base, cfg, &["Duration", "TertiaryDuration"]);
        let end_mod = q.modv(cfg, &["Duration", "TertiaryDuration"]).max(0.0);
        let tick = misc(tables, "ServerTickRate");
        let end_duration = (end_base * end_mod * debuff_mult * tick).ceil() / tick;
        let end_uptime = (end_duration / duration).min(1.0);
        // Attached debuffs stack, but only the strongest Wintertide's End deals damage.
        let end_more = max_stages * per_stage;
        num(s, Key::AttachedBrandCount) * (100.0 + average_more) + end_uptime * (100.0 + end_more)
            - 100.0
    };
    s.mods.add_mod(skill_mod("Damage", ModType::More, more, "Wintertide Brand Average Multiplier"));
}

/// Frozen Sweep: the Frozen Legion statues it comes from set its cooldown and how many sweeps
/// burst at once.
fn frozen_sweep(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
    parent_name: &str,
) {
    s.skill_data.insert(Key::ShowAverage, DataValue::Bool(false));
    s.flags.remove(SkillFlag::ShowAverage);
    s.flags.insert(SkillFlag::NotAverage);
    // PoB takes the first Frozen Legion in the actor's skills (it compares the main skill's
    // socket group slot with this skill's, which is the same skill here). Without one, PoB's
    // function fails; nothing changes here.
    let Some(parent) = env.active_skills.iter().find(|p| p.effects[0].skill.name == parent_name)
    else {
        return;
    };
    let (cooldown, stored) = {
        let q = SkillQ::new(env, &parent.mods);
        let cfg = Some(&parent.cfg);
        if q.flag(cfg, "DisableSkill") && !q.flag(cfg, "EnableSkill") {
            return;
        }
        let base = data_num(&parent.skill_data, Key::Cooldown).unwrap_or(0.0);
        let cooldown = q.override_number(cfg, "CooldownRecovery").unwrap_or_else(|| {
            (base + q.sum(ModType::Base, cfg, &["CooldownRecovery"]))
                / q.modv(cfg, &["CooldownRecovery"]).max(0.0)
        });
        let stored = data_num(&parent.skill_data, Key::StoredUses).unwrap_or(0.0)
            + q.sum(ModType::Base, cfg, &["AdditionalCooldownUses"]);
        (cooldown, stored)
    };
    let parent_cooldown = data_num(&parent.skill_data, Key::Cooldown);
    let tick = misc(tables, "ServerTickRate");
    let cooldown = (cooldown * tick).ceil() / tick;
    match parent_cooldown {
        Some(c) => set(s, Key::Cooldown, c),
        None => {
            s.skill_data.remove(&Key::Cooldown);
        }
    }
    env.player.set("Cooldown", cooldown);
    set(s, Key::HitTimeOverride, cooldown);
    match s.skill_part {
        Some(1) => set(s, Key::AverageBurstHits, 1.0),
        Some(2) => set(s, Key::AverageBurstHits, stored),
        _ => {
            s.skill_data.remove(&Key::AverageBurstHits);
        }
    }
}

/// Herald of Ash: its burning from overkill damage.
fn herald_of_ash(
    _: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let dot = opt(s, Key::HoaOverkill).unwrap_or(0.0)
        * (1.0 + num(s, Key::HoaMoreBurn) / 100.0)
        * num(s, Key::HoaOverkillPercent);
    set(s, Key::FireDot, dot);
}

/// Infernal Blow: the debuff's explosion, more per stack.
fn infernal_blow(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, source: &str) {
    let effect = SkillQ::new(env, &s.mods).sum(ModType::Base, Some(&s.cfg), &["DebuffEffect"]);
    if matches!(s.skill_part, Some(2 | 3)) {
        let stacks = tag(serde_json::json!({
            "type": "Multiplier", "var": "DebuffStack", "base": -100.0 + effect,
        }));
        s.mods.add_mod(skill_mod("Damage", ModType::More, effect, source).with_tag(stacks));
    }
    if s.skill_part == Some(3) {
        set(s, Key::DpsMultiplier, 1.0 / 6.0);
    }
}

/// Molten Shell: its explosion from the damage it took.
fn molten_shell(s: &mut ActiveSkill<'_>, mitigated: Key) {
    let added = opt(s, mitigated).unwrap_or(0.0) * num(s, Key::MoltenShellReflect) / 100.0;
    set(s, Key::FireMin, added);
    set(s, Key::FireMax, added);
}

/// Molten Strike: the chance each ball lands on the enemy, and the balls' DPS; Molten Strike of
/// the Zenith adds its fifth attack's extra balls.
fn molten_strike(env: &mut Env<'_>, s: &mut ActiveSkill<'_>, zenith: bool) {
    // The melee part has no balls.
    if s.skill_part == Some(1) {
        return;
    }
    let enemy = enemy_radius(&SkillQ::new(env, &s.mods), s);
    let p = &env.player;
    let ball = p.out("AreaOfEffectRadius");
    let inner = p.out("AreaOfEffectRadiusSecondary");
    let outer = p.out("AreaOfEffectRadiusTertiary");
    let overlap = ((enemy + ball - inner) / (outer - inner)).min(1.0);
    env.player.set("OverlapChance", overlap * 100.0);
    let count = env.player.out("ProjectileCount");
    let part = s.skill_part;
    let m = if part == Some(3) || (zenith && matches!(part, Some(5 | 6))) {
        let balls = overlap * count;
        if zenith && part == Some(6) {
            // A weighted average of the normal attacks' balls and the fifth attack's.
            let fifth = 1.0 + num(s, Key::FifthStrikeDamage) / 100.0;
            let fifth_overall = fifth * overlap * (count + num(s, Key::FifthStrikeProjectiles));
            0.8 * balls + 0.2 * fifth_overall
        } else {
            balls
        }
    } else {
        1.0
    };
    apply_dps_multiplier(env, s, m);
}

/// Monster explosions: the share of the monster's life each type of explosion deals, and the
/// chance to explode.
fn enemy_explode(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let explodes: Vec<(String, pob_mods::Explode)> = {
        let q = SkillQ::new(env, &s.mods);
        q.tabulate(ModType::List, Some(&s.cfg), "ExplodeMod")
            .into_iter()
            .filter_map(|row| match &row.value {
                ModValue::List(l) => match l.as_ref() {
                    ListValue::Explode(e) => Some((row.m.source.to_string(), e.clone())),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };
    let mut chance = 0.0;
    let mut data: Vec<(Key, f64)> = Vec::new();
    // A running sum over the data set so far (PoB's `skillData[key] or 0`).
    let get = |data: &[(Key, f64)], s: &ActiveSkill<'_>, key: Key| {
        data.iter().rev().find(|(k, _)| *k == key).map(|(_, v)| *v).or_else(|| opt(s, key))
    };
    // `<type>EffectiveExplodePercentage`; no key for a type that isn't a damage type.
    let explode_key = |ty: &str| Key::from_name(&format!("{ty}EffectiveExplodePercentage"));
    let mut new_mods: Vec<Mod> = Vec::new();
    if s.skill_part != Some(3) {
        // Only the explosion from this skill's source (an item or a passive).
        let source = s.effects[0].explode_source.clone().unwrap_or_default();
        for (mod_source, e) in &explodes {
            if *mod_source != source {
                continue;
            }
            if e.kind == "RandomElement" {
                for t in ["Fire", "Cold", "Lightning"] {
                    data.extend(explode_key(t).map(|k| (k, e.amount / 3.0)));
                }
            } else {
                data.extend(explode_key(&e.kind).map(|k| (k, e.amount)));
            }
            chance = if s.skill_part == Some(2) { 1.0 } else { e.chance };
        }
    } else {
        // Every explosion: chances summed per type and amount, in the order they come.
        let mut by_type: Vec<(String, Vec<(f64, f64)>)> = Vec::new();
        for (_, e) in &explodes {
            let index = match by_type.iter().position(|(t, _)| *t == e.kind) {
                Some(i) => i,
                None => {
                    by_type.push((e.kind.clone(), Vec::new()));
                    by_type.len() - 1
                }
            };
            let amounts = &mut by_type[index].1;
            match amounts.iter_mut().find(|(a, _)| *a == e.amount) {
                Some((_, c)) => *c += e.chance,
                None => amounts.push((e.amount, e.chance)),
            }
        }
        for (kind, amounts) in &by_type {
            let mut physical = 0.0;
            for (amount, c) in amounts {
                let weighted = amount * c;
                let types: Vec<(Key, f64)> = if kind == "RandomElement" {
                    ["Fire", "Cold", "Lightning"]
                        .iter()
                        .filter_map(|t| Some((explode_key(t)?, weighted / 3.0)))
                        .collect()
                } else {
                    explode_key(kind).map(|k| (k, weighted)).into_iter().collect()
                };
                for (key, add) in types {
                    let total = get(&data, s, key).unwrap_or(0.0) + add;
                    data.push((key, total));
                }
                if kind == "Physical" {
                    physical = 1.0 - (1.0 - physical) * (1.0 - c);
                }
                chance = 1.0 - (1.0 - chance) * (1.0 - c);
            }
            if kind == "Physical" && physical != 0.0 {
                let more = 100.0 / physical.min(1.0) - 100.0;
                new_mods.push(Mod::new(
                    ModName::new("CalcArmourAsThoughDealing"),
                    ModType::More,
                    more,
                ));
            }
        }
    }
    for (key, value) in data {
        set(s, key, value);
    }
    s.mods.add_list(new_mods);
    env.player.set("ExplodeChance", (chance * 100.0).min(100.0));
}

/// Avenging Flame: added fire damage from the triggering totem's life. The trigger step has
/// calculated the totem's skill, or it's 0 (the skill used on its own). In a comparison it's
/// the unchanged build's life (see docs/upstream-quirks.md, Q77).
fn avenging_flame(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    let source = match s.skill_data.get(&Key::TriggerSourceUUID) {
        Some(DataValue::Str(uuid)) => crate::skill_cache::main_cached(env, uuid),
        _ => None,
    };
    let totem_life = source.and_then(|c| c.get("TotemLife")).unwrap_or(0.0);
    let added = totem_life * num(s, Key::LifeDealtAsFire) / 100.0;
    set(s, Key::FireMax, opt(s, Key::FireMax).unwrap_or(0.0) + added);
    set(s, Key::FireMin, opt(s, Key::FireMin).unwrap_or(0.0) + added);
}

// `postCritFunc`. PoB's `runSkillFunc` passes the outputs it was defined with, so these get
// the skill's main output even inside an attack's per-hand pass.

/// Kinetic Fusillade: the projectiles hover before they fire, and attacking again resets
/// them, so attacking faster than that wastes damage.
fn kinetic_fusillade_post_crit(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    tables: &BTreeMap<String, Value>,
) {
    let all = s.skill_part == Some(1);
    let count = if all { env.player.out("ProjectileCount") } else { 1.0 };
    let delay = num(s, Key::DelayPerProjectile) * (count - 1.0);
    let effective = (num(s, Key::Duration) + delay) * env.player.out("DurationMod");
    // Lockstep rounds the delay to server ticks.
    let tick = misc(tables, "ServerTickTime");
    let max_aps = 1.0 / ((effective / tick).ceil() * tick);
    env.player.set("KineticFusilladeMaxEffectiveAPS", max_aps);
    let speed = env.player.get("Speed");
    if all && let Some(speed) = speed.filter(|v| *v > max_aps) {
        let original = opt(s, Key::DpsMultiplier).unwrap_or(env.player.out("ProjectileCount"));
        set(s, Key::DpsMultiplier, original * (max_aps / speed));
    }
}

/// Lightning Tendrils of Escalation: the average of four normal pulses and one stronger pulse
/// (whose crits count in full), as more damage.
fn lightning_tendrils_post_crit(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    _: PassTarget,
    _: &BTreeMap<String, Value>,
) {
    if s.skill_part != Some(1) {
        return;
    }
    let p = &env.player;
    let interval = num(s, Key::PulseInterval);
    let pulse = num(s, Key::PulseDamage) / 100.0;
    let crit = p.out("PreEffectiveCritChance") / 100.0;
    let effective_crit = p.out("CritChance") / 100.0;
    let multi = p.out("CritMultiplier");
    let average = 100.0
        * (((interval - 1.0) * (1.0 + crit * (multi - 1.0)) + (1.0 + pulse) * multi)
            / (interval * ((1.0 - effective_crit) + multi * effective_crit))
            - 1.0);
    let part = tag(serde_json::json!({ "type": "SkillPart", "skillPart": 1 }));
    s.mods.add_mod(
        skill_mod("Damage", ModType::More, average, "Average Pulse Damage")
            .with_keyword_flags(KeywordFlags::Hit | KeywordFlags::Ailment)
            .with_tag(part),
    );
}

// `explosiveArrowFunc`

/// Explosive Arrow: the fuses it can keep up and how often they explode (not for mines or
/// traps). `output` is the pass's own output; the explosion rate goes to the main output.
fn explosive_arrow(
    env: &mut Env<'_>,
    s: &mut ActiveSkill<'_>,
    target: PassTarget,
    tables: &BTreeMap<String, Value>,
) {
    // The "Arrow" part works like any other skill.
    if !matches!(s.skill_part, Some(1 | 2)) {
        return;
    }
    let (duration, fuse_limit, totems, barrage) = {
        let q = SkillQ::new(env, &s.mods);
        let cfg = Some(&s.cfg);
        let duration = skill_duration(env, &q, &s.cfg, &s.skill_data, tables);
        let fuse_limit = q.sum(ModType::Base, cfg, &["ExplosiveArrowMaxFuseCount"]);
        let totems = s.flags.contains(SkillFlag::Totem).then(|| {
            Q::player(env).override_number("TotemsSummoned").unwrap_or_else(|| {
                q.sum(ModType::Base, cfg, &["ActiveTotemLimit", "ActiveBallistaLimit"])
            })
        });
        let barrage = (q.flag(None, "SequentialProjectiles")
            && !q.flag(None, "OneShotProj")
            && !q.flag(None, "NoAdditionalProjectiles")
            && !q.flag(None, "TriggeredBySnipe"))
        .then(|| q.sum(ModType::Base, cfg, &["ProjectileCount"]));
        (duration, fuse_limit, totems, barrage)
    };
    if let Some(projectiles) = barrage {
        // Cancels the DPS multiplier Barrage gives most other skills.
        set(s, Key::DpsMultiplier, num(s, Key::DpsMultiplier) / projectiles);
    }
    let hit_chance = pget(env, target, "HitChance").unwrap_or(0.0);
    let mut rate = (hit_chance / 100.0)
        * env.player.out("Speed")
        * num(s, Key::DpsMultiplier)
        * barrage.unwrap_or(1.0);
    if let Some(totems) = totems {
        rate *= totems;
    }
    if s.skill_part == Some(2) {
        let maximum = ((rate * duration).floor() + 1.0).min(fuse_limit);
        let source = "Base";
        s.mods.add_mod(skill_mod("Multiplier:ExplosiveArrowStage", ModType::Base, maximum, source));
        s.mods.add_mod(skill_mod(
            "Multiplier:ExplosiveArrowStageAfterFirst",
            ModType::Base,
            maximum - 1.0,
            source,
        ));
        env.player.set("MaxExplosiveArrowFuseCalculated", maximum);
    } else {
        env.player.output.remove("MaxExplosiveArrowFuseCalculated");
    }
    let time_to_max = fuse_limit / rate;
    let at_limit = s.skill_part == Some(2)
        || (s.skill_part == Some(1) && s.active_stage_count.unwrap_or(0.0) + 1.0 >= fuse_limit);
    // Below the fuse limit the whole fuse duration passes before the explosion.
    let hit_time = if at_limit { duration.min(time_to_max) } else { duration };
    env.player.set("HitTime", hit_time);
    env.player.set("HitSpeed", 1.0 / hit_time);
}
