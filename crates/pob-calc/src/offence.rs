//! Offence: a port of PoB's `calcs.offence` (`CalcOffence.lua`), the damage, speed and hit
//! calculations for the main skill.
//!
//! PoB's function is about 6,000 lines, so it is ported in its own order, part by part. Ported
//! so far:
//! - the setup: skill data from `SkillData` mods, stat bonuses (Iron Grip, Iron Will,
//!   Transfiguration), and the mods that turn one stat into another (spell damage to attacks,
//!   claw mods to unarmed, light radius to accuracy, ...);
//! - repeats (Echoes), seals, random physical conversion and Momentum;
//! - skill type stats: chains, projectiles, melee weapon range, totems, area of effect, auras,
//!   reservation, curses, warcries, traps, mines, cooldowns and corpses.
//!
//! Not ported yet, marked with a TODO where it belongs: skill functions written in Lua
//! (`initialFunc`, `preSkillTypeFunc`, ...), mods that need equipped items (Energy Blade,
//! Battlemage, Spellblade) or minions, and everything from "Skill duration" on.

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_mods::{
    DataValue, ListValue, Mod, ModCfg, ModDb, ModList, ModQuery, ModStorage, ModValue, TabulateRow,
    Tag,
};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType, Var};
use serde_json::Value;

use crate::active_skill::ActiveSkill;
use crate::env::{CalcActor, Env};
use crate::tools::{Q, converted_tags, misc, names, replace_mod, round_symmetric};

/// PoB's `dmgTypeList`, in conversion order.
const DAMAGE_TYPES: [&str; 5] = ["Physical", "Lightning", "Cold", "Fire", "Chaos"];

/// Queries on a skill's mod list, with the player's mod database as its parent (PoB's
/// `skillModList`, whose parent is `actor.modDB`).
struct SkillQ<'e> {
    list: &'e ModList,
    parent: &'e ModDb,
    actor: CalcActor<'e>,
}

impl<'e> SkillQ<'e> {
    fn new(env: &'e Env<'_>, list: &'e ModList) -> SkillQ<'e> {
        SkillQ { list, parent: &env.player.mod_db, actor: CalcActor::of(&env.player, &env.enemy) }
    }

    fn q(&self) -> ModQuery<'_> {
        ModQuery::new(self.list).with_parent(self.parent).with_actor(&self.actor)
    }

    fn sum(&self, ty: ModType, cfg: Option<&ModCfg>, list: &[&str]) -> f64 {
        self.q().sum(ty, cfg, &names(list))
    }

    fn more(&self, cfg: Option<&ModCfg>, list: &[&str]) -> f64 {
        self.q().more(cfg, &names(list))
    }

    fn flag(&self, cfg: Option<&ModCfg>, name: &str) -> bool {
        self.q().flag(cfg, &names(&[name]))
    }

    fn override_number(&self, cfg: Option<&ModCfg>, name: &str) -> Option<f64> {
        self.q().override_number(cfg, &names(&[name]))
    }

    fn max(&self, cfg: Option<&ModCfg>, name: &str) -> Option<f64> {
        self.q().max(cfg, &names(&[name]))
    }

    /// PoB's `calcLib.mod(skillModList, cfg, ...)`.
    fn modv(&self, cfg: Option<&ModCfg>, list: &[&str]) -> f64 {
        (1.0 + self.sum(ModType::Inc, cfg, list) / 100.0) * self.more(cfg, list)
    }

    /// PoB's `calcLib.val(skillModList, name, cfg)`.
    fn val(&self, name: &str, cfg: Option<&ModCfg>) -> f64 {
        let base = self.sum(ModType::Base, cfg, &[name]);
        if base == 0.0 { 0.0 } else { base * self.modv(cfg, &[name]) }
    }

    fn tabulate(&self, ty: ModType, cfg: Option<&ModCfg>, name: &str) -> Vec<TabulateRow<'_>> {
        self.q().tabulate(Some(ty), cfg, &names(&[name]))
    }
}

/// A skill data value as a number (PoB's `skillData[key]`, when it holds a number).
fn data_num(data: &BTreeMap<String, DataValue>, key: &str) -> Option<f64> {
    match data.get(key) {
        Some(DataValue::Number(n)) => Some(*n),
        _ => None,
    }
}

/// Whether a skill data value is set and not `false` (Lua's truth test).
fn data_true(data: &BTreeMap<String, DataValue>, key: &str) -> bool {
    !matches!(data.get(key), None | Some(DataValue::Bool(false)))
}

/// A config tab string (PoB's `env.configInput[name]`).
fn config_str<'a>(env: &'a Env<'_>, name: &str) -> Option<&'a str> {
    match env.config_input.get(name) {
        Some(ConfigValue::String(s)) => Some(s),
        _ => None,
    }
}

/// PoB's `calcAreaMod`: increased and more area as one multiplier, rounded like the game.
pub(crate) fn area_mod(inc_area: f64, more_area: f64) -> f64 {
    let base_percent = round_symmetric(inc_area * 100.0);
    let final_percent = round_symmetric(more_area.max(0.0) * 100.0);
    let mut percent = base_percent * final_percent / 100.0;
    percent = if percent >= 0.0 { percent.floor() } else { percent.ceil() };
    percent.max(0.0) / 100.0
}

/// PoB's `calcRadius`: a radius from its base, the area multiplier and final radius mods.
pub(crate) fn radius(base: f64, area_mod: f64, radius_mod: f64) -> f64 {
    let mut percent = (100.0 * area_mod.sqrt()).floor();
    // Final radius modifiers apply after area of effect has been turned into radius.
    percent = (percent * radius_mod).floor();
    (base * percent / 100.0).floor()
}

/// PoB's `calcMoltenStrikeTertiaryRadius`: the landing distance of Molten Strike's balls, past
/// a dead zone that mods don't change.
fn molten_strike_tertiary_radius(base: f64, deadzone: f64, area_mod: f64, speed_mod: f64) -> f64 {
    let max_ignoring_speed =
        (base * base * area_mod - deadzone * deadzone * (area_mod - 1.0)).sqrt();
    ((max_ignoring_speed - deadzone) * speed_mod + deadzone).floor()
}

/// PoB's `calcSkillCooldown`: the cooldown, rounded up to server ticks unless the skill stores
/// several uses.
fn skill_cooldown(
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    data: &BTreeMap<String, DataValue>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let base = data_num(data, "cooldown").unwrap_or(0.0);
    let added = q.sum(ModType::Base, Some(cfg), &["CooldownRecovery"]);
    let cooldown = q
        .override_number(Some(cfg), "CooldownRecovery")
        .unwrap_or_else(|| (base + added) / q.modv(Some(cfg), &["CooldownRecovery"]).max(0.0));
    let stored = |key: &str| data_num(data, key).is_some_and(|n| n > 1.0);
    if stored("storedUses")
        || stored("VaalStoredUses")
        || q.sum(ModType::Base, Some(cfg), &["AdditionalCooldownUses"]) > 0.0
    {
        cooldown
    } else {
        let tick = misc(tables, "ServerTickRate");
        (cooldown * tick).ceil() / tick
    }
}

/// PoB's `calcSkillDuration`: the skill's duration, shortened by the enemy's faster debuff
/// expiry for debuffs.
fn skill_duration(
    env: &Env<'_>,
    q: &SkillQ<'_>,
    cfg: &ModCfg,
    data: &BTreeMap<String, DataValue>,
    tables: &BTreeMap<String, Value>,
) -> f64 {
    let mut list = vec!["Duration", "PrimaryDuration"];
    if data_true(data, "mineDurationAppliesToSkill") {
        list.push("MineDuration");
    }
    let duration_mod = q.modv(Some(cfg), &list).max(0.0);
    let base = data_num(data, "duration").unwrap_or(0.0)
        + q.sum(ModType::Base, Some(cfg), &["Duration", "PrimaryDuration"]);
    let mut duration = base * duration_mod;
    if data_true(data, "debuff") && env.mode_effective {
        let enemy = Q::enemy(env);
        let expire = (1.0
            + enemy.q().sum(ModType::Inc, Some(cfg), &names(&["BuffExpireFaster"])) / 100.0)
            * enemy.q().more(Some(cfg), &names(&["BuffExpireFaster"]));
        duration /= expire.max(misc(tables, "BuffExpirationSlowCap"));
    }
    duration
}

/// The config for one weapon's attacks (PoB's `weapon1Cfg`/`weapon2Cfg`): the skill's config
/// with the weapon's flags, and the `MainHandAttack`/`OffHandAttack` condition.
fn weapon_cfg(skill: &ActiveSkill<'_>, main_hand: bool) -> Option<ModCfg> {
    let flags = if main_hand { skill.weapon1_flags } else { skill.weapon2_flags };
    let attack = if main_hand { "weapon1Attack" } else { "weapon2Attack" };
    if !skill.flags.contains(attack) {
        return None;
    }
    let mut cfg = skill.cfg.clone();
    cfg.flags |= flags.unwrap_or(ModFlags::empty());
    let cond = if main_hand { "MainHandAttack" } else { "OffHandAttack" };
    cfg.skill_cond.insert(Var::new(cond), true);
    Some(cfg)
}

/// A mod for `name`, copying another mod's source and tags (PoB's
/// `NewMod(name, type, value, mod.source, flags, keywordFlags, unpack(mod))`).
fn copy_mod(
    from: &Mod,
    name: &str,
    ty: ModType,
    value: f64,
    flags: ModFlags,
    kw: KeywordFlags,
) -> Mod {
    let mut m = Mod::new(ModName::new(name), ty, value).with_flags(flags).with_keyword_flags(kw);
    m.source = from.source.clone();
    m.tags = from.tags.clone();
    m
}

/// The raw value of a tabulated mod (PoB's `value.mod.value`).
fn raw_value(row: &TabulateRow<'_>) -> f64 {
    row.m.value.as_number().unwrap_or(0.0)
}

/// PoB's `calcs.offence` for the main skill, as far as it is ported (see the file comment).
pub fn offence(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    // The skill is taken out of the environment while it is worked on, so the player's mods can
    // be read while the skill's change.
    let Some(mut skill) = env.main_skill.take() else { return };
    offence_for(env, &mut skill, tables);
    env.main_skill = Some(skill);
}

fn offence_for(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    if data_true(&skill.skill_data, "showAverage") {
        skill.flags.insert("showAverage".into());
    } else {
        skill.flags.insert("notAverage".into());
    }
    if skill.flags.contains("disable") {
        env.player.set("CombinedDPS", 0.0);
        return;
    }
    // TODO: the skill's `initialFunc` (Lua code in PoB's skill data), once skill functions are
    // ported. Default Attack has none.
    let triggered = data_true(&skill.skill_data, "triggered");
    skill.cfg.skill_cond.insert(Var::new("SkillIsTriggered"), triggered);
    if triggered {
        skill.flags.insert("triggered".into());
    }
    let focused = data_true(&skill.skill_data, "chanceToTriggerOnFocus");
    skill.cfg.skill_cond.insert(Var::new("SkillIsFocused"), focused);
    if focused {
        skill.flags.insert("focused".into());
    }

    update_skill_data(env, skill);
    stat_bonuses(env, skill, tables);
    mod_conversions(env, skill);
    repeats(env, skill);
    weapon_damage_to_spells(env, skill);
    seals(env, skill);
    random_physical(env, skill);
    momentum(env, skill);
    // TODO: the skill's `preSkillTypeFunc` (Lua code in PoB's skill data).
    skill_type_stats(env, skill, tables);
    // TODO: everything from "Skill duration" on (T6.1h–T6.1k).
}

/// `SkillData` mods set skill data values (or raise them, with `merge = "MAX"`).
fn update_skill_data(env: &Env<'_>, skill: &mut ActiveSkill<'_>) {
    let values: Vec<(String, Option<DataValue>, bool)> = {
        let q = SkillQ::new(env, &skill.mods);
        q.q()
            .list(Some(&skill.cfg), &names(&["SkillData"]))
            .into_iter()
            .filter_map(|v| match v {
                ModValue::List(l) => match *l {
                    ListValue::Data(d) => Some((d.key, d.value, d.merge.as_deref() == Some("MAX"))),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };
    for (key, value, merge_max) in values {
        if merge_max {
            let new = match value {
                Some(DataValue::Number(n)) => n,
                _ => 0.0,
            };
            let old = data_num(&skill.skill_data, &key).unwrap_or(0.0);
            skill.skill_data.insert(key, DataValue::Number(new.max(old)));
        } else {
            match value {
                Some(v) => skill.skill_data.insert(key, v),
                None => skill.skill_data.remove(&key),
            };
        }
    }
}

/// Stat bonuses that depend on the skill (Iron Grip, Iron Will, Transfiguration, Nightblade), and
/// the trap and mine limits.
fn stat_bonuses(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>, tables: &BTreeMap<String, Value>) {
    let mut new: Vec<Mod> = Vec::new();
    let (trap_limit, mine_limit) = {
        let q = SkillQ::new(env, &skill.mods);
        let str_bonus = env.player.str_dmg_bonus;
        let strength = |name: &str, flags: ModFlags| {
            Mod::new(ModName::new(name), ModType::Inc, str_bonus)
                .with_source("Strength")
                .with_flags(flags)
        };
        if q.flag(None, "IronGrip") {
            new.push(strength("PhysicalDamage", ModFlags::Attack | ModFlags::Projectile));
        }
        if q.flag(None, "IronWill") {
            new.push(strength("Damage", ModFlags::Spell));
        }
        let transfiguration = misc(tables, "Transfiguration");
        for (flag, from, source, flags) in [
            ("TransfigurationOfBody", "Life", "Transfiguration of Body", ModFlags::Attack),
            ("TransfigurationOfMind", "Mana", "Transfiguration of Mind", ModFlags::empty()),
            ("TransfigurationOfSoul", "EnergyShield", "Transfiguration of Soul", ModFlags::Spell),
        ] {
            if q.flag(None, flag) {
                let value = (q.sum(ModType::Inc, None, &[from]) * transfiguration).floor();
                new.push(
                    Mod::new(ModName::new("Damage"), ModType::Inc, value)
                        .with_source(source)
                        .with_flags(flags),
                );
            }
        }
        if Q::player(env).flag("Elusive") && q.flag(None, "SupportedByNightblade") {
            let effect = env.player.get("ElusiveEffectMod").unwrap_or(0.0) / 100.0;
            let multi = q.sum(ModType::Base, None, &["NightbladeElusiveCritMultiplier"]);
            new.push(
                Mod::new(ModName::new("CritMultiplier"), ModType::Base, (multi * effect).floor())
                    .with_source("Nightblade"),
            );
        }
        (
            q.sum(ModType::Base, Some(&skill.cfg), &["ActiveTrapLimit"]),
            q.sum(ModType::Base, Some(&skill.cfg), &["ActiveMineLimit"]),
        )
    };
    skill.mods.add_list(new);
    env.player.set("ActiveTrapLimit", trap_limit);
    env.player.set("ActiveMineLimit", mine_limit);
    // TODO: flask scaling (`LifeFlaskRecovery`, `LifeFlaskCharges` from the item mod database),
    // Energy Blade, Battlemage and Spellblade need equipped items (T6.2).
}

/// Mods that turn one stat into another, from uniques, notables and supports.
fn mod_conversions(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let mut new: Vec<Mod> = Vec::new();
    // Strength's melee bonus, zeroed when spell damage applies to attacks (no double dipping).
    let mut zero_strength = false;
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = &skill.cfg;
        let improved = |name: &str| q.max(Some(cfg), name).unwrap_or(100.0) / 100.0;
        let has = |flags: ModFlags, flag: ModFlags| flags.intersects(flag);

        // Minion damage and speed that also apply to the player.
        let minion_mods = |name: &str| -> Vec<Mod> {
            q.q()
                .list(Some(cfg), &names(&["MinionModifier"]))
                .into_iter()
                .filter_map(|v| match v {
                    ModValue::List(l) => match *l {
                        ListValue::Mod(p)
                            if p.inner.name.as_str() == name
                                && p.inner.ty == Some(ModType::Inc) =>
                        {
                            Some(*p.inner)
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        };
        if q.flag(None, "MinionDamageAppliesToPlayer")
            || q.flag(Some(cfg), "MinionDamageAppliesToPlayer")
        {
            let m = improved("ImprovedMinionDamageAppliesToPlayer");
            for inner in minion_mods("Damage") {
                let v = inner.value.as_number().unwrap_or(0.0) * m;
                let mut out =
                    copy_mod(&inner, "Damage", ModType::Inc, v, inner.flags, inner.keyword_flags);
                out.tags = converted_tags(&inner.tags, m, true);
                new.push(out);
            }
        }
        for (flag, improved_name, speed_flag) in [
            (
                "MinionAttackSpeedAppliesToPlayer",
                "ImprovedMinionAttackSpeedAppliesToPlayer",
                ModFlags::Attack,
            ),
            (
                "MinionCastSpeedAppliesToPlayer",
                "ImprovedMinionCastSpeedAppliesToPlayer",
                ModFlags::Cast,
            ),
        ] {
            if q.flag(None, flag) {
                let m = improved(improved_name);
                for inner in minion_mods("Speed") {
                    if inner.flags.is_empty() || has(inner.flags, speed_flag) {
                        let v = inner.value.as_number().unwrap_or(0.0) * m;
                        let mut out = copy_mod(
                            &inner,
                            "Speed",
                            ModType::Inc,
                            v,
                            speed_flag,
                            inner.keyword_flags,
                        );
                        out.tags = converted_tags(&inner.tags, m, true);
                        new.push(out);
                    }
                }
            }
        }
        if q.flag(None, "EvasionAppliesToSpellDamage") {
            // The Unblinking Eye.
            for row in q.tabulate(ModType::Inc, Some(&ModCfg::default()), "Evasion") {
                let ty = row.m.ty.unwrap_or(ModType::Inc);
                new.push(copy_mod(
                    row.m,
                    "Damage",
                    ty,
                    raw_value(&row),
                    ModFlags::Spell,
                    row.m.keyword_flags,
                ));
            }
        }
        if q.flag(None, "SpellDamageAppliesToAttacks")
            || q.flag(Some(cfg), "SpellDamageAppliesToAttacks")
        {
            // Crown of Eyes, Kinetic Bolt, Wandslinger.
            let m = improved("ImprovedSpellDamageAppliesToAttacks");
            let spell_cfg = ModCfg { flags: ModFlags::Spell, ..ModCfg::default() };
            for row in q.tabulate(ModType::Inc, Some(&spell_cfg), "Damage") {
                if has(row.m.flags, ModFlags::Spell) {
                    let flags = (row.m.flags - ModFlags::Spell) | ModFlags::Attack;
                    let mut out = copy_mod(
                        row.m,
                        "Damage",
                        ModType::Inc,
                        raw_value(&row) * m,
                        flags,
                        row.m.keyword_flags,
                    );
                    out.tags = converted_tags(&row.m.tags, m, false);
                    new.push(out);
                    if matches!(&row.m.source, pob_mods::ModSource::Other(s) if s == "Strength") {
                        zero_strength = true;
                    }
                }
            }
        }
        if q.flag(None, "CastSpeedAppliesToAttacks") {
            let m = improved("ImprovedCastSpeedAppliesToAttacks");
            let cast_cfg = ModCfg { flags: ModFlags::Cast, ..ModCfg::default() };
            for row in q.tabulate(ModType::Inc, Some(&cast_cfg), "Speed") {
                if has(row.m.flags, ModFlags::Cast) {
                    let flags = (row.m.flags - ModFlags::Cast) | ModFlags::Attack;
                    let mut out = copy_mod(
                        row.m,
                        "Speed",
                        ModType::Inc,
                        raw_value(&row) * m,
                        flags,
                        row.m.keyword_flags,
                    );
                    out.tags = converted_tags(&row.m.tags, m, false);
                    new.push(out);
                }
            }
        }
        if q.flag(None, "ProjectileSpeedAppliesToBowDamage") {
            for row in q.tabulate(ModType::Inc, Some(&ModCfg::default()), "ProjectileSpeed") {
                let ty = row.m.ty.unwrap_or(ModType::Inc);
                let flags = ModFlags::Bow | ModFlags::Hit;
                new.push(copy_mod(
                    row.m,
                    "Damage",
                    ty,
                    raw_value(&row),
                    flags,
                    row.m.keyword_flags,
                ));
            }
        }
        // Rigwald's Curse: claw mods apply to unarmed attacks.
        let claw_rows = |name: &str, ty: ModType, cfg_flags: ModFlags, kw: KeywordFlags| {
            let cfg = ModCfg { flags: cfg_flags, keyword_flags: kw, ..ModCfg::default() };
            q.tabulate(ty, Some(&cfg), name)
        };
        if q.flag(None, "ClawDamageAppliesToUnarmed") {
            for row in
                claw_rows("Damage", ModType::Inc, ModFlags::Claw | ModFlags::Hit, KeywordFlags::Hit)
            {
                if has(row.m.flags, ModFlags::Claw) {
                    let flags =
                        (row.m.flags - ModFlags::Claw) | ModFlags::Unarmed | ModFlags::Melee;
                    let ty = row.m.ty.unwrap_or(ModType::Inc);
                    new.push(copy_mod(
                        row.m,
                        "Damage",
                        ty,
                        raw_value(&row),
                        flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        if q.flag(None, "ClawAttackSpeedAppliesToUnarmed") {
            let cfg_flags = ModFlags::Claw | ModFlags::Attack | ModFlags::Hit;
            for row in claw_rows("Speed", ModType::Inc, cfg_flags, KeywordFlags::empty()) {
                if has(row.m.flags, ModFlags::Claw) && has(row.m.flags, ModFlags::Attack) {
                    let flags = (row.m.flags - ModFlags::Claw) | ModFlags::Unarmed;
                    let ty = row.m.ty.unwrap_or(ModType::Inc);
                    new.push(copy_mod(
                        row.m,
                        "Speed",
                        ty,
                        raw_value(&row),
                        flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        if q.flag(None, "ClawCritChanceAppliesToUnarmed") {
            let cfg_flags = ModFlags::Claw | ModFlags::Hit;
            for row in claw_rows("CritChance", ModType::Inc, cfg_flags, KeywordFlags::empty()) {
                if has(row.m.flags, ModFlags::Claw) {
                    let flags = (row.m.flags - ModFlags::Claw) | ModFlags::Unarmed;
                    let ty = row.m.ty.unwrap_or(ModType::Inc);
                    new.push(copy_mod(
                        row.m,
                        "CritChance",
                        ty,
                        raw_value(&row),
                        flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        // TODO: Law of the Wilds (claw crit chance and multiplier to minions) needs minions (T7.2).

        // Crit chance and penetration from resistances and suppression: the first flag's source.
        let p = &env.player;
        for (flag, name, ty, value) in [
            (
                "CritChanceIncreasedByUncappedLightningRes",
                "CritChance",
                ModType::Inc,
                p.out("LightningResistTotal"),
            ),
            (
                "CritChanceIncreasedByLightningRes",
                "CritChance",
                ModType::Inc,
                p.out("LightningResist"),
            ),
            (
                "CritChanceIncreasedByOvercappedLightningRes",
                "CritChance",
                ModType::Inc,
                p.out("LightningResistOverCap"),
            ),
            (
                "CritChanceIncreasedBySpellSuppressChance",
                "CritChance",
                ModType::Inc,
                p.out("SpellSuppressionChance"),
            ),
            (
                "FirePenIncreasedByUncappedFireRes",
                "FirePenetration",
                ModType::Base,
                p.out("FireResistOverCap"),
            ),
        ] {
            if q.flag(None, flag) {
                let player = Q::player(env);
                let rows = player.q().tabulate(Some(ModType::Flag), None, &names(&[flag]));
                if let Some(row) = rows.first() {
                    let mut m = Mod::new(ModName::new(name), ty, value);
                    m.source = row.m.source.clone();
                    new.push(m);
                }
            }
        }
        // Corona Solaris and Wreath of Phrecia: light radius to accuracy, area and damage.
        for (flag, name, halve) in [
            ("LightRadiusAppliesToAccuracy", "Accuracy", false),
            ("LightRadiusAppliesToAreaOfEffect", "AreaOfEffect", true),
            ("LightRadiusAppliesToDamage", "Damage", false),
        ] {
            if q.flag(None, flag) {
                for row in q.tabulate(ModType::Inc, Some(&ModCfg::default()), "LightRadius") {
                    let v = if halve { (raw_value(&row) / 2.0).floor() } else { raw_value(&row) };
                    new.push(copy_mod(
                        row.m,
                        name,
                        ModType::Inc,
                        v,
                        row.m.flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        if q.flag(None, "CastSpeedAppliesToTrapThrowingSpeed") {
            // Slavedriver's Hand.
            let cast_cfg = ModCfg { flags: ModFlags::Cast, ..ModCfg::default() };
            for row in q.tabulate(ModType::Inc, Some(&cast_cfg), "Speed") {
                if row.m.flags.is_empty() || has(row.m.flags, ModFlags::Cast) {
                    // PoB's `band(flags, bnot(Cast), bnot(Attack))` clears both bits.
                    let flags = row.m.flags - ModFlags::Cast - ModFlags::Attack;
                    new.push(copy_mod(
                        row.m,
                        "TrapThrowingSpeed",
                        ModType::Inc,
                        raw_value(&row),
                        flags,
                        row.m.keyword_flags,
                    ));
                }
            }
        }
        if data_true(&skill.skill_data, "arrowSpeedAppliesToAreaOfEffect") {
            // Galvanic Arrow.
            let bow_cfg = ModCfg { flags: ModFlags::Bow, ..ModCfg::default() };
            for row in q.tabulate(ModType::Inc, Some(&bow_cfg), "ProjectileSpeed") {
                new.push(copy_mod(
                    row.m,
                    "AreaOfEffect",
                    ModType::Inc,
                    raw_value(&row),
                    row.m.flags,
                    row.m.keyword_flags,
                ));
            }
        }
    }
    skill.mods.add_list(new);
    if zero_strength {
        for flags in [ModFlags::Melee, ModFlags::Attack | ModFlags::Projectile] {
            let m = Mod::new(ModName::new("PhysicalDamage"), ModType::Inc, 0.0)
                .with_source("Strength")
                .with_flags(flags);
            if let Some(m) = skill.mods.replace_mod_internal(m) {
                skill.mods.add_mod(m);
            }
        }
    }
    let sequential = {
        let q = SkillQ::new(env, &skill.mods);
        q.flag(None, "SequentialProjectiles")
            && !q.flag(None, "OneShotProj")
            && !q.flag(None, "NoAdditionalProjectiles")
            && !q.flag(None, "SingleProjectile")
            && !q.flag(None, "TriggeredBySnipe")
    };
    if sequential {
        // A DPS multiplier from the projectile count.
        let count = SkillQ::new(env, &skill.mods).sum(
            ModType::Base,
            Some(&skill.cfg),
            &["ProjectileCount"],
        );
        skill.skill_data.insert("dpsMultiplier".into(), DataValue::Number(count));
    }
}

/// Repeats (Spell Echo, Multistrike and similar), and the damage and area mods that depend on
/// how many times the skill repeats.
fn repeats(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let excluded = ["Instant", "Channel", "Triggered", "Retaliation", "NonRepeatable"];
    let can_repeat = {
        let q = SkillQ::new(env, &skill.mods);
        !excluded.iter().any(|t| skill.skill_types.contains(*t))
            && !q.flag(None, "CannotRepeat")
            && (skill.skill_types.contains("Attack") || skill.skill_types.contains("Spell"))
    };
    let count = if can_repeat {
        SkillQ::new(env, &skill.mods).sum(ModType::Base, Some(&skill.cfg), &["RepeatCount"])
    } else {
        0.0
    };
    let repeats = 1.0 + count;
    env.player.set("Repeats", repeats);
    if repeats <= 1.0 {
        return;
    }
    env.player.set("RepeatCount", repeats);
    let mode = config_str(env, "repeatMode");
    if mode == Some("NONE") {
        return;
    }
    let average = mode == Some("AVERAGE");
    let mut new: Vec<Mod> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let copy = |row: &TabulateRow<'_>, name: &str, ty: ModType, v: f64| {
            copy_mod(row.m, name, ty, v, row.m.flags, row.m.keyword_flags)
        };
        for row in q.tabulate(ModType::Inc, cfg, "RepeatFinalAreaOfEffect") {
            let v = if average { raw_value(&row) / repeats } else { raw_value(&row) };
            new.push(copy(&row, "AreaOfEffect", ModType::Inc, v));
        }
        for row in q.tabulate(ModType::Inc, cfg, "RepeatPerRepeatAreaOfEffect") {
            let mut v = raw_value(&row) * (repeats - 1.0);
            if average {
                v /= 2.0;
            }
            new.push(copy(&row, "AreaOfEffect", ModType::Inc, v));
        }
        for row in q.tabulate(ModType::Base, cfg, "RepeatFinalDoubleDamageChance") {
            let v = if average { raw_value(&row) / repeats } else { raw_value(&row) };
            new.push(copy(&row, "DoubleDamageChance", ModType::Base, v));
        }
        let mut final_more_total = 1.0;
        let mut more_total = 0.0;
        let only_final = q.flag(None, "OnlyFinalRepeat");
        for row in q.tabulate(ModType::More, cfg, "RepeatFinalDamage") {
            let raw = raw_value(&row);
            final_more_total *= 1.0 + raw / 100.0;
            more_total += raw;
            let v = if average && !only_final { raw / repeats } else { raw };
            new.push(copy(&row, "Damage", ModType::More, v));
        }
        for row in q.tabulate(ModType::More, cfg, "RepeatPerRepeatDamage") {
            let raw = raw_value(&row);
            let mut v = raw * (repeats - 1.0);
            if average {
                v = if final_more_total != 1.0 {
                    // The average of each repeat's damage, with the other repeat multipliers.
                    ((100.0 + raw * (repeats - 2.0) / 2.0) * (repeats - 1.0)
                        + (100.0 + raw * (repeats - 1.0)) * final_more_total)
                        / (repeats + more_total / 100.0)
                        - 100.0
                } else {
                    v / 2.0
                };
            }
            new.push(copy(&row, "Damage", ModType::More, v));
        }
        let mut last: Option<Mod> = None;
        // PoB reuses this name for the total of the "more" values.
        let final_more_total = more_total;
        for (count, word) in [(2.0, "One"), (3.0, "Two"), (4.0, "Three")] {
            if count > repeats {
                break;
            }
            let name = format!("Repeat{word}Damage");
            if average {
                for row in q.tabulate(ModType::More, cfg, &name) {
                    more_total += raw_value(&row);
                    last = Some(row.m.clone());
                }
            } else if count == repeats {
                for row in q.tabulate(ModType::More, cfg, &name) {
                    new.push(copy(&row, "Damage", ModType::More, raw_value(&row)));
                }
            }
        }
        if average && let Some(last) = last {
            let v =
                (more_total / repeats + 100.0) / (1.0 + final_more_total / repeats / 100.0) - 100.0;
            new.push(copy_mod(&last, "Damage", ModType::More, v, last.flags, last.keyword_flags));
        }
        if q.flag(None, "FinalRepeatSumsDamage") {
            for row in q.tabulate(ModType::Flag, cfg, "FinalRepeatSumsDamage") {
                let v =
                    (100.0 * repeats + final_more_total) / (1.0 + final_more_total / 100.0) - 100.0;
                new.push(copy(&row, "Damage", ModType::More, v));
            }
        }
        if skill.flags.contains("trap") || skill.flags.contains("mine") {
            new.push(
                Mod::new(ModName::new("DPS"), ModType::More, (repeats - 1.0) * 100.0)
                    .with_source("Repeat Count"),
            );
        }
    }
    skill.mods.add_list(new);
}

/// Weapon damage that applies to spells (Runegraft of the Spellbound, Spellslinger, Blade
/// Blast of Dagger Detonation).
fn weapon_damage_to_spells(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let w1 = &env.weapons.weapon_data1;
    let w2 = &env.weapons.weapon_data2;
    let value =
        |w: &crate::active_skill::WeaponData, key: &str| w.values.get(key).copied().unwrap_or(0.0);
    let spell_mod = |name: String, v: f64, source: &str| {
        Mod::new(ModName::new(&name), ModType::Base, v.floor())
            .with_source(source)
            .with_flags(ModFlags::Spell)
    };
    let mut new: Vec<Mod> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        if q.flag(None, "WeaponPhysAppliesToSpells") {
            let percent =
                q.sum(ModType::Base, Some(&skill.cfg), &["WeaponPhysAppliesToSpellsPercent"]);
            let mult = percent / 100.0;
            let source = "Runegraft of the Spellbound";
            new.push(spell_mod("PhysicalMin".into(), value(w1, "PhysicalMin") * mult, source));
            new.push(spell_mod("PhysicalMax".into(), value(w1, "PhysicalMax") * mult, source));
        }
    }
    if let Some(percent) = data_num(&skill.skill_data, "gainPercentBaseWandDamageToSpells") {
        let mult = percent / 100.0;
        let is_wand = |w: &crate::active_skill::WeaponData| w.ty.as_deref() == Some("Wand");
        for damage in DAMAGE_TYPES {
            for part in ["Min", "Max"] {
                let key = format!("{damage}{part}");
                let base = match (is_wand(w1), is_wand(w2)) {
                    (true, true) => Some((value(w1, &key) + value(w2, &key)) / 2.0),
                    (true, false) => Some(value(w1, &key)),
                    (false, true) => Some(value(w2, &key)),
                    (false, false) => None,
                };
                if let Some(base) = base {
                    new.push(spell_mod(key, base * mult, "Spellslinger"));
                }
            }
        }
    }
    if let Some(percent) = data_num(&skill.skill_data, "gainPercentBaseDaggerDamageToSpells") {
        // TODO: weapons that count as daggers (`AddedUsingDagger`) come with items (T6.2).
        let dagger1 = w1.ty.as_deref() == Some("Dagger");
        let dagger2 = w2.ty.as_deref() == Some("Dagger");
        let mult = percent / 100.0 * if dagger1 && dagger2 { 0.5 } else { 1.0 };
        for damage in DAMAGE_TYPES {
            for part in ["Min", "Max"] {
                let key = format!("{damage}{part}");
                let base = if dagger1 { value(w1, &key) } else { 0.0 }
                    + if dagger2 { value(w2, &key) } else { 0.0 };
                new.push(spell_mod(key, base * mult, "Blade Blast of Dagger Detonation"));
            }
        }
    }
    skill.mods.add_list(new);
}

/// Seals (Unleash): the seal cooldown and count, and the damage multiplier from releasing them.
fn seals(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let active = {
        let q = SkillQ::new(env, &skill.mods);
        q.flag(None, "HasSeals")
            && skill.skill_types.contains("CanRapidFire")
            && !q.flag(None, "NoRepeatBonuses")
    };
    if !active {
        return;
    }
    let cast_time = skill.effects[0].skill.cast_time.unwrap_or(1.0);
    let action_speed = env.player.out("ActionSpeedMod");
    let mut new: Vec<Mod> = Vec::new();
    let mut data: Vec<(&str, f64)> = Vec::new();
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let cooldown =
            q.sum(ModType::Base, cfg, &["SealGainFrequency"]) / q.modv(cfg, &["SealGainFrequency"]);
        let max = q.sum(ModType::Base, cfg, &["SealCount"]);
        let time_max = cooldown * max;
        data.push(("SealCooldown", cooldown));
        data.push(("SealMax", max));
        data.push(("AverageBurstHits", max));
        data.push(("TimeMaxSeals", time_max));
        if !data_true(&skill.skill_data, "hitTimeOverride") {
            let speed = 1.0 / cast_time * 1.1 * q.modv(cfg, &["Speed"]) * action_speed;
            let penalty = q.modv(cfg, &["SealRepeatPenalty"]);
            if q.flag(None, "UseMaxUnleash") {
                for row in q.tabulate(ModType::Inc, Some(&ModCfg::default()), "MaxSealCrit") {
                    new.push(copy_mod(
                        row.m,
                        "CritChance",
                        ModType::Inc,
                        raw_value(&row),
                        row.m.flags,
                        row.m.keyword_flags,
                    ));
                }
                for row in q.tabulate(ModType::More, Some(&ModCfg::default()), "MaxSealDamage") {
                    new.push(copy_mod(
                        row.m,
                        "Damage",
                        ModType::More,
                        raw_value(&row) * max,
                        row.m.flags,
                        row.m.keyword_flags,
                    ));
                }
                data.push(("dpsMultiplier", 1.0 + max * penalty));
                data.push(("hitTimeOverride", time_max.max(speed)));
            } else {
                data.push(("dpsMultiplier", 1.0 + 1.0 / cooldown / speed * penalty));
            }
        }
    }
    skill.mods.add_list(new);
    for (name, value) in data {
        match name {
            "dpsMultiplier" | "hitTimeOverride" => {
                skill.skill_data.insert(name.into(), DataValue::Number(value));
            }
            _ => env.player.set(name, value),
        }
    }
}

/// Physical damage gained or converted as a random element, by the config tab's choice.
fn random_physical(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let mode = config_str(env, "physMode").unwrap_or("AVERAGE").to_string();
    let cfgs: Vec<ModCfg> =
        [Some(skill.cfg.clone()), weapon_cfg(skill, true), weapon_cfg(skill, false)]
            .into_iter()
            .flatten()
            .collect();
    let mut new: Vec<Mod> = Vec::new();
    let mut random = false;
    {
        let q = SkillQ::new(env, &skill.mods);
        // Each mod once, even when several configs see it (PoB keys by the mod table).
        let mut seen: Vec<*const Mod> = Vec::new();
        for cfg in &cfgs {
            let total = q.sum(
                ModType::Base,
                Some(cfg),
                &[
                    "PhysicalDamageGainAsRandom",
                    "PhysicalDamageConvertToRandom",
                    "PhysicalDamageGainAsColdOrLightning",
                ],
            );
            if total <= 0.0 {
                continue;
            }
            random = true;
            for (name, prefix, split) in [
                ("PhysicalDamageGainAsRandom", "PhysicalDamageGainAs", 3.0),
                ("PhysicalDamageConvertToRandom", "PhysicalDamageConvertTo", 3.0),
                ("PhysicalDamageGainAsColdOrLightning", "PhysicalDamageGainAs", 2.0),
            ] {
                for row in q.tabulate(ModType::Base, Some(cfg), name) {
                    let ptr: *const Mod = row.m;
                    if seen.contains(&ptr) {
                        continue;
                    }
                    seen.push(ptr);
                    let raw = raw_value(&row);
                    let targets: Vec<(&str, f64)> = if split == 3.0 {
                        match mode.as_str() {
                            "AVERAGE" => vec![
                                ("Fire", raw / 3.0),
                                ("Cold", raw / 3.0),
                                ("Lightning", raw / 3.0),
                            ],
                            "FIRE" => vec![("Fire", raw)],
                            "COLD" => vec![("Cold", raw)],
                            "LIGHTNING" => vec![("Lightning", raw)],
                            _ => vec![],
                        }
                    } else {
                        match mode.as_str() {
                            "AVERAGE" | "FIRE" => {
                                vec![("Cold", raw / 2.0), ("Lightning", raw / 2.0)]
                            }
                            "COLD" => vec![("Cold", raw)],
                            "LIGHTNING" => vec![("Lightning", raw)],
                            _ => vec![],
                        }
                    };
                    for (element, v) in targets {
                        let target = format!("{prefix}{element}");
                        new.push(copy_mod(
                            row.m,
                            &target,
                            ModType::Base,
                            v,
                            row.m.flags,
                            row.m.keyword_flags,
                        ));
                    }
                }
            }
        }
    }
    if random {
        skill.flags.insert("randomPhys".into());
    }
    skill.mods.add_list(new);
}

/// Momentum: the stacks multiplier on the player, capped at the maximum.
fn momentum(env: &mut Env<'_>, skill: &mut ActiveSkill<'_>) {
    let (supported, max, extra) = {
        let q = SkillQ::new(env, &skill.mods);
        (
            q.flag(None, "SupportedByMomentum"),
            q.sum(ModType::Base, Some(&skill.cfg), &["MomentumStacksMax"]),
            q.sum(ModType::Base, Some(&skill.cfg), &["MomentumStacksExtra"]),
        )
    };
    if !supported {
        return;
    }
    let name = "Multiplier:MomentumStacks";
    let (has, current) = {
        let q = Q::player(env);
        (q.q().has_mod(ModType::Base, None, &names(&[name])), q.sum(ModType::Base, &[name]))
    };
    let combat: Tag =
        serde_json::from_value(serde_json::json!({ "type": "Condition", "var": "Combat" }))
            .expect("a valid tag");
    let stacks = |v: f64| Mod::new(ModName::new(name), ModType::Base, v).with_source("Config");
    if max > 0.0 {
        if !has {
            let v = ((max + extra) / 2.0).min(max);
            env.player.mod_db.add_mod(stacks(v).with_tag(combat));
        } else if current > max {
            replace_mod(&mut env.player, stacks(max).with_tag(combat));
        }
    } else if has {
        replace_mod(&mut env.player, stacks(0.0));
    }
}

/// Skill type stats: minions, chains, projectiles, melee range, totems, area, aura, reservation,
/// curse and warcry effect, traps, mines, cooldowns and corpses.
fn skill_type_stats(
    env: &mut Env<'_>,
    skill: &mut ActiveSkill<'_>,
    tables: &BTreeMap<String, Value>,
) {
    // TODO: minion limits and minions per cast need minions (T7.2).
    let mut out: Vec<(String, f64)> = Vec::new();
    let mut new: Vec<Mod> = Vec::new();
    let mut set_flags: Vec<&str> = Vec::new();
    let mut data: Vec<(&str, DataValue)> = Vec::new();
    let mut weapon_ranges = (None, None);
    {
        let q = SkillQ::new(env, &skill.mods);
        let cfg = Some(&skill.cfg);
        let f = |n: &str| skill.flags.contains(n);
        let t = |n: &str| skill.skill_types.contains(n);
        let sum = |list: &[&str]| q.sum(ModType::Base, cfg, list);
        let enemy = Q::enemy(env);

        if f("chaining") && !(q.flag(cfg, "CannotChain") || q.flag(cfg, "NoAdditionalChains")) {
            let mut max = if f("projectile") {
                sum(&["ChainCountMax"])
            } else {
                sum(&["ChainCountMax", "BeamChainCountMax"])
            };
            if q.flag(cfg, "AdditionalProjectilesAddChainsInstead") {
                let projectiles = if q.flag(cfg, "SingleProjectile") {
                    0.0
                } else {
                    ((sum(&["ProjectileCount"]) - 1.0) * q.more(cfg, &["ProjectileCount"])).floor()
                };
                max += projectiles;
            }
            max *= q.more(cfg, &["ChainCountMax"]);
            let chain = max.min(sum(&["ChainCount"]));
            out.extend([
                ("ChainMax".into(), max),
                ("Chain".into(), chain),
                ("ChainRemaining".into(), (max - chain).max(0.0)),
            ]);
        }
        if f("projectile") {
            if q.flag(None, "PointBlank") {
                new.push(distance_ramp_mod(
                    30.0,
                    "Point Blank",
                    &[(10.0, 1.0), (35.0, 0.0), (120.0, -1.0)],
                ));
            }
            if q.flag(None, "FarShot") {
                new.push(distance_ramp_mod(
                    100.0,
                    "Far Shot",
                    &[(10.0, -0.2), (25.0, 0.0), (70.0, 0.6)],
                ));
            }
            let count = if q.flag(cfg, "NoAdditionalProjectiles") || q.flag(cfg, "SingleProjectile")
            {
                1.0
            } else {
                let min = sum(&["ProjectileCountMinimum"]);
                let max = q.override_number(cfg, "ProjectileCountMaximum").unwrap_or(f64::INFINITY);
                let proj = (sum(&["ProjectileCount"]) * q.more(cfg, &["ProjectileCount"])).floor();
                proj.min(max).max(min)
            };
            out.push(("ProjectileCount".into(), count));
            if q.flag(cfg, "AdditionalProjectilesAddBouncesInstead") {
                let base = if q.flag(cfg, "SingleProjectile") {
                    0.0
                } else {
                    sum(&["ProjectileCount"]) + sum(&["BounceCount"]) - 1.0
                };
                out.push((
                    "BounceCount".into(),
                    (base * q.more(cfg, &["ProjectileCount"])).floor(),
                ));
            }
            if !(q.flag(cfg, "CannotSplit") || t("ProjectileNumber")) {
                let mut split = sum(&["SplitCount"])
                    + enemy.q().sum(ModType::Base, cfg, &names(&["SelfSplitCount"]));
                if q.flag(cfg, "AdditionalProjectilesAddSplitsInstead") {
                    split += if q.flag(cfg, "SingleProjectile") {
                        0.0
                    } else {
                        ((sum(&["ProjectileCount"]) - 1.0) * q.more(cfg, &["ProjectileCount"]))
                            .floor()
                    };
                }
                if q.flag(cfg, "AdditionalChainsAddSplitsInstead") {
                    split += sum(&["ChainCountMax"]);
                }
                out.push(("SplitCount".into(), split));
            }
            if !q.flag(cfg, "CannotFork") && q.flag(cfg, "ForkOnce") {
                set_flags.push("forking");
                let cap = if q.flag(cfg, "ForkTwice") { 2.0 } else { 1.0 };
                let max = sum(&["ForkCountMax"]).min(cap);
                let forked = max.min(sum(&["ForkedCount"]));
                out.extend([
                    ("ForkCountMax".into(), max),
                    ("ForkedCount".into(), forked),
                    ("ForkRemaining".into(), (max - forked).max(0.0)),
                ]);
            }
            if q.flag(cfg, "CannotPierce") {
                out.push(("PierceCount".into(), 0.0));
            } else {
                let pierce = if q.flag(cfg, "PierceAllTargets") || enemy.flag("AlwaysPierceSelf") {
                    100.0
                } else {
                    sum(&["PierceCount"])
                };
                if pierce > 0.0 {
                    set_flags.push("piercing");
                }
                out.push(("PierceCount".into(), pierce));
                out.push(("PiercedCount".into(), pierce.min(sum(&["PiercedCount"]))));
            }
            out.push(("ProjectileSpeedMod".into(), q.modv(cfg, &["ProjectileSpeed"])));
        }
        if f("melee") {
            let unarmed_range = 6.0 + sum(&["UnarmedRange"]) + 10.0 * sum(&["UnarmedRangeMetre"]);
            let weapon_range = |w: &crate::active_skill::WeaponData, main_hand: bool| match w
                .values
                .get("range")
            {
                Some(r) => {
                    let wcfg = weapon_cfg(skill, main_hand);
                    r + q.sum(ModType::Base, wcfg.as_ref(), &["MeleeWeaponRange"])
                        + 10.0 * q.sum(ModType::Base, wcfg.as_ref(), &["MeleeWeaponRangeMetre"])
                }
                None => unarmed_range,
            };
            if f("weapon1Attack") {
                weapon_ranges.0 = Some(weapon_range(&env.weapons.weapon_data1, true));
            }
            if f("weapon2Attack") {
                weapon_ranges.1 = Some(weapon_range(&env.weapons.weapon_data2, false));
            }
            if t("MeleeSingleTarget") {
                let mut range: f64 = 100.0;
                if let Some(r) = weapon_ranges.0 {
                    range = range.min(r);
                }
                if let Some(r) = weapon_ranges.1 {
                    range = range.min(r);
                }
                out.extend([
                    ("WeaponRange".into(), range + 2.0),
                    ("WeaponRangeMetre".into(), (range + 2.0) / 10.0),
                    ("StrikeTargets".into(), 1.0 + sum(&["AdditionalStrikeTarget"])),
                ]);
            }
        }
        if f("totem") {
            out.push((
                "ActiveTotemLimit".into(),
                sum(&["ActiveTotemLimit", "ActiveBallistaLimit"]),
            ));
        }
        let data_ref = &skill.skill_data;
        if f("area") || data_ref.contains_key("radius") || (f("mine") && t("Aura")) {
            area_of_effect(&q, skill, weapon_ranges, &mut out, &mut set_flags, &mut data);
        }
        if t("Aura") {
            let mut list = vec!["AuraEffect"];
            if !(data_true(data_ref, "auraCannotAffectSelf") || t("AuraAffectsEnemies")) {
                list.push("SkillAuraEffectOnSelf");
            }
            out.push(("AuraEffectMod".into(), q.modv(cfg, &list)));
        }
        if t("HasReservation") && !t("ReservationBecomesCost") {
            for pool in ["Life", "Mana"] {
                let multiplier = q.modv(cfg, &["SupportManaMultiplier"]);
                let reserved = q.modv(cfg, &[&format!("{pool}Reserved"), "Reserved"]);
                let value = if multiplier > 0.0 && reserved > 0.0 {
                    let efficiency = q.modv(
                        cfg,
                        &[&format!("{pool}ReservationEfficiency"), "ReservationEfficiency"],
                    );
                    reserved * crate::tools::floor_dec(multiplier, 4) / efficiency.max(0.0)
                } else {
                    0.0
                };
                out.push((format!("{pool}ReservedMod"), value));
            }
        }
        if t("Hex") || t("Mark") {
            out.push(("CurseEffectMod".into(), q.modv(cfg, &["CurseEffect"])));
        }
        if t("Warcry") {
            let duration = skill_duration(env, &q, &skill.cfg, data_ref, tables);
            let cooldown = q.override_number(cfg, "CooldownRecovery").unwrap_or_else(|| {
                (data_num(data_ref, "cooldown").unwrap_or(0.0) + sum(&["CooldownRecovery"]))
                    / q.modv(cfg, &["CooldownRecovery"])
            });
            let uptime = if Q::player(env).flag("Condition:WarcryMaxHit") {
                1.0
            } else {
                (duration / cooldown).min(1.0)
            };
            out.push((
                "WarcryEffectMod".into(),
                q.modv(cfg, &["WarcryEffect", "BuffEffect"]) * uptime,
            ));
        }
        if t("Link") {
            out.push(("LinkEffectMod".into(), q.modv(cfg, &["LinkEffect", "BuffEffect"])));
        }
        if t("Buff") && t("Herald") {
            out.push((
                "HeraldBuffEffectMod".into(),
                q.modv(cfg, &["BuffEffect", "BuffEffectOnSelf"]),
            ));
        }
        let has_cooldown =
            data_ref.contains_key("trapCooldown") || data_ref.contains_key("cooldown");
        if (f("trap") || f("mine")) && !has_cooldown {
            set_flags.push("notAverage");
            data.push(("showAverage", DataValue::Bool(false)));
        }
        let tick = misc(tables, "ServerTickRate");
        let action_speed = env.player.out("ActionSpeedMod");
        let mut trap_throw_count = None;
        if f("trap") {
            let mut base_speed = 1.0 / sum(&["TrapThrowingTime"]);
            let time_mod = q.modv(cfg, &["SkillTrapThrowingTime"]);
            if time_mod > 0.0 {
                base_speed *= 1.0 / time_mod;
            }
            let mut speed = base_speed * q.modv(cfg, &["TrapThrowingSpeed"]) * action_speed;
            let mut count = q.val("TrapThrowCount", cfg);
            if has_cooldown {
                count = 1.0;
            }
            let count = Q::player(env).override_number("TrapThrowCount").unwrap_or(count);
            trap_throw_count = Some(count);
            speed = speed.min(tick);
            let time = 1.0 / speed;
            out.extend([
                ("TrapThrowingSpeed".into(), speed),
                ("TrapThrowCount".into(), count),
                ("TrapThrowingTime".into(), time),
            ]);
            data.push(("timeOverride", DataValue::Number(time / count)));
            let base_cooldown =
                data_num(data_ref, "trapCooldown").or_else(|| data_num(data_ref, "cooldown"));
            if base_cooldown.is_some() || sum(&["CooldownRecovery"]) != 0.0 {
                let cooldown = match base_cooldown {
                    Some(base) => {
                        let c = q
                            .override_number(cfg, "CooldownRecovery")
                            .unwrap_or_else(|| base / q.modv(cfg, &["CooldownRecovery"]));
                        (c * tick).ceil() / tick
                    }
                    None => skill_cooldown(&q, &skill.cfg, data_ref, tables),
                };
                out.push(("TrapCooldown".into(), cooldown));
            }
            let (inc, more) = (
                1.0 + q.sum(ModType::Inc, cfg, &["TrapTriggerAreaOfEffect"]) / 100.0,
                q.more(cfg, &["TrapTriggerAreaOfEffect"]),
            );
            let trigger = radius(misc(tables, "TrapTriggerRadiusBase"), area_mod(inc, more), 1.0);
            out.push(("TrapTriggerRadius".into(), trigger));
            out.push(("TrapTriggerRadiusMetre".into(), trigger / 10.0));
        } else if data_ref.contains_key("cooldown") || sum(&["CooldownRecovery"]) != 0.0 {
            out.push(("Cooldown".into(), skill_cooldown(&q, &skill.cfg, data_ref, tables)));
        }
        if let Some(uses) = data_num(data_ref, "storedUses") {
            out.push((
                "StoredUses".into(),
                uses + sum(&["AdditionalCooldownUses", "AdditionalUses"]),
            ));
        }
        if f("mine") {
            let mut base_speed = 1.0 / sum(&["MineLayingTime"]);
            let time_mod = q.modv(cfg, &["SkillMineThrowingTime"]);
            if time_mod > 0.0 {
                base_speed *= 1.0 / time_mod;
            }
            let mut speed = base_speed * q.modv(cfg, &["MineLayingSpeed"]) * action_speed;
            let mut count = q.val("MineThrowCount", cfg);
            if has_cooldown {
                count = 1.0;
            }
            let count = Q::player(env).override_number("MineThrowCount").unwrap_or(count);
            if count >= 1.0 {
                // Each additional mine thrown takes 10% more time.
                speed /= 1.0 + (count - 1.0) * 0.1;
            }
            speed = speed.min(tick);
            let time = 1.0 / speed;
            out.extend([
                ("MineLayingSpeed".into(), speed),
                ("MineThrowCount".into(), count),
                ("MineLayingTime".into(), time),
            ]);
            let time_override = match trap_throw_count {
                Some(traps) => time / count / traps,
                None => time / count,
            };
            data.push(("timeOverride", DataValue::Number(time_override)));
            let (inc, more) = (
                1.0 + q.sum(ModType::Inc, cfg, &["MineDetonationAreaOfEffect"]) / 100.0,
                q.more(cfg, &["MineDetonationAreaOfEffect"]),
            );
            let detonation =
                radius(misc(tables, "MineDetonationRadiusBase"), area_mod(inc, more), 1.0);
            out.push(("MineDetonationRadius".into(), detonation));
            out.push(("MineDetonationRadiusMetre".into(), detonation / 10.0));
            if t("Aura") {
                let area =
                    out.iter().rev().find(|(k, _)| k == "AreaOfEffectMod").map_or(0.0, |(_, v)| *v);
                let aura_radius = radius(misc(tables, "MineAuraRadiusBase"), area, 1.0);
                out.push(("MineAuraRadius".into(), aura_radius));
                out.push(("MineAuraRadiusMetre".into(), aura_radius / 10.0));
            }
        }
        if f("totem") {
            let placement = if f("ballista") {
                sum(&["BallistaPlacementTime"])
            } else {
                sum(&["TotemPlacementTime"])
            };
            let speed = 1.0 / placement * q.modv(cfg, &["TotemPlacementSpeed"]) * action_speed;
            let limit =
                out.iter().rev().find(|(k, _)| k == "ActiveTotemLimit").map_or(0.0, |(_, v)| *v);
            let summoned = Q::player(env).override_number("TotemsSummoned").unwrap_or(limit);
            let life_mod = q.modv(cfg, &["TotemLife"]);
            let level = data_num(data_ref, "totemLevel").unwrap_or(1.0) as usize;
            let ally_life = tables["misc.json"]["monsterAllyLifeTable"][level.saturating_sub(1)]
                .as_f64()
                .unwrap_or(0.0);
            // PoB's `activeSkill.skillTotemId`: the skill's own, else one by gem colour.
            let granted = skill.effects[0].skill;
            let totem_id = granted
                .skill_totem_id
                .unwrap_or(match granted.color {
                    Some(2) => 2,
                    Some(3) => 3,
                    _ => 1,
                })
                .to_string();
            let mult =
                tables["misc.json"]["totemLifeMult"][totem_id.as_str()].as_f64().unwrap_or(0.0);
            let life = crate::tools::round((ally_life * mult).floor() * life_mod);
            out.extend([
                ("TotemPlacementSpeed".into(), speed),
                ("TotemPlacementTime".into(), 1.0 / speed),
                ("TotemsSummoned".into(), summoned),
                ("TotemLife".into(), life),
                ("TotemLifeMod".into(), life_mod),
                ("TotemEnergyShield".into(), sum(&["TotemEnergyShield"])),
                ("TotemBlockChance".into(), sum(&["TotemBlockChance"])),
                ("TotemArmour".into(), sum(&["TotemArmour"])),
            ]);
        }
        if f("warcry") {
            let base_speed = 1.0 / sum(&["WarcryCastTime"]);
            let mut speed = base_speed * q.modv(cfg, &["WarcrySpeed"]) * action_speed;
            speed = speed.min(tick);
            let mut time = 1.0 / speed;
            if q.flag(cfg, "InstantWarcry") || data_true(data_ref, "triggeredByAutoexertion") {
                time = 0.0;
            }
            out.push(("WarcryCastTime".into(), time));
        }
        if f("corpse") {
            let level = sum(&["CorpseLevel"]);
            let misc_tables = &tables["misc.json"];
            let life_table = misc_tables["monsterLifeTable"]
                [(level.max(1.0) as usize).saturating_sub(1)]
            .as_f64()
            .unwrap_or(0.0);
            let variety = match data_ref.get("corpseMonsterVariety") {
                Some(DataValue::Str(s)) => {
                    misc_tables["monsterVarietyLifeMult"][s.as_str()].as_f64().unwrap_or(1.0)
                }
                _ => 1.0,
            };
            let map = misc_tables["mapLevelLifeMult"]
                [(env.enemy_level as usize).to_string().as_str()]
            .as_f64()
            .unwrap_or(1.0);
            let base = life_table * variety * map;
            let inc = 1.0 + q.sum(ModType::Inc, cfg, &["CorpseLife"]) / 100.0;
            out.extend([
                ("CorpseLevel".into(), level),
                ("BaseCorpseLife".into(), base),
                ("CorpseLifeInc".into(), inc),
                ("CorpseLife".into(), base * inc),
            ]);
        }
    }
    skill.mods.add_list(new);
    for flag in set_flags {
        if flag == "notAverage" {
            skill.flags.insert("notAverage".into());
            skill.flags.remove("showAverage");
        } else {
            skill.flags.insert(flag.into());
        }
    }
    for (key, value) in data {
        skill.skill_data.insert(key.into(), value);
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
}

/// A damage mod for attack projectiles that ramps with distance (Point Blank, Far Shot).
fn distance_ramp_mod(value: f64, source: &str, ramp: &[(f64, f64)]) -> Mod {
    let tag: Tag = serde_json::from_value(serde_json::json!({
        "type": "DistanceRamp",
        "ramp": ramp.iter().map(|(d, m)| [*d, *m]).collect::<Vec<_>>(),
    }))
    .expect("a valid tag");
    Mod::new(ModName::new("Damage"), ModType::More, value)
        .with_source(source)
        .with_flags(ModFlags::Attack | ModFlags::Projectile)
        .with_tag(tag)
}

/// PoB's `calcAreaOfEffect`: the area multiplier and the skill's radii.
fn area_of_effect(
    q: &SkillQ<'_>,
    skill: &ActiveSkill<'_>,
    weapon_ranges: (Option<f64>, Option<f64>),
    out: &mut Vec<(String, f64)>,
    set_flags: &mut Vec<&str>,
    data: &mut Vec<(&str, DataValue)>,
) {
    let cfg = Some(&skill.cfg);
    let mods = |list: &[&str]| (1.0 + q.sum(ModType::Inc, cfg, list) / 100.0, q.more(cfg, list));
    let (inc, more) = mods(&["AreaOfEffect", "AreaOfEffectPrimary"]);
    let area = area_mod(inc, more);
    out.push(("AreaOfEffectMod".into(), area));
    let radius_mod = q.modv(cfg, &["AreaOfEffectRadius"]);
    let skill_data = &skill.skill_data;
    let mut base_radius = data_num(skill_data, "radius");
    if data_true(skill_data, "radiusIsWeaponRange") {
        let mut range: f64 = 0.0;
        if skill.flags.contains("weapon1Attack") {
            range = range.max(weapon_ranges.0.unwrap_or(0.0));
        }
        if skill.flags.contains("weapon2Attack") {
            range = range.max(weapon_ranges.1.unwrap_or(0.0));
        }
        base_radius = Some(range + 2.0);
        data.push(("radius", DataValue::Number(range + 2.0)));
    }
    let Some(base) = base_radius else { return };
    set_flags.push("area");
    let extra = data_num(skill_data, "radiusExtra").unwrap_or(0.0);
    let primary =
        radius(base + extra + q.sum(ModType::Base, cfg, &["AreaOfEffect"]), area, radius_mod);
    out.push(("AreaOfEffectRadius".into(), primary));
    out.push(("AreaOfEffectRadiusMetres".into(), primary / 10.0));
    if let Some(secondary) = data_num(skill_data, "radiusSecondary") {
        let (inc, more) = mods(&["AreaOfEffect", "AreaOfEffectSecondary"]);
        let area2 = area_mod(inc, more);
        let r = radius(secondary + extra, area2, radius_mod);
        out.push(("AreaOfEffectModSecondary".into(), area2));
        out.push(("AreaOfEffectRadiusSecondary".into(), r));
        out.push(("AreaOfEffectRadiusSecondaryMetres".into(), r / 10.0));
    }
    if let Some(tertiary) = data_num(skill_data, "radiusTertiary") {
        let (inc, more) = mods(&["AreaOfEffect", "AreaOfEffectTertiary"]);
        let area3 = area_mod(inc, more);
        out.push(("AreaOfEffectModTertiary".into(), area3));
        let base3 = tertiary + extra;
        let r = if data_true(skill_data, "projectileSpeedAppliesToMSAreaOfEffect") {
            let (inc, more) = mods(&["ProjectileSpeed"]);
            let speed = crate::tools::round_dec(crate::tools::round_dec(inc * more, 10), 2);
            out.push(("SpeedModTertiary".into(), speed));
            let deadzone = data_num(skill_data, "radiusSecondary").unwrap_or(0.0);
            molten_strike_tertiary_radius(base3, deadzone, area3, speed)
        } else if let Some(margin) = data_num(skill_data, "radiusTertiaryBaseMargin") {
            // Explosive Trap's smaller explosions: the base radius varies by up to `margin`%.
            let m = margin / 100.0;
            let width = margin * 2.0 + 1.0;
            let mut occurrences: BTreeMap<i64, f64> = BTreeMap::new();
            let mut deviation = 1.0 - m;
            // PoB's `for deviation = 1 - margin, 1 + margin + 0.01, 0.01`.
            while deviation <= 1.0 + m + 0.01 {
                *occurrences.entry((base3 * deviation).floor() as i64).or_default() += 1.0;
                deviation += 0.01;
            }
            let total: f64 =
                occurrences.iter().map(|(r, n)| radius(*r as f64, area3, radius_mod) * n).sum();
            total / width
        } else {
            radius(base3, area3, radius_mod)
        };
        out.push(("AreaOfEffectRadiusTertiary".into(), r));
        out.push(("AreaOfEffectRadiusTertiaryMetres".into(), r / 10.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_and_radius_like_pob() {
        // 50% increased area: radius × sqrt(1.5) = 1.224 → 122%.
        assert_eq!(area_mod(1.5, 1.0), 1.5);
        assert_eq!(radius(20.0, 1.5, 1.0), 24.0);
        // Reduced area below zero is clamped.
        assert_eq!(area_mod(-0.5, 1.0), 0.0);
    }
}
