//! Damage against the player's pools: ports of PoB's `calcs.reducePoolsByDamage` and
//! `calcs.takenHitFromDamage` (`CalcDefence.lua`).
//!
//! A hit drains, in order: allies that take damage first (Frost Shield, minions, totems, ...),
//! aegis, guard skills, ward, energy shield, mana through Mind over Matter, then life (with part
//! of the loss prevented and taken over time instead). What can't be absorbed is overkill.
//! The damage estimates repeat this hit after hit to count the hits it takes to die.

use pob_types::ModType;

use crate::env::Env;
use crate::tools::{Q, round};

/// PoB's `dmgTypeList`, in conversion order. Pools index their per-type values by position.
pub(crate) const DAMAGE_TYPES: [&str; 5] = ["Physical", "Lightning", "Cold", "Fire", "Chaos"];

pub(crate) fn is_elemental(damage: &str) -> bool {
    matches!(damage, "Fire" | "Cold" | "Lightning")
}

/// An ally that takes part of each hit before the player (PoB's `allyLifePoolList`): its life
/// output, mitigation output, the mod that redirects damage to it, a fallback life mod, and
/// whether it only takes melee hits.
pub(crate) struct AllyPool {
    pub life: &'static str,
    pub mitigation: &'static str,
    pub redirect: Option<&'static str>,
    pub fallback: Option<&'static str>,
    pub melee_only: bool,
}

/// PoB's `allyLifePoolList`, in the order damage reaches them.
pub(crate) const ALLY_POOLS: [AllyPool; 9] = [
    AllyPool {
        life: "TotalMinionLife",
        mitigation: "MinionAllyDamageMitigation",
        redirect: Some("takenFromMinionBeforeYou"),
        fallback: Some("Multiplier:MinionLife"),
        melee_only: false,
    },
    AllyPool {
        life: "TotalRadianceSentinelLife",
        mitigation: "RadianceSentinelAllyDamageMitigation",
        redirect: Some("takenFromRadianceSentinelBeforeYou"),
        fallback: None,
        melee_only: false,
    },
    AllyPool {
        life: "TotalSpectreLife",
        mitigation: "SpectreAllyDamageMitigation",
        redirect: Some("takenFromSpectresBeforeYou"),
        fallback: None,
        melee_only: false,
    },
    AllyPool {
        life: "TotalTotemLife",
        mitigation: "TotemAllyDamageMitigation",
        redirect: Some("takenFromTotemsBeforeYou"),
        fallback: None,
        melee_only: false,
    },
    AllyPool {
        life: "TotalVaalRejuvenationTotemLife",
        mitigation: "VaalRejuvenationTotemAllyDamageMitigation",
        redirect: Some("takenFromVaalRejuvenationTotemsBeforeYou"),
        fallback: None,
        melee_only: false,
    },
    AllyPool {
        life: "TotalVoidSpawnLife",
        mitigation: "VoidSpawnAllyDamageMitigation",
        redirect: Some("takenFromVoidSpawnBeforeYou"),
        fallback: None,
        melee_only: false,
    },
    AllyPool {
        life: "TotalStoneGolemLife",
        mitigation: "StoneGolemAllyDamageMitigation",
        redirect: Some("takenFromStoneGolemBeforeYou"),
        fallback: None,
        melee_only: true,
    },
    AllyPool {
        life: "AlliedEnergyShield",
        mitigation: "SoulLinkMitigation",
        redirect: None,
        fallback: None,
        melee_only: false,
    },
    AllyPool {
        life: "FrostShieldLife",
        mitigation: "FrostShieldDamageMitigation",
        redirect: None,
        fallback: None,
        melee_only: false,
    },
];

/// PoB's `calcLifeHitPoolWithLossPrevention`: the damage `life` can take when part of the loss
/// is prevented, and more of it below half life.
pub(crate) fn life_hit_pool(life: f64, max_life: f64, prevented: f64, below_half: f64) -> f64 {
    let half = max_life * 0.5;
    let above_low = (life - half).max(0.0);
    above_low / (1.0 - prevented / 100.0)
        + life.min(half) / (1.0 - below_half / 100.0) / (1.0 - prevented / 100.0)
}

/// One ally's pool during a fight: the life it has left and the share of each hit it takes.
/// Allies stay in [`ALLY_POOLS`] order, the order damage reaches them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AllyState {
    pub remaining: f64,
    pub percent: f64,
}

/// What is left of each pool between hits (PoB's `poolTable` and the table
/// `reducePoolsByDamage` returns).
#[derive(Debug, Clone, Default)]
pub(crate) struct Pools {
    pub allies: Vec<AllyState>,
    pub aegis: [f64; 5],
    pub shared_aegis: f64,
    pub shared_elemental_aegis: f64,
    pub guard: [f64; 5],
    pub shared_guard: f64,
    pub ward: f64,
    /// The chance that ward is still up (after it breaks, with a chance to avoid breaking).
    pub ward_active_chance: Option<f64>,
    pub energy_shield: f64,
    pub mana: f64,
    pub life: f64,
    pub life_loss_lost_over_time: f64,
    pub life_below_half_loss_lost_over_time: f64,
    /// Damage taken that recoup can recover, per type.
    pub recoupable: [f64; 5],
    pub overkill: f64,
    pub hit_pool_remaining: f64,
}

/// PoB's `buildAllyLifePools`: the allies with life and mitigation above zero.
pub(crate) fn ally_pools(env: &Env<'_>) -> Vec<AllyState> {
    let p = &env.player;
    ALLY_POOLS
        .iter()
        .filter_map(|ally| {
            let life = p.get(ally.life)?;
            let mitigation = p.get(ally.mitigation)?;
            (life > 0.0 && mitigation > 0.0)
                .then_some(AllyState { remaining: life, percent: mitigation.min(100.0) / 100.0 })
        })
        .collect()
}

impl Pools {
    /// The full pools from the player's outputs (what PoB uses when no pool table is given).
    pub(crate) fn from_output(env: &Env<'_>) -> Pools {
        let p = &env.player;
        let mut pools = Pools {
            allies: ally_pools(env),
            shared_aegis: p.get("sharedAegis").unwrap_or(0.0),
            shared_elemental_aegis: p.get("sharedElementalAegis").unwrap_or(0.0),
            shared_guard: p.get("sharedGuardAbsorb").unwrap_or(0.0),
            ward: p.get("Ward").unwrap_or(0.0),
            energy_shield: p.out("EnergyShieldRecoveryCap"),
            mana: p.get("ManaUnreserved").unwrap_or(0.0),
            life: p.get("LifeRecoverable").unwrap_or(0.0),
            ..Pools::default()
        };
        for (i, damage) in DAMAGE_TYPES.iter().enumerate() {
            pools.aegis[i] = p.get(&format!("{damage}Aegis")).unwrap_or(0.0);
            pools.guard[i] = p.get(&format!("{damage}GuardAbsorb")).unwrap_or(0.0);
        }
        pools
    }
}

/// Takes as much of `remainder` as `pool` holds out of both (an aegis absorbing a hit).
fn absorb(pool: &mut f64, remainder: &mut f64) {
    let taken = remainder.min(*pool);
    *pool -= taken;
    *remainder -= taken;
}

/// PoB's `calcs.reducePoolsByDamage`: the pools after one hit of `damage` (per type, `None` for
/// types the hit doesn't have).
pub(crate) fn reduce_pools(env: &Env<'_>, mut pools: Pools, damage: [Option<f64>; 5]) -> Pools {
    let p = &env.player;
    let q = Q::player(env);
    let sum = |name: &str| q.sum(ModType::Base, &[name]);
    // Damage is rounded up, and zero damage leaves the type out.
    let damage: [Option<f64>; 5] = damage.map(|d| d.filter(|d| *d > 0.0).map(f64::ceil));
    let damage_total: f64 = damage.iter().flatten().sum();
    let present = || DAMAGE_TYPES.iter().enumerate().filter(|(i, _)| damage[*i].is_some());

    let ward_active = pools.ward_active_chance.unwrap_or(if pools.ward > 0.0 { 1.0 } else { 0.0 });
    let ward_avoid_break = if q.flag("Condition:WardNotBreak") {
        1.0
    } else {
        (sum("WardAvoidBreakChance") / 100.0).min(1.0)
    };
    let ward_bypass_below = sum("WardBypassBelowPercent") / 100.0;
    let below_half_prevented = sum("LifeLossBelowHalfPrevented");
    let es_protects_mana = q.flag("EnergyShieldProtectsMana");
    let prevented = p.out("preventedLifeLoss");
    let life_max = p.out("Life");
    let mut ward = pools.ward.max(0.0);
    let ward_before = ward;
    let mut energy_shield = pools.energy_shield.max(0.0);
    let mut mana = pools.mana.max(0.0);
    let mut life = pools.life.max(0.0);
    let mut lost_over_time = pools.life_loss_lost_over_time;
    let mut below_half_lost_over_time = pools.life_below_half_loss_lost_over_time;
    let mut overkill = 0.0;

    // Mind over Matter (with Eldritch Battery and bypass) pools per type, set up front so a
    // pool isn't spent twice by different types.
    let hit_pool_initial = life_hit_pool(life, life_max, prevented, below_half_prevented);
    let shared_mom = p.out("sharedMindOverMatter");
    let mom_effect =
        |damage: &str| (shared_mom + p.out(&format!("{damage}MindOverMatter"))).min(100.0) / 100.0;
    let es_bypass = |damage: &str| p.out(&format!("{damage}EnergyShieldBypass")) / 100.0;
    let mut mom_remaining = [0.0; 5];
    let mut es_remaining = [0.0; 5];
    for (i, damage) in present() {
        let effect = mom_effect(damage);
        let max_mom = hit_pool_initial / (1.0 - effect) - hit_pool_initial;
        let mom_pool = if effect < 1.0 { max_mom.min(mana) } else { mana };
        let life_plus_mom = hit_pool_initial + mom_pool;
        let bypass = es_bypass(damage);
        let es_pool = if bypass > 0.0 {
            (life_plus_mom / bypass - life_plus_mom).min(energy_shield)
        } else {
            energy_shield
        };
        if es_protects_mana && bypass < 1.0 {
            es_remaining[i] = (max_mom * (1.0 - bypass))
                .min(energy_shield)
                .min(life_plus_mom / (1.0 - (1.0 - bypass) * effect) - life_plus_mom)
                .floor();
            mom_remaining[i] = (max_mom - es_remaining[i]).min(mom_pool).floor();
        } else {
            es_remaining[i] = es_pool.floor();
            mom_remaining[i] = mom_pool.floor();
        }
    }

    let ward_bypass = sum("WardBypass");
    for (i, damage_type) in DAMAGE_TYPES.iter().enumerate() {
        let Some(mut remainder) = damage[i] else { continue };
        for ally in pools.allies.iter_mut() {
            if ally.remaining > 0.0 {
                let taken = (remainder * ally.percent).min(ally.remaining);
                ally.remaining = (ally.remaining - taken).floor();
                remainder -= taken;
            }
        }
        // Damage to allies doesn't count as the player taking it.
        pools.recoupable[i] += remainder;
        if pools.aegis[i] > 0.0 {
            absorb(&mut pools.aegis[i], &mut remainder);
        }
        if is_elemental(damage_type) && pools.shared_elemental_aegis > 0.0 {
            absorb(&mut pools.shared_elemental_aegis, &mut remainder);
        }
        if pools.shared_aegis > 0.0 {
            absorb(&mut pools.shared_aegis, &mut remainder);
        }
        if pools.guard[i] > 0.0 {
            let rate = p.out(&format!("{damage_type}GuardAbsorbRate"));
            let taken = (remainder * rate / 100.0).min(pools.guard[i]);
            pools.guard[i] = (pools.guard[i] - taken).floor();
            remainder -= taken;
        }
        if pools.shared_guard > 0.0 {
            let taken =
                (remainder * p.out("sharedGuardAbsorbRate") / 100.0).min(pools.shared_guard);
            pools.shared_guard = (pools.shared_guard - taken).floor();
            remainder -= taken;
        }
        if ward > 0.0
            && (ward_bypass_below == 0.0 || damage_total >= ward_before * ward_bypass_below)
        {
            let taken = (remainder * (1.0 - ward_bypass / 100.0)).min(ward);
            ward -= taken;
            remainder -= taken * ward_active;
        }
        let effect = mom_effect(damage_type);
        let bypass = es_bypass(damage_type);
        let es_pool = es_remaining[i];
        if energy_shield > 0.0 && !es_protects_mana && bypass < 1.0 {
            let taken = (remainder * (1.0 - bypass)).min(es_pool);
            for (j, _) in present() {
                es_remaining[j] = (es_remaining[j] - taken).max(0.0);
            }
            energy_shield -= taken;
            remainder -= taken;
        }
        if effect > 0.0 {
            let mut mom_damage = (remainder * effect).ceil();
            if es_protects_mana && energy_shield > 0.0 && bypass < 1.0 {
                let taken = (mom_damage * (1.0 - bypass)).min(es_pool).ceil();
                for (j, _) in present() {
                    es_remaining[j] = (es_remaining[j] - taken).max(0.0).floor();
                }
                energy_shield -= taken;
                remainder -= taken;
                mom_damage -= taken;
            }
            let taken = mom_damage.min(mom_remaining[i]).ceil();
            for (j, _) in present() {
                mom_remaining[j] = (mom_remaining[j] - taken).max(0.0).floor();
            }
            mana -= taken;
            remainder -= taken;
        }
        if p.out("preventedLifeLossTotal") > 0.0 {
            let half = life_max * 0.5;
            let over_half = (life - half).max(0.0);
            let prevent = prevented / 100.0;
            let pool_above_low = over_half / (1.0 - prevent);
            let prevent_below_half = below_half_prevented / 100.0;
            let can_take = pool_above_low
                + life.min(half).max(0.0) / (1.0 - prevent_below_half) / (1.0 - prevent);
            if can_take < remainder {
                overkill += remainder - can_take;
                remainder = can_take;
            }
            if p.out("preventedLifeLossBelowHalf") != 0.0 {
                let split = remainder.min(pool_above_low);
                remainder -= split;
                lost_over_time += split * prevent;
                life -= split * (1.0 - prevent);
                if life <= half {
                    let unspecific = remainder * prevent;
                    lost_over_time += unspecific;
                    remainder -= unspecific;
                    let specific = remainder * prevent_below_half;
                    below_half_lost_over_time += specific;
                    remainder -= specific;
                }
            } else {
                let taken = remainder * prevented / 100.0;
                lost_over_time += taken;
                remainder -= taken;
            }
        }
        if life > 0.0 {
            let taken = remainder.min(life);
            life -= taken;
            remainder -= taken;
        }
        overkill += remainder;
    }
    let mut mom_min = f64::INFINITY;
    let mut es_min = f64::INFINITY;
    for (i, _) in present() {
        mom_min = mom_min.min(mom_remaining[i]);
        es_min = es_min.min(es_remaining[i]);
    }
    let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
    let life_pool = if life >= 1.0 {
        life_hit_pool(life, life_max, prevented, below_half_prevented)
    } else {
        0.0
    };
    let hit_pool_remaining = life_pool + finite(mom_min) + finite(es_min);
    let broke = ward < ward_before;
    Pools {
        ward: if broke { if ward_avoid_break > 0.0 { ward_before } else { 0.0 } } else { ward }
            .floor(),
        ward_active_chance: Some(if broke { ward_active * ward_avoid_break } else { ward_active }),
        energy_shield: energy_shield.floor(),
        mana: mana.floor(),
        life: life.floor(),
        life_loss_lost_over_time: lost_over_time.ceil(),
        life_below_half_loss_lost_over_time: below_half_lost_over_time.ceil(),
        overkill: overkill.ceil(),
        hit_pool_remaining: hit_pool_remaining.floor(),
        ..pools
    }
}

/// PoB's `calcs.takenHitFromDamage`: the damage per type that a raw hit of `raw` damage of
/// `damage_type` does after conversion and mitigation, and their sum.
pub(crate) fn taken_hit_from_damage(
    env: &Env<'_>,
    shift: &crate::estimates::ShiftTable,
    raw: f64,
    damage_type: &str,
) -> (f64, [Option<f64>; 5]) {
    let p = &env.player;
    let q = Q::player(env);
    let dr_max = p.out("DamageReductionMax");
    let mitigation = |damage: f64, ty: &str| {
        let resist_mult = p.out(&format!("{ty}ResistTakenHitMulti"));
        let armour = p.out(&format!("{ty}EffectiveAppliedArmour"));
        let armour_dr = crate::estimates::armour_reduction_f(armour, damage * resist_mult);
        let flat_dr = if q.flag(&format!("SelfIgnoreBase{ty}DamageReduction")) {
            0.0
        } else {
            p.get(&format!("Base{ty}DamageReductionWhenHit"))
                .or_else(|| p.get(&format!("Base{ty}DamageReduction")))
                .unwrap_or(0.0)
        };
        let total_dr = (armour_dr + flat_dr).min(dr_max);
        let overwhelm = if q.flag(&format!("SelfIgnore{ty}DamageReduction")) {
            0.0
        } else {
            p.out(&format!("{ty}EnemyOverwhelm"))
        };
        resist_mult * (1.0 - (total_dr - overwhelm).min(dr_max).max(0.0) / 100.0)
    };
    let vaal_arctic = (-q.sum(ModType::More, &["VaalArcticArmourMitigation"]) / 100.0).min(1.0);
    let mut total = 0.0;
    let mut damages = [None; 5];
    for (i, to) in DAMAGE_TYPES.iter().enumerate() {
        let percent = shift[damage_type][to];
        let flat = p.out(&format!("{to}takenFlat"));
        if percent > 0.0 || flat != 0.0 {
            let converted = raw * percent / 100.0;
            let after = p.out(&format!("{to}AfterReductionTakenHitMulti"));
            let reduced = round((converted * mitigation(converted, to) + flat).max(0.0) * after)
                * (1.0 - vaal_arctic);
            total += reduced;
            damages[i] = (reduced > 0.0 || percent > 0.0).then_some(reduced);
        }
    }
    (total, damages)
}
