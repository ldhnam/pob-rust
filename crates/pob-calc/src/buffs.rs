//! Buffs and auras on the player: a port of the player side of PoB's buff loop in
//! `calcs.perform` (`CalcPerform.lua`, "Combine buffs/debuffs" to "Process misc
//! buffs/modifiers").
//!
//! Each active skill's buffs (from the `GlobalEffect` tags of its mods) are scaled by their
//! effect and collected by name; buffs of the same name don't stack, the highest value of each
//! mod wins (`mergeBuff`). By kind:
//! - `GlobalDB`: mods that go straight to the player, for other skills to see;
//! - `Buff`: the skill's buffs on the player, scaled by buff effect;
//! - `Guard`: guard skills, of which one non-Vaal and the Vaal ones apply;
//! - `Warcry`: warcry buffs, scaled by warcry power and by how long they last against their
//!   cooldown, plus exerted attack counts;
//! - `Aura`: auras on the player (scaled by aura effect, with extra aura mods), on totems when
//!   the main skill is a totem, and on enemies with "auras affect enemies".
//!
//! After the loop the collected buffs apply, then the extra auras (`ExtraAura`, which includes
//! life or mana reserved granted as an aura), keystones granted by buffs, and The Dancing
//! Dervish's weapon.
//!
//! Not ported yet, marked with a TODO where it belongs: debuffs and curses on the enemy, links,
//! buffs on minions, the party tab's buffs, and minions' own buffs.

use std::collections::{BTreeMap, BTreeSet};

use pob_mods::{DataValue, ListValue, Mod, ModCfg, ModQuery, ModStorage, ModValue, Tag};
use pob_types::{ModName, ModType, Var};
use serde_json::Value;

use crate::active_skill::{ActiveSkill, SkillBuff};
use crate::env::Env;
use crate::flasks::{Buffs, merge_buff, scaled};
use crate::tools::names;

/// What the buff loop collects, to apply once every skill is done.
#[derive(Debug, Default)]
pub(crate) struct BuffState {
    /// The player's buffs by name, in the order first seen.
    buffs: Buffs,
    /// Buffs that don't count as buffs (`thisIsNotABuff`), by name.
    not_buffs: BTreeSet<String>,
    /// Guard skill buffs, in the order first seen.
    guards: Buffs,
    /// Debuffs on the enemy by name (here: auras that affect enemies).
    debuffs: Buffs,
}

/// A skill's name without spaces, for its `AffectedBy<name>` condition.
fn compact(name: &str) -> String {
    name.replace(' ', "")
}

fn data_true(data: &BTreeMap<String, DataValue>, key: &str) -> bool {
    !matches!(data.get(key), None | Some(DataValue::Bool(false)))
}

/// The mods of a list value (`ExtraAuraEffect`, `ExtraAuraDebuffEffect`) for this skill,
/// added up by name, type, flags and tags.
fn extra_effect_mods(env: &Env<'_>, cfg: &ModCfg, name: &str) -> Vec<Mod> {
    let mut out: Vec<Mod> = Vec::new();
    let values = ModQuery::new(&env.player.mod_db).list(Some(cfg), &names(&[name]));
    for value in values {
        let ModValue::List(list) = value else { continue };
        let ListValue::Mod(payload) = *list else { continue };
        let m = *payload.inner;
        match out.iter_mut().find(|o| o.same_params(&m)) {
            Some(o) => {
                if let (ModValue::Number(a), ModValue::Number(b)) = (&mut o.value, &m.value) {
                    *a += *b;
                }
            }
            None => out.push(m),
        }
    }
    out
}

/// PoB's buff loop over the player's active skills, for the player's own buffs (see the file
/// comment). Sets the `AffectedBy...` conditions and the player mods the loop adds directly;
/// the buffs themselves apply in [`apply_buffs`].
pub(crate) fn collect_buffs(env: &mut Env<'_>, tables: &BTreeMap<String, Value>) -> BuffState {
    let mut state = BuffState::default();
    let mut warcries: BTreeSet<String> = BTreeSet::new();
    let mut applied_combustion = false;
    for i in 0..env.active_skills.len() {
        let skill = &env.active_skills[i];
        let mut conditions: Vec<String> = Vec::new();
        let mut player_mods: Vec<Mod> = Vec::new();
        let mut enemy_mods: Vec<Mod> = Vec::new();
        // Conditions set on the main skill's own mod list (auras on totems).
        let mut main_skill_conditions: Vec<String> = Vec::new();
        for buff in &skill.buffs {
            let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
            if let Some(c) = buff.cond
                && !skill_q.get_condition(c, Some(&skill.cfg), false)
            {
                continue;
            }
            match buff.ty.as_str() {
                "GlobalDB" => player_mods.extend(buff.mods.iter().cloned()),
                "Buff" => self_buff(env, skill, buff, &mut conditions, &mut state),
                "Guard" => guard_buff(env, skill, buff, &mut state),
                "Warcry" => warcry_buff(
                    env,
                    skill,
                    buff,
                    tables,
                    &mut warcries,
                    &mut conditions,
                    &mut player_mods,
                    &mut state,
                ),
                "Aura" => aura_buff(
                    env,
                    skill,
                    buff,
                    &mut conditions,
                    &mut main_skill_conditions,
                    &mut state,
                ),
                // TODO: debuffs, aura debuffs and curses on the enemy, and links (to minions
                // and party members).
                _ => {}
            }
        }
        let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
        let player_q = ModQuery::new(&env.player.mod_db);
        // Wither stacks from this skill.
        if skill_q.flag(None, &names(&["Condition:CanWither"])) {
            // TODO: a minion's wither (`MinionWitherEffect`).
            let mut effect = player_q.sum(ModType::Inc, None, &names(&["WitherEffect"]));
            if player_q.flag(None, &names(&["UnholyMight"])) {
                effect +=
                    player_q.sum(ModType::Inc, None, &names(&["UnholyMightAlsoWitherEffect"]));
            }
            let stack = (6.0 * (1.0 + effect / 100.0)).floor();
            player_mods.push(Mod::new("WitherEffectStack", ModType::Max, stack));
        }
        // Combustion: the first ignite-capable damaging skill it supports lowers the ignited
        // enemy's fire resistance.
        let enemy_ignited =
            ModQuery::new(&env.enemy.mod_db).flag(None, &names(&["Condition:Ignited"]));
        let damaging = skill.skill_types.contains("Damage") || skill.skill_types.contains("Attack");
        if enemy_ignited && damaging && !applied_combustion {
            let combustion = skill.effects.iter().skip(1).any(|e| e.skill.name == "Combustion");
            if combustion && !skill_q.flag(Some(&skill.cfg), &names(&["CannotIgnite"])) {
                let value =
                    skill_q.sum(ModType::Base, Some(&skill.cfg), &names(&["CombustionFireResist"]));
                let tags = [
                    serde_json::json!({
                        "type": "GlobalEffect", "effectType": "Debuff",
                        "effectName": "Combustion"
                    }),
                    serde_json::json!({ "type": "Condition", "var": "Ignited" }),
                ];
                let mut m = Mod::new("FireResist", ModType::Base, value).with_source("Combustion");
                m.tags = tags
                    .into_iter()
                    .map(|t| serde_json::from_value(t).expect("a valid tag"))
                    .collect();
                enemy_mods.push(m);
                applied_combustion = true;
            }
        }
        // TODO: buffs from minions' own skills.
        for c in conditions {
            env.player.cond(&c, true);
        }
        env.player.mod_db.add_list(player_mods);
        env.enemy.mod_db.add_list(enemy_mods);
        if !main_skill_conditions.is_empty()
            && let Some(m) = env.main_skill_index.and_then(|m| env.active_skills.get_mut(m))
        {
            for c in main_skill_conditions {
                m.mods.conditions.insert(Var::new(&c), true);
            }
        }
    }
    crate::perform::sync_main_skill(env);
    state
}

/// The query a buff's effect is read from: the skill's mod list and config for the skill's own
/// buff, else the player's mods without a config (PoB's `modStore` and `skillCfg`).
fn effect_store<'q>(
    env: &'q Env<'_>,
    skill: &'q ActiveSkill<'_>,
    buff: &SkillBuff,
) -> (ModQuery<'q>, Option<&'q ModCfg>) {
    if buff.active_skill_buff {
        (ModQuery::new(&skill.mods).with_parent(&env.player.mod_db), Some(&skill.cfg))
    } else {
        (ModQuery::new(&env.player.mod_db), None)
    }
}

/// A `Buff`: on the player unless it applies to others only, scaled by buff effect.
fn self_buff(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    buff: &SkillBuff,
    conditions: &mut Vec<String>,
    state: &mut BuffState,
) {
    if !env.mode_buffs || (skill.flags.contains("totem") && !buff.allow_totem_buff) {
        return;
    }
    let (store, cfg) = effect_store(env, skill, buff);
    if !buff.apply_not_player {
        conditions.push(format!("AffectedBy{}", compact(&buff.name)));
        let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
        let own = format!("{}Effect", compact(&buff.name));
        let inc = store.sum(
            ModType::Inc,
            cfg,
            &names(&["BuffEffect", "BuffEffectOnSelf", "BuffEffectOnPlayer"]),
        ) + skill_q.sum(ModType::Inc, Some(&skill.cfg), &names(&[&own]));
        let more = store.more(cfg, &names(&["BuffEffect", "BuffEffectOnSelf"]));
        merge_buff(&scaled(&buff.mods, (1.0 + inc / 100.0) * more), &mut state.buffs, &buff.name);
        if data_true(&skill.skill_data, "thisIsNotABuff") {
            state.not_buffs.insert(buff.name.clone());
        }
    }
    // TODO: the buff on minions and allies (`applyMinions`, `applyAllies`, "buffs apply to
    // allies"), and the party tab's exports.
}

/// A `Guard` buff: collected apart; [`apply_buffs`] picks which guards apply.
fn guard_buff(env: &Env<'_>, skill: &ActiveSkill<'_>, buff: &SkillBuff, state: &mut BuffState) {
    if !env.mode_buffs || (skill.flags.contains("totem") && !buff.allow_totem_buff) {
        return;
    }
    if buff.apply_not_player {
        return;
    }
    let (store, cfg) = effect_store(env, skill, buff);
    let inc = store.sum(
        ModType::Inc,
        cfg,
        &names(&["BuffEffect", "BuffEffectOnSelf", "BuffEffectOnPlayer"]),
    );
    let more = store.more(cfg, &names(&["BuffEffect", "BuffEffectOnSelf"]));
    merge_buff(&scaled(&buff.mods, (1.0 + inc / 100.0) * more), &mut state.guards, &buff.name);
}

/// A `Warcry`: exerted attacks, and the warcry's buff scaled by warcry power and uptime.
#[allow(clippy::too_many_arguments)]
fn warcry_buff(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    buff: &SkillBuff,
    tables: &BTreeMap<String, Value>,
    warcries: &mut BTreeSet<String>,
    conditions: &mut Vec<String>,
    player_mods: &mut Vec<Mod>,
    state: &mut BuffState,
) {
    if !env.mode_buffs {
        return;
    }
    let store = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    let cfg = Some(&skill.cfg);
    let player = ModQuery::new(&env.player.mod_db);
    // "Intimidating Cry" → "Intimidating", "General's Cry" → "General".
    let warcry = buff.name.replace(" Cry", "").replace("'s", "").replace(' ', "");
    let main_cfg = env.main_skill.as_ref().map(|m| &m.cfg);
    let base_exerts =
        store.sum(ModType::Base, main_cfg, &names(&[&format!("{warcry}ExertedAttacks")]));
    if base_exerts > 0.0 {
        let extra = store.sum(ModType::Base, None, &names(&["ExtraExertedAttacks"]));
        let mult = store.more(None, &names(&["ExtraExertedAttacks"]));
        let exerts = ((base_exerts + extra) * mult).floor();
        player_mods.push(Mod::new(format!("Num{warcry}Exerts").as_str(), ModType::Base, exerts));
        if warcries.insert(buff.name.clone()) {
            player_mods.push(
                Mod::new("Multiplier:ExertingWarcryCount", ModType::Base, 1.0)
                    .with_source(&buff.name),
            );
        }
    }
    if store.flag(None, &names(&["CannotShareWarcryBuffs"])) {
        return;
    }
    let power = player.override_number(None, &names(&["WarcryPower"])).unwrap_or_else(|| {
        let base = player.sum(ModType::Base, None, &names(&["WarcryPower"]));
        let inc = player.sum(ModType::Inc, None, &names(&["WarcryPower"]));
        (base * (1.0 + inc / 100.0)).max(player.sum(
            ModType::Base,
            None,
            &names(&["MinimumWarcryPower"]),
        ))
    });
    // Each warcry mod's bonus from warcry power (`warcryPowerBonus`), from its first tag.
    let power_bonus = |m: &Mod| match m.tags.first() {
        Some(Tag::GlobalEffect { effect_type, div: Some(div), limit, .. })
            if effect_type == "Warcry" =>
        {
            (limit.map_or(power, |l| power.min(l)) / div).floor()
        }
        _ => 1.0,
    };
    let duration = crate::offence::skill_duration_of(env, skill, tables);
    let cooldown = store.override_number(cfg, &names(&["CooldownRecovery"])).unwrap_or_else(|| {
        let base = match skill.skill_data.get("cooldown") {
            Some(DataValue::Number(n)) => *n,
            _ => 0.0,
        };
        let recovery = names(&["CooldownRecovery"]);
        let modv =
            (1.0 + store.sum(ModType::Inc, cfg, &recovery) / 100.0) * store.more(cfg, &recovery);
        (base + store.sum(ModType::Base, cfg, &recovery)) / modv
    });
    let uptime = if player.flag(None, &names(&["Condition:WarcryMaxHit"])) {
        1.0
    } else {
        (duration / cooldown).min(1.0)
    };
    if !player.flag(None, &names(&["CannotGainWarcryBuffs"])) && !buff.apply_not_player {
        conditions.push(format!("AffectedBy{warcry}"));
        let inc = store.sum(
            ModType::Inc,
            cfg,
            &names(&["BuffEffect", "BuffEffectOnSelf", "BuffEffectOnPlayer"]),
        );
        let more = store.more(cfg, &names(&["BuffEffect", "BuffEffectOnSelf"]));
        let mut src = Vec::new();
        for m in &buff.mods {
            let mult = (1.0 + inc / 100.0) * more * power_bonus(m) * uptime;
            src.extend(scaled(std::slice::from_ref(m), mult));
        }
        merge_buff(&src, &mut state.buffs, &buff.name);
    }
    // TODO: warcries on minions (with Rallying Cry's weapon damage), and the party tab's
    // exports.
}

/// An `Aura`: on the player (unless it can't affect the player), with the extra aura mods the
/// player has, scaled by aura effect; on totems' resistances and defences when the main skill
/// is a totem; and on enemies with "auras affect enemies".
fn aura_buff(
    env: &Env<'_>,
    skill: &ActiveSkill<'_>,
    buff: &SkillBuff,
    conditions: &mut Vec<String>,
    main_skill_conditions: &mut Vec<String>,
    state: &mut BuffState,
) {
    if !env.mode_buffs {
        return;
    }
    let cfg = Some(&skill.cfg);
    let skill_q = ModQuery::new(&skill.mods).with_parent(&env.player.mod_db);
    let player = ModQuery::new(&env.player.mod_db);
    let pflag = |n: &str| player.flag(None, &names(&[n]));
    let extra = extra_effect_mods(env, &skill.cfg, "ExtraAuraEffect");
    let effect = |list: &[&str]| {
        let n = names(list);
        (1.0 + skill_q.sum(ModType::Inc, cfg, &n) / 100.0) * skill_q.more(cfg, &n)
    };
    if !data_true(&skill.skill_data, "auraCannotAffectSelf") {
        let mult = effect(&[
            "AuraEffect",
            "BuffEffect",
            "BuffEffectOnSelf",
            "AuraEffectOnSelf",
            "AuraBuffEffect",
            "SkillAuraEffectOnSelf",
        ]);
        // TODO: a stronger copy of the aura from the party tab wins.
        conditions.push("AffectedByAura".into());
        if let Some(rest) = buff.name.strip_prefix("Vaal ") {
            conditions.push(format!("AffectedBy{}", compact(rest)));
        }
        conditions.push(format!("AffectedBy{}", compact(&buff.name)));
        let mut src = scaled(&buff.mods, mult);
        src.extend(scaled(&extra, mult));
        merge_buff(&src, &mut state.buffs, &buff.name);
    }
    let reaches_allies = !(pflag("SelfAurasCannotAffectAllies")
        || pflag("SelfAurasOnlyAffectYou")
        || pflag("SelfAuraSkillsCannotAffectAllies"));
    if reaches_allies {
        // TODO: the aura on minions, and the party tab's exports.
        if pflag("AurasAffectEnemies")
            && !skill_q.flag(cfg, &names(&["SelfAurasAffectYouAndLinkedTarget"]))
        {
            let mult = effect(&["AuraEffect", "BuffEffect"]);
            let mut src = scaled(&buff.mods, mult);
            src.extend(scaled(&extra, mult));
            merge_buff(&src, &mut state.debuffs, &buff.name);
        }
    }
    let main_is_totem = env.main_skill.as_ref().is_some_and(|m| m.flags.contains("totem"));
    if main_is_totem
        && !(pflag("SelfAurasCannotAffectAllies") || pflag("SelfAuraSkillsCannotAffectAllies"))
    {
        main_skill_conditions.push(format!("AffectedBy{}", compact(&buff.name)));
        main_skill_conditions.push("AffectedByAura".into());
        let scale = effect(&["AuraEffect", "BuffEffect", "AuraBuffEffect"]).max(0.0);
        let mut src = Vec::new();
        for m in extra.iter().chain(&buff.mods) {
            let name = m.name.as_str();
            let defence = matches!(name, "EnergyShield" | "Armour" | "Evasion")
                || name.ends_with("Resist")
                || name.ends_with("ResistMax");
            if !defence {
                continue;
            }
            let mut totem = m.clone();
            totem.name = ModName::new(&format!("Totem{name}"));
            if scale != 1.0 {
                scale_totem_value(&mut totem.value, scale);
            }
            src.push(totem);
        }
        merge_buff(&src, &mut state.buffs, &format!("Totem {}", buff.name));
    }
    // An aura with an added debuff (`ExtraAuraDebuffEffect`) but no aura debuff of its own.
    let only_you = pflag("SelfAurasOnlyAffectYou")
        || skill_q.flag(cfg, &names(&["SelfAurasAffectYouAndLinkedTarget"]));
    let has_aura_debuff = skill.buffs.iter().any(|b| b.ty == "AuraDebuff");
    if env.mode_effective && !only_you && !has_aura_debuff {
        let extra_debuff = extra_effect_mods(env, &skill.cfg, "ExtraAuraDebuffEffect");
        if !extra_debuff.is_empty() {
            // PoB adds the mods without scaling them (it works out a multiplier and doesn't
            // use it).
            merge_buff(&extra_debuff, &mut state.debuffs, &buff.name);
        }
    }
}

/// PoB's scaling of a totem's copy of an aura mod: whole numbers are rounded to 2 decimals and
/// truncated, other values are scaled as they are.
fn scale_totem_value(value: &mut ModValue, scale: f64) {
    let scale_number = |v: f64| {
        if v.floor() == v {
            (((v * scale) * 100.0 + 0.5).floor() / 100.0).trunc()
        } else {
            v * scale
        }
    };
    match value {
        ModValue::Number(v) => *v = scale_number(*v),
        ModValue::List(list) => {
            if let ListValue::Mod(payload) = list.as_mut()
                && let ModValue::Number(v) = &mut payload.inner.value
            {
                *v = scale_number(*v);
            }
        }
        _ => {}
    }
}

/// Applies what the loop collected: the guards that can be up together (every Vaal guard plus
/// one other, or Vaal Molten Shell alone), the player's buffs (each counting for `BuffOnSelf`
/// unless it isn't a buff) and the debuffs on the enemy.
pub(crate) fn apply_buffs(env: &mut Env<'_>, state: BuffState) {
    let BuffState { mut buffs, not_buffs, guards, debuffs } = state;
    let mut slots: Vec<(String, Vec<Mod>)> = Vec::new();
    let mut non_vaal = false;
    for (name, mods) in guards {
        if name == "Vaal Molten Shell" {
            slots.clear();
            non_vaal = false;
            slots.push((name, mods));
            break;
        } else if name.starts_with("Vaal") {
            slots.push((name, mods));
        } else if !non_vaal {
            slots.push((name, mods));
            non_vaal = true;
        }
    }
    if non_vaal {
        env.player.cond("AffectedByNonVaalGuardSkill", true);
    }
    for (name, mods) in slots {
        env.player.cond("AffectedByGuardSkill", true);
        env.player.cond(&format!("AffectedBy{}", compact(&name)), true);
        merge_buff(&mods, &mut buffs, &name);
    }
    for (name, mods) in buffs {
        env.player.mod_db.add_list(mods);
        if !not_buffs.contains(&name) {
            add_multiplier(env, "BuffOnSelf", 1.0);
        }
        // TODO: the buffs' minion modifiers (`addMinionModifiers`).
    }
    // TODO: buffs on minions.
    for (_, mods) in debuffs {
        env.enemy.mod_db.add_list(mods);
    }
    // TODO: curse slots (`CurseOnEnemy`, `Cursed`, `Marked`).
}

fn add_multiplier(env: &mut Env<'_>, name: &str, value: f64) {
    *env.player.mod_db.multipliers.entry(Var::new(name)).or_insert(0.0) += value;
}

/// Hallowing Flame, and the extra auras the player has (`ExtraAura`: granted reserved life or
/// mana, Aul's Uprising, ...), scaled by the player's own buff and aura effect; each counts for
/// `BuffOnSelf`. A totem main skill gets a `Totem` copy of each (except speed and crits).
pub(crate) fn extra_auras(env: &mut Env<'_>) {
    let player = ModQuery::new(&env.player.mod_db);
    let main_cfg = env.main_skill.as_ref().map(|m| m.cfg.clone());
    if player.flag(main_cfg.as_ref(), &names(&["Condition:CanInflictHallowingFlame"])) {
        let magnitude =
            player.override_number(None, &names(&["HallowingFlameMagnitude"])).unwrap_or_else(
                || player.sum(ModType::Inc, None, &names(&["HallowingFlameMagnitude"])),
            );
        let value = (25.0 * (1.0 + magnitude / 100.0)).floor();
        let tags = [
            serde_json::json!({ "type": "GlobalEffect", "effectType": "Global", "unscalable": true }),
            serde_json::json!({ "type": "ActorCondition", "actor": "enemy", "var": "HallowingFlame" }),
            serde_json::json!({ "type": "Multiplier", "var": "HallowingFlame", "actor": "enemy" }),
        ];
        let mut inner = Mod::new("PhysicalDamageGainAsFire", ModType::Base, value)
            .with_source("Hallowing Flame");
        inner.tags =
            tags.into_iter().map(|t| serde_json::from_value(t).expect("a valid tag")).collect();
        let payload = pob_mods::ModPayload {
            inner: Box::new(inner),
            only_allies: false,
            from_allies: false,
            minion_type: None,
        };
        let value = ModValue::List(Box::new(ListValue::Mod(payload)));
        env.player.mod_db.add_mod(Mod::new("ExtraAura", ModType::List, value));
    }
    let player = ModQuery::new(&env.player.mod_db);
    let pflag = |n: &str| player.flag(None, &names(&[n]));
    let allies_cannot_affect = pflag("AlliesAurasCannotAffectSelf");
    let self_cannot_affect_allies = pflag("SelfAurasCannotAffectAllies");
    let main_is_totem = env.main_skill.as_ref().is_some_and(|m| m.flags.contains("totem"));
    let auras: Vec<pob_mods::ModPayload> = player
        .list(None, &names(&["ExtraAura"]))
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::Mod(p) => Some(p),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let self_names = names(&["BuffEffectOnSelf", "AuraEffectOnSelf"]);
    let mut buff_count = 0.0;
    for aura in auras {
        let mut new_mods = Vec::new();
        let m = *aura.inner;
        if !aura.only_allies && !(aura.from_allies && allies_cannot_affect) {
            // Read again for each aura: an earlier one can change the effect.
            let player = ModQuery::new(&env.player.mod_db);
            let scale = (1.0 + player.sum(ModType::Inc, None, &self_names) / 100.0)
                * player.more(None, &self_names);
            new_mods.extend(scaled(std::slice::from_ref(&m), scale));
            buff_count += 1.0;
        }
        if aura.from_allies || !self_cannot_affect_allies {
            // TODO: the extra aura on minions, and the party tab's exports.
            let blacklisted = matches!(m.name.as_str(), "Speed" | "CritMultiplier" | "CritChance");
            if main_is_totem && !blacklisted {
                let mut totem = m.clone();
                let name = m.name.as_str();
                totem.name = match name.strip_prefix("Condition:") {
                    Some(rest) => ModName::new(&format!("Condition:Totem{rest}")),
                    None => ModName::new(&format!("Totem{name}")),
                };
                new_mods.push(totem);
            }
        }
        env.player.mod_db.add_list(new_mods);
    }
    if buff_count > 0.0 {
        add_multiplier(env, "BuffOnSelf", buff_count);
    }
    // TODO: the Guardian's extra auras and the party tab's.
}

/// The Dancing Dervish: with "weapons are disabled", the player is unarmed; otherwise its
/// weapon mods apply.
pub(crate) fn dancing_dervish(env: &mut Env<'_>) {
    let disabled = ModQuery::new(&env.player.mod_db).flag(None, &names(&["DisableWeapons"]));
    if disabled {
        env.weapons.weapon_data1 = crate::active_skill::WeaponData::unarmed(env.class_id);
        env.player.cond("Unarmed", true);
        if !env.gear.items.contains_key("Gloves") {
            env.player.cond("Unencumbered", true);
        }
    } else if let Some(list) = &env.gear.dervish_mods {
        let mods = list.mods.clone();
        env.player.mod_db.add_list(mods);
    }
}
