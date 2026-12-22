//! The main calculation pass: a port of PoB's `calcs.perform` (`CalcPerform.lua`).
//!
//! PoB's `perform` runs its steps in a fixed order, and this file keeps that order. Ported so
//! far:
//! - the start: keystone merging (`modLib.mergeKeystones`), Alchemist's Genius, banners, warcry
//!   power, enemy modifiers, the loop over the active skills (brands, totems, Doom, Shocked
//!   Ground, Bonechill, Skitterbots, guaranteed chills), the "only one minion" condition,
//!   Bisco's loot outputs, and the
//!   conversions from Breach rings (damage to aura effect) and Rigwald's Hunt (minion life to
//!   player life);
//! - Mageblood, flasks and tinctures in use ([`crate::flasks`]), attribute requirement strings;
//! - `doActorAttribsConditions`: weapon and skill conditions, shrines, exposure, attributes
//!   (with Omniscience) and the bonuses they give;
//! - `doActorLifeMana`: maximum life and mana;
//! - each skill's reservation and `doActorLifeManaReservation`: reserved and unreserved life
//!   and mana; heralds and auras affecting the player;
//! - `doActorCharges`: charge limits and counts, for the player and the enemy;
//! - the curse limit, the enemy's impale stacks and non-damaging ailments;
//! - then defence ([`crate::defence`]), the damage estimates and offence;
//! - at the end, the main skill's gem level and quality.
//!
//! The main skill's minion ([`crate::minion`]) goes through the same steps in the player's
//! place. The allies whose life can be spent before the player's (minions and totems) get their
//! life worked out just before defence.
//!
//! Triggers ([`crate::triggers`]) and mirages ([`crate::mirages`]) run between defence and
//! offence. The party tab's members ([`crate::party`]) add their buffs, curses and enemy mods.
//!
//! Buffs, auras, debuffs and curses are in [`crate::buffs`], and `doActorMisc` (the states after
//! buffs) in [`crate::actor_misc`]; exposures and consecrated ground on the enemy come after its
//! ailments.
//!
//! PoB also builds breakdown text for its calcs tab. Only the numbers are ported here.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::ConfigValue;
use pob_mods::{ListValue, Mod, ModCfg, ModQuery, ModSource, ModStorage, ModValue, SkillGrant};
use pob_types::{
    KeywordFlags, ModFlags, ModName, ModType, SkillDataKey as Key, SkillFlag, SkillType, Var,
};
use serde_json::Value;

use crate::env::{Actor, Env};
use crate::flasks;
use crate::tools::{Q, add, converted_tags, misc, names, new_mod, replace_mod, round};

/// PoB's `calcs.perform`, as far as it is ported (see the file comment).
///
/// `tables` are the game data's JSON tables (`data.misc` is read from them).
pub fn perform(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    // Keystones from the tree and items add their mods once.
    env.keystones_added.clear();
    crate::tree::merge_keystones(&mut env.player.mod_db, &env.keystones, &mut env.keystones_added);
    env.player.output.clear();
    env.enemy.output.clear();
    // The mods a skill gains from here on go in a list above its own. A mirage's copy, which
    // isn't one of the environment's skills, has that list already.
    for skill in &mut env.active_skills {
        skill.mods.start_layer();
    }
    if env.main_skill_index.is_some()
        && let Some(main) = &mut env.main_skill
    {
        main.mods.start_layer();
    }
    // The main skill's minion (its skills and mod database), the other summoning skills'
    // minion skills, and the active Animated Guardian.
    crate::minion::setup_minion(env, tables);
    crate::minion::other_minion_skills(env, tables);
    crate::minion::find_guardian(env);

    let genius = {
        let q = Q::player(env);
        q.flag("AlchemistsGenius").then(|| 1.0 + q.sum(ModType::Inc, &["BuffEffectOnSelf"]) / 100.0)
    };
    if let Some(effect) = genius {
        let p = &mut env.player;
        add(p, "FlaskEffect", ModType::Inc, (10.0 * effect).floor(), "Alchemist's Genius");
        add(p, "FlaskChargesGained", ModType::Inc, (20.0 * effect).floor(), "Alchemist's Genius");
    }

    // Banners.
    let valour = {
        let q = Q::player(env);
        q.flag("Condition:BannerPlanted").then(|| {
            let max = q.sum(ModType::Base, &["MaximumValour"]);
            q.sum(ModType::Base, &["Multiplier:ValourStacks"]).min(max)
        })
    };
    if let Some(valour) = valour {
        add(&mut env.player, "Multiplier:BannerValour", ModType::Base, valour, "Base");
    }

    let cry_wolf = {
        let q = Q::player(env);
        q.flag("CryWolfMinimumPower") && q.sum(ModType::Base, &["WarcryPower"]) < 10.0
    };
    if cry_wolf {
        let source = "Minimum Warcry Power from CryWolf";
        add(&mut env.player, "WarcryPower", ModType::Override, 10.0, source);
    }
    if Q::player(env).flag("WarcryInfinitePower") {
        let source = "Warcries have infinite power";
        add(&mut env.player, "WarcryPower", ModType::Override, 999_999.0, source);
    }
    let power = {
        let q = Q::player(env);
        q.override_number("WarcryPower").unwrap_or_else(|| q.sum(ModType::Base, &["WarcryPower"]))
    };
    env.player.set("WarcryPower", power);
    env.player.mod_db.multipliers.insert("WarcryPower".into(), power);

    // The player's, the minion's and the Guardian's enemy modifiers go to the enemy, then the
    // enemy's to the player.
    crate::actor_misc::apply_enemy_modifiers_for(env, true, true);
    crate::minion::with_minion(env, false, |env| {
        crate::actor_misc::apply_enemy_modifiers_for(env, true, true);
    });
    if env.mode_effective {
        guardian_enemy_mods_and_scorch(env);
    }
    crate::actor_misc::apply_enemy_modifiers_for(env, false, true);

    let skill_effects = per_skill_effects(env);
    let summoned_minions = skill_effects.summoned_minions;
    // PoB's `x ~= 0 and x or nil`: a config value of 0 means "not set".
    let count_override = match env.config_input.get("multiplierSummonedMinion") {
        Some(ConfigValue::Number(n)) if *n != 0.0 => Some(*n),
        _ => None,
    };
    env.player.cond("OnlyMinion", count_override.unwrap_or(summoned_minions) == 1.0);

    // Bisco's Collar: loot quantity from normal enemies, rarity from magic ones.
    let (quantity, rarity) = {
        let q = Q::player(env);
        let normal = q.sum(ModType::Inc, &["LootQuantityNormalEnemies"]);
        let magic = q.sum(ModType::Inc, &["LootRarityMagicEnemies"]);
        let quantity =
            if normal > 0.0 { normal + q.sum(ModType::Inc, &["LootQuantity"]) } else { 0.0 };
        let rarity = if magic > 0.0 { magic + q.sum(ModType::Inc, &["LootRarity"]) } else { 0.0 };
        (quantity, rarity)
    };
    env.player.set("LootQuantityNormalEnemies", quantity);
    env.player.set("LootRarityMagicEnemies", rarity);

    armour_es_to_life(env);
    damage_to_aura_effect(env);
    minion_life_to_player(env);
    flasks::mageblood(env);
    let mut flask_effects = flasks::flask_effects(env);
    // PoB works these out in breakdown blocks.
    if env.build_breakdown {
        flasks::flask_and_tincture_outputs(env);
    }
    if env.mode_combat {
        // PoB merges flasks in two steps; the second (below) adds recovery, which buffs change.
        flasks::merge_flasks(env, &flask_effects, false);
        // Flasks can grant keystones.
        crate::tree::merge_keystones(
            &mut env.player.mod_db,
            &env.keystones,
            &mut env.keystones_added,
        );
    }

    attributes_and_conditions(env, tables);
    life_and_mana(&mut env.player, &env.enemy, tables);
    minion_attributes(env, tables);

    // Life and mana reserved by skills.
    let (extra_life, extra_mana, life_efficiency, mana_efficiency) = {
        let q = Q::player(env);
        (
            q.sum(ModType::Base, &["ExtraLifeReserved"]),
            q.sum(ModType::Base, &["ExtraManaReserved"]),
            q.sum(ModType::Inc, &["LifeReservationEfficiency", "ReservationEfficiency"]),
            q.sum(ModType::Inc, &["ManaReservationEfficiency", "ReservationEfficiency"]),
        )
    };
    let mut reserved = Reserved {
        life_percent: extra_life,
        life_uncancellable: extra_life,
        mana_uncancellable: extra_mana,
        ..Reserved::default()
    };
    env.player.set("LifeReservationEfficiency", life_efficiency);
    env.player.set("ManaReservationEfficiency", mana_efficiency);
    skill_reservations(env, &mut reserved);
    let grant_auras = !Q::player(env).flag("ManaIncreasedByOvercappedLightningRes");
    life_mana_reservation(&mut env.player, &env.enemy, &reserved, grant_auras, tables);
    if env.mode_combat {
        shrines(env, ShrineStage::Rest);
        flasks::merge_tinctures(env);
    }
    attribute_requirements(env);

    if env.mode_buffs {
        heralds_and_auras(env);
    }
    mana_to_shock_effect(env);
    // PoB counts charges early, so stats that depend on them work, and again after buffs.
    charges(&mut env.player, &env.enemy, &env.party, true);
    cached_stages(env);
    // The skills' buffs, then the party tab's.
    let mut buff_state = crate::buffs::collect_buffs(env, tables);
    if buff_state.non_unique_flasks_to_minion {
        flask_effects.set_non_unique_to_minion();
    }
    if env.mode_combat {
        flasks::merge_flasks(env, &flask_effects, true);
        alternate_charges(env);
    }
    crate::buffs::extra_curses(env, &mut buff_state, tables);
    let curse_limit = {
        let q = Q::player(env);
        if q.flag("CurseLimitIsMaximumPowerCharges") {
            env.player.out("PowerChargesMax")
        } else {
            q.sum(ModType::Base, &["EnemyCurseLimit"])
        }
    };
    env.player.set("EnemyCurseLimit", curse_limit);
    // The guards and buffs apply, and the curses take their slots.
    let ally_buffs = crate::buffs::apply_buffs(env, buff_state, curse_limit);
    let guard = env.player.mod_db.conditions.get(&Var::new("AffectedByGuardSkill")).copied();
    env.player.set_bool("GuardSkillActive", guard.unwrap_or(false));
    guaranteed_chills(env, &skill_effects.guaranteed_chill);
    impale_stacks(env);
    // Foulborn Choir of the Storm: mana from overcapped lightning resistance, now that the
    // buffs are in. PoB works the resistances out on a stand-in for the player without items,
    // so the mods that conversions add don't stay; only the outputs do.
    if !grant_auras {
        let mut stand_in = env.player.clone();
        stand_in.items = None;
        crate::defence::resistances(&mut stand_in, &env.enemy, tables);
        env.player.output = stand_in.output;
        life_and_mana(&mut env.player, &env.enemy, tables);
        life_mana_reservation(&mut env.player, &env.enemy, &reserved, true, tables);
    }
    crate::buffs::extra_auras(env);
    // PoB reads `AffectedByAuraMod` here, but its table of affected actors is never filled.
    // Buffs can grant keystones.
    crate::tree::merge_keystones(&mut env.player.mod_db, &env.keystones, &mut env.keystones_added);
    crate::buffs::dancing_dervish(env);
    defence_for_conditionals(env);
    crate::minion::with_minion(env, false, defence_for_conditionals);
    // Charges again (buffs can change them), then the player's states, then the minion's.
    charges(&mut env.player, &env.enemy, &env.party, true);
    crate::actor_misc::do_actor_misc(env, true, tables);
    crate::minion::with_minion(env, false, |env| {
        // Only the player gets its inspiration charges.
        charges(&mut env.player, &env.enemy, &env.party, false);
        crate::actor_misc::do_actor_misc(env, true, tables);
    });
    enemy_ailments(env, skill_effects.guaranteed_bonechill);
    chill_and_shock_multipliers(env);

    // The enemy's charges and states.
    charges(&mut env.enemy, &env.player, &env.party, false);
    crate::actor_misc::do_actor_misc(env, false, tables);
    exposures(env);
    consecrated_ground_on_enemy(env);
    if !env.skip_ehp {
        ally_life(env, &ally_buffs, count_override, tables);
    }

    crate::defence::defence(env, tables);
    if !env.skip_ehp {
        crate::estimates::defence_estimations(env, tables);
    }
    crate::triggers::triggers(env, tables);
    if !crate::mirages::mirages(env, tables) {
        crate::offence::offence(env, tables);
    }
    // The minion: defence, damage estimates and offence for its main skill.
    if env.minion.is_some() {
        if Q::player(env).flag("MinionsGainYourSpellSuppressionChance") {
            let chance = env.player.out("SpellSuppressionChance");
            if let Some(m) = env.minion.as_mut() {
                m.actor.mod_db.add_mod(
                    Mod::new(ModName::new("SpellSuppressionChance"), ModType::Base, chance)
                        .with_source("Player"),
                );
            }
        }
        // The summoning skill's summon speed, from the player's offence, for the minion's
        // skills that use it.
        let summon_speed =
            env.main_skill.as_ref().and_then(|s| match s.skill_data.get(&Key::SummonSpeed) {
                Some(pob_mods::DataValue::Number(n)) => Some(*n),
                _ => None,
            });
        if let Some(m) = env.minion.as_mut() {
            for s in m.skills.iter_mut().chain(m.main_skill.as_mut()) {
                s.summon_speed = summon_speed;
            }
        }
        crate::minion::with_minion(env, true, |env| {
            crate::defence::defence(env, tables);
            if !env.skip_ehp {
                crate::estimates::defence_estimations(env, tables);
            }
        });
        // The minion's trigger reads the player's skills, so it runs between the swaps.
        crate::triggers::minion_triggers(env, tables);
        crate::minion::with_minion(env, true, |env| {
            crate::offence::offence(env, tables);
        });
    }
    // (PoB writes the buffs the party tab exports here when its export box is ticked; that
    // text is only for the tab, and the box isn't saved with builds.)
    main_gem_level_and_quality(env);
    // The results stay in the skill cache under the main skill.
    crate::skill_cache::cache_data(env);
}

/// The stages some skills sustain, from their own outputs calculated as the main skill (PoB
/// reads them from the skill cache to keep its order of operations): Blight's and Penance Brand
/// of Dissipation's most stages, Scorching Ray's (always 7), and Earthquake of Amplification's
/// duration in tenths of a second. Only the parts that build up (part 2); skills limited in
/// this calculation are left alone.
fn cached_stages(env: &mut Env<'_>) {
    use crate::skill_cache::{cached_output_values, skill_uuid};
    let main_cfg = env.main_skill.as_ref().map(|s| s.cfg.clone());
    let mut new_mods: Vec<(usize, Vec<Mod>)> = Vec::new();
    for (i, skill) in env.active_skills.iter().enumerate() {
        if skill.flags.contains(SkillFlag::Disable)
            || skill.skill_part != Some(2)
            || env.limited_skills.contains(&skill_uuid(skill))
        {
            continue;
        }
        let name = skill.effects[0].skill.name.as_str();
        let compact: String = name.split_whitespace().collect();
        let stage_mods = |maximum: f64| {
            ["MaxStages", "StageAfterFirst"].map(|suffix| {
                let name = format!("Multiplier:{compact}{suffix}");
                Mod::new(name.as_str(), ModType::Base, maximum).with_source("Base")
            })
        };
        let mods: Vec<Mod> = match name {
            "Blight" | "Blight of Contagion" | "Blight of Atrophy" => {
                let v = cached_output_values(env, skill, &["Speed", "Duration"]);
                let (rate, duration) = (v[0].unwrap_or(0.0), v[1].unwrap_or(0.0));
                let base_max = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db).sum(
                    ModType::Base,
                    main_cfg.as_ref(),
                    &names(&["BlightBaseMaxStages"]),
                );
                stage_mods(((rate * duration).floor() - 1.0).min(base_max - 1.0)).into()
            }
            "Penance Brand of Dissipation" => {
                // `HitSpeed` is the brand's activation frequency.
                let v = cached_output_values(env, skill, &["HitSpeed", "Duration"]);
                let (frequency, duration) = (v[0].unwrap_or(0.0), v[1].unwrap_or(0.0));
                let ticks = ((frequency * duration).floor() - 1.0).clamp(0.0, 19.0);
                stage_mods(ticks).into()
            }
            "Scorching Ray" | "Scorching Ray of Immolation" => stage_mods(7.0).into(),
            "Earthquake of Amplification" => {
                let duration = cached_output_values(env, skill, &["Duration"])[0].unwrap_or(0.0);
                let tenths = (duration * 10.0).floor();
                vec![
                    Mod::new("Multiplier:100msEarthquakeDuration", ModType::Base, tenths)
                        .with_source("Skill:EarthquakeAltX"),
                ]
            }
            _ => continue,
        };
        new_mods.push((i, mods));
    }
    for (i, mods) in new_mods {
        env.active_skills[i].mods.add_list(mods);
    }
    sync_main_skill(env);
}

/// An ally whose life can be spent before the player's (PoB's life pools): the output its life
/// goes to, the mod that redirects damage to it, its source name, and the output or stat that
/// counts how many there are.
struct LifePool {
    life: &'static str,
    redirect: &'static str,
    source: &'static str,
    limit: Option<&'static str>,
}

/// The minions whose life can be spent first, by summoning skill (PoB's
/// `minionLifePoolBySkill`).
const MINION_LIFE_POOLS: [(&str, LifePool); 3] = [
    (
        "Summon Sentinel of Radiance",
        LifePool {
            life: "TotalRadianceSentinelLife",
            redirect: "takenFromRadianceSentinelBeforeYou",
            source: "Sentinel of Radiance",
            limit: None,
        },
    ),
    (
        "Summon Void Spawn",
        LifePool {
            life: "TotalVoidSpawnLife",
            redirect: "takenFromVoidSpawnBeforeYou",
            source: "Void Spawns",
            limit: Some("ActiveVoidSpawnLimit"),
        },
    ),
    (
        "Summon Stone Golem of Safeguarding",
        LifePool {
            life: "TotalStoneGolemLife",
            redirect: "takenFromStoneGolemBeforeYou",
            source: "Stone Golem",
            limit: None,
        },
    ),
];
const SPECTRE_POOL: LifePool = LifePool {
    life: "TotalSpectreLife",
    redirect: "takenFromSpectresBeforeYou",
    source: "Spectres",
    limit: Some("ActiveSpectreLimit"),
};
const COMPANION_POOL: LifePool = LifePool {
    life: "TotalMinionLife",
    redirect: "takenFromMinionBeforeYou",
    source: "Minion",
    limit: None,
};
/// The totems' pools (PoB's `totemLifePoolByStat`): the life output, the redirect, the source.
const TOTEM_POOL: (&str, &str, &str) = ("TotalTotemLife", "takenFromTotemsBeforeYou", "Totem");
const VAAL_TOTEM_POOL: (&str, &str, &str) = (
    "TotalVaalRejuvenationTotemLife",
    "takenFromVaalRejuvenationTotemsBeforeYou",
    "Vaal Rejuvenation Totem",
);

/// PoB's ally life step: when damage can be taken by allies first, the life of those allies
/// joins the player's mods (`Total<ally>Life`). Minions: each summoning skill whose minion can
/// be damaged fills its pool once (spectres one per group, the first group filling the slots
/// left), with the minion set up for that (the main skill's minion as it is). Totems: the
/// totem with the most life, or Vaal Rejuvenation Totem's own pool.
fn ally_life(
    env: &mut Env<'_>,
    ally_buffs: &crate::buffs::AllyBuffs,
    count_override: Option<f64>,
    tables: &BTreeMap<String, Value>,
) {
    let redirects: Vec<&str> = [SPECTRE_POOL.redirect, COMPANION_POOL.redirect]
        .into_iter()
        .chain(MINION_LIFE_POOLS.iter().map(|(_, p)| p.redirect))
        .chain([TOTEM_POOL.1, VAAL_TOTEM_POOL.1])
        .collect();
    let base = |env: &Env<'_>, name: &str| Q::player(env).sum(ModType::Base, &[name]);
    if Q::player(env).sum(ModType::Base, &redirects) == 0.0 {
        return;
    }
    let mut calculated: BTreeSet<&str> = BTreeSet::new();
    let mut spectre_count = 0.0;
    // The first spectre group's life, and where its life went (to add the unfilled slots).
    let mut first_spectre: Option<f64> = None;
    let spectre_limit = env
        .player
        .get("ActiveSpectreLimit")
        .unwrap_or(0.0)
        .min(count_override.unwrap_or(f64::INFINITY));
    let mut new_mods: Vec<Mod> = Vec::new();
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        if skill.minion.is_none()
            || skill.flags.contains(SkillFlag::Disable)
            || skill.skill_types.contains(SkillType::MinionsAreUndamagable)
        {
            continue;
        }
        let spectre = skill.flags.contains(SkillFlag::Spectre);
        let name = skill.effects[0].skill.name.as_str();
        let skill_pool = if spectre {
            Some(&SPECTRE_POOL)
        } else {
            MINION_LIFE_POOLS.iter().find(|(n, _)| *n == name).map(|(_, p)| p)
        };
        let mut pools: Vec<&LifePool> = skill_pool.into_iter().collect();
        // Companionship sits on the skill it supports, which names the one minion it affects.
        let companionship = skill
            .buffs
            .iter()
            .any(|b| b.mods.iter().any(|m| m.name.as_str() == COMPANION_POOL.redirect));
        if companionship {
            pools.push(&COMPANION_POOL);
            if let Some(p) = skill_pool
                && base(env, p.redirect) != 0.0
                && base(env, COMPANION_POOL.redirect) != 0.0
            {
                // Both redirects spend the same minion's life, so they share one pool.
                pools = vec![&COMPANION_POOL];
                let flag = format!("MinionLifeShares{}", p.life);
                new_mods.push(
                    Mod::new(flag.as_str(), ModType::Flag, true).with_source("Companionship"),
                );
            }
        }
        let mut minion_life: Option<f64> = None;
        for pool in pools {
            let is_spectre_pool = std::ptr::eq(pool, &SPECTRE_POOL);
            let room = if is_spectre_pool {
                spectre_count < spectre_limit
            } else {
                !calculated.contains(pool.life)
            };
            let q = Q::player(env);
            if !room
                || q.sum(ModType::Base, &[pool.redirect]) == 0.0
                || q.override_number(pool.life).is_some()
            {
                continue;
            }
            let life = match minion_life {
                Some(l) => l,
                None => {
                    let l = minion_life_for(env, i, ally_buffs, tables);
                    minion_life = Some(l);
                    l
                }
            };
            let skill = &env.active_skills[i];
            let mut count = match pool.limit {
                Some(limit) => env
                    .player
                    .get(limit)
                    .unwrap_or_else(|| crate::offence::skill_val(env, skill, limit)),
                None => 1.0,
            };
            if is_spectre_pool {
                count = 1.0;
                spectre_count += 1.0;
                first_spectre.get_or_insert(life);
            } else {
                calculated.insert(pool.life);
            }
            new_mods
                .push(Mod::new(pool.life, ModType::Base, life * count).with_source(pool.source));
        }
    }
    if let Some(life) = first_spectre
        && spectre_count < spectre_limit
    {
        // Each Raise Spectre group is one spectre; the first group fills the slots left.
        let count = spectre_limit - spectre_count;
        new_mods.push(
            Mod::new(SPECTRE_POOL.life, ModType::Base, life * count)
                .with_source(SPECTRE_POOL.source),
        );
    }
    // Totems: the eligible kind with the most life is taken as the nearest.
    let mut normal: Option<f64> = None;
    let mut vaal: Option<f64> = None;
    for skill in &env.active_skills {
        let totem_level = skill.skill_data.contains_key(&Key::TotemLevel);
        if !skill.flags.contains(SkillFlag::Totem)
            || skill.flags.contains(SkillFlag::Disable)
            || !totem_level
        {
            continue;
        }
        let life = crate::offence::skill_totem_life(env, skill, tables);
        if skill.effects[0].skill.name == "Vaal Rejuvenation Totem" {
            vaal = Some(life);
        } else if normal.is_none_or(|n| life > n) {
            normal = Some(life);
        }
    }
    let nearest_is_vaal = vaal.is_some_and(|v| normal.is_none_or(|n| v > n));
    let q = Q::player(env);
    let totem_override = q.override_number(TOTEM_POOL.0);
    let totem_redirect = q.sum(ModType::Base, &[TOTEM_POOL.1]);
    let nearest = if nearest_is_vaal { vaal } else { normal };
    let nearest_is_vaal = nearest_is_vaal && totem_override.is_none();
    if let Some(life) = nearest
        && !nearest_is_vaal
        && totem_redirect != 0.0
        && totem_override.is_none()
    {
        new_mods.push(Mod::new(TOTEM_POOL.0, ModType::Base, life).with_source(TOTEM_POOL.2));
    }
    if let Some(life) = vaal
        && (q.sum(ModType::Base, &[VAAL_TOTEM_POOL.1]) != 0.0
            || (nearest_is_vaal && totem_redirect != 0.0))
        && q.override_number(VAAL_TOTEM_POOL.0).is_none()
    {
        new_mods
            .push(Mod::new(VAAL_TOTEM_POOL.0, ModType::Base, life).with_source(VAAL_TOTEM_POOL.2));
    }
    env.player.mod_db.add_list(new_mods);
}

/// The life of the minion skill `index` summons, for its life pool: the main skill's minion's
/// life worked out again, or another skill's minion set up for it (attributes, conditions,
/// life and mana).
fn minion_life_for(
    env: &mut Env<'_>,
    index: usize,
    ally_buffs: &crate::buffs::AllyBuffs,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    if Some(index) == env.main_skill_index && env.minion.is_some() {
        return crate::minion::with_minion(env, false, |env| {
            life_and_mana(&mut env.player, &env.enemy, tables);
            env.player.out("Life")
        })
        .unwrap_or(0.0);
    }
    let Some(minion) = crate::minion::life_pool_minion(
        env,
        index,
        &ally_buffs.buffs,
        &ally_buffs.minion_buffs,
        tables,
    ) else {
        return 0.0;
    };
    // Calculated in the main minion's place, which is put back afterwards.
    // `Option::replace` puts the new value in and returns the old one.
    let main = env.minion.replace(minion);
    let life = crate::minion::with_minion(env, false, |env| {
        attributes_and_conditions(env, tables);
        life_and_mana(&mut env.player, &env.enemy, tables);
        env.player.out("Life")
    })
    .unwrap_or(0.0);
    env.minion = main;
    life
}

/// The active Guardian's part of the enemy modifier step: when it isn't the main skill's minion,
/// its `EnemyModifier` mods go to the enemy; and its Scorch (`ScorchBase`, scaled by its own
/// `EnemyScorchEffect`) sets the player's `ScorchOverride`.
fn guardian_enemy_mods_and_scorch(env: &mut Env<'_>) {
    let Some(db) = crate::minion::guardian_db(env) else { return };
    let q = ModQuery::new(db);
    let mut enemy_mods = Vec::new();
    if !env.guardian_is_minion {
        for row in q.tabulate(None, None, &names(&["EnemyModifier"])) {
            if let ModValue::List(l) = &row.value
                && let ListValue::Mod(p) = l.as_ref()
            {
                let mut m = (*p.inner).clone();
                if m.source == ModSource::Unset {
                    m.set_source(row.m.source.clone());
                }
                enemy_mods.push(m);
            }
        }
    }
    let effect_names = names(&["EnemyScorchEffect"]);
    let effect =
        (1.0 + q.sum(ModType::Inc, None, &effect_names) / 100.0) * q.more(None, &effect_names);
    let scorch: Vec<Mod> = q
        .tabulate(Some(ModType::Base), None, &names(&["ScorchBase"]))
        .into_iter()
        .map(|row| {
            let value = row.value.as_number().unwrap_or(0.0) * effect;
            let mut m = Mod::new(ModName::new("ScorchOverride"), ModType::Base, value);
            m.source = row.m.source.clone();
            m
        })
        .collect();
    env.enemy.mod_db.add_list(enemy_mods);
    env.player.mod_db.add_list(scorch);
}

/// The minion's part of PoB's attributes step: a hostile minion gets the player's enemy
/// modifiers; a friendly one the summoning skill's `MinionModifier`s and the keystones its mods
/// name. Then its attributes, conditions, life and mana.
fn minion_attributes(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let Some(minion) = env.minion.as_ref() else { return };
    if minion.hostile {
        let mods: Vec<Mod> = ModQuery::new(&env.player.mod_db)
            .tabulate(None, None, &names(&["EnemyModifier"]))
            .into_iter()
            .filter_map(|row| match &row.value {
                ModValue::List(l) => match l.as_ref() {
                    ListValue::Mod(p) => {
                        let mut m = (*p.inner).clone();
                        if m.source == ModSource::Unset {
                            m.source = row.m.source.clone();
                        }
                        Some(m)
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        if let Some(m) = env.minion.as_mut() {
            m.actor.mod_db.add_list(mods);
        }
    } else {
        if let Some(main) = env.main_skill.clone() {
            crate::minion::add_minion_modifiers(env, &main.mods, &main.cfg, true);
        }
        let keystones = &env.keystones;
        if let Some(m) = env.minion.as_mut() {
            let names: Vec<String> = ModQuery::new(&m.actor.mod_db)
                .list(None, &names(&["Keystone"]))
                .into_iter()
                .filter_map(|v| match v {
                    ModValue::List(l) => match *l {
                        ListValue::Str(name) => Some(name),
                        _ => None,
                    },
                    _ => None,
                })
                .collect();
            for name in names {
                if let Some(mods) = keystones.get(&name) {
                    m.actor.mod_db.add_list(mods.iter().cloned());
                }
            }
        }
    }
    crate::minion::with_minion(env, false, |env| {
        attributes_and_conditions(env, tables);
        life_and_mana(&mut env.player, &env.enemy, tables);
    });
}

/// The main skill's gem level and quality (with what items, global mods, supports and the
/// socket colour add), when it comes from a gem.
fn main_gem_level_and_quality(env: &mut Env<'_>) {
    let Some(skill) = &env.main_skill else { return };
    let active = &skill.effects[0];
    if active.src_level.is_none() {
        return;
    }
    let q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    let sum = |name: &str| q.sum(ModType::Base, Some(&skill.cfg), &names(&[name]));
    let level = f64::from(active.level);
    let quality = sum("GemQuality")
        + sum("GemSupportQuality")
        + sum("GemItemQuality")
        + sum("GemGlobalQuality")
        + sum("GemSocketQuality");
    env.player.set_bool("GemHasLevel", true);
    env.player.set("GemLevel", level);
    env.player.set_bool("GemHasQuality", true);
    env.player.set("GemQuality", quality);
}

/// Attribute requirements: the highest requirement of each attribute among items and gems.
fn attribute_requirements(env: &mut Env<'_>) {
    let (omni, ignore, req_mult) = {
        let q = Q::player(env);
        let omni =
            q.flag("OmniscienceRequirements").then(|| q.modv(&["OmniAttributeRequirements"]));
        (omni, q.flag("IgnoreAttributeRequirements"), q.modv(&["GlobalAttributeRequirements"]))
    };
    let attributes: &[&str] =
        if omni.is_some() { &["Omni", "Str", "Dex", "Int"] } else { &["Str", "Dex", "Int"] };
    // Items first, then gems (PoB's `requirementsTable`). A gem's requirement uses its skill's
    // multiplier, from the skill's mod list.
    let mut requirements: Vec<(&crate::items::Requirement, f64)> =
        env.gear.requirements.iter().map(|r| (r, req_mult)).collect();
    for (req, skill) in &env.gem_requirements {
        let mult = match skill.and_then(|i| env.active_skills.get(i)) {
            Some(s) => {
                let name = names(&["GlobalAttributeRequirements"]);
                let q = ModQuery::new(&s.mods).with_parent(&env.player.mod_db);
                (1.0 + q.sum(ModType::Inc, Some(&s.cfg), &name) / 100.0)
                    * q.more(Some(&s.cfg), &name)
            }
            None => req_mult,
        };
        requirements.push((req, mult));
    }
    for attr in attributes {
        let shown = if omni.is_some() { "Omni" } else { attr };
        let mut highest = 0.0_f64;
        // The first source with the highest requirement (a later one must be higher).
        let mut source: Option<&str> = None;
        for (req, req_mult) in &requirements {
            let value = match *attr {
                "Str" => req.str_,
                "Dex" => req.dex,
                "Int" => req.int,
                _ => 0.0,
            };
            if value <= 0.0 {
                continue;
            }
            let mut need = (value * req_mult).floor();
            if let Some(omni_mult) = omni {
                need = (need * (1.0 / (omni_mult - 1.0))).floor();
            }
            if need > highest {
                highest = need;
                source = Some(&req.name);
            }
        }
        let source = source.map(str::to_string);
        if ignore {
            highest = 0.0;
        }
        env.player.set(&format!("Req{attr}String"), 0.0);
        if highest > env.player.get(&format!("Req{shown}")).unwrap_or(0.0) {
            env.player.set(&format!("Req{shown}"), highest);
            // PoB writes an unmet requirement in red (`colorCodes.NEGATIVE`) in a breakdown
            // block, which runs when breakdowns are built. The value is a whole number.
            if env.build_breakdown && highest > env.player.get(shown).unwrap_or(0.0) {
                env.player.set_str(&format!("Req{shown}String"), &format!("^xDD0022{highest}"));
            } else {
                env.player.set(&format!("Req{shown}String"), highest);
            }
            if let Some(source) = source {
                env.requirement_sources.insert(shown.to_string(), source);
            }
        }
    }
}

/// PoB's `calcs.defenceForConditionals`: each piece of gear's own armour, evasion, energy
/// shield and ward (`ArmourOnHelmet`, ...), which some mods check.
fn defence_for_conditionals(env: &mut Env<'_>) {
    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = Q::player(env);
        for slot in ["Helmet", "Gloves", "Boots", "Body Armour", "Weapon 2", "Weapon 3"] {
            let Some(data) =
                env.gear.items.get(slot).and_then(|i| i.mods.as_ref()?.armour_data.as_ref())
            else {
                continue;
            };
            for what in ["Ward", "EnergyShield", "Armour", "Evasion"] {
                if q.flag(&format!("GainNo{what}From{slot}")) {
                    continue;
                }
                let base = data.get(what).and_then(Value::as_f64).unwrap_or(0.0);
                if base > 0.0 {
                    out.push((format!("{what}On{slot}"), base));
                }
            }
        }
    }
    for (k, v) in out {
        env.player.set(&k, v);
    }
}

/// A non-damaging ailment as applied to the enemy in `perform`: the enemy condition it sets,
/// the decimals its value keeps, and its default maximum (PoB's `data.nonDamagingAilment`).
struct EnemyAilment {
    name: &'static str,
    condition: &'static str,
    precision: i32,
    max: f64,
}

const ENEMY_AILMENTS: [EnemyAilment; 5] = [
    EnemyAilment { name: "Chill", condition: "Chilled", precision: 0, max: 30.0 },
    EnemyAilment { name: "Shock", condition: "Shocked", precision: 0, max: 50.0 },
    EnemyAilment { name: "Scorch", condition: "Scorched", precision: 0, max: 30.0 },
    EnemyAilment { name: "Brittle", condition: "Brittle", precision: 2, max: 6.0 },
    EnemyAilment { name: "Sap", condition: "Sapped", precision: 0, max: 20.0 },
];

/// "Gain maximum Life instead of maximum Energy Shield from equipped Armour items": each armour
/// piece's base energy shield (after its local mods) becomes life.
fn armour_es_to_life(env: &mut Env<'_>) {
    if !Q::player(env).flag("ConvertArmourESToLife") {
        return;
    }
    // PoB lists "Weapon 3" too, a slot that never holds an item.
    for slot in ["Helmet", "Gloves", "Boots", "Body Armour", "Weapon 2", "Weapon 3"] {
        let es = (env.gear.items.get(slot))
            .and_then(|item| item.mods.as_ref()?.armour_data.as_ref())
            .map(|data| crate::items::data_num(data, "EnergyShield"));
        if let Some(es) = es.filter(|es| *es > 0.0) {
            add(
                &mut env.player,
                "Life",
                ModType::Base,
                es,
                &format!("{slot} ES to Life Conversion"),
            );
        }
    }
}

/// Copies the main skill again from its entry in `active_skills`, after a step changed the
/// skills (PoB's main skill is the same table as its entry).
pub(crate) fn sync_main_skill(env: &mut Env<'_>) {
    if let Some(i) = env.main_skill_index {
        env.main_skill = env.active_skills.get(i).cloned();
    }
}

/// What one skill reserves from one pool.
#[derive(Debug, Default)]
struct PoolReservation {
    flat: f64,
    percent: f64,
}

/// PoB's reservation stages: each multiplier is applied to a whole number, dropping the
/// fraction (`m_modf`), then efficiency divides and the result is rounded.
fn reserve(
    base: f64,
    inc: f64,
    resource_more: f64,
    generic_more: f64,
    eff: f64,
    eff_more: f64,
) -> f64 {
    if base == 0.0 {
        return 0.0;
    }
    let mut v = base + (base * inc / 100.0).trunc();
    v += (v * (resource_more - 1.0)).trunc();
    v += (v * (generic_more - 1.0)).trunc();
    round(v / (1.0 + eff / 100.0) / eff_more).max(0.0)
}

/// Each skill's life and mana reservation (the skill loop before PoB's
/// `doActorLifeManaReservation`): flat and percent, scaled by the supports' multiplier, the
/// increased and more reserved mods and reservation efficiency, moved to life by Blood Magic.
/// The skill keeps `<Pool>ReservedBase` and `<Pool>ReservedPercent`; the totals go into
/// `reserved`.
fn skill_reservations(env: &mut Env<'_>, reserved: &mut Reserved) {
    let mana = env.player.out("Mana");
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        let data_true = |k: Key| {
            !matches!(skill.skill_data.get(&k), None | Some(pob_mods::DataValue::Bool(false)))
        };
        if data_true(Key::RequiresManaReservation) && mana == 0.0 {
            let skill = &mut env.active_skills[i];
            skill.flags.insert(SkillFlag::Disable);
            skill.disable_reason = Some("This skill requires reserving Mana".into());
            continue;
        }
        let reserves = (skill.skill_types.contains(SkillType::HasReservation)
            || data_true(Key::TriggeredByAutoexertion))
            && !skill.skill_types.contains(SkillType::ReservationBecomesCost)
            && !skill.flags.contains(SkillFlag::Disable);
        if !reserves {
            continue;
        }
        let q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
        let cfg = Some(&skill.cfg);
        let more = |list: &[&str]| q.more(cfg, &names(list));
        let sum = |ty: ModType, list: &[&str]| q.sum(ty, cfg, &names(list));
        let flag = |n: &str| q.flag(cfg, &names(&[n]));
        let num = |k: Key| match skill.skill_data.get(&k) {
            Some(pob_mods::DataValue::Number(n)) => Some(*n),
            _ => None,
        };
        let active = &skill.effects[0];
        let level = active.skill.levels.iter().find(|l| l.level == active.level);
        let mult = crate::tools::floor_dec(more(&["SupportManaMultiplier"]), 4);
        let mut mana_flat = num(Key::ManaReservationFlat)
            .or(level.and_then(|l| l.mana_reservation_flat))
            .unwrap_or(0.0);
        let cost = level.map(|l| &l.cost).filter(|c| !c.is_empty());
        if flag("ManaCostGainAsReservation")
            && let Some(cost) = cost
        {
            mana_flat = sum(ModType::Base, &["ManaCostBase"]) + cost.get("Mana").unwrap_or(&0.0);
        }
        let mut mana_percent = num(Key::ManaReservationPercent)
            .or(level.and_then(|l| l.mana_reservation_percent))
            .unwrap_or(0.0);
        let mut life_flat = num(Key::LifeReservationFlat).unwrap_or(0.0);
        if flag("LifeCostGainAsReservation")
            && let Some(cost) = cost
        {
            life_flat = sum(ModType::Base, &["LifeCostBase"]) + cost.get("Life").unwrap_or(&0.0);
        }
        let mut life_percent = num(Key::LifeReservationPercent)
            .or(level.and_then(|l| l.life_reservation_percent))
            .unwrap_or(0.0);
        // Forced values (PoB's `<Pool>Reservation<Flat|Percent>Forced` skill data).
        let mut forced: BTreeMap<Key, Option<f64>> = BTreeMap::new();
        for k in [
            Key::ManaReservationFlatForced,
            Key::ManaReservationPercentForced,
            Key::LifeReservationFlatForced,
            Key::LifeReservationPercentForced,
        ] {
            forced.insert(k, num(k));
        }
        let blood_magic = flag("BloodMagicReserved") && !data_true(Key::RequiresManaReservation);
        if blood_magic {
            life_flat += mana_flat;
            mana_flat = 0.0;
            life_percent += mana_percent;
            mana_percent = 0.0;
            let mana_forced_flat = forced.insert(Key::ManaReservationFlatForced, None);
            forced.insert(Key::LifeReservationFlatForced, mana_forced_flat.flatten());
            let mana_forced_percent = forced.insert(Key::ManaReservationPercentForced, None);
            forced.insert(Key::LifeReservationPercentForced, mana_forced_percent.flatten());
        }
        let uncancellable = flag("HasUncancellableReservation");
        let is_blood_sacrament = skill.cfg.skill_name.as_deref() == Some("Blood Sacrament");
        let mut results: Vec<(&str, PoolReservation)> = Vec::new();
        for (pool, base_flat, base_percent) in
            [("Mana", mana_flat, mana_percent), ("Life", life_flat, life_percent)]
        {
            let resource_more = more(&[&format!("{pool}Reserved")]);
            let generic_more = more(&["Reserved"]);
            let inc = sum(ModType::Inc, &[&format!("{pool}Reserved"), "Reserved"]);
            let eff_names =
                [format!("{pool}ReservationEfficiency"), "ReservationEfficiency".into()];
            let eff_list: Vec<&str> = eff_names.iter().map(String::as_str).collect();
            let eff = sum(ModType::Inc, &eff_list).max(-100.0);
            let eff_more = more(&eff_list);
            let (forced_flat, forced_percent) = match pool {
                "Mana" => (Key::ManaReservationFlatForced, Key::ManaReservationPercentForced),
                _ => (Key::LifeReservationFlatForced, Key::LifeReservationPercentForced),
            };
            let flat = match forced[&forced_flat] {
                Some(v) => v,
                None => {
                    let base = (base_flat * mult).trunc();
                    reserve(base, inc, resource_more, generic_more, eff, eff_more)
                }
            };
            let percent = match forced[&forced_percent] {
                Some(v) => v,
                None => {
                    let base = (base_percent * 100.0 * mult).trunc();
                    reserve(base, inc, resource_more, generic_more, eff, eff_more) / 100.0
                }
            };
            let mut res = PoolReservation { flat, percent };
            if let Some(n) = skill.active_mine_count {
                res.flat *= n;
                res.percent *= n;
            }
            // Blood Sacrament reserves more per stage channelled.
            if is_blood_sacrament && let Some(stages) = skill.active_stage_count {
                res.flat *= stages + 1.0;
                res.percent *= stages + 1.0;
            }
            results.push((pool, res));
        }
        let skill = &mut env.active_skills[i];
        for (pool, res) in results {
            let max = env.player.out(pool);
            let (base_key, percent_key) = match pool {
                "Mana" => (Key::ManaReservedBase, Key::ManaReservedPercent),
                _ => (Key::LifeReservedBase, Key::LifeReservedPercent),
            };
            let (base_total, percent_total, uncancellable_total) = match pool {
                "Mana" => (
                    &mut reserved.mana_base,
                    &mut reserved.mana_percent,
                    &mut reserved.mana_uncancellable,
                ),
                _ => (
                    &mut reserved.life_base,
                    &mut reserved.life_percent,
                    &mut reserved.life_uncancellable,
                ),
            };
            let data = |n: f64| pob_mods::DataValue::Number(n);
            if res.flat != 0.0 {
                skill.skill_data.insert(base_key, data(res.flat));
                *base_total += res.flat;
            }
            if res.percent != 0.0 {
                skill.skill_data.insert(percent_key, data(res.percent));
                let base = res.flat + (max * res.percent / 100.0).ceil();
                skill.skill_data.insert(base_key, data(base));
                *percent_total += res.percent;
            }
            if uncancellable {
                *uncancellable_total += res.percent;
            }
        }
        // Blood Magic moves the forced values to life on the skill too.
        if blood_magic {
            for (k, v) in &forced {
                match v {
                    Some(v) => skill.skill_data.insert(*k, pob_mods::DataValue::Number(*v)),
                    None => skill.skill_data.remove(k),
                };
            }
        }
    }
    // The reserving skills with buffs, for stats like "per 1% of mana reserved by this aura".
    env.player.reserving_skills = env
        .active_skills
        .iter()
        .filter(|s| {
            s.skill_types.contains(SkillType::HasReservation)
                && !s.flags.contains(SkillFlag::Disable)
                && !s.buffs.is_empty()
        })
        .map(|s| {
            let num = |k: Key| match s.skill_data.get(&k) {
                Some(pob_mods::DataValue::Number(n)) => *n,
                _ => 0.0,
            };
            crate::env::ReservingSkill {
                buff_names: s.buffs.iter().map(|b| b.name.clone()).collect(),
                mana_base: num(Key::ManaReservedBase),
                life_base: num(Key::LifeReservedBase),
            }
        })
        .collect();
    sync_main_skill(env);
}

/// What the per-skill loop leaves for later steps of perform.
#[derive(Debug, Default)]
struct SkillEffects {
    /// Skills that always chill (chilling areas, non-hit chills), by index in `active_skills`.
    guaranteed_chill: Vec<usize>,
    /// One of them is supported by Bonechill.
    guaranteed_bonechill: bool,
    /// Minions summoned by the skills (PoB's `summonedMinions`).
    summoned_minions: f64,
    /// The minions counted, by limit name (or skill and minion type for unlimited ones).
    minion_counts: BTreeMap<String, MinionCount>,
}

/// PoB's loop over the active skills near the start of `calcs.perform`: attached brands,
/// totems, Doom on hexes, Shocked Ground, Bonechill, Skitterbots, guaranteed chills, warcry
/// bonuses that apply once, and skills triggered on death.
///
/// The main skill is a copy of its entry in `active_skills`; it is copied again afterwards,
/// since this loop can change a skill's mods.
fn per_skill_effects(env: &mut Env<'_>) -> SkillEffects {
    let mut out = SkillEffects::default();
    let player_cfg_sum = |env: &Env<'_>, name: &str| Q::player(env).sum(ModType::Base, &[name]);
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        let types = |t: SkillType| skill.skill_types.contains(t);
        let flag = |f: SkillFlag| skill.flags.contains(f);
        let q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
        let cfg = Some(&skill.cfg);
        let sum = |cfg: Option<&ModCfg>, list: &[&str]| q.sum(ModType::Base, cfg, &names(list));
        let skill_flag = |name: &str| q.flag(None, &names(&[name]));
        let name = skill.effects[0].skill.name.clone();
        let data_true = |k: Key| {
            matches!(skill.skill_data.get(&k), Some(pob_mods::DataValue::Bool(true)))
                || matches!(skill.skill_data.get(&k), Some(pob_mods::DataValue::Number(_)))
        };
        let mut new_skill_mods: Vec<Mod> = Vec::new();
        let mut new_skill_data: Vec<(Key, pob_mods::DataValue)> = Vec::new();
        let mut player_mods: Vec<Mod> = Vec::new();
        let mut enemy_mods: Vec<Mod> = Vec::new();
        let mut multipliers: Vec<(&str, f64)> = Vec::new();
        let mut enemy_multipliers: Vec<(&str, f64)> = Vec::new();
        let mut outputs: Vec<(&str, f64)> = Vec::new();
        if types(SkillType::Brand) {
            let attach_limit =
                sum(cfg, &["BrandsAttachedLimit"]).min(sum(cfg, &["ActiveBrandLimit"]));
            let configured = player_cfg_sum(env, "Multiplier:ConfigBrandsAttachedToEnemy");
            let attached =
                if configured > 0.0 { configured.min(attach_limit) } else { attach_limit };
            new_skill_data.push((Key::AttachedBrandCount, pob_mods::DataValue::Number(attached)));
            let active = player_cfg_sum(env, "Multiplier:ConfigActiveBrands");
            let mult = |n: &str| env.player.mod_db.multipliers.get(&Var::new(n)).copied();
            let active_brand = active.min(sum(cfg, &["ActiveBrandLimit"]));
            multipliers.push(("ActiveBrand", active_brand.max(mult("ActiveBrand").unwrap_or(0.0))));
            multipliers.push((
                "BrandsAttachedToEnemy",
                attached.max(mult("BrandsAttachedToEnemy").unwrap_or(0.0)),
            ));
            let enemy_attached =
                env.enemy.mod_db.multipliers.get(&Var::new("BrandsAttached")).copied();
            enemy_multipliers.push(("BrandsAttached", attached.max(enemy_attached.unwrap_or(0.0))));
        }
        if flag(SkillFlag::Totem) {
            // PoB reads the limit from the main skill, whichever skill is the totem.
            let limit = env.main_skill.as_ref().map_or(0.0, |m| {
                ModQuery::new(&m.mods).with_parent(&env.player.mod_db).sum(
                    ModType::Base,
                    Some(&m.cfg),
                    &names(&["ActiveTotemLimit", "ActiveBallistaLimit"]),
                )
            });
            let limit = limit.max(env.player.get("ActiveTotemLimit").unwrap_or(0.0));
            let summoned = Q::player(env).override_number("TotemsSummoned").unwrap_or(limit);
            outputs.push(("ActiveTotemLimit", limit));
            outputs.push(("TotemsSummoned", summoned));
            let enemy_totems =
                env.enemy.mod_db.multipliers.get(&Var::new("TotemsSummoned")).copied();
            enemy_multipliers.push(("TotemsSummoned", summoned.max(enemy_totems.unwrap_or(0.0))));
        }
        // PoB checks `Sum("BASE", nil, "MaxDoom")`, a number, so every hex qualifies.
        if flag(SkillFlag::Hex)
            && flag(SkillFlag::Curse)
            && !types(SkillType::TotemCastsWhenNotDetached)
        {
            let hex_doom = player_cfg_sum(env, "Multiplier:HexDoomStack");
            let max_doom = sum(None, &["MaxDoom"]);
            let doom_effect = q.more(None, &names(&["DoomEffect"]));
            let limit = max_doom.max(env.player.get("HexDoomLimit").unwrap_or(0.0));
            outputs.push(("HexDoomLimit", limit));
            new_skill_mods.push(
                Mod::new("CurseEffect", ModType::Inc, hex_doom.min(max_doom) * doom_effect)
                    .with_source("Doom"),
            );
            let current = env.player.mod_db.multipliers.get(&Var::new("HexDoom")).copied();
            multipliers.push(("HexDoom", hex_doom.max(current.unwrap_or(0.0)).min(limit)));
        }
        if name == "Vaal Lightning Trap" || name == "Shock Ground" {
            let effect = sum(None, &["ShockedGroundEffect"])
                * (1.0 + q.sum(ModType::Inc, None, &names(&["EnemyShockEffect"])) / 100.0);
            let tag: pob_mods::Tag = serde_json::from_value(serde_json::json!({
                "type": "ActorCondition", "actor": "enemy", "var": "OnShockedGround"
            }))
            .expect("a valid tag");
            player_mods.push(
                Mod::new("ShockOverride", ModType::Base, effect)
                    .with_source("Shocked Ground")
                    .with_tag(tag),
            );
        }
        let bonechill = data_true(Key::SupportBonechill);
        let has_bonechill = bonechill
            && (types(SkillType::ChillingArea)
                || types(SkillType::NonHitChill)
                || !skill_flag("CannotChill"));
        let mut skitterbot_bonechill = false;
        let flag_mod = |n: &str| Mod::new(n, ModType::Flag, true).with_source(&name);
        if name == "Summon Skitterbots" {
            let ailment_effect = q.sum(ModType::Inc, None, &names(&["SkitterbotAilmentEffect"]));
            let skill_source = ModCfg { source: Some("Skill".into()), ..ModCfg::default() };
            let effect_inc = |stat: &str| {
                q.sum(ModType::Inc, Some(&skill_source), &names(&[stat])) + ailment_effect
            };
            let affects_player = skill_flag("SkitterbotAffectPlayer");
            let mut ailment = |kind: &str, cond: &str, default: f64| {
                let effect = default * (1.0 + effect_inc(&format!("Enemy{kind}Effect")) / 100.0);
                player_mods.push(
                    Mod::new(format!("{kind}Override").as_str(), ModType::Base, effect)
                        .with_source(&name),
                );
                enemy_mods.push(flag_mod(&format!("Condition:{cond}")));
                if affects_player {
                    player_mods.push(flag_mod(kind));
                    player_mods.push(
                        Mod::new(format!("Self{kind}Override").as_str(), ModType::Base, effect)
                            .with_source(&name),
                    );
                }
            };
            if !skill_flag("SkitterbotsCannotShock") {
                ailment("Shock", "Shocked", 15.0);
            }
            if !skill_flag("SkitterbotsCannotChill") {
                ailment("Chill", "Chilled", 10.0);
                skitterbot_bonechill = bonechill;
            }
            if skill_flag("ScorchingSkitterbot") {
                ailment("Scorch", "Scorched", 10.0);
            }
            // PoB adds this after the chill mods, before Scorching Skitterbots' (order doesn't
            // change sums).
            if skitterbot_bonechill {
                out.guaranteed_bonechill = true;
                player_mods.push(flag_mod("SkitterbotBonechill"));
            }
        } else if flag(SkillFlag::GuaranteedChill)
            || types(SkillType::ChillingArea)
            || (types(SkillType::NonHitChill) && !skill_flag("CannotChill"))
        {
            out.guaranteed_chill.push(i);
            enemy_mods.push(flag_mod("Condition:Chilled"));
            if bonechill {
                out.guaranteed_bonechill = true;
            }
        }
        // The skill's minions: each type counts up to its limit (`<limit>` output), or one.
        let mut minion_limits: Vec<(String, f64)> = Vec::new();
        if !flag(SkillFlag::Disable)
            && let Some(monsters) = env.monsters
        {
            for ty in &skill.minion_list {
                let Some(data) = monsters.get(ty).filter(|d| d.hostile != Some(true)) else {
                    continue;
                };
                let key = data
                    .limit
                    .clone()
                    .unwrap_or_else(|| format!("{}:{ty}", skill.effects[0].skill_id));
                let mut count = 1.0;
                if let Some(limit) = &data.limit {
                    // PoB's `calcLib.val(skillModList, limit)` (no config) times the skill's
                    // `ActiveMinionLimit` more multiplier, unless overridden.
                    let val = || {
                        let l = names(&[limit.as_str()]);
                        let base = q.sum(ModType::Base, None, &l);
                        if base == 0.0 {
                            return 0.0;
                        }
                        base * (1.0 + q.sum(ModType::Inc, None, &l) / 100.0) * q.more(None, &l)
                    };
                    count = Q::player(env)
                        .override_number(limit)
                        .unwrap_or_else(|| val() * q.more(cfg, &names(&["ActiveMinionLimit"])))
                        .floor();
                    minion_limits.push((limit.clone(), count));
                }
                let entry = out.minion_counts.entry(key).or_default();
                entry.total = entry.total.max(count);
                if !types(SkillType::Vaal) {
                    entry.non_vaal = Some(entry.non_vaal.unwrap_or(0.0).max(count));
                }
                if flag(SkillFlag::PermanentMinion) {
                    entry.permanent = Some(entry.permanent.unwrap_or(0.0).max(count));
                }
            }
        }
        if types(SkillType::CreatesMinion) && !types(SkillType::MinionsAreUndamagable) {
            player_mods.push(Mod::new("Condition:HaveDamageableMinion", ModType::Flag, true));
        }
        if env.mode_buffs && flag(SkillFlag::Warcry) {
            let main_cfg = env.main_skill.as_ref().map(|m| m.cfg.clone());
            let player = Q::player(env);
            if name == "Rallying Cry"
                && !skill_flag("CannotShareWarcryBuffs")
                && !player.flag("RallyingActive")
            {
                let bonus = sum(main_cfg.as_ref(), &["RallyingCryExertDamageBonus"]);
                player_mods.push(Mod::new("RallyingExertMoreDamagePerAlly", ModType::Base, bonus));
                player_mods.push(Mod::new("RallyingActive", ModType::Flag, true));
            } else if name == "Seismic Cry" && !player.flag("SeismicActive") {
                let bonus = sum(main_cfg.as_ref(), &["SeismicAoEMoreMultiplier"]);
                player_mods.push(Mod::new("SeismicMoreAoE", ModType::Base, bonus));
                player_mods.push(Mod::new("SeismicActive", ModType::Flag, true));
            }
        }
        if data_true(Key::TriggeredOnDeath) && !flag(SkillFlag::Minion) {
            new_skill_data.push((Key::Triggered, pob_mods::DataValue::Bool(true)));
            let main_cfg = env.main_skill.as_ref().map(|m| m.cfg.clone());
            for ty in [ModType::Inc, ModType::More] {
                let rows = q.tabulate(Some(ty), main_cfg.as_ref(), &names(&["TriggeredDamage"]));
                // A copy named `Damage`, with the mod's own value, flags and tags.
                for row in rows {
                    let mut m = row.m.clone();
                    m.name = ModName::new("Damage");
                    new_skill_mods.push(m);
                }
            }
            // A trigger time of a minute: any large value would do.
            new_skill_data.push((Key::TriggerTime, pob_mods::DataValue::Number(60.0 * 1000.0)));
        }
        if has_bonechill {
            env.player.set_bool("HasBonechill", true);
        }
        let skill = &mut env.active_skills[i];
        skill.mods.add_list(new_skill_mods);
        for (k, v) in new_skill_data {
            skill.skill_data.insert(k, v);
        }
        // The Saviour's Reflection, and skills it triggers.
        let saviour = !matches!(
            skill.skill_data.get(&Key::TriggeredBySaviour),
            None | Some(pob_mods::DataValue::Bool(false))
        );
        if skill.effects[0].skill.name == "Reflection" || saviour {
            skill.info_message = Some("Triggered by a Crit from The Saviour".into());
            skill.info_trigger = Some("Saviour".into());
        }
        env.player.mod_db.add_list(player_mods);
        env.enemy.mod_db.add_list(enemy_mods);
        for (k, v) in multipliers {
            env.player.mod_db.multipliers.insert(Var::new(k), v);
        }
        for (k, v) in enemy_multipliers {
            env.enemy.mod_db.multipliers.insert(Var::new(k), v);
        }
        for (k, v) in outputs {
            env.player.set(k, v);
        }
        for (k, v) in minion_limits {
            let old = env.player.get(&k).unwrap_or(0.0);
            env.player.set(&k, v.max(old));
        }
    }
    if let Some(i) = env.main_skill_index {
        env.main_skill = env.active_skills.get(i).cloned();
    }
    // The minions summoned, in combat (PoB adds these with "Config" as source).
    let in_combat = || -> pob_mods::Tag {
        serde_json::from_value(serde_json::json!({ "type": "Condition", "var": "Combat" }))
            .expect("a valid tag")
    };
    let mut mods = Vec::new();
    for counts in out.minion_counts.values() {
        out.summoned_minions += counts.total;
        let mut add = |name: &str, value: f64| {
            mods.push(
                Mod::new(name, ModType::Base, value).with_source("Config").with_tag(in_combat()),
            );
        };
        add("Multiplier:SummonedMinion", counts.total);
        if let Some(n) = counts.non_vaal {
            add("Multiplier:NonVaalSummonedMinion", n);
        }
        if let Some(n) = counts.permanent {
            add("Multiplier:PermanentMinion", n);
        }
    }
    env.player.mod_db.add_list(mods);
    out
}

/// How many minions of one kind the skills summon (PoB's `minionCounts` entry): the most any
/// skill summons, and the most among non-Vaal skills and permanent minions.
#[derive(Debug, Default)]
struct MinionCount {
    total: f64,
    non_vaal: Option<f64>,
    permanent: Option<f64>,
}

/// Guaranteed chills, worked out after buffs so chilling areas get the buffs' chill effect:
/// each sets a chill override of its effect.
fn guaranteed_chills(env: &mut Env<'_>, skills: &[usize]) {
    let mut mods = Vec::new();
    for &i in skills {
        let Some(skill) = env.active_skills.get(i) else { continue };
        let q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
        let name = names(&["EnemyChillEffect"]);
        let effect = 10.0
            * (1.0 + q.sum(ModType::Inc, Some(&skill.cfg), &name) / 100.0)
            * q.more(Some(&skill.cfg), &name);
        let source = skill.effects[0].skill.name.clone();
        mods.push(Mod::new("ChillOverride", ModType::Base, effect).with_source(&source));
    }
    env.player.mod_db.add_list(mods);
}

/// Brutal charges (from endurance charges) and affliction charges (from frenzy charges): the
/// mods each charge gives.
fn alternate_charges(env: &mut Env<'_>) {
    let per_charge = |var: &str| -> pob_mods::Tag {
        serde_json::from_value(serde_json::json!({ "type": "Multiplier", "var": var }))
            .expect("a valid tag")
    };
    let (brutal, affliction) = {
        let q = Q::player(env);
        let brutal =
            q.flag("UseEnduranceCharges") && q.flag("EnduranceChargesConvertToBrutalCharges");
        let affliction =
            q.flag("UseFrenzyCharges") && q.flag("FrenzyChargesConvertToAfflictionCharges");
        (
            brutal.then(|| q.sum(ModType::Base, &["PerBrutalTripleDamageChance"])),
            affliction.then(|| {
                (
                    q.sum(ModType::Base, &["PerAfflictionAilmentDamage"]),
                    q.sum(ModType::Base, &["PerAfflictionNonDamageEffect"]),
                )
            }),
        )
    };
    let db = &mut env.player.mod_db;
    if let Some(chance) = brutal {
        // PoB gives this mod no source.
        let m = Mod::new("TripleDamageChance", ModType::Base, chance)
            .with_tag(per_charge("BrutalCharge"));
        db.add_mod(m);
    }
    if let Some((damage, effect)) = affliction {
        let tag = per_charge("AfflictionCharge");
        db.add_mod(
            Mod::new("Damage", ModType::More, damage)
                .with_source("Affliction Charges")
                .with_keyword_flags(KeywordFlags::Ailment)
                .with_tag(tag.clone()),
        );
        for name in [
            "EnemyChillEffect",
            "EnemyShockEffect",
            "EnemyFreezeEffect",
            "EnemyScorchEffect",
            "EnemyBrittleEffect",
            "EnemySapEffect",
        ] {
            let m = Mod::new(name, ModType::More, effect)
                .with_source("Affliction Charges")
                .with_tag(tag.clone());
            db.add_mod(m);
        }
    }
}

/// A `Condition` tag.
fn condition_tag(var: &str) -> pob_mods::Tag {
    pob_mods::Tag::Condition { actor: None, var: Some(Var::new(var)), var_list: None, neg: false }
}

/// The strongest chill, shock, scorch, brittle and sap on the enemy (from the config tab and
/// guaranteed sources), capped at their maximum, and the enemy mods they give.
///
/// PoB checks `enemy value > 0 or modDB:Sum(...)`; a sum is a number, which Lua counts as true
/// even when it is 0, so every ailment is applied unless the enemy is immune (see
/// docs/upstream-quirks.md, Q47).
fn enemy_ailments(env: &mut Env<'_>, guaranteed_bonechill: bool) {
    // Bonechill makes chill raise cold damage taken: from a supported skill that always chills,
    // or when the enemy is chilled by the config tab.
    let bonechill = env.player.truthy("HasBonechill")
        && (guaranteed_bonechill || Q::enemy(env).sum(ModType::Base, &["ChillVal"]) > 0.0);
    for ailment in &ENEMY_AILMENTS {
        let name = ailment.name;
        let blocked = {
            let enemy = Q::enemy(env);
            let avoid =
                [&format!("Avoid{name}") as &str, "AvoidAilments", "AvoidElementalAilments"];
            enemy.flag(&format!("Condition:Already{}", ailment.condition))
                || enemy.flag_any(&[&format!("{name}Immune"), "ElementalAilmentImmune"])
                || enemy.sum(ModType::Base, &avoid) >= 100.0
        };
        if blocked {
            continue;
        }
        let (base_name, override_name, minimum_name) =
            (format!("{name}Base"), format!("{name}Override"), format!("{name}Minimum"));
        let mut player_mods: Vec<Mod> = Vec::new();
        let mut enemy_mods: Vec<Mod> = Vec::new();
        let (current, maximum, stacked_current) = {
            let player = Q::player(env);
            let enemy = Q::enemy(env);
            let skill = env.main_skill.as_ref();
            let rows = player.q().tabulate(
                Some(ModType::Base),
                None,
                &names(&[&base_name, &override_name, &minimum_name]),
            );
            let (mut strongest, mut minimum) = (0.0_f64, 0.0);
            for row in rows {
                let m = row.m;
                let mut effect = m.value.as_number().unwrap_or(0.0);
                let scales = m.name.as_str() == base_name || m.name.as_str() == minimum_name;
                if m.name.as_str() == override_name {
                    let mut flag = Mod::new(
                        ModName::new(&format!("Condition:{}", ailment.condition)),
                        ModType::Flag,
                        true,
                    );
                    flag.source = m.source.clone();
                    enemy_mods.push(flag);
                }
                let effect_name = format!("Enemy{name}Effect");
                if scales {
                    // The main skill's ailment effect counts when it inflicts the ailment
                    // with hits and a node checks the highest damage; otherwise the general
                    // one. Scorch, sap and brittle have no guaranteed sources from hits.
                    let from_skill = skill.filter(|s| {
                        !matches!(name, "Scorch" | "Sap" | "Brittle")
                            && s.flags.contains(SkillFlag::Hit)
                            && player.flag("ChecksHighestDamage")
                            && !crate::offence::skill_flag(env, s, &format!("Cannot{name}"))
                    });
                    effect *= match from_skill {
                        Some(s) => crate::offence::skill_modv(env, s, &effect_name),
                        None => player.modv(&[&effect_name]),
                    };
                }
                effect *= enemy.modv(&[&format!("Self{name}Effect")]);
                if scales {
                    let mut copy = Mod::new(ModName::new(&override_name), ModType::Base, effect)
                        .with_flags(m.flags)
                        .with_keyword_flags(m.keyword_flags);
                    copy.source = m.source.clone();
                    copy.tags = m.tags.clone();
                    player_mods.push(copy);
                    if m.name.as_str() == minimum_name {
                        minimum += effect;
                    }
                }
                strongest = strongest.max(effect).max(minimum);
            }
            let max_name = format!("{name}Max");
            let maximum = player.override_number(&max_name).unwrap_or_else(|| {
                // The highest maximum among the active skills.
                env.active_skills
                    .iter()
                    .map(|s| ailment.max + crate::offence::skill_base_sum(env, s, &max_name))
                    .fold(0.0, f64::max)
            });
            let scale = 10f64.powi(ailment.precision);
            let value = strongest.max(enemy.sum(ModType::Base, &[&format!("{name}Val")]));
            let current = (value.min(maximum) * scale).floor() / scale;
            // Stacking shock and scorch.
            let stacks_max = |n: &str| {
                let max_name = format!("{n}StacksMax");
                player
                    .override_number(&max_name)
                    .unwrap_or_else(|| player.sum(ModType::Base, &[&max_name]))
            };
            let stacked = match name {
                "Shock" if player.flag("ShockCanStack") => Some(stacks_max("Shock")),
                "Scorch" if player.flag("ScorchCanStack") => Some(stacks_max("Scorch")),
                _ => None,
            };
            let stacked_current = stacked.map(|limit| {
                let stacks = enemy.sum(ModType::Base, &[&format!("Multiplier:{name}Stacks")]);
                current * stacks.min(limit)
            });
            enemy_mods.extend(enemy_ailment_mods(&player, name, current, stacked, bonechill));
            (current, maximum, stacked_current)
        };
        env.player.set(&format!("Maximum{name}"), maximum);
        env.player.set(&format!("Current{name}"), stacked_current.unwrap_or(current));
        for m in player_mods {
            env.player.mod_db.add_mod(m);
        }
        for m in enemy_mods {
            env.enemy.mod_db.add_mod(m);
        }
        // Keeps the ailment from applying twice (for minions).
        let already = Mod::new(
            ModName::new(&format!("Condition:Already{}", ailment.condition)),
            ModType::Flag,
            true,
        )
        .with_tag(condition_tag(ailment.condition));
        env.enemy.mod_db.add_mod(already);
    }
    // The chill and shock effect multipliers follow the current values.
    for name in ["Chill", "Shock"] {
        let Some(current) = env.player.get(&format!("Current{name}")) else { continue };
        let multiplier_name = format!("Multiplier:{name}Effect");
        let multiplier = Q::enemy(env).sum(ModType::Base, &[&multiplier_name]);
        if multiplier < current {
            let m = Mod::new(ModName::new(&multiplier_name), ModType::Base, current - multiplier)
                .with_source("");
            env.enemy.mod_db.add_mod(m);
        }
    }
}

/// The enemy mods a non-damaging ailment gives at a value. `stack_limit` is set for stacking
/// shock and scorch.
fn enemy_ailment_mods(
    player: &Q<'_>,
    name: &str,
    num: f64,
    stack_limit: Option<f64>,
    bonechill: bool,
) -> Vec<Mod> {
    let new = |stat: &str, ty: ModType, value: f64, source: &str, cond: &str| {
        Mod::new(ModName::new(stat), ty, value).with_source(source).with_tag(condition_tag(cond))
    };
    // A `Multiplier` tag on the stack count, up to the limit.
    let stacks_tag = |var: &str, limit: f64| -> pob_mods::Tag {
        serde_json::from_value(
            serde_json::json!({ "type": "Multiplier", "var": var, "limit": limit }),
        )
        .expect("a valid tag")
    };
    match name {
        "Chill" => {
            let mut mods = vec![new("ActionSpeed", ModType::Inc, -num, "Chill", "Chilled")];
            if player.flag("ChillEffectIncDamageTaken") {
                mods.push(new("DamageTaken", ModType::Inc, num, "Ahuana's Bite", "Chilled"));
            } else if player.flag("ChillEffectIncColdDamageTaken") {
                mods.push(new("ColdDamageTaken", ModType::Inc, num, "Chilled by Hits", "Chilled"));
            } else if player.flag("ChillingAreaIncColdDamageTaken") {
                mods.push(new("ColdDamageTaken", ModType::Inc, num, "Chilling Area", "Chilled"));
            } else if bonechill {
                mods.push(new("ColdDamageTaken", ModType::Inc, num, "Bonechill", "Chilled"));
            }
            if player.flag("ChillEffectLessDamageDealt") {
                mods.push(new("Damage", ModType::More, -num / 2.0, "Shaper of Winter", "Chilled"));
            }
            mods
        }
        "Shock" => {
            let m = new("DamageTaken", ModType::Inc, num, "Shock", "Shocked");
            vec![match stack_limit {
                Some(limit) => m.with_tag(stacks_tag("ShockStacks", limit)),
                None => m,
            }]
        }
        "Scorch" => {
            let m = new("ElementalResist", ModType::Base, -num, "Scorch", "Scorched");
            vec![match stack_limit {
                Some(limit) => m.with_tag(stacks_tag("ScorchStacks", limit)),
                None => m,
            }]
        }
        "Brittle" => vec![new("SelfCritChance", ModType::Base, num, "Brittle", "Brittle")],
        _ => vec![new("Damage", ModType::More, -num, "Sap", "Sapped")],
    }
}

/// The impale stacks on the enemy: the player's maximum when the config tab leaves it blank,
/// and at most the maximum when it is set higher.
fn impale_stacks(env: &mut Env<'_>) {
    let player = Q::player(env);
    let max = player.sum(ModType::Base, &["ImpaleStacksMax"])
        * (1.0 + player.sum(ModType::Base, &["ImpaleAdditionalDurationChance"]) / 100.0);
    let enemy = Q::enemy(env);
    let name = names(&["Multiplier:ImpaleStacks"]);
    let has = enemy.q().has_mod(ModType::Base, None, &name);
    let over = has && enemy.sum(ModType::Base, &["Multiplier:ImpaleStacks"]) > max;
    let combat = pob_mods::Tag::Condition {
        actor: None,
        var: Some(Var::new("Combat")),
        var_list: None,
        neg: false,
    };
    let m = Mod::new(ModName::new("Multiplier:ImpaleStacks"), ModType::Base, max)
        .with_source("Config")
        .with_tag(combat);
    if !has {
        env.enemy.mod_db.add_mod(m);
    } else if over {
        replace_mod(&mut env.enemy, m);
    }
}

/// Breach rings: increased damage of an element also applies to that element's auras.
fn damage_to_aura_effect(env: &mut Env<'_>) {
    for element in ["Lightning", "Fire", "Cold", "Chaos", "Physical"] {
        let new_mods: Vec<Mod> = {
            let q = Q::player(env);
            if !q.flag(&format!("{element}DamageAppliesTo{element}AuraEffect")) {
                continue;
            }
            // PoB writes `Sum(...) or 100`, but a sum is never nil, so without an `Improved...`
            // mod nothing converts (see docs/upstream-quirks.md, Q33).
            let improved = format!("Improved{element}DamageAppliesTo{element}AuraEffect");
            let multiplier = q.sum(ModType::Base, &[&improved]) / 100.0;
            let limit = q.max(&format!("{element}DamageAppliesTo{element}AuraEffectLimit"));
            let keyword = KeywordFlags::from_name(element).unwrap_or(KeywordFlags::empty());
            let mut total = 0.0;
            let mut out = Vec::new();
            let damage = ModName::new(&format!("{element}Damage"));
            let cfg = ModCfg::default();
            for row in q.q().tabulate(Some(ModType::Inc), Some(&cfg), &[damage]) {
                let ModValue::Number(value) = row.m.value else { continue };
                let mut converted = (value * multiplier).floor();
                if let Some(limit) = limit
                    && converted > 0.0
                {
                    let remaining = limit - total;
                    if remaining <= 0.0 {
                        converted = 0.0;
                    } else {
                        converted = converted.min(remaining);
                        total += converted;
                    }
                }
                if converted != 0.0 {
                    out.push(converted_mod(row.m, "AuraEffect", converted, keyword, multiplier));
                }
            }
            out
        };
        env.player.mod_db.add_list(new_mods);
    }
}

/// A copy of `from` under a new name and value, keeping its type, source and flags, with the
/// given keyword flags and PoB's `calcLib.getConvertedModTags(mod, multiplier, true)` tags.
fn converted_mod(from: &Mod, name: &str, value: f64, keyword: KeywordFlags, mult: f64) -> Mod {
    let mut m = Mod::new(ModName::new(name), from.ty.unwrap_or(ModType::Inc), value)
        .with_flags(from.flags)
        .with_keyword_flags(keyword);
    m.source = from.source.clone();
    m.tags = converted_tags(&from.tags, mult, true);
    m
}

/// The enemy's `ChillEffect` and `ShockEffect` multipliers raised to the current chill and
/// shock, for mods that count them.
fn chill_and_shock_multipliers(env: &mut Env<'_>) {
    for (ailment, mult) in
        [("Chill", "Multiplier:ChillEffect"), ("Shock", "Multiplier:ShockEffect")]
    {
        let Some(current) = env.player.get(&format!("Current{ailment}")) else { continue };
        let have = Q::enemy(env).sum(ModType::Base, &[mult]);
        if have < current {
            add(&mut env.enemy, mult, ModType::Base, current - have, "");
        }
    }
}

/// Exposures: of each element's exposures on the enemy, the lowest applies (made stronger by
/// "extra exposure" and exposure effect), at least the exposure minimum. Elemental
/// Equilibrium (from 3.16 trees) stops an exposure of an element the enemy was hit by.
fn exposures(env: &mut Env<'_>) {
    let old_tree =
        env.tree_version.split('_').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    let (major, minor) =
        (old_tree.first().copied().unwrap_or(0), old_tree.get(1).copied().unwrap_or(0));
    for element in ["Fire", "Cold", "Lightning"] {
        let mut player_mods = Vec::new();
        let mut enemy_mods = Vec::new();
        {
            let player = Q::player(env);
            let enemy = Q::enemy(env);
            let applies = (major <= 3 && minor <= 15)
                || !player.flag("ElementalEquilibrium")
                || !enemy.flag(&format!("Condition:HitBy{element}Damage"));
            if !applies {
                continue;
            }
            let rows = enemy.q().tabulate(
                Some(ModType::Base),
                None,
                &names(&[&format!("{element}Exposure")]),
            );
            let mut lowest: Option<(f64, ModSource)> = None;
            for row in rows {
                let Some(v) = row.value.as_number() else { continue };
                if lowest.as_ref().is_none_or(|(min, _)| v < *min) {
                    lowest = Some((v, row.m.source.clone()));
                }
            }
            let Some((mut value, source)) = lowest else { continue };
            let extra = player.q().tabulate(
                Some(ModType::Base),
                None,
                &names(&["ExtraExposure", &format!("Extra{element}Exposure")]),
            );
            for row in extra {
                value += row.value.as_number().unwrap_or(0.0);
            }
            let inc =
                player.sum(ModType::Inc, &["ExposureEffect", &format!("{element}ExposureEffect")]);
            if inc != 0.0 {
                value *= 1.0 + inc / 100.0;
            }
            if let Some(min) = player.override_number("ExposureMin") {
                value = value.min(min);
            }
            let flag = |n: &str| Mod::new(n, ModType::Flag, true).with_source("");
            enemy_mods.push(flag(&format!("Condition:Has{element}Exposure")));
            let mut resist = Mod::new(format!("{element}Resist").as_str(), ModType::Base, value);
            resist.source = source;
            enemy_mods.push(resist);
            player_mods.push(flag("Condition:AppliedExposureRecently"));
        }
        env.enemy.mod_db.add_list(enemy_mods);
        env.player.mod_db.add_list(player_mods);
    }
}

/// Consecrated Ground on the enemy raises its damage taken, made stronger by the player's
/// consecrated ground effect.
fn consecrated_ground_on_enemy(env: &mut Env<'_>) {
    let value = {
        let enemy = Q::enemy(env);
        if !enemy.flag("Condition:OnConsecratedGround") {
            return;
        }
        let effect = 1.0 + Q::player(env).sum(ModType::Inc, &["ConsecratedGroundEffect"]) / 100.0;
        (enemy.sum(ModType::Inc, &["DamageTakenConsecratedGround"]) * effect).floor()
    };
    add(&mut env.enemy, "DamageTaken", ModType::Inc, value, "Consecrated Ground");
}

/// Heralds and auras affecting the player, each skill name once: `Multiplier:Herald` with the
/// `AffectedByHerald` condition, and `Multiplier:AuraAffectingSelf` for auras that reach the
/// player.
fn heralds_and_auras(env: &mut Env<'_>) {
    let mut heralds: BTreeSet<String> = BTreeSet::new();
    let mut auras: BTreeSet<String> = BTreeSet::new();
    for skill in &env.active_skills {
        let name = skill.cfg.skill_name.clone().unwrap_or_default();
        let types = |t: SkillType| skill.skill_types.contains(t);
        let cannot_affect_self = !matches!(
            skill.skill_data.get(&Key::AuraCannotAffectSelf),
            None | Some(pob_mods::DataValue::Bool(false))
        );
        if types(SkillType::Herald) && !heralds.contains(&name) {
            heralds.insert(name);
        } else if types(SkillType::Aura)
            && !types(SkillType::AuraAffectsEnemies)
            && !cannot_affect_self
            && !auras.contains(&name)
        {
            auras.insert(name);
        }
    }
    let db = &mut env.player.mod_db;
    let mut add = |key: &str, n: usize| {
        let entry = db.multipliers.entry(Var::new(key)).or_insert(0.0);
        *entry += n as f64;
    };
    if !heralds.is_empty() {
        add("Herald", heralds.len());
    }
    if !auras.is_empty() {
        add("AuraAffectingSelf", auras.len());
    }
    if !heralds.is_empty() {
        env.player.cond("AffectedByHerald", true);
    }
}

/// Lightning Mastery: increased and reduced maximum mana also applies to shock effect.
fn mana_to_shock_effect(env: &mut Env<'_>) {
    let new_mods: Vec<Mod> = {
        let q = Q::player(env);
        if !q.flag("ManaAppliesToShockEffect") {
            return;
        }
        let multiplier = q.max("ImprovedManaAppliesToShockEffect").unwrap_or(100.0) / 100.0;
        let rows = q.q().tabulate(Some(ModType::Inc), None, &names(&["Mana"]));
        rows.into_iter()
            .filter_map(|row| {
                let value = row.value.as_number()?;
                let mut m =
                    Mod::new("EnemyShockEffect", ModType::Inc, (value * multiplier).floor())
                        .with_flags(row.m.flags)
                        .with_keyword_flags(row.m.keyword_flags);
                m.source = row.m.source.clone();
                m.tags = converted_tags(&row.m.tags, multiplier, false);
                Some(m)
            })
            .collect()
    };
    env.player.mod_db.add_list(new_mods);
}

/// Rigwald's Hunt: increased and reduced minion life also applies to the player.
fn minion_life_to_player(env: &mut Env<'_>) {
    let new_mods: Vec<Mod> = {
        let q = Q::player(env);
        if !q.flag("MinionLifeAppliesToPlayer") {
            return;
        }
        let multiplier = q.max("ImprovedMinionLifeAppliesToPlayer").unwrap_or(100.0) / 100.0;
        let mut out = Vec::new();
        for value in q.q().list(None, &[ModName::new("MinionModifier")]) {
            let ModValue::List(list) = value else { continue };
            let ListValue::Mod(payload) = *list else { continue };
            let inner = &payload.inner;
            if inner.name.as_str() != "Life" || inner.ty != Some(ModType::Inc) {
                continue;
            }
            let Some(v) = inner.value.as_number() else { continue };
            let life = (v * multiplier).floor();
            out.push(converted_mod(inner, "Life", life, inner.keyword_flags, multiplier));
        }
        out
    };
    env.player.mod_db.add_list(new_mods);
}

/// PoB's `data.weaponTypeInfo`: whether a weapon type is one-handed and melee, and the name
/// used in its `Using<name>` condition.
fn weapon_info(ty: &str) -> Option<(bool, bool, &'static str)> {
    Some(match ty {
        "None" => (true, true, "None"),
        "Bow" => (false, false, "Bow"),
        "Claw" => (true, true, "Claw"),
        "Dagger" => (true, true, "Dagger"),
        "Staff" => (false, true, "Staff"),
        "Wand" => (true, false, "Wand"),
        "One Handed Axe" => (true, true, "Axe"),
        "One Handed Mace" | "Sceptre" => (true, true, "Mace"),
        "One Handed Sword" => (true, true, "Sword"),
        "Two Handed Axe" => (false, true, "Axe"),
        "Two Handed Mace" => (false, true, "Mace"),
        "Two Handed Sword" => (false, true, "Sword"),
        "Thrusting One Handed Sword" => (true, true, "Sword"),
        "Fishing Rod" => (false, true, "Fishing"),
        _ => return None,
    })
}

/// PoB's `weaponTypeInfo[type].label`, for the types that have one.
fn weapon_label(ty: &str) -> Option<&'static str> {
    match ty {
        "Sceptre" => Some("Sceptre"),
        "Thrusting One Handed Sword" => Some("One Handed Sword"),
        _ => None,
    }
}

/// PoB's `doActorAttribsConditions` for the player, which ends with `doActorLifeMana`.
fn attributes_and_conditions(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    weapon_conditions(env);
    if env.mode_combat {
        combat_conditions(env);
        // The player gets the life shrines now and the rest later; a minion gets them all now.
        let minion = env.parent.is_some();
        shrines(env, if minion { ShrineStage::All } else { ShrineStage::Life });
    }
    if env.mode_effective {
        exposure_conditions(env);
    }

    if Q::player(env).flag("Omniscience") {
        omniscience(env);
    } else {
        // Twice, because attributes can depend on how they compare ("while Strength is higher
        // than Dexterity").
        for _ in 0..2 {
            let values = {
                let q = Q::player(env);
                ["Str", "Dex", "Int"].map(|stat| round(q.val(stat)).max(0.0))
            };
            for (stat, value) in ["Str", "Dex", "Int"].iter().zip(values) {
                env.player.set(stat, value);
            }
            attribute_conditions(&mut env.player);
        }
    }
    let p = &env.player;
    let (s, d, i) = (p.out("Str"), p.out("Dex"), p.out("Int"));
    env.player.set("TotalAttr", s + d + i);
    let devotion = Q::player(env).sum(ModType::Base, &["Devotion"]);
    env.player.set("Devotion", devotion);
    attribute_bonuses(env, tables, [s, d, i]);
    life_and_mana(&mut env.player, &env.enemy, tables);
}

/// "Counts as all one-handed melee weapons" (Varunastra): the weapon counts as an axe, sword,
/// dagger, mace and claw. Records which of those it added (PoB's `AddedUsing<type>` on the
/// weapon data).
fn counts_as_all_1h(player: &mut Actor, weapon: &mut crate::active_skill::WeaponData) {
    let has = |player: &Actor, c: &str| player.mod_db.conditions.get(&Var::new(c)) == Some(&true);
    for ty in ["Axe", "Sword", "Dagger", "Mace", "Claw"] {
        let cond = format!("Using{ty}");
        // Varunastra is a sword, so it always counts as one it added.
        let added = (ty == "Sword"
            && weapon.name.as_deref().is_some_and(|n| n.contains("Varunastra")))
            || !has(player, &cond);
        weapon.added_using.insert(ty.to_string(), added);
        player.cond(&cond, true);
    }
    // GGG said one Varunastra counts as wielding two different weapon types.
    player.cond("WieldingDifferentWeaponTypes", true);
}

/// The weapon and gear conditions of PoB's `doActorAttribsConditions`.
fn weapon_conditions(env: &mut Env<'_>) {
    let items = &env.gear.items;
    let weapons = &mut env.weapons;
    let player = &mut env.player;
    let has_item = |slot: &str| items.contains_key(slot);
    let shield = items.get("Weapon 2").is_some_and(|i| i.item_type.as_deref() == Some("Shield"));
    if shield || env.gear.aegis_mods.is_some() {
        player.cond("UsingShield", true);
    } else if !has_item("Weapon 2") {
        player.cond("OffHandIsEmpty", true);
    }
    match weapons.weapon_data1.ty.clone().as_deref() {
        Some("None") => {
            player.cond("Unarmed", true);
            if !has_item("Weapon 2") && !has_item("Gloves") {
                player.cond("Unencumbered", true);
            }
        }
        Some(ty) => {
            if let Some((one_hand, melee, flag)) = weapon_info(ty) {
                player.cond(&format!("Using{flag}"), true);
                if weapons.weapon_data1.counts_as_all_1h {
                    counts_as_all_1h(player, &mut weapons.weapon_data1);
                }
                if melee {
                    player.cond("UsingMeleeWeapon", true);
                }
                let hands = if one_hand { "UsingOneHandedWeapon" } else { "UsingTwoHandedWeapon" };
                player.cond(hands, true);
            }
        }
        None => {}
    }
    for slot in ["Helmet", "Body Armour", "Gloves", "Boots"] {
        if has_item(slot) {
            player.cond(&format!("Using{slot}"), true);
        }
    }
    // Grafts: "Using<last word of the base name>".
    for slot in ["Graft 1", "Graft 2"] {
        if let Some(word) = items
            .get(slot)
            .and_then(|i| i.base_name.as_deref())
            .and_then(|b| b.split_once(char::is_whitespace).map(|(_, rest)| rest))
            .and_then(|rest| rest.split_whitespace().next())
        {
            player.cond(&format!("Using{word}"), true);
        }
    }
    if let Some(ty) = weapons.weapon_data2.ty.clone()
        && let Some((one_hand, melee, flag)) = weapon_info(&ty)
    {
        player.cond(&format!("Using{flag}"), true);
        if weapons.weapon_data2.counts_as_all_1h {
            counts_as_all_1h(player, &mut weapons.weapon_data2);
        }
        if melee {
            player.cond("UsingMeleeWeapon", true);
        }
        player.cond(if one_hand { "UsingOneHandedWeapon" } else { "UsingTwoHandedWeapon" }, true);
    }
    let (w1, w2) = (&weapons.weapon_data1, &weapons.weapon_data2);
    if let (Some(t1), Some(t2)) = (w1.ty.as_deref(), w2.ty.as_deref()) {
        player.cond("DualWielding", true);
        let both =
            |kind: &str| (t1 == kind || w1.counts_as_all_1h) && (t2 == kind || w2.counts_as_all_1h);
        if both("Claw") {
            player.cond("DualWieldingClaws", true);
        }
        if both("Dagger") {
            player.cond("DualWieldingDaggers", true);
        }
        // Thrusting one-handed swords count as one-handed swords.
        let kind = |w: &crate::active_skill::WeaponData, t: &str| -> String {
            if t == "One Handed Sword" && w.sub_type.as_deref() == Some("Thrusting") {
                return "One Handed Sword".into();
            }
            weapon_label(t).map(str::to_string).or_else(|| w.sub_type.clone()).unwrap_or(t.into())
        };
        if kind(w1, t1) != kind(w2, t2) {
            let one_hand = |t: &str| weapon_info(t).is_some_and(|i| i.0);
            if one_hand(t1) && one_hand(t2) {
                player.cond("WieldingDifferentWeaponTypes", true);
            }
        }
    }
}

/// Conditions from what the main skill is (an attack, a totem, ...) and the ailments the
/// player can inflict.
fn combat_conditions(env: &mut Env<'_>) {
    let Some(skill) = env.main_skill.as_ref() else { return };
    let f = |n: SkillFlag| skill.flags.contains(n);
    let t = |n: SkillType| skill.skill_types.contains(n);
    let triggered = match skill.skill_data.get(&Key::Triggered) {
        None | Some(pob_mods::DataValue::Bool(false)) => false,
        Some(_) => true,
    };
    let mut set: Vec<&str> = Vec::new();
    if !triggered && !f(SkillFlag::Trap) && !f(SkillFlag::Mine) && !f(SkillFlag::Totem) {
        if f(SkillFlag::Attack) {
            set.push("AttackedRecently");
        } else if f(SkillFlag::Spell) {
            set.push("CastSpellRecently");
        }
        if t(SkillType::Movement) {
            set.push("UsedMovementSkillRecently");
        }
        if f(SkillFlag::Minion) && !f(SkillFlag::PermanentMinion) {
            set.push("UsedMinionSkillRecently");
        }
        if t(SkillType::Vaal) {
            set.push("UsedVaalSkillRecently");
        }
        if t(SkillType::Channel) {
            set.push("Channelling");
        }
    }
    if f(SkillFlag::Hit) && !f(SkillFlag::Trap) && !f(SkillFlag::Mine) && !f(SkillFlag::Totem) {
        set.push("HitRecently");
        if f(SkillFlag::Spell) {
            set.push("HitSpellRecently");
        }
    }
    if f(SkillFlag::Totem) {
        set.extend(["HaveTotem", "SummonedTotemRecently"]);
        if f(SkillFlag::Hit) {
            set.push("TotemsHitRecently");
            if f(SkillFlag::Spell) {
                set.push("TotemsSpellHitRecently");
            }
        }
    }
    if f(SkillFlag::Mine) {
        set.push("DetonatedMinesRecently");
    }
    if f(SkillFlag::Trap) {
        set.push("TriggeredTrapsRecently");
    }
    {
        let q = Q::player(env);
        let never_crit = q.q().flag(Some(&skill.cfg), &[ModName::new("NeverCrit")]);
        let alt = q.flag("CritAlwaysAltAilments") && !never_crit;
        let chance = |n: &str| q.sum(ModType::Base, &[n]) > 0.0;
        if chance("EnemyScorchChance") || alt || q.flag("IgniteCanScorch") {
            set.push("CanInflictScorch");
        }
        if chance("EnemyBrittleChance") || alt {
            set.push("CanInflictBrittle");
        }
        if chance("EnemySapChance") || alt {
            set.push("CanInflictSap");
        }
    }
    for c in set {
        env.player.cond(c, true);
    }
}

/// A shrine mod: name, type, value before the buff effect, whether it is rounded down after
/// scaling, and its mod flags.
type ShrineMod = (&'static str, ModType, f64, bool, ModFlags);

const NO: ModFlags = ModFlags::empty();

/// Shrine buffs, in PoB's order. Most values scale with the shrine buff effect and round
/// down; the replenishing shrines' don't round, and a few don't scale at all (added in
/// [`shrines`]).
const SHRINES: &[(&str, &[ShrineMod])] = &[
    (
        "Acceleration",
        &[
            ("ActionSpeed", ModType::Inc, 50.0, true, NO),
            ("ProjectileSpeed", ModType::Inc, 80.0, true, NO),
        ],
    ),
    (
        "Brutal",
        &[
            ("Damage", ModType::Inc, 50.0, true, NO),
            ("EnemyStunDuration", ModType::Inc, 30.0, true, NO),
        ],
    ),
    ("Diamond", &[]),
    ("Divine", &[]),
    (
        "Echoing",
        &[
            ("Speed", ModType::More, 100.0, true, ModFlags::Attack),
            ("Speed", ModType::More, 100.0, true, ModFlags::Cast),
            ("RepeatCount", ModType::Base, 1.0, true, NO),
        ],
    ),
    ("Gloom", &[("NonChaosDamageGainAsChaos", ModType::Base, 10.0, true, NO)]),
    ("GreaterFreezing", &[("PhysicalDamageGainAsCold", ModType::Base, 30.0, true, NO)]),
    ("GreaterShocking", &[("PhysicalDamageGainAsLightning", ModType::Base, 30.0, true, NO)]),
    ("GreaterSkeletal", &[("PhysicalDamageGainAsChaos", ModType::Base, 30.0, true, NO)]),
    (
        "Impenetrable",
        &[
            ("Armour", ModType::Inc, 100.0, true, NO),
            ("Evasion", ModType::Inc, 100.0, true, NO),
            ("EnergyShield", ModType::Inc, 100.0, true, NO),
        ],
    ),
    (
        "Massive",
        &[("Life", ModType::Inc, 40.0, true, NO), ("AreaOfEffect", ModType::Inc, 40.0, true, NO)],
    ),
    (
        "Replenishing",
        &[
            ("ManaRegen", ModType::Inc, 200.0, false, NO),
            ("LifeRegenPercent", ModType::Base, 6.7, false, NO),
        ],
    ),
    (
        "Resistance",
        &[
            ("ElementalResist", ModType::Base, 50.0, true, NO),
            ("ElementalResistMax", ModType::Base, 10.0, true, NO),
            ("ChaosResistMax", ModType::Base, 10.0, true, NO),
        ],
    ),
    (
        "Resonating",
        &[
            ("PowerChargesMax", ModType::Base, 1.0, true, NO),
            ("FrenzyChargesMax", ModType::Base, 1.0, true, NO),
            ("EnduranceChargesMax", ModType::Base, 1.0, true, NO),
        ],
    ),
    (
        "LesserAcceleration",
        &[
            ("ActionSpeed", ModType::Inc, 10.0, true, NO),
            ("ProjectileSpeed", ModType::Inc, 30.0, true, NO),
        ],
    ),
    (
        "LesserBrutal",
        &[
            ("Damage", ModType::Inc, 20.0, true, NO),
            ("EnemyStunDuration", ModType::Inc, 20.0, true, NO),
        ],
    ),
    (
        "LesserImpenetrable",
        &[
            ("Armour", ModType::Inc, 50.0, true, NO),
            ("Evasion", ModType::Inc, 50.0, true, NO),
            ("EnergyShield", ModType::Inc, 50.0, true, NO),
        ],
    ),
    (
        "LesserMassive",
        &[("Life", ModType::Inc, 20.0, true, NO), ("AreaOfEffect", ModType::Inc, 20.0, true, NO)],
    ),
    (
        "LesserReplenishing",
        &[
            ("ManaRegen", ModType::Inc, 100.0, false, NO),
            ("LifeRegenPercent", ModType::Base, 3.3, false, NO),
        ],
    ),
    (
        "LesserResistance",
        &[
            ("ElementalResist", ModType::Base, 25.0, true, NO),
            ("ElementalResistMax", ModType::Base, 2.0, true, NO),
            ("ChaosResistMax", ModType::Base, 2.0, true, NO),
        ],
    ),
    ("BloodShrineOfRats", &[("ElementalDamageGainAsChaos", ModType::Base, 30.0, true, NO)]),
    ("BloodShrineOfLocusts", &[("DotMultiplier", ModType::Base, 30.0, true, NO)]),
    (
        "BloodShrineOfToads",
        &[("BloodShrineExplodingToadTriggerChance", ModType::Base, 25.0, true, NO)],
    ),
    (
        "BloodShrineOfCrows",
        &[
            ("ChaosResist", ModType::Base, 50.0, true, NO),
            ("ElementalDamageFromHitsTakenAsChaos", ModType::Base, 10.0, true, NO),
            ("PhysicalDamageFromHitsTakenAsChaos", ModType::Base, 10.0, true, NO),
        ],
    ),
    ("BloodShrineOfBats", &[("EnemyCurseLimit", ModType::Base, 1.0, true, NO)]),
];

/// The flag that turns a shrine on (`AccelerationShrine`, `BloodShrineOfRats`).
fn shrine_flag(name: &str) -> String {
    if name.starts_with("BloodShrine") { name.to_string() } else { format!("{name}Shrine") }
}

/// The source PoB gives a shrine's mods: "Acceleration Shrine", "Blood Shrine of Rats".
fn shrine_source(flag: &str) -> String {
    let mut out = String::new();
    for (i, c) in flag.char_indices() {
        if i > 0 && c.is_ascii_uppercase() {
            out.push(' ');
        }
        out.push(c);
    }
    out.replace(" Of ", " of ")
}

/// Which shrines [`shrines`] adds (PoB's `stage` argument).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShrineStage {
    /// The Massive Shrines, which add life: before the life pool is calculated.
    Life,
    /// The other shrines, after life reservation (their effect can depend on it).
    Rest,
    /// Every shrine at once, for a minion.
    All,
}

/// The shrines that add life, applied in [`ShrineStage::Life`].
fn is_life_shrine(name: &str) -> bool {
    matches!(name, "Massive" | "LesserMassive")
}

/// PoB's `doActorShrineBuffs` for the player, for one stage.
fn shrines(env: &mut Env<'_>, stage: ShrineStage) {
    let (effect, active) = {
        let q = Q::player(env);
        let effect = 1.0 + q.sum(ModType::Inc, &["BuffEffectOnSelf", "ShrineBuffEffect"]) / 100.0;
        let active: Vec<&str> = SHRINES
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| match stage {
                ShrineStage::Life => is_life_shrine(name),
                ShrineStage::Rest => !is_life_shrine(name),
                ShrineStage::All => true,
            })
            .filter(|name| q.flag(&shrine_flag(name)))
            // The lesser Acceleration Shrine does nothing next to the greater one.
            .filter(|name| *name != "LesserAcceleration" || !q.flag("AccelerationShrine"))
            .collect();
        // PoB adds the life shrines first (`sort_by_key` is stable: the rest keep their order).
        let mut active = active;
        active.sort_by_key(|name| !is_life_shrine(name));
        (effect, active)
    };
    let p = &mut env.player;
    for name in active {
        let source = shrine_source(&shrine_flag(name));
        let mods = SHRINES.iter().find(|(n, _)| *n == name).map_or(&[][..], |(_, m)| *m);
        for (stat, ty, value, floor, flags) in mods {
            let scaled = value * effect;
            new_mod(p, stat, *ty, if *floor { scaled.floor() } else { scaled }, &source, *flags);
        }
        // The mods that don't scale with the shrine buff effect.
        match name {
            "Brutal" | "LesserBrutal" => {
                add(p, "EnemyKnockbackChance", ModType::Inc, 100.0, &source);
            }
            "Diamond" => add(p, "CritChance", ModType::Override, 100.0, &source),
            "Divine" => add(p, "DamageTaken", ModType::More, -100.0, &source),
            "BloodShrineOfBats" => {
                let grant = SkillGrant {
                    skill_id: Some("Enfeeble".into()),
                    level: Some(1),
                    triggered: false,
                    no_supports: false,
                    trigger_chance: None,
                    value: None,
                    applies_to_granted_skills: false,
                    apply_to_player: false,
                    item_requirement: None,
                    source: None,
                };
                let value = ModValue::List(Box::new(ListValue::Skill(grant)));
                let m = Mod::new(ModName::new("ExtraCurse"), ModType::List, value);
                p.mod_db.add_mod(m.with_source(&source));
            }
            _ => {}
        }
    }
}

/// Whether the main skill or the player can apply each exposure.
fn exposure_conditions(env: &mut Env<'_>) {
    let Some(skill) = env.main_skill.as_ref() else { return };
    let mut set = Vec::new();
    {
        let q = Q::player(env);
        for element in ["Fire", "Cold", "Lightning"] {
            let name = ModName::new(&format!("{element}ExposureChance"));
            let on_skill = ModQuery::new(&skill.mods).with_actor(&q.actor).sum(
                ModType::Base,
                Some(&skill.cfg),
                &[name],
            );
            if on_skill > 0.0 || q.q().sum(ModType::Base, None, &[name]) > 0.0 {
                set.push(format!("CanApply{element}Exposure"));
            }
        }
    }
    for c in set {
        env.player.cond(&c, true);
    }
}

/// The attribute comparison conditions and `LowestAttribute`, from the Str/Dex/Int outputs.
fn attribute_conditions(p: &mut Actor) {
    let (s, d, i) = (p.out("Str"), p.out("Dex"), p.out("Int"));
    let mut sorted = [s, d, i];
    sorted.sort_by(f64::total_cmp);
    p.set("LowestAttribute", sorted[0]);
    p.cond("TwoHighestAttributesEqual", sorted[1] == sorted[2]);
    p.cond("DexHigherThanInt", d > i);
    p.cond("StrHigherThanInt", s > i);
    p.cond("IntHigherThanDex", i > d);
    p.cond("StrHigherThanDex", s > d);
    p.cond("IntHigherThanStr", i > s);
    p.cond("DexHigherThanStr", d > s);
    p.cond("StrHighestAttribute", s >= d && s >= i);
    p.cond("IntHighestAttribute", i >= s && i >= d);
    p.cond("DexHighestAttribute", d >= s && d >= i);
    p.cond("IntSingleHighestAttribute", i > s && i > d);
    p.cond("DexSingleHighestAttribute", d > s && d > i);
}

/// PoB's `calculateOmniscience`: attributes stay at the class's base values, and what they
/// would gain becomes Omniscience instead.
fn omniscience(env: &mut Env<'_>) {
    let base = env.class_base;
    let stats = ["Str", "Dex", "Int"];
    for pass in 1..=2 {
        if pass != 1 {
            for (k, stat) in stats.iter().enumerate() {
                let (value, b, inc, more) = {
                    let q = Q::player(env);
                    let value = round(q.val(stat)).min(base[k]);
                    let sum = |ty| q.sum(ty, &[stat]);
                    (value, sum(ModType::Base), sum(ModType::Inc), sum(ModType::More))
                };
                let p = &mut env.player;
                p.set(stat, value);
                let source = format!("{stat} conversion Omniscience");
                add(p, "Omni", ModType::Base, b - base[k], &source);
                add(p, "Omni", ModType::Inc, inc, "Omniscience");
                add(p, "Omni", ModType::More, more, "Omniscience");
            }
        }
        if pass != 2 {
            // Mods to two or three attributes would count more than once: take them back out.
            let reduction = {
                let q = Q::player(env);
                [ModType::Base, ModType::Inc, ModType::More].map(|ty| {
                    let sum = |n: &str| q.sum(ty, &[n]);
                    sum("StrDex") + sum("StrInt") + sum("DexInt") + 2.0 * sum("All")
                })
            };
            let src = "Reduction from Double/Triple Dipped attributes to Omniscience";
            let p = &mut env.player;
            add(p, "Omni", ModType::Base, -reduction[0], src);
            add(p, "Omni", ModType::Inc, -reduction[1], src);
            add(p, "Omni", ModType::More, -reduction[2], src);
        }
        for (k, stat) in stats.iter().enumerate() {
            env.player.set(stat, base[k]);
        }
        let omni = round(Q::player(env).val("Omni")).max(0.0);
        env.player.set("Omni", omni);
        attribute_conditions(&mut env.player);
    }
}

/// Life and melee damage from Strength, accuracy and evasion from Dexterity, mana and energy
/// shield from Intelligence.
fn attribute_bonuses(env: &mut Env<'_>, tables: &BTreeMap<String, Value>, [s, d, i]: [f64; 3]) {
    let q = Q::player(env);
    if q.flag("NoAttributeBonuses") {
        return;
    }
    let mut mods: Vec<(&str, ModType, f64, &str, ModFlags)> = Vec::new();
    let mut str_dmg_bonus = None;
    if !q.flag("NoStrengthAttributeBonuses") {
        if !q.flag("NoStrBonusToLife") {
            mods.push(("Life", ModType::Base, (s / 2.0).floor(), "Strength", NO));
        }
        let ratio = q.sum(ModType::Base, &["StrDmgBonusRatioOverride"]);
        let melee_str = s + q.sum(ModType::Base, &["DexIntToMeleeBonus"]);
        let bonus =
            if ratio > 0.0 { (melee_str * ratio).floor() } else { (melee_str / 5.0).floor() };
        str_dmg_bonus = Some(bonus);
        mods.push(("PhysicalDamage", ModType::Inc, bonus, "Strength", ModFlags::Melee));
    }
    if !q.flag("NoDexterityAttributeBonuses") {
        let per_dex = q
            .override_number("DexAccBonusOverride")
            .unwrap_or_else(|| misc(tables, "AccuracyPerDexBase"));
        mods.push(("Accuracy", ModType::Base, d * per_dex, "Dexterity", NO));
        if !q.flag("NoDexBonusToEvasion") {
            mods.push(("Evasion", ModType::Inc, (d / 5.0).floor(), "Dexterity", NO));
        }
    }
    if !q.flag("NoIntelligenceAttributeBonuses") {
        if !q.flag("NoIntBonusToMana") {
            mods.push(("Mana", ModType::Base, (i / 2.0).floor(), "Intelligence", NO));
        }
        if !q.flag("NoIntBonusToES") {
            mods.push(("EnergyShield", ModType::Inc, (i / 10.0).floor(), "Intelligence", NO));
        }
    }
    // `q` borrows the player's database; it has to go before the mods can be added.
    drop(q);
    if let Some(bonus) = str_dmg_bonus {
        env.player.str_dmg_bonus = bonus;
    }
    for (name, ty, value, source, flags) in mods {
        new_mod(&mut env.player, name, ty, value, source, flags);
    }
}

/// PoB's `doActorLifeMana`: maximum life and mana.
pub fn life_and_mana(player: &mut Actor, enemy: &Actor, tables: &BTreeMap<String, Value>) {
    let q = Q::new(player, enemy);
    let low = q.sum(ModType::Base, &["LowLifePercentage"]);
    let full = q.sum(ModType::Base, &["FullLifePercentage"]);
    let ci = q.flag("ChaosInoculation");
    let life = if ci {
        1.0
    } else {
        let base = q.sum(ModType::Base, &["Life"]);
        let inc = q.sum(ModType::Inc, &["Life"]);
        let more = q.more("Life");
        let conv = q.sum(ModType::Base, &["LifeConvertToEnergyShield"]);
        q.override_number("Life").unwrap_or_else(|| {
            round(base * (1.0 + inc / 100.0) * more * (1.0 - conv / 100.0)).max(1.0)
        })
    };
    let mana_conv = q.sum(ModType::Base, &["ManaConvertToArmour"]);
    let mana = round(q.val("Mana") * (1.0 - mana_conv / 100.0));
    drop(q);

    let low = if low > 0.0 { low } else { misc(tables, "LowPoolThreshold") };
    player.set("LowLifePercentage", 100.0 * low);
    player.set("FullLifePercentage", 100.0 * if full > 0.0 { full } else { 1.0 });
    // PoB's `Flag` gives nil rather than false, so the output is set only when true.
    if ci {
        player.set_bool("ChaosInoculation", true);
        player.cond("FullLife", true);
    }
    player.set("Life", life);
    player.set("Mana", mana);
    player.set("LowestOfMaximumLifeAndMaximumMana", life.min(mana));
    player.set("MaximumLifeManaDifference", (life - mana).abs());
}

/// What skills reserve from each pool (PoB's `actor.reserved_<pool>Base` / `Percent`, and
/// `uncancellable_<pool>Reservation`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Reserved {
    pub life_base: f64,
    pub life_percent: f64,
    pub life_uncancellable: f64,
    pub mana_base: f64,
    pub mana_percent: f64,
    pub mana_uncancellable: f64,
}

/// PoB's `doActorLifeManaReservation`: reserved and unreserved life and mana, the `LowLife` and
/// `LowMana` conditions, and with `grant_auras`, the auras granted from reserved life or mana.
pub fn life_mana_reservation(
    actor: &mut Actor,
    enemy: &Actor,
    reserved: &Reserved,
    grant_auras: bool,
    tables: &BTreeMap<String, Value>,
) {
    let pools = [
        ("Life", reserved.life_base, reserved.life_percent, reserved.life_uncancellable),
        ("Mana", reserved.mana_base, reserved.mana_percent, reserved.mana_uncancellable),
    ];
    for (pool, base, percent, uncancellable) in pools {
        let max = actor.out(pool);
        let (low_perc, aura_mods) = {
            let q = Q::new(actor, enemy);
            let auras = if grant_auras {
                q.q().list(None, &[ModName::new(&format!("GrantReserved{pool}AsAura"))])
            } else {
                Vec::new()
            };
            (q.sum(ModType::Base, &[&format!("Low{pool}Percentage")]), auras)
        };
        let mut reserved = 0.0;
        if max > 0.0 {
            reserved = base + (max * percent / 100.0).ceil();
            actor.set(&format!("{pool}Reserved"), reserved.min(max));
            actor.set(&format!("{pool}ReservedPercent"), (reserved / max * 100.0).min(100.0));
            actor.set(&format!("{pool}Unreserved"), max - reserved);
            actor.set(&format!("{pool}UnreservedPercent"), (max - reserved) / max * 100.0);
            // PoB takes the smaller of the reservation and 0, so this is never above 0.
            actor.set(&format!("{pool}UncancellableReservation"), uncancellable.min(0.0));
            actor.set(&format!("{pool}CancellableReservation"), 100.0 - uncancellable);
            let threshold =
                if low_perc > 0.0 { low_perc } else { misc(tables, "LowPoolThreshold") };
            if (max - reserved) / max <= threshold {
                actor.cond(&format!("Low{pool}"), true);
            }
        }
        for value in aura_mods {
            let ModValue::List(list) = value else { continue };
            let ListValue::Mod(mut payload) = *list else { continue };
            if let Some(v) = payload.inner.value.as_number() {
                payload.inner.value = ModValue::Number((v * reserved.min(max)).floor());
            }
            let aura = pob_mods::ModPayload {
                only_allies: false,
                from_allies: false,
                minion_type: None,
                inner: payload.inner,
            };
            let value = ModValue::List(Box::new(ListValue::Mod(aura)));
            actor.mod_db.add_mod(Mod::new(ModName::new("ExtraAura"), ModType::List, value));
        }
    }
}

/// PoB's `doActorCharges`: charge limits, durations and counts, and the multipliers that count
/// them. `is_player` gives the player its inspiration charges.
pub fn charges(actor: &mut Actor, enemy: &Actor, party: &crate::party::Party, is_player: bool) {
    // `max(x, 0)` for a sum.
    fn at_least_zero(x: f64) -> f64 {
        x.max(0.0)
    }
    // The source of the first mod with this name (PoB's `modDB.mods[name][1].source`).
    fn first_source(actor: &Actor, name: &str) -> ModSource {
        let mods = actor.mod_db.mods_named(ModName::new(name));
        mods.first().map(|m| m.source.clone()).unwrap_or_default()
    }
    // Maximum frenzy and endurance charges can be set to another maximum, and PoB does that
    // part way through, so the queries are in steps around the replacements.
    let power_max = {
        let q = Q::new(actor, enemy);
        let max = q.override_number("PowerChargesMax");
        max.unwrap_or_else(|| at_least_zero(q.sum(ModType::Base, &["PowerChargesMax"])))
    };
    let (frenzy_is_power, endurance_is_frenzy) = {
        let q = Q::new(actor, enemy);
        (
            q.flag("MaximumFrenzyChargesIsMaximumPowerCharges"),
            q.flag("MaximumEnduranceChargesIsMaximumFrenzyCharges"),
        )
    };
    if frenzy_is_power {
        let mut m = Mod::new(ModName::new("FrenzyChargesMax"), ModType::Override, power_max);
        m.source = first_source(actor, "MaximumFrenzyChargesIsMaximumPowerCharges");
        replace_mod(actor, m);
    }
    let frenzy_max = {
        let q = Q::new(actor, enemy);
        q.override_number("FrenzyChargesMax").unwrap_or_else(|| {
            let base = q.sum(ModType::Base, &["FrenzyChargesMax"]);
            at_least_zero(if frenzy_is_power { power_max } else { base })
        })
    };
    if endurance_is_frenzy {
        let mut m = Mod::new(ModName::new("EnduranceChargesMax"), ModType::Override, frenzy_max);
        m.source = first_source(actor, "MaximumEnduranceChargesIsMaximumFrenzyCharges");
        replace_mod(actor, m);
    }

    let mut out: Vec<(&str, f64)> = Vec::new();
    {
        let q = Q::new(actor, enemy);
        let sum = |n: &str| q.sum(ModType::Base, &[n]);
        let flag = |n: &str| q.flag(n);
        let ovr = |n: &str| q.override_number(n);
        // PoB's `calcLib.mod(modDB, nil, name, "ChargeDuration")`.
        let duration = |n: &str| {
            let list = [n, "ChargeDuration"];
            let more = q.q().more(None, &names(&list));
            (sum("ChargeDuration") * (1.0 + q.sum(ModType::Inc, &list) / 100.0) * more).floor()
        };

        let power_min = at_least_zero(sum("PowerChargesMin"));
        let power_duration = duration("PowerChargesDuration");
        let frenzy_min = at_least_zero(sum("FrenzyChargesMin"));
        let frenzy_duration = duration("FrenzyChargesDuration");
        let endurance_min = at_least_zero(sum("EnduranceChargesMin"));
        // A party member's "maximum endurance charges equal to yours" gives theirs.
        let party_max = party
            .out("EnduranceChargesMax")
            .filter(|_| party.flag("PartyMemberMaximumEnduranceChargesEqualToYours"));
        let endurance_max = ovr("EnduranceChargesMax").unwrap_or_else(|| {
            at_least_zero(party_max.unwrap_or_else(|| {
                if endurance_is_frenzy { frenzy_max } else { sum("EnduranceChargesMax") }
            }))
        });
        let endurance_duration = duration("EnduranceChargesDuration");
        let siphoning_max = at_least_zero(sum("SiphoningChargesMax"));
        let challenger_max = at_least_zero(sum("ChallengerChargesMax"));
        let blitz_max = at_least_zero(sum("BlitzChargesMax"));
        let inspiration_max = at_least_zero(sum("InspirationChargesMax"));
        let crab_max = at_least_zero(sum("CrabBarriersMax"));
        let pick = |cond: bool, a: f64, b: f64| if cond { a } else { b };
        let brutal_min = if flag("MinimumEnduranceChargesEqualsMinimumBrutalCharges") {
            let all = flag("MinimumEnduranceChargesIsMaximumEnduranceCharges");
            at_least_zero(pick(all, endurance_max, endurance_min))
        } else {
            0.0
        };
        let brutal_max =
            pick(flag("MaximumEnduranceChargesEqualsMaximumBrutalCharges"), endurance_max, 0.0)
                .max(0.0);
        let brine_max = at_least_zero(endurance_max);
        let absorption_min = if flag("MinimumPowerChargesEqualsMinimumAbsorptionCharges") {
            let all = flag("MinimumPowerChargesIsMaximumPowerCharges");
            at_least_zero(pick(all, power_max, power_min))
        } else {
            0.0
        };
        let absorption_max =
            pick(flag("MaximumPowerChargesEqualsMaximumAbsorptionCharges"), power_max, 0.0)
                .max(0.0);
        let affliction_min = if flag("MinimumFrenzyChargesEqualsMinimumAfflictionCharges") {
            let all = flag("MinimumFrenzyChargesIsMaximumFrenzyCharges");
            at_least_zero(pick(all, frenzy_max, frenzy_min))
        } else {
            0.0
        };
        let affliction_max =
            pick(flag("MaximumFrenzyChargesEqualsMaximumAfflictionCharges"), frenzy_max, 0.0)
                .max(0.0);
        let blood_max = at_least_zero(sum("BloodChargesMax"));
        let spirit_max = at_least_zero(sum("SpiritChargesMax"));
        let infusions_max = sum("SpiritInfusionsMax")
            + if flag("Condition:CanGainSpiritInfusion") { 10.0 } else { 0.0 };

        // The minimums can be raised to the maximums.
        let frenzy_min =
            pick(flag("MinimumFrenzyChargesIsMaximumFrenzyCharges"), frenzy_max, frenzy_min);
        let endurance_min = pick(
            flag("MinimumEnduranceChargesIsMaximumEnduranceCharges"),
            endurance_max,
            endurance_min,
        );
        let power_min =
            pick(flag("MinimumPowerChargesIsMaximumPowerCharges"), power_max, power_min);

        // Current charges: what the config tab says to use, else none.
        let used = |use_flag: &str, name: &str, max: f64| {
            if flag(use_flag) { ovr(name).unwrap_or(max) } else { 0.0 }
        };
        let mut power = used("UsePowerCharges", "PowerCharges", power_max);
        let mut absorption = 0.0;
        if flag("PowerChargesConvertToAbsorptionCharges") {
            absorption = power.max(absorption_max.min(absorption_min));
            power = 0.0;
        } else {
            power = power.max(power_max.min(power_min));
        }
        let removable_power = (power - power_min).max(0.0);
        let mut frenzy = used("UseFrenzyCharges", "FrenzyCharges", frenzy_max);
        let mut affliction = 0.0;
        if flag("FrenzyChargesConvertToAfflictionCharges") {
            affliction = frenzy.max(affliction_max.min(affliction_min));
            frenzy = 0.0;
        } else {
            frenzy = frenzy.max(frenzy_max.min(frenzy_min));
        }
        let removable_frenzy = (frenzy - frenzy_min).max(0.0);
        let mut endurance = used("UseEnduranceCharges", "EnduranceCharges", endurance_max);
        // Brine charges have their own config setting, and none with Brutal charges.
        let brine = if flag("UseBrineCharges")
            && flag("CanGainBrineCharges")
            && !flag("EnduranceChargesConvertToBrutalCharges")
        {
            ovr("BrineCharges").unwrap_or(brine_max)
        } else {
            0.0
        };
        let mut brutal = 0.0;
        if flag("EnduranceChargesConvertToBrutalCharges") {
            brutal = endurance.max(brutal_max.min(brutal_min));
            endurance = 0.0;
        } else {
            endurance = endurance.max(endurance_max.min(endurance_min));
        }
        let removable_endurance = (endurance - endurance_min).max(0.0);
        let siphoning = used("UseSiphoningCharges", "SiphoningCharges", siphoning_max);
        let challenger = used("UseChallengerCharges", "ChallengerCharges", challenger_max);
        let blitz = used("UseBlitzCharges", "BlitzCharges", blitz_max);
        let inspiration =
            if is_player { ovr("InspirationCharges").unwrap_or(inspiration_max) } else { 0.0 };
        let ghost_shrouds = used("UseGhostShrouds", "GhostShrouds", 3.0);
        let blood = ovr("BloodCharges").unwrap_or(blood_max).min(blood_max);
        let spirit = ovr("SpiritCharges").unwrap_or(0.0).min(spirit_max);
        // PoB reads the override `SpiritInfusion`, without the plural.
        let infusions = ovr("SpiritInfusion").unwrap_or(0.0).min(infusions_max);
        let crab = ovr("CrabBarriers").unwrap_or(crab_max).min(crab_max);
        if flag("HaveMaximumPowerCharges") {
            power = power_max;
        }
        if flag("HaveMaximumFrenzyCharges") {
            frenzy = frenzy_max;
        }
        if flag("HaveMaximumEnduranceCharges") {
            endurance = endurance_max;
        }
        let total = power + frenzy + endurance;
        let removable_total = removable_endurance + removable_frenzy + removable_power;

        out.extend([
            ("PowerChargesMin", power_min),
            ("PowerChargesMax", power_max),
            ("PowerChargesDuration", power_duration),
            ("FrenzyChargesMin", frenzy_min),
            ("FrenzyChargesMax", frenzy_max),
            ("FrenzyChargesDuration", frenzy_duration),
            ("EnduranceChargesMin", endurance_min),
            ("EnduranceChargesMax", endurance_max),
            ("EnduranceChargesDuration", endurance_duration),
            ("SiphoningChargesMax", siphoning_max),
            ("ChallengerChargesMax", challenger_max),
            ("BlitzChargesMax", blitz_max),
            ("InspirationChargesMax", inspiration_max),
            ("CrabBarriersMax", crab_max),
            ("BrutalChargesMin", brutal_min),
            ("BrutalChargesMax", brutal_max),
            ("BrineChargesMax", brine_max),
            ("AbsorptionChargesMin", absorption_min),
            ("AbsorptionChargesMax", absorption_max),
            ("AfflictionChargesMin", affliction_min),
            ("AfflictionChargesMax", affliction_max),
            ("BloodChargesMax", blood_max),
            ("SpiritChargesMax", spirit_max),
            ("SpiritInfusionsMax", infusions_max),
            ("PowerCharges", power),
            ("FrenzyCharges", frenzy),
            ("EnduranceCharges", endurance),
            ("SiphoningCharges", siphoning),
            ("ChallengerCharges", challenger),
            ("BlitzCharges", blitz),
            ("InspirationCharges", inspiration),
            ("GhostShrouds", ghost_shrouds),
            ("BrutalCharges", brutal),
            ("BrineCharges", brine),
            ("AbsorptionCharges", absorption),
            ("AfflictionCharges", affliction),
            ("BloodCharges", blood),
            ("SpiritCharges", spirit),
            ("SpiritInfusions", infusions),
            ("CrabBarriers", crab),
            ("RemovablePowerCharges", removable_power),
            ("RemovableFrenzyCharges", removable_frenzy),
            ("RemovableEnduranceCharges", removable_endurance),
            ("TotalCharges", total),
            ("RemovableTotalCharges", removable_total),
        ]);
    }
    for (name, value) in &out {
        actor.set(name, *value);
    }
    let multipliers = [
        ("PowerCharge", "PowerCharges"),
        ("PowerChargeMax", "PowerChargesMax"),
        ("RemovablePowerCharge", "RemovablePowerCharges"),
        ("FrenzyCharge", "FrenzyCharges"),
        ("RemovableFrenzyCharge", "RemovableFrenzyCharges"),
        ("EnduranceCharge", "EnduranceCharges"),
        ("RemovableEnduranceCharge", "RemovableEnduranceCharges"),
        ("TotalCharges", "TotalCharges"),
        ("RemovableTotalCharges", "RemovableTotalCharges"),
        ("SiphoningCharge", "SiphoningCharges"),
        ("ChallengerCharge", "ChallengerCharges"),
        ("BlitzCharge", "BlitzCharges"),
        ("InspirationCharge", "InspirationCharges"),
        ("GhostShroud", "GhostShrouds"),
        ("CrabBarrier", "CrabBarriers"),
        ("BrutalCharge", "BrutalCharges"),
        ("BrineCharge", "BrineCharges"),
        ("AbsorptionCharge", "AbsorptionCharges"),
        ("AfflictionCharge", "AfflictionCharges"),
        ("BloodCharge", "BloodCharges"),
        ("SpiritCharge", "SpiritCharges"),
        ("SpiritInfusion", "SpiritInfusions"),
    ];
    for (var, output) in multipliers {
        let value = actor.out(output);
        actor.mod_db.multipliers.insert(var.into(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag_mod(name: &str) -> Mod {
        Mod::new(ModName::new(name), ModType::Flag, ModValue::Bool(true))
    }

    /// The aura effect the Breach ring conversion adds for 20% increased lightning damage.
    fn converted_aura_effect(improved: Option<f64>) -> f64 {
        let mut env = Env::default();
        let db = &mut env.player.mod_db;
        db.add_mod(flag_mod("LightningDamageAppliesToLightningAuraEffect"));
        db.add_mod(Mod::new(ModName::new("LightningDamage"), ModType::Inc, 20.0));
        if let Some(v) = improved {
            let name = "ImprovedLightningDamageAppliesToLightningAuraEffect";
            db.add_mod(Mod::new(ModName::new(name), ModType::Base, v));
        }
        damage_to_aura_effect(&mut env);
        let q = Q::player(&env);
        // The converted mod carries the Lightning keyword, so only lightning skills see it.
        let cfg = ModCfg { keyword_flags: KeywordFlags::Lightning, ..ModCfg::default() };
        q.q().sum(ModType::Inc, Some(&cfg), &[ModName::new("AuraEffect")])
    }

    /// PoB's `Sum(...) or 100` never falls back to 100, so nothing converts without the
    /// `Improved...` mod (see docs/upstream-quirks.md, Q33).
    #[test]
    fn breach_conversion_needs_the_improved_mod() {
        assert_eq!(converted_aura_effect(None), 0.0);
        assert_eq!(converted_aura_effect(Some(50.0)), 10.0);
    }

    #[test]
    fn shrine_sources_read_like_pob() {
        assert_eq!(shrine_source(&shrine_flag("LesserAcceleration")), "Lesser Acceleration Shrine");
        assert_eq!(shrine_source(&shrine_flag("BloodShrineOfRats")), "Blood Shrine of Rats");
    }
}
