//! Setting up a calculation: a port of the start of PoB's `calcs.initEnv` and of
//! `calcs.initModDB` (`CalcSetup.lua`).
//!
//! [`init_env`] makes the player and the enemy and fills their mod databases with:
//! - the class's base attributes and the level (`Multiplier:Level`),
//! - PoB's base mods (resistance caps, charge limits, condition-driven effects; [`init_mod_db`]),
//! - level-based life, mana and accuracy, and other base values,
//! - the bandit choice and the Pantheon gods,
//! - the enemy's base accuracy,
//! - the config tab's player and enemy mods,
//! - the passive tree: the allocation counts and the allocated nodes' mods ([`crate::tree`]),
//!   and the tree's keystones for `perform` to merge;
//! - the equipped items ([`crate::items`]): their mods, conditions and counts, and the weapon
//!   data for each hand.
//!
//! Then the skills from the socket groups ([`crate::skills`]), each with its mod list; without
//! a main skill from them, the player uses Default Attack with their weapons.

use std::collections::BTreeSet;
use std::rc::Rc;

use pob_build::model::{Build, ConfigValue, LoadContext};
use pob_modparser::dsl::md;
use pob_mods::{Mod, ModDb, ModStorage, ModValue, Tag};
use pob_types::{KeywordFlags, ModFlags};
use serde_json::{Value, json};

use crate::active_skill::{
    SkillActor, SkillContext, SkillEffect, WeaponData, build_active_skill_mod_list,
    create_active_skill,
};
use crate::env::{Actor, CalcMode, Env};

/// A tag from its PoB form, e.g. `json!({ "type": "Condition", "var": "Maimed" })`.
fn tag(v: Value) -> Tag {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("bad tag {v}: {e}"))
}

/// PoB's `modDB:NewMod(name, type, value, source, [flags, [keywordFlags,]] tags...)`.
// The parameters mirror PoB's `NewMod`, so the ported calls read like the Lua.
#[allow(clippy::too_many_arguments)]
fn new_mod(
    db: &mut ModDb,
    name: &str,
    ty: &str,
    value: impl Into<ModValue>,
    source: &str,
    flags: ModFlags,
    keyword_flags: KeywordFlags,
    tags: &[Value],
) {
    let mut m: Mod =
        md(name, ty, value).with_source(source).with_flags(flags).with_keyword_flags(keyword_flags);
    for t in tags {
        m = m.with_tag(tag(t.clone()));
    }
    db.add_mod(m);
}

/// The game constants PoB reads (`data.characterConstants`, `data.misc`, monster tables).
pub struct Constants<'a> {
    character: &'a Value,
    misc: &'a Value,
    tables: &'a Value,
}

impl<'a> Constants<'a> {
    /// The constants in the game data's tables.
    pub fn new(tables: &'a std::collections::BTreeMap<String, Value>) -> Constants<'a> {
        static EMPTY: Value = Value::Null;
        Constants {
            character: tables
                .get("misc.json")
                .and_then(|m| m.get("characterConstants"))
                .unwrap_or(&EMPTY),
            misc: tables.get("data_misc.json").unwrap_or(&EMPTY),
            tables: tables.get("misc.json").unwrap_or(&EMPTY),
        }
    }

    /// `data.characterConstants[key]` (0 if missing).
    fn c(&self, key: &str) -> f64 {
        self.character.get(key).and_then(Value::as_f64).unwrap_or(0.0)
    }

    /// `data.misc[key]`.
    fn misc(&self, key: &str) -> f64 {
        self.misc.get(key).and_then(Value::as_f64).unwrap_or(0.0)
    }

    /// `data.<table>[level]` for a 1-based level table such as `monsterAccuracyTable`.
    fn level_table(&self, table: &str, level: f64) -> f64 {
        let i = (level as usize).saturating_sub(1);
        self.tables.get(table).and_then(|t| t.get(i)).and_then(Value::as_f64).unwrap_or(0.0)
    }
}

/// PoB's `calcs.initModDB`: base mods every actor (player, enemy, minion) starts with.
pub fn init_mod_db(env: &Env, db: &mut ModDb, k: &Constants<'_>) {
    let none = (ModFlags::empty(), KeywordFlags::empty());
    let mut add = |name: &str, ty: &str, value: ModValue, tags: &[Value]| {
        new_mod(db, name, ty, value, "Base", none.0, none.1, tags);
    };
    let num = ModValue::Number;
    let yes = || ModValue::Bool(true);
    let cond = |var: &str| json!({ "type": "Condition", "var": var });
    let max_res = k.c("base_maximum_all_resistances_%");
    for name in [
        "FireResistMax",
        "ColdResistMax",
        "LightningResistMax",
        "ChaosResistMax",
        "TotemFireResistMax",
        "TotemColdResistMax",
        "TotemLightningResistMax",
        "TotemChaosResistMax",
    ] {
        add(name, "BASE", num(max_res), &[]);
    }
    add("BlockChanceMax", "BASE", num(k.c("maximum_block_%")), &[]);
    add("SpellBlockChanceMax", "BASE", num(k.c("base_maximum_spell_block_%")), &[]);
    add("SpellDodgeChanceMax", "BASE", num(75.0), &[]);
    add("ChargeDuration", "BASE", num(10.0), &[]);
    add("PowerChargesMax", "BASE", num(k.c("max_power_charges")), &[]);
    add("FrenzyChargesMax", "BASE", num(k.c("max_frenzy_charges")), &[]);
    add("EnduranceChargesMax", "BASE", num(k.c("max_endurance_charges")), &[]);
    add("SiphoningChargesMax", "BASE", num(0.0), &[]);
    add("ChallengerChargesMax", "BASE", num(0.0), &[]);
    add("BlitzChargesMax", "BASE", num(0.0), &[]);
    add("InspirationChargesMax", "BASE", num(k.c("maximum_righteous_charges")), &[]);
    add("CrabBarriersMax", "BASE", num(0.0), &[]);
    add("BrutalChargesMax", "BASE", num(0.0), &[]);
    add("BrineChargesMax", "BASE", num(0.0), &[]);
    let brine = json!({ "type": "Multiplier", "var": "BrineCharge" });
    add(
        "PhysicalDamageGainAsCold",
        "BASE",
        num(k.c("physical_damage_%_to_add_as_cold_per_brine_charge")),
        std::slice::from_ref(&brine),
    );
    add(
        "PhysicalDamageGainAsLightning",
        "BASE",
        num(k.c("physical_damage_%_to_add_as_lightning_per_brine_charge")),
        &[brine],
    );
    add("AbsorptionChargesMax", "BASE", num(0.0), &[]);
    add("AfflictionChargesMax", "BASE", num(0.0), &[]);
    add("BloodChargesMax", "BASE", num(k.c("maximum_blood_scythe_charges")), &[]);
    add("MaxLifeLeechRate", "BASE", num(k.c("maximum_life_leech_rate_%_per_minute") / 60.0), &[]);
    add("MaxManaLeechRate", "BASE", num(k.c("maximum_mana_leech_rate_%_per_minute") / 60.0), &[]);
    add("ImpaleStacksMax", "BASE", num(k.c("impaled_debuff_number_of_reflected_hits")), &[]);
    add("SoulEaterMax", "BASE", num(k.c("soul_eater_maximum_stacks")), &[]);
    add("BleedStacksMax", "BASE", num(1.0), &[]);
    add("MaxEnergyShieldLeechRate", "BASE", num(10.0), &[]);
    add(
        "MaxLifeLeechInstance",
        "BASE",
        num(k.c("maximum_life_leech_amount_per_leech_%_max_life")),
        &[],
    );
    add(
        "MaxManaLeechInstance",
        "BASE",
        num(k.c("maximum_mana_leech_amount_per_leech_%_max_mana")),
        &[],
    );
    add(
        "MaxEnergyShieldLeechInstance",
        "BASE",
        num(k.c("maximum_energy_shield_leech_amount_per_leech_%_max_energy_shield")),
        &[],
    );
    add("TrapThrowingTime", "BASE", num(0.6), &[]);
    add("MineLayingTime", "BASE", num(0.3), &[]);
    add("WarcryCastTime", "BASE", num(0.8), &[]);
    add("TotemPlacementTime", "BASE", num(0.6), &[]);
    add("BallistaPlacementTime", "BASE", num(0.5), &[]);
    add("ActiveTotemLimit", "BASE", num(k.c("base_number_of_totems_allowed")), &[]);
    add("ShockStacksMax", "BASE", num(1.0), &[]);
    add("ScorchStacksMax", "BASE", num(1.0), &[]);
    add("MovementSpeed", "INC", num(-30.0), &[cond("Maimed")]);
    drop(add);
    let attack = ModFlags::Attack;
    let spell = ModFlags::Spell;
    let kw = KeywordFlags::empty();
    new_mod(db, "DamageTaken", "INC", 10.0, "Base", attack, kw, &[cond("Intimidated")]);
    new_mod(
        db,
        "DamageTaken",
        "INC",
        10.0,
        "Base",
        attack,
        kw,
        &[
            json!({ "type": "Condition", "var": "Intimidated", "neg": true }),
            cond("Party:Intimidated"),
        ],
    );
    new_mod(db, "DamageTaken", "INC", 10.0, "Base", spell, kw, &[cond("Unnerved")]);
    new_mod(
        db,
        "DamageTaken",
        "INC",
        10.0,
        "Base",
        spell,
        kw,
        &[json!({ "type": "Condition", "var": "Unnerved", "neg": true }), cond("Party:Unnerved")],
    );
    let mut add = |name: &str, ty: &str, value: ModValue, tags: &[Value]| {
        new_mod(db, name, ty, value, "Base", none.0, none.1, tags);
    };
    let debuff =
        |name: &str| json!({ "type": "GlobalEffect", "effectName": name, "effectType": "Debuff" });
    add("Damage", "MORE", num(-10.0), &[cond("Debilitated"), debuff("Debilitated")]);
    add("MovementSpeed", "MORE", num(-20.0), &[cond("Debilitated"), debuff("Debilitated")]);
    add("Damage", "MORE", num(-10.0), &[cond("MalignantMadness"), debuff("Malignant Madness")]);
    add("ActionSpeed", "INC", num(-10.0), &[cond("MalignantMadness"), debuff("Malignant Madness")]);
    add("Condition:Burning", "FLAG", yes(), &[json!({ "type": "IgnoreCond" }), cond("Ignited")]);
    add(
        "Condition:Poisoned",
        "FLAG",
        yes(),
        &[
            json!({ "type": "IgnoreCond" }),
            json!({ "type": "MultiplierThreshold", "var": "PoisonStack", "threshold": 1 }),
        ],
    );
    // Effects that are on while a condition of the same (or a similar) name is.
    for (name, var) in [
        ("Blind", "Blinded"),
        ("Chill", "Chilled"),
        ("Freeze", "Frozen"),
        ("Fortify", "Fortify"),
        ("Fortified", "Fortified"),
        ("Excommunicated", "Excommunicated"),
        ("Fanaticism", "Fanaticism"),
        ("Onslaught", "Onslaught"),
        ("UnholyMight", "UnholyMight"),
        ("ChaoticMight", "ChaoticMight"),
        ("Tailwind", "Tailwind"),
        ("Adrenaline", "Adrenaline"),
        ("AccelerationShrine", "AccelerationShrine"),
        ("BrutalShrine", "BrutalShrine"),
        ("DiamondShrine", "DiamondShrine"),
        ("DivineShrine", "DivineShrine"),
        ("EchoingShrine", "EchoingShrine"),
        ("GloomShrine", "GloomShrine"),
        ("GreaterFreezingShrine", "GreaterFreezingShrine"),
        ("GreaterShockingShrine", "GreaterShockingShrine"),
        ("GreaterSkeletalShrine", "GreaterSkeletalShrine"),
        ("ImpenetrableShrine", "ImpenetrableShrine"),
        ("MassiveShrine", "MassiveShrine"),
        ("ReplenishingShrine", "ReplenishingShrine"),
        ("ResistanceShrine", "ResistanceShrine"),
        ("ResonatingShrine", "ResonatingShrine"),
    ] {
        add(name, "FLAG", yes(), &[cond(var)]);
    }
    // A lesser shrine counts only without its greater version.
    for (lesser, greater) in [
        ("LesserAccelerationShrine", "AccelerationShrine"),
        ("LesserBrutalShrine", "BrutalShrine"),
        ("LesserImpenetrableShrine", "ImpenetrableShrine"),
        ("LesserMassiveShrine", "MassiveShrine"),
        ("LesserReplenishingShrine", "ReplenishingShrine"),
        ("LesserResistanceShrine", "ResistanceShrine"),
    ] {
        add(
            lesser,
            "FLAG",
            yes(),
            &[cond(lesser), json!({ "type": "Condition", "var": greater, "neg": true })],
        );
    }
    for name in [
        "BloodShrineOfRats",
        "BloodShrineOfLocusts",
        "BloodShrineOfToads",
        "BloodShrineOfCrows",
        "BloodShrineOfBats",
        "AlchemistsGenius",
        "LuckyHits",
        "Convergence",
    ] {
        add(name, "FLAG", yes(), &[cond(name)]);
    }
    add("PhysicalDamageReduction", "BASE", num(-15.0), &[cond("Crushed")]);
    add("CritChanceCap", "BASE", num(100.0), &[]);
    db.conditions.insert("Buffed".into(), env.mode_buffs);
    db.conditions.insert("Combat".into(), env.mode_combat);
    db.conditions.insert("Effective".into(), env.mode_effective);
}

/// The active config set's input `name`.
fn config_input<'b>(build: &'b Build, name: &str) -> Option<&'b ConfigValue> {
    build.config.sets.get(&build.config.active_config_set).and_then(|s| s.input.get(name))
}

/// Adds a Pantheon god's soul mods (PoB's `pantheon.applySoulMod`): every soul's lines are
/// parsed, and all of them take the first soul's name as their source.
fn apply_soul_mods(db: &mut ModDb, god: &Value) {
    let souls = god.get("souls").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let first = souls.first().and_then(|s| s.get("name")).and_then(Value::as_str).unwrap_or("");
    let source = format!("Pantheon:{first}");
    for soul in souls {
        for line in soul.get("mods").and_then(Value::as_array).into_iter().flatten() {
            let Some(text) = line.get("line").and_then(Value::as_str) else { continue };
            let mut stats = pob_modparser::ParseStats::default();
            if let Ok(pob_modparser::Parsed { mods: Some(mods), extra: None }) =
                pob_modparser::parse_line(text, &mut stats)
            {
                for mut m in mods {
                    m.set_source(pob_mods::ModSource::parse(&source));
                    db.add_mod(m);
                }
            }
        }
    }
}

/// Curses entered in the config tab's custom modifiers that need items of an influence ("...
/// while you have at least N Crusader items"): PoB makes granted skills of them, like curses
/// granted by items.
fn config_curses(build: &Build, ctx: &LoadContext<'_>) -> Vec<crate::skills::GrantedSkill> {
    let mut list = pob_mods::ModList::new();
    list.add_list(build.config_mods.mods.mods.iter().cloned());
    let rows = pob_mods::ModQuery::new(&list).list(None, &crate::tools::names(&["ExtraSkill"]));
    rows.into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                pob_mods::ListValue::Skill(s) => Some(s),
                _ => None,
            },
            _ => None,
        })
        .filter(|s| s.item_requirement.is_some())
        .filter_map(|s| {
            let skill_id = s.skill_id.filter(|id| ctx.skills.skills.contains_key(id))?;
            Some(crate::skills::GrantedSkill {
                skill_id,
                level: s.level.unwrap_or(1),
                no_supports: s.no_supports,
                triggered: s.triggered,
                trigger_chance: s.trigger_chance,
                source: "Config".into(),
                slot: None,
                from_item: false,
                item_requirement: s.item_requirement,
            })
        })
        .collect()
}

/// The nodes items grant (PoB's `env.grantedPassives`), which count as allocated:
/// - "Allocates <notable>" from the player's mods or the allocated nodes' (anoints, Putrid
///   Seed);
/// - an ascendancy notable named by both Forbidden Flame and Forbidden Flesh, when both are
///   for the character's class.
///
/// A name the build's tree doesn't have is looked up among the newest tree's ascendancy
/// notables, as PoB does. Such a node has no mods here unless the build's tree has its id.
fn granted_nodes(
    ctx: &LoadContext<'_>,
    db: &ModDb,
    initial_nodes: &pob_mods::ModList,
    gear: &crate::items::ItemSetup,
    spec: &pob_build::model::Spec,
    tree: &pob_build::model::TreeData,
) -> BTreeSet<u32> {
    use crate::tree::{ascendancy_by_name, notable_by_name};
    use pob_mods::{ListValue, ModQuery};
    let latest = ctx.tree(&ctx.latest_tree);
    let latest_ascendancy = |name: &str| latest.as_ref().and_then(|t| ascendancy_by_name(t, name));
    let granted = crate::tools::names(&["GrantedPassive"]);
    let passives = ModQuery::new(db)
        .list(None, &granted)
        .into_iter()
        .chain(ModQuery::new(initial_nodes).list(None, &granted));
    let mut out = BTreeSet::new();
    for value in passives {
        let ModValue::List(list) = value else { continue };
        let ListValue::Str(name) = *list else { continue };
        let id = notable_by_name(tree, &name)
            .or_else(|| ascendancy_by_name(tree, &name))
            .or_else(|| latest_ascendancy(&name));
        out.extend(id);
    }
    // PoB's `matchedName`: the first jewel naming a node records its side; a jewel of the other
    // side naming it next makes the match. Anything else starts over.
    let class = tree.raw.classes.get(spec.spec.class_id as usize).map(|c| c.name.as_str());
    let for_class = |title: &str| gear.class_restrictions.get(title).map(String::as_str) == class;
    let mut seen: Vec<(String, String, bool)> = Vec::new();
    for value in ModQuery::new(db).list(None, &crate::tools::names(&["GrantedAscendancyNode"])) {
        let ModValue::List(list) = value else { continue };
        let ListValue::AscendancyNode(node) = *list else { continue };
        match seen.iter_mut().find(|(name, _, _)| *name == node.name) {
            Some(entry) if entry.1 != node.side && !entry.2 => {
                entry.2 = true;
                let id =
                    ascendancy_by_name(tree, &node.name).or_else(|| latest_ascendancy(&node.name));
                if for_class("ForbiddenFlesh") && for_class("ForbiddenFlame") {
                    out.extend(id);
                }
            }
            Some(entry) => *entry = (node.name, node.side, false),
            None => seen.push((node.name, node.side, false)),
        }
    }
    out
}

/// The weapons the player attacks with (PoB's `weaponData1`/`weaponData2`): each hand's
/// weapon, unarmed in an empty main hand.
fn weapons(env: &Env<'_>, gear: &crate::items::ItemSetup) -> SkillActor {
    let hand = |slot: &str, index: usize| {
        let item = gear.items.get(slot)?;
        let data = item.mods.as_ref()?.weapon_data.get(index)?;
        Some(crate::items::weapon_data(data))
    };
    let flag = |name: &str| {
        pob_mods::ModQuery::new(&env.player.mod_db).flag(None, &crate::tools::names(&[name]))
    };
    let main_item = gear.items.get("Weapon 1");
    let mut weapon1 = hand("Weapon 1", 0).unwrap_or_else(|| WeaponData::unarmed(env.class_id));
    // Hide of the Vendigo: attacks with an empty main hand count as using a claw.
    if main_item.is_none() && flag("CanAttackAsClawUnarmed") {
        weapon1.as_though_using = Some(std::collections::BTreeMap::from([("Claw".into(), true)]));
    }
    let weapon2 = if weapon1.counts_as_dual_wielding {
        hand("Weapon 1", 1).unwrap_or_default()
    } else if !gear.items.contains_key("Weapon 2") {
        // Hollow Palm Technique: unarmed in both hands, without a weapon or gloves.
        let hollow_palm = env.player.mod_db.mods_named("Keystone".into()).iter().any(|m| {
            matches!(&m.value, ModValue::List(l)
                if matches!(l.as_ref(), pob_mods::ListValue::Str(s) if s == "Hollow Palm Technique"))
        });
        if main_item.is_none() && !gear.items.contains_key("Gloves") && hollow_palm {
            WeaponData::unarmed(env.class_id)
        } else {
            WeaponData::default()
        }
    } else {
        hand("Weapon 2", 1).unwrap_or_default()
    };
    let ty = |slot: &str| gear.items.get(slot).and_then(|i| i.item_type.clone());
    SkillActor {
        weapon_data1: weapon1,
        weapon_data2: weapon2,
        weapon1_type: ty("Weapon 1"),
        weapon2_type: ty("Weapon 2"),
        ..SkillActor::default()
    }
}

/// What building a player skill's mod list needs from `env`: `actor_db` is the skill's actor's
/// mods (PoB's `activeSkill.actor.modDB`), which become the parent of the skill's mods.
pub(crate) fn skill_context<'e>(
    env: &'e Env<'_>,
    actor_db: &'e ModDb,
    build: &'e Build,
    ctx: &'e LoadContext<'_>,
) -> SkillContext<'e> {
    let tables = &ctx.game.tables;
    let distance = |k: &str| match env.config_input.get(k) {
        Some(ConfigValue::Number(n)) => Some(*n),
        _ => build.config.sets.get(&build.config.active_config_set).and_then(|s| {
            match s.placeholder.get(k) {
                Some(ConfigValue::Number(n)) => Some(*n),
                _ => None,
            }
        }),
    };
    SkillContext {
        mod_db: actor_db,
        player_db: &env.player.mod_db,
        enemy_db: &env.enemy.mod_db,
        enemy_level: env.enemy_level,
        mode_buffs: env.mode_buffs,
        mode_combat: env.mode_combat,
        mode_effective: env.mode_effective,
        melee_distance: distance("meleeDistance"),
        projectile_distance: distance("projectileDistance"),
        character_level: build.level,
        shared_stat_map: &ctx.game.skill_stat_map,
        game_constants: &tables["misc.json"]["gameConstants"],
        minions: &ctx.game.monsters,
        spectres: &build.spectres,
        misc: &tables["misc.json"],
        iron_mass: env.gear.iron_mass_mods.is_some(),
        items: Some(&build.items),
        equipped: env.player.items.as_deref(),
    }
}

/// PoB's `calcs.initEnv(build, "MAIN")`: the player and enemy with their base mods, the config
/// tab's mods, the passive tree and the items (see the file comment).
///
/// `'c` covers both the build and the load context: the environment keeps both, to calculate
/// other skills later (see [`crate::skill_cache`]).
pub fn init_env<'c>(build: &'c Build, ctx: &'c LoadContext<'_>) -> Env<'c> {
    init_env_with(build, ctx, CalcMode::Main, &Rc::default(), None)
}

/// [`init_env`] for one of PoB's calculations: the main one, or the Calcs tab's (`CALCS`).
pub fn init_env_mode<'c>(build: &'c Build, ctx: &'c LoadContext<'_>, mode: CalcMode) -> Env<'c> {
    init_env_with(build, ctx, mode, &Rc::default(), None)
}

/// [`init_env_mode`] with changes to the build (PoB's `override`).
pub fn init_env_override<'c>(
    build: &'c Build,
    ctx: &'c LoadContext<'_>,
    mode: CalcMode,
    calc_override: &Rc<crate::env::CalcOverride>,
) -> Env<'c> {
    init_env_with(build, ctx, mode, calc_override, None)
}

/// [`init_env_override`], with the `ExtraJewelFunc` mods a first pass found (PoB's
/// `override.extraJewelFuncs`).
fn init_env_with<'c>(
    build: &'c Build,
    ctx: &'c LoadContext<'_>,
    mode: CalcMode,
    calc_override: &Rc<crate::env::CalcOverride>,
    extra_jewel_funcs: Option<&pob_mods::ModList>,
) -> Env<'c> {
    let tables = &ctx.game.tables;
    // PoB's mod queries read gem names from its global data; ours from this lookup.
    crate::skills::install_gem_lookup(&ctx.skills);
    let k = Constants::new(tables);
    let level = build.level;
    let enemy_level = if build.config_mods.mods.enemy_level > 0.0 {
        build.config_mods.mods.enemy_level
    } else {
        f64::from(level).min(k.misc("MaxEnemyLevel"))
    };
    // The buff mode: `MAIN` uses `EFFECTIVE` (all three on); the Calcs tab picks its own.
    let calcs_input = crate::env::CalcsInput::from_build(build);
    let buff_mode =
        if mode == CalcMode::Calcs { calcs_input.buff_mode.as_str() } else { "EFFECTIVE" };
    let (mode_buffs, mode_combat, mode_effective) = match buff_mode {
        "EFFECTIVE" => (true, true, true),
        "COMBAT" => (true, true, false),
        "BUFFED" => (true, false, false),
        _ => (false, false, false),
    };
    let active_set = build.config.sets.get(&build.config.active_config_set);
    let inputs = active_set.map(|s| s.input.clone()).unwrap_or_default();
    let placeholders = active_set.map(|s| s.placeholder.clone()).unwrap_or_default();
    let mut env = Env {
        player: Actor { mod_db: ModDb::new(), level, ..Actor::default() },
        enemy: Actor { mod_db: ModDb::new(), level: enemy_level as u32, ..Actor::default() },
        enemy_level,
        mode,
        calcs_input,
        mode_buffs,
        mode_combat,
        mode_effective,
        config_input: inputs,
        config_placeholder: placeholders,
        source: Some(crate::skill_cache::CalcSource { build, ctx }),
        // `MAIN` and `CALCS` build breakdowns, `CALCULATOR` doesn't.
        build_breakdown: mode != CalcMode::Calculator,
        calc_override: Rc::clone(calc_override),
        ..Env::default()
    };
    let mut db = ModDb::new();
    let spec = match &calc_override.spec {
        Some(changed) => Some(&changed.spec),
        None => build.tree.specs.get(build.tree.active_spec.saturating_sub(1)),
    };
    let class = spec.and_then(|s| {
        let tree = ctx.tree(&s.tree_version)?;
        tree.raw.classes.get(s.spec.class_id as usize).map(|c| (c.base_str, c.base_dex, c.base_int))
    });
    let (str_, dex, int) = class.unwrap_or((0, 0, 0));
    env.class_base = [f64::from(str_), f64::from(dex), f64::from(int)];
    let base = |db: &mut ModDb, name: &str, value: f64, tags: &[Value]| {
        new_mod(db, name, "BASE", value, "Base", ModFlags::empty(), KeywordFlags::empty(), tags);
    };
    base(&mut db, "Str", f64::from(str_), &[]);
    base(&mut db, "Dex", f64::from(dex), &[]);
    base(&mut db, "Int", f64::from(int), &[]);
    db.multipliers.insert("Level".into(), f64::from(level.clamp(1, 100)));
    init_mod_db(&env, &mut db, &k);
    let per_level = |base: f64| json!({ "type": "Multiplier", "var": "Level", "base": base });
    base(&mut db, "Life", k.c("life_per_level"), &[per_level(38.0)]);
    base(&mut db, "Mana", k.c("mana_per_level"), &[per_level(34.0)]);
    base(
        &mut db,
        "ManaRegen",
        k.misc("ManaRegenBase"),
        &[json!({ "type": "PerStat", "stat": "Mana", "div": 1 })],
    );
    base(&mut db, "Devotion", 0.0, &[]);
    base(&mut db, "Evasion", k.c("base_evasion_rating"), &[]);
    let acc = k.c("accuracy_rating_per_level");
    base(&mut db, "Accuracy", acc, &[per_level(-acc)]);
    base(&mut db, "CritMultiplier", k.c("base_critical_strike_multiplier") - 100.0, &[]);
    base(
        &mut db,
        "DotMultiplier",
        k.c("critical_ailment_dot_multiplier_+"),
        &[json!({ "type": "Condition", "var": "CriticalStrike" })],
    );
    let penalty = match config_input(build, "resistancePenalty") {
        Some(ConfigValue::Number(n)) => *n,
        _ => -60.0,
    };
    for name in ["FireResist", "ColdResist", "LightningResist", "ChaosResist"] {
        base(&mut db, name, penalty, &[]);
    }
    base(&mut db, "TotemFireResist", 40.0, &[]);
    base(&mut db, "TotemColdResist", 40.0, &[]);
    base(&mut db, "TotemLightningResist", 40.0, &[]);
    base(&mut db, "TotemChaosResist", 20.0, &[]);
    let mult = |var: &str| json!({ "type": "Multiplier", "var": var });
    let none = KeywordFlags::empty();
    new_mod(
        &mut db,
        "CritChance",
        "INC",
        k.c("critical_strike_chance_+%_per_power_charge"),
        "Base",
        ModFlags::empty(),
        none,
        &[mult("PowerCharge")],
    );
    new_mod(
        &mut db,
        "Speed",
        "INC",
        k.c("base_attack_speed_+%_per_frenzy_charge"),
        "Base",
        ModFlags::Attack,
        none,
        &[mult("FrenzyCharge")],
    );
    new_mod(
        &mut db,
        "Speed",
        "INC",
        k.c("base_cast_speed_+%_per_frenzy_charge"),
        "Base",
        ModFlags::Cast,
        none,
        &[mult("FrenzyCharge")],
    );
    new_mod(
        &mut db,
        "Damage",
        "MORE",
        k.c("object_inherent_damage_+%_final_per_frenzy_charge"),
        "Base",
        ModFlags::empty(),
        none,
        &[mult("FrenzyCharge")],
    );
    base(
        &mut db,
        "PhysicalDamageReduction",
        k.c("physical_damage_reduction_%_per_endurance_charge"),
        &[mult("EnduranceCharge")],
    );
    base(
        &mut db,
        "ElementalDamageReduction",
        k.c("elemental_damage_reduction_%_per_endurance_charge"),
        &[mult("EnduranceCharge")],
    );
    base(&mut db, "MaximumRage", k.c("maximum_rage"), &[]);
    base(&mut db, "Multiplier:GaleForce", 0.0, &[]);
    base(&mut db, "MaximumGaleForce", 10.0, &[]);
    base(&mut db, "MaximumFortification", k.c("base_max_fortification"), &[]);
    base(&mut db, "MaximumValour", 50.0, &[]);
    base(&mut db, "Multiplier:IntensityLimit", 3.0, &[]);
    let rampage = json!({ "type": "Multiplier", "var": "Rampage",
        "limit": k.c("max_rampage_stacks") / 20.0, "div": 20 });
    new_mod(
        &mut db,
        "Damage",
        "INC",
        k.c("damage_+%_per_10_rampage_stacks"),
        "Base",
        ModFlags::empty(),
        none,
        std::slice::from_ref(&rampage),
    );
    new_mod(
        &mut db,
        "MovementSpeed",
        "INC",
        k.c("movement_velocity_+%_per_10_rampage_stacks"),
        "Base",
        ModFlags::empty(),
        none,
        &[rampage],
    );
    base(&mut db, "ActiveTrapLimit", k.c("base_number_of_traps_allowed"), &[]);
    base(&mut db, "ActiveMineLimit", k.c("base_number_of_remote_mines_allowed"), &[]);
    base(&mut db, "MineThrowCount", 1.0, &[]);
    base(&mut db, "TrapThrowCount", 1.0, &[]);
    base(&mut db, "ActiveBrandLimit", 3.0, &[]);
    base(&mut db, "EnemyCurseLimit", 1.0, &[]);
    base(&mut db, "SocketedCursesHexLimitValue", 1.0, &[]);
    base(&mut db, "ProjectileCount", 1.0, &[]);
    let cond = |var: &str| json!({ "type": "Condition", "var": var });
    let not = |var: &str| json!({ "type": "Condition", "var": var, "neg": true });
    let dual_speed = k.c("dual_wield_inherent_attack_speed_+%_final");
    new_mod(
        &mut db,
        "Speed",
        "MORE",
        dual_speed,
        "Base",
        ModFlags::Attack,
        none,
        &[cond("DualWielding"), not("DoubledInherentDualWieldingSpeed")],
    );
    new_mod(
        &mut db,
        "Speed",
        "MORE",
        2.0 * dual_speed,
        "Base",
        ModFlags::Attack,
        none,
        &[cond("DualWielding"), cond("DoubledInherentDualWieldingSpeed")],
    );
    let dual_block = k.c("inherent_block_while_dual_wielding_%");
    base(
        &mut db,
        "BlockChance",
        dual_block,
        &[cond("DualWielding"), not("NoInherentBlock"), not("DoubledInherentDualWieldingBlock")],
    );
    base(
        &mut db,
        "BlockChance",
        2.0 * dual_block,
        &[cond("DualWielding"), not("NoInherentBlock"), cond("DoubledInherentDualWieldingBlock")],
    );
    new_mod(
        &mut db,
        "Damage",
        "MORE",
        200.0,
        "Base",
        ModFlags::empty(),
        KeywordFlags::Bleed,
        &[
            json!({ "type": "ActorCondition", "actor": "enemy", "var": "Moving" }),
            not("NoExtraBleedDamageToMovingEnemy"),
        ],
    );
    let flag = |db: &mut ModDb, name: &str, tags: &[Value]| {
        new_mod(db, name, "FLAG", true, "Base", ModFlags::empty(), KeywordFlags::empty(), tags);
    };
    flag(&mut db, "Condition:BloodStance", &[not("SandStance")]);
    flag(&mut db, "Condition:PrideMinEffect", &[not("PrideMaxEffect")]);
    base(
        &mut db,
        "PerBrutalTripleDamageChance",
        k.c("chance_to_deal_triple_damage_%_per_brutal_charge"),
        &[],
    );
    base(
        &mut db,
        "PerAfflictionAilmentDamage",
        k.c("ailment_damage_+%_final_per_affliction_charge"),
        &[],
    );
    base(
        &mut db,
        "PerAfflictionNonDamageEffect",
        k.c("non_damaging_ailment_effect_+%_final_per_affliction_charge"),
        &[],
    );
    base(
        &mut db,
        "PerAbsorptionElementalEnergyShieldRecoup",
        k.c("elemental_damage_taken_goes_to_energy_shield_over_4_seconds_%_per_absorption_charge"),
        &[],
    );
    base(&mut db, "TinctureLimit", 1.0, &[]);
    base(&mut db, "ManaDegenPercentTincture", 1.0, &[mult("EffectiveManaBurnStacks")]);
    base(&mut db, "LifeDegenPercentTincture", 1.0, &[mult("WeepingWoundsStacks")]);
    base(&mut db, "PresenceRadius", k.c("base_presence_radius"), &[]);

    // The bandit choice: a reward from one bandit, or a passive point for killing all three.
    let bandit_mod = |db: &mut ModDb, name: &str, ty: &str, value: f64| {
        new_mod(db, name, ty, value, "Bandit", ModFlags::empty(), KeywordFlags::empty(), &[]);
    };
    match config_input(build, "bandit") {
        Some(ConfigValue::String(b)) if b == "Alira" => {
            bandit_mod(&mut db, "ElementalResist", "BASE", 15.0);
        }
        Some(ConfigValue::String(b)) if b == "Kraityn" => {
            bandit_mod(&mut db, "MovementSpeed", "INC", 8.0);
        }
        Some(ConfigValue::String(b)) if b == "Oak" => bandit_mod(&mut db, "Life", "BASE", 40.0),
        _ => bandit_mod(&mut db, "ExtraPoints", "BASE", 1.0),
    }
    // Pantheon gods.
    for key in ["pantheonMajorGod", "pantheonMinorGod"] {
        if let Some(ConfigValue::String(god)) = config_input(build, key)
            && god != "None"
            && let Some(data) = tables.get("pantheons.json").and_then(|p| p.get(god))
        {
            apply_soul_mods(&mut db, data);
        }
    }

    // The enemy.
    let mut enemy = ModDb::new();
    init_mod_db(&env, &mut enemy, &k);
    new_mod(
        &mut enemy,
        "Accuracy",
        "BASE",
        k.level_table("monsterAccuracyTable", enemy_level),
        "Base",
        ModFlags::empty(),
        KeywordFlags::empty(),
        &[],
    );
    new_mod(
        &mut enemy,
        "Condition:AgainstDamageOverTime",
        "FLAG",
        true,
        "Base",
        ModFlags::Dot,
        KeywordFlags::empty(),
        &[json!({ "type": "ActorCondition", "actor": "player", "var": "Combat" })],
    );

    // The config tab's mods.
    db.add_list(build.config_mods.mods.mods.iter().cloned());
    enemy.add_list(build.config_mods.mods.enemy_mods.iter().cloned());
    // The party tab's members, and its mods on the enemy.
    env.party = std::rc::Rc::new(crate::party::party(build, &ctx.skills));
    env.player.party = Some(std::rc::Rc::clone(&env.party));
    enemy.add_list(env.party.enemy_mods.iter().cloned());
    // The override's conditions.
    for c in &calc_override.conditions {
        db.conditions.insert(c.as_str().into(), true);
    }
    let energy_blade = db.conditions.get(&"AffectedByEnergyBlade".into()) == Some(&true);

    // The passive tree: counts first (PoB adds them before the items), then, after the items,
    // the allocated nodes' mods.
    let tree = spec.and_then(|s| Some((s, ctx.tree(&s.tree_version)?)));
    let view =
        tree.as_ref().map(|(s, t)| crate::tree::TreeView::new(build, ctx, s, t, calc_override));
    let tree_mods = view.as_ref().map(crate::tree::plain_tree_mods);
    if let Some(t) = &tree_mods {
        // PoB adds these without a source.
        let count = |db: &mut ModDb, name: &str, n: u32| {
            if n > 0 {
                db.add_mod(Mod::new(name, pob_types::ModType::Base, f64::from(n)));
            }
        };
        count(&mut db, "Multiplier:AllocatedNotable", t.notables);
        count(&mut db, "Multiplier:AllocatedKeystone", t.keystones);
        count(&mut db, "Multiplier:AllocatedMastery", t.masteries);
        count(&mut db, "Multiplier:AllocatedMasteryType", t.mastery_types.len() as u32);
        let life = t.mastery_types.get("Life Mastery").copied().unwrap_or(0);
        count(&mut db, "Multiplier:AllocatedLifeMastery", life);
        // Tattoos per tattoo type, as multipliers.
        for (ty, n) in &t.tattoo_types {
            db.multipliers.insert(ty.as_str().into(), f64::from(*n));
        }
    }
    if let Some((_, t)) = &tree {
        env.keystones = crate::tree::keystone_map(t, tables.get("legion_keystones.json"));
    }
    // The items, merged into the player's mod database (PoB's `mergeDB`: mods, then conditions
    // and multipliers, which replace the player's).
    let initial_nodes = tree_mods
        .as_ref()
        .map(|t| crate::tree::initial_node_mods(t, &env.keystones))
        .unwrap_or_default();
    let mut gear = crate::items::equip_items(
        build,
        ctx,
        &initial_nodes,
        view.as_ref(),
        extra_jewel_funcs,
        calc_override,
        energy_blade,
    );
    db.add_list(std::mem::take(&mut gear.player_mods));
    for (k, v) in &gear.player_multipliers {
        db.multipliers.insert(k.as_str().into(), *v);
    }
    db.add_db(&gear.db);
    gear.db.mods.clear();
    // The item database keeps its conditions and multipliers: later stages read it directly.
    for (k, v) in &gear.db.conditions {
        db.conditions.insert(*k, *v);
    }
    for (k, v) in &gear.db.multipliers {
        db.multipliers.insert(*k, *v);
    }
    // The allocated nodes' mods, now with the radius jewels' effects, and the nodes items grant.
    // Skills granted by passives, items and the config tab, and explosion sources, in PoB's
    // order (`env.grantedSkills`, `env.explodeSources`).
    let mut granted_skills: Vec<crate::skills::GrantedSkill> = Vec::new();
    let mut explode_sources: Vec<String> = Vec::new();
    if let (Some(view), Some((spec, tree))) = (&view, &tree) {
        let mut granted = granted_nodes(ctx, &db, &initial_nodes, &gear, spec, tree);
        granted.retain(|id| calc_override.remove_granted != Some(*id));
        for id in &granted {
            gear.extra_radius_nodes.remove(id);
        }
        env.granted_passives.clone_from(&granted);
        let mods =
            crate::tree::tree_mods(view, &gear.radius_jewels, &gear.extra_radius_nodes, &granted);
        env.radius_jewels = Rc::new((
            std::mem::take(&mut gear.radius_jewels),
            std::mem::take(&mut gear.extra_radius_nodes),
        ));
        db.add_list(mods.mods);
        granted_skills = mods.granted_skills;
        explode_sources = mods.explode_nodes.iter().map(|id| format!("Tree:{id}")).collect();
    }
    granted_skills.extend(gear.granted_skills.iter().cloned());
    explode_sources.extend(gear.explode_sources.iter().cloned());
    granted_skills.extend(config_curses(build, ctx));
    // Passives that give jewels extra radius functions: PoB runs the whole setup again with
    // them (once).
    if extra_jewel_funcs.is_none() {
        let rows = pob_mods::ModQuery::new(&db).tabulate(
            Some(pob_types::ModType::List),
            None,
            &crate::tools::names(&["ExtraJewelFunc"]),
        );
        if !rows.is_empty() {
            let mut list = pob_mods::ModList::new();
            list.add_list(rows.into_iter().map(|r| r.m.clone()).collect::<Vec<_>>());
            return init_env_with(build, ctx, mode, calc_override, Some(&list));
        }
    }

    env.player.mod_db = db;
    env.enemy.mod_db = enemy;
    env.class_id = spec.map_or(0, |s| s.spec.class_id);
    env.tree_version = spec.map_or_else(|| ctx.latest_tree.clone(), |s| s.tree_version.clone());

    env.weapons = weapons(&env, &gear);
    env.skill_data = Some(&ctx.skills);
    env.monsters = Some(&ctx.game.monsters);
    env.shared_stat_map = Some(&ctx.game.skill_stat_map);
    env.player.items = Some(Rc::clone(&gear.items));
    env.gear = gear;
    // The skills from the socket groups: with an override, the groups the build made (see
    // `CalcOverride::base_groups`).
    env.granted_groups = match &calc_override.base_groups {
        Some(groups) => Rc::clone(groups),
        None => Rc::new(crate::env::GrantedGroups { skills: granted_skills, explode_sources }),
    };
    let groups = Rc::clone(&env.granted_groups);
    let bonus = crate::tools::misc(tables, "MatchingSocketQualityBonus");
    let setup = crate::skills::setup_skills(
        build,
        ctx,
        &mut env.player.mod_db,
        &env.gear,
        &env.weapons,
        bonus,
        &groups.skills,
        &groups.explode_sources,
        (env.mode == CalcMode::Calcs).then_some(env.calcs_input.skill_number),
        calc_override.gem.as_ref(),
        calc_override.added.as_ref(),
    );
    // Energy Blade turns the weapons into others: PoB runs the whole setup again with this
    // condition, which `equip_items` checks (once: the condition is then set).
    if setup.energy_blade && !energy_blade {
        let mut with_blade = crate::env::CalcOverride::clone(calc_override);
        with_blade.conditions.push("AffectedByEnergyBlade".into());
        return init_env_with(build, ctx, mode, &Rc::new(with_blade), extra_jewel_funcs);
    }
    env.active_skills = setup.skills;
    env.gem_requirements = setup.requirements;
    let mut main = setup.main;
    // Without a main skill from the groups, the player uses Default Attack (`Melee`) at level 1.
    if main.is_none()
        && let Some(melee) = ctx.skills.skills.get("Melee")
    {
        let effect = SkillEffect::new("Melee", melee, 1, 0.0);
        main = Some(env.active_skills.len());
        env.active_skills.push(create_active_skill(effect, &[]));
    }
    {
        // Every active skill gets its mod list. (Taken out of `env` while `sctx` borrows it.)
        let mut skills = std::mem::take(&mut env.active_skills);
        let sctx = skill_context(&env, &env.player.mod_db, build, ctx);
        for skill in &mut skills {
            build_active_skill_mod_list(&sctx, &env.weapons, skill);
        }
        env.active_skills = skills;
    }
    // The most mines out at once among the skills.
    for skill in &env.active_skills {
        if let Some(n) = skill.active_mine_count.filter(|n| *n > 0.0) {
            let key = pob_types::Var::new("ActiveMineCount");
            let old = env.enemy.mod_db.multipliers.get(&key).copied().unwrap_or(0.0);
            env.enemy.mod_db.multipliers.insert(key, old.max(n));
        }
    }
    env.main_skill = main.and_then(|i| env.active_skills.get(i).cloned());
    env.main_skill_index = main;
    env
}
