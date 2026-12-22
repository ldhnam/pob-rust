//! Defences: a port of PoB's `calcs.resistances` and `calcs.defence` (`CalcDefence.lua`).
//!
//! `calcs.defence` runs after `perform` and fills the actor's defensive outputs, in this order:
//! action speed, resistances, block, conversions into regeneration and defences, armour,
//! evasion, energy shield and ward, evade chance, spell suppression, dodge, recovery rates,
//! leech caps, regeneration and degeneration, energy shield recharge, recoup, damage reduction,
//! movement speed, recovery on block, avoidance, and ailments on the actor.
//!
//! A minion runs the same code in the player's place, and reads its parent (the player) for
//! the stats that copy it. The damage estimates that follow in PoB
//! (`calcs.buildDefenceEstimations`: damage taken, maximum hit, effective health) are in
//! [`crate::estimates`].
//!
//! The player can copy some stats from the party tab's members (block, leech rate, movement
//! speed), as a minion copies its parent's.

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_mods::{Mod, ModCfg, ModStorage, ModValue, Tag};
use pob_types::{ModFlags, ModName, ModType, Var};
use serde_json::Value;

use crate::env::{Actor, Env};
use crate::tools::{Q, add, floor_dec, misc, names, replace_mod, round, round_dec};

/// PoB's `resistTypeList`.
const RESISTS: [&str; 4] = ["Fire", "Cold", "Lightning", "Chaos"];

/// PoB's `dmgTypeList`, in conversion order.
const DAMAGE_TYPES: [&str; 5] = ["Physical", "Lightning", "Cold", "Fire", "Chaos"];

/// PoB's `data.elementalAilmentTypeList` and `data.nonElementalAilmentTypeList`.
const ELEMENTAL_AILMENTS: [&str; 7] =
    ["Ignite", "Chill", "Freeze", "Shock", "Scorch", "Brittle", "Sap"];
const NON_ELEMENTAL_AILMENTS: [&str; 2] = ["Bleed", "Poison"];

/// PoB's `data.ailmentTypeList`.
const AILMENTS: [&str; 9] =
    ["Bleed", "Poison", "Ignite", "Chill", "Freeze", "Shock", "Scorch", "Brittle", "Sap"];

fn is_elemental(resist: &str) -> bool {
    matches!(resist, "Fire" | "Cold" | "Lightning")
}

/// A name list with the elemental name added for elements (PoB's
/// `elem.."Resist", isElemental[elem] and "ElementalResist"`).
fn with_elemental<'a>(name: &'a str, elemental: &'a str, elem: &str) -> Vec<&'a str> {
    if is_elemental(elem) { vec![name, elemental] } else { vec![name] }
}

/// PoB's `calcs.actionSpeedMod`.
pub fn action_speed_mod(actor: &Actor, enemy: &Actor, tables: &BTreeMap<String, Value>) -> f64 {
    let q = Q::new(actor, enemy);
    let minimum = q.max("MinimumActionSpeed").unwrap_or(0.0);
    let max_reduction = q.max("MaximumActionSpeedReduction");
    let temporal_chains = q
        .sum(ModType::Inc, &["TemporalChainsActionSpeed"])
        .max(-misc(tables, "TemporalChainsEffectCap"));
    let mut speed = 1.0 + (temporal_chains + q.sum(ModType::Inc, &["ActionSpeed"])) / 100.0;
    speed = speed.max(minimum / 100.0);
    if let Some(reduction) = max_reduction {
        speed = speed.min((100.0 - reduction) / 100.0);
    }
    speed
}

/// PoB's `calcs.resistances`: resistance conversions, then each resistance with its cap.
pub fn resistances(actor: &mut Actor, enemy: &Actor, tables: &BTreeMap<String, Value>) {
    actor.set("PhysicalResist", 0.0);

    // Maximum resistance conversions: the maximum from mods other than the base value.
    for from in RESISTS {
        let mut max_res: Option<f64> = None;
        for to in RESISTS {
            let new = {
                let q = Q::new(actor, enemy);
                let rate = q.sum(ModType::Base, &[&format!("{from}MaxResConvertTo{to}")]) / 100.0;
                if rate == 0.0 {
                    continue;
                }
                let max =
                    *max_res.get_or_insert_with(|| not_base_sum(&q, &format!("{from}ResistMax")));
                (max != 0.0).then_some(max * rate)
            };
            if let Some(v) = new {
                let source = format!("{from} To {to} Max Resistance Conversion");
                add(actor, &format!("{to}ResistMax"), ModType::Base, v, &source);
            }
        }
    }
    // Resistance conversions.
    for from in RESISTS {
        let mut res: Option<f64> = None;
        for to in RESISTS {
            let mut new: Vec<Mod> = Vec::new();
            {
                let q = Q::new(actor, enemy);
                let rate = q.sum(ModType::Base, &[&format!("{from}ResConvertTo{to}")]) / 100.0;
                if rate == 0.0 {
                    continue;
                }
                let r = *res.get_or_insert_with(|| not_base_sum(&q, &format!("{from}Resist")));
                let to_name = ModName::new(&format!("{to}Resist"));
                if r != 0.0 {
                    let source = format!("{from} To {to} Resistance Conversion");
                    new.push(Mod::new(to_name, ModType::Base, r * rate).with_source(&source));
                }
                let from_name = ModName::new(&format!("{from}Resist"));
                for ty in [ModType::Inc, ModType::More] {
                    for row in q.q().tabulate(Some(ty), None, &[from_name]) {
                        let Some(v) = row.value.as_number() else { continue };
                        let mut m = Mod::new(to_name, ty, v * rate);
                        m.source = row.m.source.clone();
                        new.push(m);
                    }
                }
            }
            actor.mod_db.add_list(new);
        }
    }

    // Melding of the Flesh: every maximum elemental resistance is the highest one.
    if Q::new(actor, enemy).flag("ElementalResistMaxIsHighestResistMax") {
        let (highest, highest_type) = {
            let q = Q::new(actor, enemy);
            let mut highest = (0.0, "");
            for elem in RESISTS {
                let max = resist_max(&q, elem, tables);
                if max > highest.0 && is_elemental(elem) {
                    highest = (max, elem);
                }
            }
            highest
        };
        for elem in RESISTS.iter().filter(|e| is_elemental(e)) {
            let source = format!("{highest_type} Melding of the Flesh");
            add(actor, &format!("{elem}ResistMax"), ModType::Override, highest, &source);
        }
    }

    for elem in RESISTS {
        let values = {
            let q = Q::new(actor, enemy);
            let min = misc(tables, "ResistFloor").trunc();
            let max = resist_max(&q, elem, tables).trunc();
            let totem_max_name = format!("Totem{elem}ResistMax");
            let totem_max = q
                .override_number(&totem_max_name)
                .unwrap_or_else(|| {
                    let list = with_elemental(&totem_max_name, "TotemElementalResistMax", elem);
                    q.sum(ModType::Base, &list).min(misc(tables, "MaxResistCap"))
                })
                .trunc();
            let name = format!("{elem}Resist");
            let list = with_elemental(&name, "ElementalResist", elem);
            let (total, dot_total) = match q.override_number(&name) {
                Some(total) => (total, None),
                None => {
                    let base = q.sum(ModType::Base, &list);
                    let inc = q.modv(&list).max(0.0);
                    let dot_cfg = ModCfg { flags: ModFlags::Dot, ..ModCfg::default() };
                    let dot_base = q.sum_cfg(ModType::Base, &dot_cfg, &list);
                    (base * inc, Some(dot_base * inc))
                }
            };
            let totem_name = format!("Totem{elem}Resist");
            let totem_total = q.override_number(&totem_name).unwrap_or_else(|| {
                let list = with_elemental(&totem_name, "TotemElementalResist", elem);
                q.sum(ModType::Base, &list) * q.modv(&list).max(0.0)
            });
            // Fractional resistances are truncated (Lua's `math.modf`).
            let total = total.trunc();
            let dot_total = dot_total.map_or(total, f64::trunc);
            let totem_total = totem_total.trunc();
            (min, max, total, dot_total, totem_max, totem_total)
        };
        let (min, max, total, dot_total, totem_max, totem_total) = values;
        let clamp = |v: f64, max: f64| v.min(max).max(min);
        let final_ = clamp(total, max);
        let totem_final = clamp(totem_total, totem_max);
        actor.set(&format!("{elem}Resist"), final_);
        actor.set(&format!("{elem}ResistTotal"), total);
        actor.set(&format!("{elem}ResistOverCap"), (total - max).max(0.0));
        actor.set(&format!("{elem}ResistOver75"), (final_ - 75.0).max(0.0));
        actor.set(&format!("Missing{elem}Resist"), (max - final_).max(0.0));
        actor.set(&format!("{elem}ResistOverTime"), clamp(dot_total, max));
        actor.set(&format!("Totem{elem}Resist"), totem_final);
        actor.set(&format!("Totem{elem}ResistTotal"), totem_total);
        actor.set(&format!("Totem{elem}ResistOverCap"), (totem_total - totem_max).max(0.0));
        actor.set(&format!("MissingTotem{elem}Resist"), (totem_max - totem_final).max(0.0));
    }
}

/// The sum of `BASE` mods named `name` whose source isn't `Base`.
fn not_base_sum(q: &Q<'_>, name: &str) -> f64 {
    let rows = q.q().tabulate(Some(ModType::Base), None, &[ModName::new(name)]);
    rows.iter()
        .filter(|r| !matches!(&r.m.source, pob_mods::ModSource::Other(s) if s == "Base"))
        .filter_map(|r| r.value.as_number())
        .sum()
}

/// A resistance's maximum: the override, else the sum capped at `MaxResistCap`.
fn resist_max(q: &Q<'_>, elem: &str, tables: &BTreeMap<String, Value>) -> f64 {
    let name = format!("{elem}ResistMax");
    q.override_number(&name).unwrap_or_else(|| {
        let list = with_elemental(&name, "ElementalResistMax", elem);
        q.sum(ModType::Base, &list).min(misc(tables, "MaxResistCap"))
    })
}

/// A config tab number (PoB's `env.configInput[name]`).
pub(crate) fn config_number(env: &Env<'_>, name: &str) -> Option<f64> {
    match env.config_input.get(name) {
        Some(ConfigValue::Number(n)) => Some(*n),
        _ => None,
    }
}

/// Changes a chance by luck: lucky rolls twice and takes the better, unlucky the worse, and
/// Unexciting takes the median of three (PoB's block and suppression rolls).
fn apply_rolls(chance_percent: f64, rolls: f64, unexciting: bool) -> f64 {
    if rolls == 0.0 {
        return chance_percent;
    }
    let p = chance_percent / 100.0;
    if unexciting {
        (3.0 * p.powi(2) - 2.0 * p.powi(3)) * 100.0
    } else if rolls > 0.0 {
        (1.0 - (1.0 - p).powf(rolls + 1.0)) * 100.0
    } else {
        p.powf(rolls.abs()) * chance_percent
    }
}

/// The extra rolls for a chance: lucky +1, unlucky −1, doubled by Extreme Luck, or the config
/// tab's "unlucky worst of" setting for effective health.
fn rolls(env: &Env<'_>, q: &Q<'_>, lucky: &str, unlucky: &str) -> f64 {
    let mut rolls = 0.0;
    if env.mode_effective {
        if q.flag(lucky) {
            rolls += 1.0;
        }
        if q.flag(unlucky) {
            rolls -= 1.0;
        }
        if q.flag("ExtremeLuck") {
            rolls *= 2.0;
        }
    }
    if let Some(worst_of) = config_number(env, "EHPUnluckyWorstOf")
        && worst_of != 1.0
    {
        rolls = -worst_of / 2.0;
    }
    rolls
}

/// PoB's `calcs.hitChance`: the chance for a hit with `accuracy` to hit `evasion`.
pub fn hit_chance(evasion: f64, accuracy: f64) -> f64 {
    if accuracy < 0.0 {
        return 5.0;
    }
    let raw = accuracy / (accuracy + (evasion / 5.0).powf(0.9)) * 125.0;
    round(raw).clamp(5.0, 100.0)
}

/// Resistances the player gives the minion (`ResistanceAddedToMinions`): a share of each of the
/// player's resistances, rounded down.
fn resistances_added_to_minion(env: &mut Env<'_>) {
    if env.minion.is_none() {
        return;
    }
    let rows: Vec<(f64, pob_mods::ModSource)> = Q::player(env)
        .q()
        .tabulate(Some(ModType::Base), None, &names(&["ResistanceAddedToMinions"]))
        .into_iter()
        .map(|r| (r.value.as_number().unwrap_or(0.0), r.m.source.clone()))
        .collect();
    if rows.iter().map(|(v, _)| v).sum::<f64>() <= 0.0 {
        return;
    }
    let mut mods = Vec::new();
    for (value, source) in rows {
        for element in ["Fire", "Cold", "Lightning", "Chaos"] {
            let fin = env.player.out(&format!("{element}Resist"));
            let mut m = pob_mods::Mod::new(
                pob_types::ModName::new(&format!("{element}Resist")),
                ModType::Base,
                (fin * value / 100.0).floor(),
            );
            m.source = source.clone();
            mods.push(m);
        }
    }
    if let Some(minion) = env.minion.as_mut() {
        minion.actor.mod_db.add_list(mods);
    }
}

/// PoB's `calcs.defence` for the player (see the file comment).
pub fn defence(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let speed = action_speed_mod(&env.player, &env.enemy, tables);
    env.player.set("ActionSpeedMod", speed);
    resistances(&mut env.player, &env.enemy, tables);
    resistances_added_to_minion(env);
    // A minion's life and mana again, then its (empty) reservation, now its resistances are
    // known (PoB's "Formless Inferno" step).
    if env.parent.is_some() {
        crate::perform::life_and_mana(&mut env.player, &env.enemy, tables);
        let reserved = crate::perform::Reserved::default();
        crate::perform::life_mana_reservation(
            &mut env.player,
            &env.enemy,
            &reserved,
            false,
            tables,
        );
    }
    block(env, tables);
    conversions_into_defences(env);
    primary_defences(env, tables);
    suppression_and_dodge(env, tables);
    recovery(env, tables);
    regeneration(env);
    energy_shield_recharge(env, tables);
    recoup(env);
    misc_defences(env, tables);
    ailments_on_self(env);
}

/// Attack and spell block, and their effective values against the enemy.
fn block(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let cap = misc(tables, "BlockChanceCap");
    let attack: [(&str, f64); 5] = {
        let q = Q::player(env);
        // A minion's parent (the player), while the minion is calculated.
        let parent = env.parent.as_deref();
        let mut block_max = q.sum(ModType::Base, &["BlockChanceMax"]).min(cap);
        // The party member's (PoB's `actor.partyMembers`: the player's only).
        let party = env.player.party.as_deref();
        if q.flag("MaximumBlockAttackChanceIsEqualToParent")
            && let Some(p) = parent
        {
            block_max = p.out("BlockChanceMax");
        } else if q.flag("MaximumBlockAttackChanceIsEqualToPartyMember")
            && let Some(v) = party.and_then(|p| p.out("BlockChanceMax"))
        {
            block_max = v;
        }
        // The shield's (or shields') block chance.
        let shield_block: f64 = ["Weapon 2", "Weapon 3"]
            .iter()
            .filter_map(|s| env.gear.items.get(*s)?.mods.as_ref()?.armour_data.as_ref())
            .map(|d| d.get("BlockChance").and_then(Value::as_f64).unwrap_or(0.0))
            .sum();
        // With Necromantic Aegis the shield's block goes to minions, so the player's own
        // `ReplaceShieldBlock` doesn't apply.
        let aegis = env.keystones_added.contains("Necromantic Aegis");
        let replace = if aegis { None } else { q.override_number("ReplaceShieldBlock") };
        let mut base_block = replace.unwrap_or(shield_block);
        // A minion with the Aegis shield takes the player's shield block override.
        if aegis
            && let Some(p) = parent
            && let Some(r) = pob_mods::ModQuery::new(&p.mod_db)
                .override_number(None, &names(&["ReplaceShieldBlock"]))
        {
            base_block = r;
        }
        let inc = q.sum(ModType::Inc, &["BlockChance"]);
        let more = q.more("BlockChance");
        let block_from_parent =
            q.flag("BlockAttackChanceIsEqualToParent").then_some(parent).flatten();
        let block_from_party = party
            .and_then(|p| p.out("BlockChance"))
            .filter(|_| q.flag("BlockAttackChanceIsEqualToPartyMember"));
        let (block, block_over_cap) = if let Some(p) = block_from_parent {
            (p.out("BlockChance").min(block_max), 0.0)
        } else if let Some(v) = block_from_party {
            (v.min(block_max), 0.0)
        } else if q.flag("MaxBlockIfNotBlockedRecently") {
            (block_max, 0.0)
        } else {
            let total = round(
                (base_block + q.sum(ModType::Base, &["BlockChance"])) * (1.0 + inc / 100.0) * more,
            );
            (total.min(block_max), (total - block_max).max(0.0))
        };
        let projectile =
            q.sum(ModType::Base, &["ProjectileBlockChance"]) * q.modv(&["BlockChance"]);
        let projectile_block = (block + projectile).min(block_max);
        [
            ("BlockChanceMax", block_max),
            ("BlockChanceOverCap", block_over_cap),
            ("ShieldBlockChance", shield_block),
            ("BlockChance", block),
            ("ProjectileBlockChance", projectile_block),
        ]
    };
    // Saved before spell block is worked out: its mods can depend on attack block ("+1% Chance to
    // Block Spell Damage per 5% Chance to Block Attack Damage").
    for (name, value) in attack {
        env.player.set(name, value);
    }
    let [block_max, block_over_cap, _, mut block, mut projectile_block] = attack.map(|(_, v)| v);
    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = Q::player(env);
        let enemy = Q::enemy(env);
        let inc = q.sum(ModType::Inc, &["BlockChance"]);
        let more = q.more("BlockChance");
        let spell_max = if q.flag("SpellBlockChanceMaxIsBlockChanceMax") {
            block_max
        } else {
            q.sum(ModType::Base, &["SpellBlockChanceMax"]).min(cap)
        };
        let (mut spell, mut spell_projectile, spell_over_cap) =
            if q.flag("MaxSpellBlockIfNotBlockedRecently") {
                (spell_max, spell_max, 0.0)
            } else if q.flag("SpellBlockChanceIsBlockChance") {
                (block, projectile_block, block_over_cap)
            } else {
                let total =
                    round(q.sum(ModType::Base, &["SpellBlockChance"]) * (1.0 + inc / 100.0) * more);
                let spell = total.min(spell_max);
                let extra = q.sum(ModType::Base, &["ProjectileSpellBlockChance"])
                    * q.modv(&["SpellBlockChance"]);
                (spell, (spell + extra).min(spell_max).max(0.0), (total - spell_max).max(0.0))
            };
        if q.flag("CannotBlockAttacks") {
            block = 0.0;
            projectile_block = 0.0;
        }
        if q.flag("CannotBlockSpells") {
            spell = 0.0;
            spell_projectile = 0.0;
        }
        out.extend([
            ("SpellBlockChanceOverCap".to_string(), spell_over_cap),
            ("BlockChance".to_string(), block),
            ("ProjectileBlockChance".to_string(), projectile_block),
            ("SpellBlockChanceMax".to_string(), spell_max),
            ("SpellBlockChance".to_string(), spell),
            ("SpellProjectileBlockChance".to_string(), spell_projectile),
        ]);
        let mut effective_sum = 0.0;
        let values = [block, projectile_block, spell, spell_projectile];
        for (kind, value) in [
            "BlockChance",
            "ProjectileBlockChance",
            "SpellBlockChance",
            "SpellProjectileBlockChance",
        ]
        .iter()
        .zip(values)
        {
            let mut effective = if env.mode_effective {
                (value - enemy.sum(ModType::Base, &["reduceEnemyBlock"])).max(0.0)
            } else {
                value
            };
            let r = rolls(env, &q, &format!("{kind}IsLucky"), &format!("{kind}IsUnlucky"));
            effective = apply_rolls(effective, r, q.flag("Unexciting"));
            effective_sum += effective;
            out.push((format!("Effective{kind}"), effective));
        }
        out.push(("EffectiveAverageBlockChance".to_string(), effective_sum / 4.0));
        out.push(("BlockEffect".to_string(), 100.0 - q.sum(ModType::Base, &["BlockEffect"])));
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
    let effect = env.player.out("BlockEffect");
    if effect != 0.0 {
        env.player.set_bool("ShowBlockEffect", true);
        env.player.set("DamageTakenOnBlock", 100.0 - effect);
    }
}

/// Mods that turn one stat's increases into another's: light radius into life regeneration,
/// mana regeneration and armour into energy shield recharge, and resistances or spell block
/// into defences.
fn conversions_into_defences(env: &mut Env<'_>) {
    let conversions = [
        ("LightRadius", "LifeRegen", "LightRadiusAppliesToLifeRegen"),
        ("ManaRegen", "EnergyShieldRecharge", "ManaRegenAppliesToEnergyShieldRecharge"),
    ];
    for (from, to, flag) in conversions {
        let new = {
            let q = Q::player(env);
            let multiplier = q.max(flag).unwrap_or(0.0) / 100.0;
            if multiplier == 0.0 {
                continue;
            }
            increases_as(&q, &[from], to, multiplier)
        };
        env.player.mod_db.add_list(new);
    }
    let new = {
        let q = Q::player(env);
        if q.flag("ArmourAppliesToEnergyShieldRecharge") {
            let multiplier =
                q.max("ImprovedArmourAppliesToEnergyShieldRecharge").unwrap_or(100.0) / 100.0;
            increases_as(
                &q,
                &["Armour", "ArmourAndEvasion", "Defences"],
                "EnergyShieldRecharge",
                multiplier,
            )
        } else {
            Vec::new()
        }
    };
    env.player.mod_db.add_list(new);

    // A defence increased by a resistance or by spell block: the first flag's source.
    let p = &env.player;
    let by_output = [
        ("ArmourIncreasedByUncappedFireRes", "Armour", p.out("FireResistTotal")),
        ("ArmourIncreasedByOvercappedFireRes", "Armour", p.out("FireResistOverCap")),
        ("EvasionRatingIncreasedByUncappedColdRes", "Evasion", p.out("ColdResistTotal")),
        ("EvasionRatingIncreasedByOvercappedColdRes", "Evasion", p.out("ColdResistOverCap")),
        (
            "EnergyShieldIncreasedByChanceToBlockSpellDamage",
            "EnergyShield",
            p.out("SpellBlockChance"),
        ),
        ("EnergyShieldIncreasedByChaosResistance", "EnergyShield", p.out("ChaosResist")),
    ];
    for (flag, stat, value) in by_output {
        let source = {
            let q = Q::player(env);
            if !q.flag(flag) {
                continue;
            }
            let rows = q.q().tabulate(Some(ModType::Flag), None, &[ModName::new(flag)]);
            rows.first().map(|r| r.m.source.clone())
        };
        let mut m = Mod::new(ModName::new(stat), ModType::Inc, value);
        m.source = source.unwrap_or_default();
        env.player.mod_db.add_mod(m);
    }
}

/// Copies of the `INC` mods named `from`, as `to` at `multiplier` of their value (rounded down),
/// with PoB's `calcLib.getConvertedModTags(mod, multiplier)` tags.
fn increases_as(q: &Q<'_>, from: &[&str], to: &str, multiplier: f64) -> Vec<Mod> {
    let rows = q.q().tabulate(Some(ModType::Inc), None, &names(from));
    rows.into_iter()
        .filter_map(|row| {
            let v = row.m.value.as_number()?;
            let mut m = Mod::new(ModName::new(to), ModType::Inc, (v * multiplier).floor())
                .with_flags(row.m.flags)
                .with_keyword_flags(row.m.keyword_flags);
            m.source = row.m.source.clone();
            m.tags = row
                .m
                .tags
                .iter()
                .map(|t| {
                    let mut copy = t.clone();
                    if let Tag::Multiplier { limit_total: true, limit, .. }
                    | Tag::PerStat { limit_total: true, limit, .. } = &mut copy
                    {
                        *limit = limit.map(|l| l * multiplier);
                    }
                    copy
                })
                .collect();
            Some(m)
        })
        .collect()
}

/// The slots whose items give armour, evasion, energy shield and ward, in PoB's order.
const DEFENCE_SLOTS: [&str; 6] =
    ["Helmet", "Gloves", "Boots", "Body Armour", "Weapon 2", "Weapon 3"];

/// Armour, evasion, energy shield and ward, and the chance to evade enemy attacks.
fn primary_defences(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let mut out: Vec<(&str, f64)> = Vec::new();
    let capping_es: Option<bool>;
    {
        let q = Q::player(env);
        let iron_reflexes = q.flag("IronReflexes");
        let (mut ward, mut energy_shield, mut armour, mut evasion) = (0.0, 0.0, 0.0, 0.0);
        let (mut gear_ward, mut gear_es, mut gear_armour, mut gear_evasion) = (0.0, 0.0, 0.0, 0.0);
        let energy_shield_to_ward = q.flag("EnergyShieldToWard");
        // Each piece of gear's own defences, with the mods for that slot.
        for slot in DEFENCE_SLOTS {
            let Some(data) =
                env.gear.items.get(slot).and_then(|i| i.mods.as_ref()?.armour_data.as_ref())
            else {
                continue;
            };
            let cfg = pob_mods::ModCfg { slot_name: Some(slot.to_string()), ..Default::default() };
            let c = Some(&cfg);
            let modv = |list: &[&str]| {
                let list = names(list);
                (1.0 + q.q().sum(ModType::Inc, c, &list) / 100.0) * q.q().more(c, &list)
            };
            let value = |k: &str| data.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            let gain = |what: &str| !q.flag(&format!("GainNo{what}From{slot}"));
            let es_base = if gain("EnergyShield") { value("EnergyShield") } else { 0.0 };
            let mut armour_base = if gain("Armour") { value("Armour") } else { 0.0 };
            let mut evasion_base = if gain("Evasion") && !(!gain("Armour") && iron_reflexes) {
                value("Evasion")
            } else {
                0.0
            };
            let mut ward_base = if gain("Ward") { value("Ward") } else { 0.0 };
            if slot == "Body Armour" && q.flag("ConvertBodyArmourArmourEvasionToWard") {
                let conversion = (q.sum(ModType::Base, &["BodyArmourArmourEvasionToWardPercent"])
                    / 100.0)
                    .min(1.0);
                let (armour_conv, evasion_conv) =
                    (armour_base * conversion, evasion_base * conversion);
                armour_base -= armour_conv;
                evasion_base -= evasion_conv;
                ward_base += evasion_conv + armour_conv;
            }
            if ward_base > 0.0 {
                if energy_shield_to_ward {
                    let inc =
                        q.q().sum(ModType::Inc, c, &names(&["Ward", "Defences", "EnergyShield"]));
                    let more = q.q().more(c, &names(&["Ward", "Defences"]));
                    ward += ward_base * (1.0 + inc / 100.0) * more;
                } else {
                    ward += ward_base * modv(&["Ward", "Defences"]);
                }
                gear_ward += ward_base;
            }
            if es_base > 0.0 {
                if energy_shield_to_ward {
                    energy_shield += es_base * q.q().more(c, &names(&["EnergyShield", "Defences"]));
                    gear_es += es_base;
                } else if !q.flag("ConvertArmourESToLife") {
                    let es_armour = format!("{slot}ESAndArmour");
                    energy_shield += es_base * modv(&["EnergyShield", "Defences", &es_armour]);
                    gear_es += es_base;
                }
            }
            if armour_base > 0.0 {
                let es_armour = format!("{slot}ESAndArmour");
                armour +=
                    armour_base * modv(&["Armour", "ArmourAndEvasion", "Defences", &es_armour]);
                gear_armour += armour_base;
            }
            if evasion_base > 0.0 {
                gear_evasion += evasion_base;
                if iron_reflexes {
                    armour +=
                        evasion_base * modv(&["Armour", "Evasion", "ArmourAndEvasion", "Defences"]);
                } else {
                    evasion += evasion_base * modv(&["Evasion", "ArmourAndEvasion", "Defences"]);
                }
            }
        }

        let ward_base = q.sum(ModType::Base, &["Ward"]);
        if ward_base > 0.0 {
            if energy_shield_to_ward {
                let inc = q.sum(ModType::Inc, &["Ward", "Defences", "EnergyShield"]);
                ward += ward_base * (1.0 + inc / 100.0) * q.more_of(&["Ward", "Defences"]);
            } else {
                ward += ward_base * q.modv(&["Ward", "Defences"]);
            }
        }
        let es_base = q.sum(ModType::Base, &["EnergyShield"]);
        if es_base > 0.0 {
            energy_shield += if energy_shield_to_ward {
                es_base * q.more_of(&["EnergyShield", "Defences"])
            } else {
                es_base * q.modv(&["EnergyShield", "Defences"])
            };
        }
        let armour_base = q.sum(ModType::Base, &["Armour", "ArmourAndEvasion"]);
        if armour_base > 0.0 {
            armour += armour_base * q.modv(&["Armour", "ArmourAndEvasion", "Defences"]);
        }
        let evasion_base = q.sum(ModType::Base, &["Evasion", "ArmourAndEvasion"]);
        if evasion_base > 0.0 {
            if iron_reflexes {
                armour +=
                    evasion_base * q.modv(&["Armour", "Evasion", "ArmourAndEvasion", "Defences"]);
            } else {
                evasion += evasion_base * q.modv(&["Evasion", "ArmourAndEvasion", "Defences"]);
            }
        }
        let mana_to_armour = q.sum(ModType::Base, &["ManaConvertToArmour"]);
        if mana_to_armour > 0.0 {
            let base = 2.0 * q.sum(ModType::Base, &["Mana"]) * mana_to_armour / 100.0;
            armour += base * q.modv(&["Mana", "Armour", "ArmourAndEvasion", "Defences"]);
        }
        let mana_to_es = q.sum(ModType::Base, &["ManaGainAsEnergyShield"]);
        if mana_to_es > 0.0 {
            let base = q.sum(ModType::Base, &["Mana"]) * mana_to_es / 100.0;
            energy_shield += base * q.modv(&["Mana", "EnergyShield", "Defences"]);
        }
        let ci = q.flag("ChaosInoculation");
        let life_to_armour = q.sum(ModType::Base, &["LifeGainAsArmour"]);
        if life_to_armour > 0.0 {
            let base = q.sum(ModType::Base, &["Life"]) * life_to_armour / 100.0;
            armour += if ci {
                1.0
            } else {
                base * q.modv(&["Life", "Armour", "ArmourAndEvasion", "Defences"])
            };
        }
        let life_to_es =
            q.sum(ModType::Base, &["LifeConvertToEnergyShield", "LifeGainAsEnergyShield"]);
        if life_to_es > 0.0 {
            let base = q.sum(ModType::Base, &["Life"]) * life_to_es / 100.0;
            energy_shield +=
                if ci { 1.0 } else { base * q.modv(&["Life", "EnergyShield", "Defences"]) };
        }
        let evasion_to_armour = q.sum(ModType::Base, &["EvasionGainAsArmour"]);
        if evasion_to_armour > 0.0 {
            let base = (q.sum(ModType::Base, &["Evasion", "ArmourAndEvasion"]) + gear_evasion)
                * evasion_to_armour
                / 100.0;
            armour += base * q.modv(&["Evasion", "Armour", "ArmourAndEvasion", "Defences"]);
        }
        let energy_shield =
            q.override_number("EnergyShield").unwrap_or_else(|| round(energy_shield).max(0.0));
        let armour = q.override_number("Armour").unwrap_or_else(|| round(armour).max(0.0));
        let melee_evasion = round(evasion * q.modv(&["MeleeEvasion"])).max(0.0);
        let projectile_evasion = round(evasion * q.modv(&["ProjectileEvasion"])).max(0.0);
        let evasion = round(evasion).max(0.0);
        let ward = ward.floor().max(0.0);

        // Whether energy shield recovery is capped (by armour, evasion or the config's low
        // energy shield), as PoB's `a and b or c and d or e`.
        let armour_cap = q.flag("ArmourESRecoveryCap");
        let evasion_cap = q.flag("EvasionESRecoveryCap");
        let low_es = match env.config_input.get("conditionLowEnergyShield") {
            Some(ConfigValue::Bool(b)) => Some(*b),
            _ => None,
        };
        capping_es =
            if (armour_cap && armour < energy_shield) || (evasion_cap && evasion < energy_shield) {
                Some(true)
            } else {
                low_es
            };
        let recovery_cap = if capping_es == Some(true) {
            let cap = if armour_cap && evasion_cap {
                armour.min(evasion)
            } else if armour_cap {
                armour
            } else if evasion_cap {
                evasion
            } else {
                energy_shield
            };
            if low_es == Some(true) {
                (energy_shield * misc(tables, "LowPoolThreshold")).min(cap)
            } else {
                cap
            }
        } else {
            energy_shield
        };

        out.extend([
            ("EnergyShield", energy_shield),
            ("Armour", armour),
            ("Evasion", evasion),
            ("MeleeEvasion", melee_evasion),
            ("ProjectileEvasion", projectile_evasion),
            ("LowestOfArmourAndEvasion", armour.min(evasion)),
            ("Ward", ward),
            ("Gear:Ward", gear_ward),
            ("Gear:EnergyShield", gear_es),
            ("Gear:Armour", gear_armour),
            ("Gear:Evasion", gear_evasion),
            ("EnergyShieldRecoveryCap", recovery_cap),
        ]);

        // Evade chance.
        let enemy = Q::enemy(env);
        if q.flag("CannotEvade") || enemy.flag("CannotBeEvaded") {
            out.extend([
                ("EvadeChance", 0.0),
                ("MeleeEvadeChance", 0.0),
                ("ProjectileEvadeChance", 0.0),
            ]);
        } else if q.flag("AlwaysEvade") {
            out.extend([
                ("EvadeChance", 100.0),
                ("MeleeEvadeChance", 100.0),
                ("ProjectileEvadeChance", 100.0),
            ]);
        } else {
            let accuracy = round(enemy.val("Accuracy"));
            let evade_chance = q.sum(ModType::Base, &["EvadeChance"]);
            let hit_chance_mod = enemy.modv(&["HitChance"]);
            let (mut stat, mut melee_stat, mut projectile_stat) =
                (evasion, melee_evasion, projectile_evasion);
            if q.flag("EvadeChanceBasedOnWard") {
                let multiplier =
                    q.override_number("EvadeChanceBasedOnWardPercent").unwrap_or(0.0) / 100.0;
                stat = ward * multiplier;
                melee_stat = stat;
                projectile_stat = stat;
            }
            let cap = misc(tables, "EvadeChanceCap");
            let evade =
                |stat: f64| 100.0 - (hit_chance(stat, accuracy) - evade_chance) * hit_chance_mod;
            let melee = (evade(melee_stat) * q.modv(&["EvadeChance", "MeleeEvadeChance"]))
                .min(cap)
                .max(0.0);
            let projectile = (evade(projectile_stat)
                * q.modv(&["EvadeChance", "ProjectileEvadeChance"]))
            .min(cap)
            .max(0.0);
            out.extend([("MeleeEvadeChance", melee), ("ProjectileEvadeChance", projectile)]);
            if melee != projectile {
                out.push(("EvadeChance", evade(stat)));
                out.push(("splitEvade", 1.0));
            } else {
                out.push(("EvadeChance", melee));
                out.push(("noSplitEvade", 1.0));
            }
        }
    }
    for (name, value) in out {
        match name {
            "splitEvade" | "noSplitEvade" => env.player.set_bool(name, true),
            _ => env.player.set(name, value),
        }
    }
    if let Some(capping) = capping_es {
        env.player.set_bool("CappingES", capping);
    }
}

/// Spell suppression and dodge.
fn suppression_and_dodge(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let suppression = Q::player(env).sum(ModType::Base, &["SpellSuppressionChance"]);
    // Acrobatics: spell suppression becomes spell dodge.
    if Q::player(env).flag("ConvertSpellSuppressionToSpellDodge") {
        add(&mut env.player, "SpellDodgeChance", ModType::Base, suppression / 2.0, "Acrobatics");
    }
    let mut out: Vec<(&str, f64)> = Vec::new();
    {
        let q = Q::player(env);
        let enemy = Q::enemy(env);
        let total = q.override_number("SpellSuppressionChance").unwrap_or(suppression);
        let cap = misc(tables, "SuppressionChanceCap");
        let chance = total.min(cap);
        let effect = (misc(tables, "SuppressionEffect")
            + q.sum(ModType::Base, &["SpellSuppressionEffect"]))
        .max(0.0);
        let mut effective = if enemy.flag("CannotBeSuppressed") { 0.0 } else { chance };
        let r = rolls(env, &q, "SpellSuppressionChanceIsLucky", "SpellSuppressionChanceIsUnlucky");
        effective = apply_rolls(effective, r, q.flag("Unexciting"));
        out.extend([
            ("SpellSuppressionChance", chance),
            ("SpellSuppressionEffect", effect),
            ("EffectiveSpellSuppressionChance", effective),
            ("SpellSuppressionChanceOverCap", (total - cap).max(0.0)),
        ]);

        let attack_dodge = q.sum(ModType::Base, &["AttackDodgeChance"]);
        let spell_dodge = q.sum(ModType::Base, &["SpellDodgeChance"]);
        let attack_max = misc(tables, "DodgeChanceCap");
        let spell_max = q
            .override_number("SpellDodgeChanceMax")
            .unwrap_or_else(|| q.sum(ModType::Base, &["SpellDodgeChanceMax"]));
        let reduce = enemy.sum(ModType::Base, &["reduceEnemyDodge"]);
        let cannot = enemy.flag("CannotBeDodged");
        let effective = |total: f64, max: f64| {
            if cannot { 0.0 } else { (total - reduce).max(0.0).min(max) }
        };
        let mut effective_attack = effective(attack_dodge, attack_max);
        let mut effective_spell = effective(spell_dodge, spell_max);
        if env.mode_effective && q.flag("DodgeChanceIsUnlucky") {
            effective_attack = effective_attack / 100.0 * effective_attack;
            effective_spell = effective_spell / 100.0 * effective_spell;
        }
        out.extend([
            ("AttackDodgeChance", attack_dodge.min(attack_max)),
            ("EffectiveAttackDodgeChance", effective_attack),
            ("SpellDodgeChance", spell_dodge.min(spell_max)),
            ("EffectiveSpellDodgeChance", effective_spell),
            ("AttackDodgeChanceOverCap", (attack_dodge - attack_max).max(0.0)),
            ("SpellDodgeChanceOverCap", (spell_dodge - spell_max).max(0.0)),
        ]);
    }
    for (name, value) in out {
        env.player.set(name, value);
    }
}

/// Missing life for Petrified Blood, recovery rate modifiers and leech caps.
fn recovery(env: &mut Env<'_>, _tables: &BTreeMap<String, Value>) {
    let mut out: Vec<(&str, f64)> = Vec::new();
    {
        let p = &env.player;
        let q = Q::player(env);
        let mut missing_life = 0.0;
        let petrified = q.q().get_condition(Var::new("AffectedByPetrifiedBlood"), None, false);
        let unreserved = p.out("LifeUnreserved");
        if petrified && unreserved > 0.0 {
            let current = unreserved.min(p.out("Life") * p.out("LowLifePercentage") / 100.0);
            missing_life = 100.0 * (unreserved - current) / unreserved;
        }
        out.push((
            "MissingUnreservedLifePercent",
            q.override_number("MissingUnreservedLifePercent").unwrap_or(missing_life),
        ));
        let life_rate = if q.flag("CannotRecoverLifeOutsideLeech") {
            1.0
        } else {
            q.modv(&["LifeRecoveryRate"])
        };
        out.extend([
            ("LifeRecoveryRateMod", life_rate),
            ("ManaRecoveryRateMod", q.modv(&["ManaRecoveryRate"])),
            ("EnergyShieldRecoveryRateMod", q.modv(&["EnergyShieldRecoveryRate"])),
        ]);
        let (life, es, mana) = (p.out("Life"), p.out("EnergyShield"), p.out("Mana"));
        // Vampiric Link: a minion's maximum leech rate is its parent's, a player's the party
        // member's.
        let party = env.player.party.as_deref().and_then(|p| p.out("MaxLifeLeechRatePercent"));
        let life_rate_percent = match (env.parent.as_deref(), party) {
            (Some(parent), _) if q.flag("MaximumLifeLeechIsEqualToParent") => {
                parent.out("MaxLifeLeechRatePercent")
            }
            (_, Some(v)) if q.flag("MaximumLifeLeechIsEqualToPartyMember") => v,
            _ => q.val("MaxLifeLeechRate"),
        };
        out.extend([
            ("MaxLifeLeechInstance", life * q.val("MaxLifeLeechInstance") / 100.0),
            ("MaxLifeLeechRatePercent", life_rate_percent),
            ("MaxLifeLeechRate", life * life_rate_percent / 100.0),
            ("MaxEnergyShieldLeechInstance", es * q.val("MaxEnergyShieldLeechInstance") / 100.0),
            ("MaxEnergyShieldLeechRate", es * q.val("MaxEnergyShieldLeechRate") / 100.0),
            ("MaxManaLeechInstance", mana * q.val("MaxManaLeechInstance") / 100.0),
            ("MaxManaLeechRate", mana * q.val("MaxManaLeechRate") / 100.0),
        ]);
    }
    for (name, value) in out {
        env.player.set(name, value);
    }
}

/// Regeneration, degeneration and recovery of mana, life, energy shield and rage.
fn regeneration(env: &mut Env<'_>) {
    const RESOURCES: [&str; 4] = ["Mana", "Life", "Energy Shield", "Rage"];
    for (i, resource_name) in RESOURCES.iter().enumerate() {
        let resource = resource_name.replace(' ', "");
        let pool = env.player.out(&resource);
        let recovery_rate_mod = match env.player.output.get(&format!("{resource}RecoveryRateMod")) {
            Some(crate::env::OutputValue::Num(n)) => *n,
            _ => 1.0,
        };
        let regen_name = format!("{resource}Regen");
        let (mut inc, more, no_regen, zealots_oath) = {
            let q = Q::player(env);
            (
                q.sum(ModType::Inc, &[&regen_name]),
                q.more(&regen_name),
                q.flag(&format!("No{resource}Regen")) || q.flag(&format!("CannotGain{resource}")),
                resource == "Life" && q.flag("ZealotsOath"),
            )
        };
        let mut regen_rate = 0.0;
        if no_regen {
            env.player.set(&regen_name, 0.0);
        } else if zealots_oath {
            env.player.set("LifeRegen", 0.0);
            let (base, percent) = {
                let q = Q::player(env);
                (q.sum(ModType::Base, &["LifeRegen"]), q.sum(ModType::Base, &["LifeRegenPercent"]))
            };
            if base > 0.0 {
                add(&mut env.player, "EnergyShieldRegen", ModType::Base, base, "Zealot's Oath");
            }
            if percent > 0.0 {
                let p = &mut env.player;
                add(p, "EnergyShieldRegenPercent", ModType::Base, percent, "Zealot's Oath");
            }
        } else {
            // Legacy chain breaker: increased regeneration applies to a later resource instead.
            if inc != 0.0 {
                for later in &RESOURCES[i + 1..] {
                    let later_key = later.replace(' ', "");
                    let flag = format!("{resource}RegenTo{later_key}Regen");
                    if Q::player(env).flag(&flag) {
                        let source = format!("{resource_name} instead applies to {later}");
                        add(
                            &mut env.player,
                            &format!("{later_key}Regen"),
                            ModType::Inc,
                            inc,
                            &source,
                        );
                        inc = 0.0;
                    }
                }
            }
            if resource == "Life" {
                let (conversion, base, percent) = {
                    let q = Q::player(env);
                    (
                        q.sum(ModType::Base, &["LifeRegenAppliesToEnergyShield"]),
                        q.sum(ModType::Base, &["LifeRegen"]),
                        q.sum(ModType::Base, &["LifeRegenPercent"]),
                    )
                };
                if conversion > 0.0 {
                    let c = conversion.min(100.0) / 100.0;
                    let src = "Life Regen to ES Regen";
                    let p = &mut env.player;
                    add(p, "EnergyShieldRegen", ModType::Base, floor_dec(base * c, 2), src);
                    add(
                        p,
                        "EnergyShieldRegenPercent",
                        ModType::Base,
                        floor_dec(percent * c, 2),
                        src,
                    );
                }
            }
            let base_regen = {
                let q = Q::player(env);
                q.sum(ModType::Base, &[&regen_name])
                    + pool * q.sum(ModType::Base, &[&format!("{resource}RegenPercent")]) / 100.0
            };
            let regen = base_regen * (1.0 + inc / 100.0) * more;
            if regen != 0.0 {
                // Pious Path: regeneration also recovers a later resource.
                for later in &RESOURCES[i + 1..] {
                    let later_key = later.replace(' ', "");
                    if Q::player(env).flag(&format!("{resource}RegenerationRecovers{later_key}")) {
                        let source = format!("{resource_name} Regeneration Recovers {later}");
                        add(
                            &mut env.player,
                            &format!("{later_key}Recovery"),
                            ModType::Base,
                            regen,
                            &source,
                        );
                    }
                }
            }
            regen_rate = round_dec(regen * recovery_rate_mod, 1);
            env.player.set(&regen_name, regen_rate);
        }
        env.player.set(&format!("{resource}RegenInc"), inc);
        let (degen, recovery, unaffected) = {
            let q = Q::player(env);
            let mut base = q.sum(ModType::Base, &[&format!("{resource}Degen")])
                + pool * q.sum(ModType::Base, &[&format!("{resource}DegenPercent")]) / 100.0;
            let tincture = q.sum(ModType::Base, &[&format!("{resource}DegenPercentTincture")]);
            // A tincture degenerates at least 1 per stack.
            base += (pool * tincture / 100.0).max(tincture);
            let degen =
                if base > 0.0 { base * q.modv(&[&format!("{resource}Degen")]) } else { 0.0 };
            (
                degen,
                q.sum(ModType::Base, &[&format!("{resource}Recovery")]) * recovery_rate_mod,
                q.flag(&format!("UnaffectedBy{resource}Regen")),
            )
        };
        env.player.set(&format!("{resource}Degen"), degen);
        env.player.set(&format!("{resource}Recovery"), recovery);
        let regen_recovery = (if unaffected { 0.0 } else { regen_rate }) - degen + recovery;
        env.player.set(&format!("{resource}RegenRecovery"), regen_recovery);
        if regen_recovery > 0.0 {
            let m = Mod::new(
                ModName::new(&format!("Condition:CanGain{resource}")),
                ModType::Flag,
                ModValue::Bool(true),
            )
            .with_source(&format!("{resource_name}Regen"));
            env.player.mod_db.add_mod(m);
        }
        let percent = if pool > 0.0 { round_dec(regen_recovery / pool * 100.0, 1) } else { 0.0 };
        env.player.set(&format!("{resource}RegenPercent"), percent);
    }
}

/// Energy shield recharge (or life recharge with Eternal Youth).
fn energy_shield_recharge(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let mut out: Vec<(&str, f64)> = Vec::new();
    let (applies_to_life, to_es) = {
        let q = Q::player(env);
        // PoB's `Flag(a) and not Flag(b)`: nil when the first flag is missing.
        let applies_to_life = q
            .flag("EnergyShieldRechargeAppliesToLife")
            .then(|| !q.flag("CannotRecoverLifeOutsideLeech"));
        let to_life = applies_to_life == Some(true);
        let to_es =
            !(q.flag("NoEnergyShieldRecharge") || q.flag("CannotGainEnergyShield") || to_life);
        if to_life || to_es {
            let inc = q.sum(ModType::Inc, &["EnergyShieldRecharge"]);
            let more = q.more("EnergyShieldRecharge");
            let base = q
                .override_number("EnergyShieldRecharge")
                .unwrap_or_else(|| misc(tables, "EnergyShieldRechargeBase"));
            let p = &env.player;
            if to_life {
                let recharge = p.out("Life") * base * (1.0 + inc / 100.0) * more;
                out.push(("LifeRecharge", round(recharge * p.out("LifeRecoveryRateMod"))));
            } else {
                let recharge = p.out("EnergyShield") * base * (1.0 + inc / 100.0) * more;
                let rate = p.out("EnergyShieldRecoveryRateMod");
                out.push(("EnergyShieldRecharge", round(recharge * rate)));
            }
            let faster = q.sum(ModType::Inc, &["EnergyShieldRechargeFaster"]);
            let delay = misc(tables, "EnergyShieldRechargeDelay") / (1.0 + faster / 100.0);
            out.push(("EnergyShieldRechargeDelay", delay));
        } else {
            out.push(("EnergyShieldRecharge", 0.0));
        }
        (applies_to_life, to_es)
    };
    if let Some(to_life) = applies_to_life {
        env.player.set_bool("EnergyShieldRechargeAppliesToLife", to_life);
    }
    env.player.set_bool("EnergyShieldRechargeAppliesToEnergyShield", to_es);
    for (name, value) in out {
        env.player.set(name, value);
    }
}

/// Recoup: damage taken recovered over a few seconds.
fn recoup(env: &mut Env<'_>) {
    const TYPES: [&str; 3] = ["Life", "Mana", "EnergyShield"];
    let mut any = 0.0;
    let (inc, more) = {
        let q = Q::player(env);
        (
            1.0 + q.sum(ModType::Inc, &["RecoupRecoveryAmount"]) / 100.0,
            q.more("RecoupRecoveryAmount"),
        )
    };
    // The first `FLAG` mod's source, for mods that inherit it.
    let flag_source = |env: &Env<'_>, flag: &str| {
        let q = Q::player(env);
        let rows = q.q().tabulate(Some(ModType::Flag), None, &[ModName::new(flag)]);
        rows.first().map(|r| r.m.source.clone()).unwrap_or_default()
    };
    // One recoup type added to another.
    for from in TYPES {
        for to in TYPES.iter().filter(|t| **t != from) {
            let flag = format!("Add{from}RecoupTo{to}Recoup");
            if Q::player(env).flag(&flag) {
                let base = Q::player(env).sum(ModType::Base, &[&format!("{from}Recoup")]);
                let mut m = Mod::new(ModName::new(&format!("{to}Recoup")), ModType::Base, base);
                m.source = flag_source(env, &flag);
                env.player.mod_db.add_mod(m);
            }
        }
    }
    let rate_mod = |env: &Env<'_>, ty: &str| env.player.out(&format!("{ty}RecoveryRateMod"));
    for ty in TYPES {
        let (cannot, instead) = {
            let q = Q::player(env);
            (
                ty == "Life" && q.flag("CannotRecoupLife"),
                ty == "Life" && q.flag("EnergyShieldRecoupInsteadOfLife"),
            )
        };
        if cannot {
            env.player.set("LifeRecoup", 0.0);
        } else if instead {
            env.player.set("LifeRecoup", 0.0);
            let life = Q::player(env).sum(ModType::Base, &["LifeRecoup"]);
            add(
                &mut env.player,
                "EnergyShieldRecoup",
                ModType::Base,
                life,
                "Life Recoup Conversion",
            );
        } else {
            let base = Q::player(env).sum(ModType::Base, &[&format!("{ty}Recoup")]);
            let value = base * rate_mod(env, ty) * inc * more;
            env.player.set(&format!("{ty}Recoup"), value);
            any += value;
        }
    }
    let absorption = {
        let q = Q::player(env);
        (q.flag("UsePowerCharges") && q.flag("PowerChargesConvertToAbsorptionCharges"))
            .then(|| q.sum(ModType::Base, &["PerAbsorptionElementalEnergyShieldRecoup"]))
    };
    if let Some(per_charge) = absorption {
        for element in ["Cold", "Fire", "Lightning"] {
            let name = ModName::new(&format!("{element}EnergyShieldRecoup"));
            // Read from PoB's shape, so the many unused fields keep their defaults.
            let tag: Tag = serde_json::from_value(
                serde_json::json!({ "type": "Multiplier", "var": "AbsorptionCharge" }),
            )
            .expect("a valid tag");
            let m = Mod::new(name, ModType::Base, per_charge)
                .with_source("Absorption Charges")
                .with_tag(tag);
            env.player.mod_db.add_mod(m);
        }
    }
    for ty in TYPES {
        for damage in DAMAGE_TYPES {
            let name = format!("{damage}{ty}Recoup");
            let (value, cannot, instead) = {
                let q = Q::player(env);
                (
                    q.sum(ModType::Base, &[&name]),
                    ty == "Life" && q.flag("CannotRecoupLife"),
                    ty == "Life" && q.flag("EnergyShieldRecoupInsteadOfLife"),
                )
            };
            if cannot {
                env.player.set(&name, 0.0);
            } else if instead {
                env.player.set(&name, 0.0);
                let es_name = format!("{damage}EnergyShieldRecoup");
                add(&mut env.player, &es_name, ModType::Base, value, "Life Recoup Conversion");
            } else {
                let v = value * rate_mod(env, ty) * inc * more;
                env.player.set(&name, v);
                any += v;
            }
            for to in TYPES.iter().filter(|t| **t != ty) {
                let flag = format!("Add{ty}RecoupTo{to}Recoup");
                if Q::player(env).flag(&flag) {
                    let to_name = ModName::new(&format!("{damage}{to}Recoup"));
                    let mut m = Mod::new(to_name, ModType::Base, value);
                    m.source = flag_source(env, &flag);
                    replace_mod(&mut env.player, m);
                }
            }
        }
    }
    // Pseudo recoup, e.g. physical damage prevented from hits regenerated.
    for resource in TYPES {
        let result = {
            let q = Q::player(env);
            if q.flag(&format!("No{resource}Regen")) || q.flag(&format!("CannotGain{resource}")) {
                continue;
            }
            let base_name = format!("PhysicalDamageMitigated{resource}PseudoRecoup");
            let base = q.sum(ModType::Base, &[&base_name]);
            if base <= 0.0 {
                continue;
            }
            let mut duration = q.sum(ModType::Base, &[&format!("{base_name}Duration")]);
            if duration == 0.0 {
                duration = 4.0;
            }
            let regen = format!("{resource}Regen");
            let value = base
                * (1.0 + q.sum(ModType::Inc, &[&regen]) / 100.0)
                * q.more(&regen)
                * rate_mod(env, resource);
            (base_name, duration, value)
        };
        let (base_name, duration, value) = result;
        env.player.set(&format!("{base_name}Duration"), duration);
        env.player.set(&base_name, value);
        any += value;
    }
    env.player.set("anyRecoup", any);
}

/// Ward recharge, damage reduction, movement speed, recovery on block, and avoidance.
fn misc_defences(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) {
    let ward_delay = {
        let faster = Q::player(env).sum(ModType::Inc, &["WardRechargeFaster"]);
        misc(tables, "WardRechargeDelay") / (1.0 + faster / 100.0)
    };
    env.player.set("WardRechargeDelay", ward_delay);

    // Damage reduction.
    let dr_max = Q::player(env)
        .override_number("DamageReductionMax")
        .unwrap_or_else(|| misc(tables, "DamageReductionCap"));
    env.player.set("DamageReductionMax", dr_max);
    // PoB adds this mod without a source.
    let armour_applies =
        Mod::new(ModName::new("ArmourAppliesToPhysicalDamageTaken"), ModType::Base, 100.0);
    env.player.mod_db.add_mod(armour_applies);
    for damage in DAMAGE_TYPES {
        let (base, when_hit) = {
            let q = Q::player(env);
            let name = format!("{damage}DamageReduction");
            let over = q.override_number(&name);
            let list = with_elemental(&name, "ElementalDamageReduction", damage);
            let base = over.unwrap_or_else(|| q.sum(ModType::Base, &list).max(0.0).min(dr_max));
            let when_hit = over.unwrap_or_else(|| {
                (base + q.sum(ModType::Base, &[&format!("{damage}DamageReductionWhenHit")]))
                    .max(0.0)
                    .min(dr_max)
            });
            (base, when_hit)
        };
        env.player.set(&format!("Base{damage}DamageReduction"), base);
        env.player.set(&format!("Base{damage}DamageReductionWhenHit"), when_hit);
    }

    let mut out: Vec<(String, f64)> = Vec::new();
    let mut bools: Vec<(&str, bool)> = Vec::new();
    let mut new_mods: Vec<Mod> = Vec::new();
    {
        let q = Q::player(env);
        let enemy = Q::enemy(env);
        // Movement speed equal to the highest linked party member's.
        let party = env.player.party.as_deref().and_then(|p| p.out("MovementSpeedMod"));
        let linked = party.filter(|_| q.flag("MovementSpeedEqualHighestLinkedPlayers"));
        let mut movement = q
            .override_number("MovementSpeed")
            .or(linked)
            .unwrap_or_else(|| q.modv(&["MovementSpeed"]));
        if q.flag("MovementSpeedCannotBeBelowBase") {
            movement = movement.max(1.0);
        }
        out.push(("MovementSpeedMod".into(), movement));
        out.push(("EffectiveMovementSpeedMod".into(), movement * env.player.out("ActionSpeedMod")));
        if enemy.flag("Blind") {
            out.push((
                "BlindEffectMod".into(),
                enemy.modv(&["BlindEffect", "BuffEffectOnSelf"]) * 100.0,
            ));
        }
        let can_recover_life = !q.flag("CannotRecoverLifeOutsideLeech");
        let sum = |n: &str| q.sum(ModType::Base, &[n]);
        out.push(("LifeOnBlock".into(), if can_recover_life { sum("LifeOnBlock") } else { 0.0 }));
        out.push((
            "LifeOnSuppress".into(),
            if can_recover_life { sum("LifeOnSuppress") } else { 0.0 },
        ));
        out.push(("ManaOnBlock".into(), sum("ManaOnBlock")));
        out.push(("EnergyShieldOnBlock".into(), sum("EnergyShieldOnBlock")));
        out.push(("EnergyShieldOnSpellBlock".into(), sum("EnergyShieldOnSpellBlock")));
        out.push(("EnergyShieldOnSuppress".into(), sum("EnergyShieldOnSuppress")));

        // Damage avoidance.
        let avoid_cap = misc(tables, "AvoidChanceCap");
        let mut specific = false;
        for damage in DAMAGE_TYPES {
            let chance = sum(&format!("Avoid{damage}DamageChance")).min(avoid_cap);
            specific |= chance > 0.0;
            out.push((format!("Avoid{damage}DamageChance"), chance));
        }
        bools.push(("specificTypeAvoidance", specific));
        out.push(("AvoidProjectilesChance".into(), sum("AvoidProjectilesChance").min(avoid_cap)));
        out.push((
            "AvoidAllDamageFromHitsChance".into(),
            sum("AvoidAllDamageFromHitsChance").min(avoid_cap),
        ));
        let immune_or = |flag: &str, value: f64| if q.flag(flag) { 100.0 } else { value };
        out.push((
            "BlindAvoidChance".into(),
            immune_or("BlindImmune", sum("AvoidBlind").min(100.0)),
        ));
        out.push((
            "ImpaleAvoidChance".into(),
            immune_or("ImpaleImmune", sum("AvoidImpale").min(100.0)),
        ));
        // PoB's `Flag` gives nil rather than false, so these are set only when true.
        for (output, flag) in [
            ("CorruptedBloodImmunity", "CorruptedBloodImmune"),
            ("MaimImmunity", "MaimImmune"),
            ("HinderImmunity", "HinderImmune"),
            ("KnockbackImmunity", "KnockbackImmune"),
        ] {
            if q.flag(flag) {
                bools.push((output, true));
            }
        }

        let suppression = sum("SpellSuppressionChance");
        if q.flag("SpellSuppressionAppliesToAilmentAvoidance") {
            // Ancestral Vision.
            let percent = sum("SpellSuppressionAppliesToAilmentAvoidancePercent") / 100.0;
            let value = (percent * suppression).floor();
            new_mods.push(
                Mod::new(ModName::new("AvoidElementalAilments"), ModType::Base, value)
                    .with_source("Ancestral Vision"),
            );
        }
        if q.flag("SpellSuppressionAppliesToChanceToDefendWithArmour") {
            // Foulborn Ancestral Vision.
            let percent =
                q.max("SpellSuppressionAppliesToChanceToDefendWithArmourPercent").unwrap_or(0.0);
            let armour = q
                .max("SpellSuppressionAppliesToChanceToDefendWithArmourPercentArmour")
                .unwrap_or(0.0)
                - 100.0;
            let cond = |var: &str, neg: bool| Tag::Condition {
                actor: None,
                var: Some(Var::new(var)),
                var_list: None,
                neg,
            };
            let defend = |value: f64, source: &str| {
                Mod::new(ModName::new("ArmourDefense"), ModType::Max, value).with_source(source)
            };
            let chance = percent * suppression / 100.0;
            new_mods.push(
                defend(armour, "Chance to Defend from Spell Suppression: Max Calc")
                    .with_tag(cond("ArmourMax", false)),
            );
            new_mods.push(
                defend(
                    chance.min(1.0) * armour,
                    "Chance to Defend from Spell Suppression: Average Calc",
                )
                .with_tag(cond("ArmourAvg", false)),
            );
            new_mods.push(
                defend(
                    chance.floor().min(1.0) * armour,
                    "Chance to Defend from Spell Suppression: Min Calc",
                )
                .with_tag(cond("ArmourMax", true))
                .with_tag(cond("ArmourAvg", true)),
            );
        }
    }
    env.player.mod_db.add_list(new_mods);
    for (name, value) in out {
        env.player.set(&name, value);
    }
    for (name, value) in bools {
        env.player.set_bool(name, value);
    }

    let armour_defense = Q::player(env).max("ArmourDefense").unwrap_or(0.0) / 100.0;
    env.player.set("ArmourDefense", armour_defense);
    if armour_defense > 0.0 {
        env.player.set("RawArmourDefense", (1.0 + armour_defense) * 100.0);
    }
}

/// Avoidance, effect and duration of ailments, curses and other debuffs on the player.
fn ailments_on_self(env: &mut Env<'_>) {
    // Stormshroud (only shown in breakdowns).
    let stormshroud = {
        let q = Q::player(env);
        q.flag("ShockAvoidAppliesToElementalAilments")
            .then(|| q.sum(ModType::Base, &["AvoidShock"]))
    };
    if let Some(base) = stormshroud.filter(|b| *b != 0.0) {
        add(
            &mut env.player,
            "AvoidShockAppliesToElementalAilments",
            ModType::Base,
            base,
            "Stormshroud",
        );
    }
    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = Q::player(env);
        let sum = |list: &[&str]| q.sum(ModType::Base, list);
        for ailment in NON_ELEMENTAL_AILMENTS {
            let chance = if q.flag(&format!("{ailment}Immune")) {
                100.0
            } else {
                sum(&[&format!("Avoid{ailment}"), "AvoidAilments"]).min(100.0).floor()
            };
            out.push((format!("{ailment}AvoidChance"), chance));
        }
        let shock_to_all = q.flag("ShockAvoidAppliesToElementalAilments");
        for ailment in ELEMENTAL_AILMENTS {
            let chance = if q.flag_any(&[&format!("{ailment}Immune"), "ElementalAilmentImmune"]) {
                100.0
            } else {
                let shock =
                    if shock_to_all && ailment != "Shock" { sum(&["AvoidShock"]) } else { 0.0 };
                let list = [
                    format!("Avoid{ailment}"),
                    "AvoidAilments".into(),
                    "AvoidElementalAilments".into(),
                ];
                let list: Vec<&str> = list.iter().map(String::as_str).collect();
                (sum(&list) + shock).min(100.0).floor()
            };
            out.push((format!("{ailment}AvoidChance"), chance));
        }
        let curse_avoid =
            if q.flag("CurseImmune") { 100.0 } else { sum(&["AvoidCurse"]).min(100.0) };
        out.push(("CurseAvoidChance".into(), curse_avoid));
        out.push((
            "SilenceAvoidChance".into(),
            if q.flag("SilenceImmune") { 100.0 } else { curse_avoid },
        ));
        out.push(("CritExtraDamageReduction".into(), sum(&["ReduceCritExtraDamage"]).min(100.0)));
        out.push(("LightRadiusMod".into(), q.modv(&["LightRadius"])));
        out.push(("LightRadiusInc".into(), q.sum(ModType::Inc, &["LightRadius"]).max(0.0)));
        let effect = |name: &str| q.more(name) * (100.0 + q.sum(ModType::Inc, &[name]));
        out.push(("CurseEffectOnSelf".into(), effect("CurseEffectOnSelf").max(0.0)));
        out.push(("ExposureEffectOnSelf".into(), effect("ExposureEffectOnSelf")));
        out.push(("WitherEffectOnSelf".into(), effect("WitherEffectOnSelf")));
        let expiration_rate = sum(&["SelfDebuffExpirationRate"]);
        let expiration_mod = 10000.0 / (100.0 + expiration_rate);
        out.push(("DebuffExpirationRate".into(), expiration_rate));
        out.push(("DebuffExpirationModifier".into(), expiration_mod));
        out.push((
            "SelfBlindDuration".into(),
            effect("SelfBlindDuration") * expiration_mod / 100.0,
        ));
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
    let expiration_rate = env.player.out("DebuffExpirationRate");
    let show = env.player.out("DebuffExpirationModifier") != 100.0;
    env.player.set_bool("showDebuffExpirationModifier", show);

    // Firesong (only shown in breakdowns).
    let firesong = {
        let q = Q::player(env);
        q.flag("IgniteDurationAppliesToElementalAilments")
            .then(|| (q.sum(ModType::Inc, &["SelfIgniteDuration"]), q.more("SelfIgniteDuration")))
    };
    if let Some((inc, more)) = firesong {
        let name = "SelfIgniteDurationToElementalAilments";
        if inc != 0.0 {
            add(&mut env.player, name, ModType::Inc, inc, "Firesong");
        }
        if more != 1.0 {
            add(&mut env.player, name, ModType::More, more, "Firesong");
        }
    }

    let mut out: Vec<(String, f64)> = Vec::new();
    {
        let q = Q::player(env);
        let enemy = Q::enemy(env);
        for ailment in NON_ELEMENTAL_AILMENTS {
            let name = format!("Self{ailment}Duration");
            let list = [name.as_str(), "SelfAilmentDuration"];
            let more = q.more_of(&list);
            let inc = (100.0 + q.sum(ModType::Inc, &list)) * 100.0;
            let rate = q.sum(ModType::Base, &[&format!("Self{ailment}DebuffExpirationRate")]);
            out.push((name.clone(), inc * more / (100.0 + expiration_rate + rate)));
        }
        let ignite_to_all = q.flag("IgniteDurationAppliesToElementalAilments");
        for ailment in ELEMENTAL_AILMENTS {
            let name = format!("Self{ailment}Duration");
            let list = [name.as_str(), "SelfAilmentDuration", "SelfElementalAilmentDuration"];
            let ignite = ignite_to_all && ailment != "Ignite";
            let more = q.more_of(&list) * if ignite { q.more("SelfIgniteDuration") } else { 1.0 };
            let inc_ignite =
                if ignite { q.sum(ModType::Inc, &["SelfIgniteDuration"]) } else { 0.0 };
            let inc = (100.0 + q.sum(ModType::Inc, &list) + inc_ignite) * 100.0;
            let rate = q.sum(ModType::Base, &[&format!("Self{ailment}DebuffExpirationRate")]);
            out.push((name.clone(), more * inc / (100.0 + expiration_rate + rate)));
        }
        for ailment in AILMENTS {
            let enemy_effect = format!("Enemy{ailment}Effect");
            // PoB's condition name, e.g. `Condition:ShockedSelf` (and `BleededSelf`).
            let own = if q.flag(&format!("Condition:{ailment}edSelf")) {
                q.modv(&[&enemy_effect])
            } else {
                enemy.modv(&[&enemy_effect])
            };
            out.push((
                format!("Self{ailment}Effect"),
                q.modv(&[&format!("Self{ailment}Effect")]) * own * 100.0,
            ));
        }
    }
    for (name, value) in out {
        env.player.set(&name, value);
    }
}
