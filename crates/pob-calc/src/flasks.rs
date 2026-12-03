//! Flasks and tinctures in use: a port of the flask part of PoB's `calcs.perform`
//! (`CalcPerform.lua`: Mageblood, the flask breakdown outputs, `mergeFlasks` and
//! `mergeTinctures`).
//!
//! A flask in use adds its buff mods and its own mods, scaled by flask effect, and conditions
//! such as `UsingFlask` and `UsingDivineLifeFlask`. Flasks of one kind don't stack. PoB can't
//! tell which buff a flask grants, so it groups them: utility buffs by base, a unique's mods by
//! its name, a magic flask's mods by the mods themselves. In each group it keeps the highest
//! value of each mod ([`merge_buff`]).
//!
//! PoB merges flasks twice. The first pass, before attributes, adds the buffs. The second, after
//! buffs (which can change flask recovery), adds the life and mana recovery of flasks whose
//! effect isn't removed at full life.
//!
//! Not ported yet: flasks applying to minions (they need minions, which come with socket
//! groups).

use std::collections::{BTreeMap, BTreeSet};

use pob_mods::{Mod, ModCfg, ModList, ModStorage, ModValue};
use pob_types::{ModFlags, ModType, Var};
use serde_json::Value;

use crate::env::Env;
use crate::items::{SlotFlask, data_num};
use crate::tools::Q;

/// Flask effect and duration sums, read once before the first merge (PoB reads them into
/// locals that both merges use).
#[derive(Debug, Clone, Copy)]
pub(crate) struct FlaskEffects {
    effect_inc: f64,
    effect_inc_magic: f64,
    effect_inc_magic_no_adjacent: f64,
    total_rate_inc: f64,
    dur_inc: f64,
}

/// Buff groups by key, in the order they were first made (PoB's tables of mod lists).
pub(crate) type Buffs = Vec<(String, Vec<Mod>)>;

/// The `{ actor = "player" }` config PoB reads flask and tincture effect with.
fn player_cfg() -> ModCfg {
    ModCfg { actor: Some("player".into()), ..ModCfg::default() }
}

/// An item's flask or tincture data, or an empty table.
fn item_data(f: &SlotFlask, tincture: bool) -> &BTreeMap<String, Value> {
    static EMPTY: BTreeMap<String, Value> = BTreeMap::new();
    let mods = f.item.mods.as_ref();
    let data = if tincture {
        mods.and_then(|m| m.tincture_data.as_ref())
    } else {
        mods.and_then(|m| m.flask_data.as_ref())
    };
    data.unwrap_or(&EMPTY)
}

/// The item's base name without spaces, for its `Using<Base>` condition.
fn using_condition(f: &SlotFlask) -> String {
    let base = f.item.base_name.as_deref().unwrap_or("");
    format!("Using{}", base.split_whitespace().collect::<String>())
}

/// Mageblood: switches on the first (left) and last (right) magic utility flasks.
pub(crate) fn mageblood(env: &mut Env<'_>) {
    let (left, right) = {
        let q = Q::player(env);
        (
            q.sum(ModType::Base, &["LeftActiveMagicUtilityFlasks"]),
            q.sum(ModType::Base, &["RightActiveMagicUtilityFlasks"]),
        )
    };
    if left <= 0.0 && right <= 0.0 {
        return;
    }
    // PoB matches the base name, so "Hybrid Flask" covers every hybrid base.
    let magic_utility: Vec<usize> = (env.gear.flasks.iter().enumerate())
        .filter(|(_, f)| {
            let base = f.item.base_name.as_deref().unwrap_or("");
            f.item.rarity == "MAGIC"
                && !["Life Flask", "Mana Flask", "Hybrid Flask"].iter().any(|b| base.contains(b))
        })
        .map(|(i, _)| i)
        .collect();
    let count = magic_utility.len();
    let from_left = left.min(count as f64).max(0.0) as usize;
    let from_right = ((count as f64 - right).max(0.0).ceil() as usize).min(count);
    for &i in magic_utility[..from_left].iter().chain(&magic_utility[from_right..]) {
        env.gear.flasks[i].active = true;
    }
}

/// The flask outputs PoB works out for its breakdowns, which it builds for the main output,
/// so they are always there (see docs/upstream-quirks.md, Q46). Also the tincture ones.
pub(crate) fn flask_and_tincture_outputs(env: &mut Env<'_>) {
    let used_flasks = env.gear.flasks.iter().filter(|f| f.active).count() as f64;
    let q = Q::player(env);
    let cfg = player_cfg();
    let inc = |name: &str| q.sum_cfg(ModType::Inc, &cfg, &[name]);
    let base = |name: &str| q.sum(ModType::Base, &[name]);
    let per_empty_flask = base("FlaskChargesGeneratedPerEmptyFlask") * (5.0 - used_flasks);
    let total = base("FlaskChargesGenerated") + per_empty_flask;
    let values = [
        ("FlaskEffect", inc("FlaskEffect")),
        ("FlaskChargeGen", total),
        ("LifeFlaskChargeGen", total + base("LifeFlaskChargesGenerated")),
        ("ManaFlaskChargeGen", total + base("ManaFlaskChargesGenerated")),
        ("UtilityFlaskChargeGen", total + base("UtilityFlaskChargesGenerated")),
        ("FlaskChargeOnCritChance", base("FlaskChargeOnCritChance").min(100.0)),
        ("TinctureEffect", inc("TinctureEffect")),
        ("TinctureLimit", base("TinctureLimit")),
    ];
    for (k, v) in values {
        env.player.set(k, v);
    }
}

/// Reads the flask effect and duration sums both merges use.
pub(crate) fn flask_effects(env: &Env<'_>) -> FlaskEffects {
    let q = Q::player(env);
    let cfg = player_cfg();
    FlaskEffects {
        effect_inc: q.sum_cfg(ModType::Inc, &cfg, &["FlaskEffect"]),
        effect_inc_magic: q.sum_cfg(ModType::Inc, &cfg, &["MagicUtilityFlaskEffect"]),
        effect_inc_magic_no_adjacent: q.sum_cfg(
            ModType::Inc,
            &cfg,
            &["MagicFlaskNoAdjacentEffect"],
        ),
        total_rate_inc: q.sum(ModType::Inc, &["FlaskRecoveryRate"]),
        dur_inc: q.sum(ModType::Inc, &["FlaskDuration"]),
    }
}

/// PoB's `mergeBuff`: adds `src` to the group `key`. A mod (other than a list) with the same
/// name, type, flags and tags as one already in the group isn't added; the higher number wins.
pub(crate) fn merge_buff(src: &[Mod], dest: &mut Buffs, key: &str) {
    let index = match dest.iter().position(|(k, _)| k == key) {
        Some(i) => i,
        None => {
            dest.push((key.to_string(), Vec::new()));
            dest.len() - 1
        }
    };
    let group = &mut dest[index].1;
    for m in src {
        let found = if m.ty == Some(ModType::List) {
            None
        } else {
            group.iter_mut().find(|d| m.same_params(d))
        };
        match found {
            Some(d) => {
                if let (ModValue::Number(new), ModValue::Number(old)) = (&m.value, &d.value)
                    && new > old
                {
                    *d = m.clone();
                }
            }
            None => group.push(m.clone()),
        }
    }
}

/// The mods scaled by an effect multiplier (PoB's `ScaleAddList` into a new list).
pub(crate) fn scaled(mods: &[Mod], scale: f64) -> Vec<Mod> {
    let mut list = ModList::new();
    list.scale_add_list(mods.iter().cloned(), scale, false);
    list.mods
}

/// The group key of a flask's or tincture's own mods: a unique's name, or else the mods' names,
/// types, flags and tags (PoB joins `modLib.formatModParams`; only equality matters here).
fn mods_key(f: &SlotFlask, mods: &[Mod]) -> String {
    if matches!(f.item.rarity.as_str(), "UNIQUE" | "RELIC") {
        return f.item.title.clone().unwrap_or_default();
    }
    mods.iter()
        .map(|m| format!("{}|{:?}|{:?}|{:?}|{:?}&", m.name, m.ty, m.flags, m.keyword_flags, m.tags))
        .collect()
}

/// PoB's `getFlaskInstantRecovery`: the share of the flask's recovery that is instant.
fn instant_recovery(q: &Q<'_>, f: &SlotFlask) -> f64 {
    let data = item_data(f, false);
    let mut perc = data_num(data, "instantPerc");
    if q.flag("Condition:LowLife") {
        perc += data_num(data, "instantLowLifePerc");
    }
    if f.life {
        perc += q.sum(ModType::Base, &["LifeFlaskInstantRecovery"]);
    }
    if f.mana {
        perc += q.sum(ModType::Base, &["ManaFlaskInstantRecovery"]);
    }
    perc.min(100.0)
}

/// PoB's `calcFlaskRecovery`: life or mana recovery per second from a flask whose effect isn't
/// removed at full life. `ty` is "Life" or "Mana".
fn flask_recovery(q: &Q<'_>, fx: &FlaskEffects, ty: &str, f: &SlotFlask) -> Vec<Mod> {
    let data = item_data(f, false);
    let lower = ty.to_lowercase();
    let kept = data.get(&format!("{lower}EffectNotRemoved")).and_then(Value::as_bool);
    if kept != Some(true) && !q.flag(&format!("{ty}FlaskEffectNotRemoved")) {
        return Vec::new();
    }
    let base = data_num(data, &format!("{lower}Base"));
    let instant = instant_recovery(q, f);
    let recovery = format!("Flask{ty}Recovery");
    let rate = format!("Flask{ty}RecoveryRate");
    let mut total = base
        * (1.0 - instant / 100.0)
        * (1.0 + q.sum(ModType::Inc, &[&recovery]) / 100.0)
        * q.more(&recovery)
        * (1.0 + fx.dur_inc / 100.0);
    let duration = data_num(data, "duration") * (1.0 + fx.dur_inc / 100.0)
        / (1.0 + fx.total_rate_inc / 100.0)
        / (1.0 + q.sum(ModType::Inc, &[&rate]) / 100.0)
        / q.more(&rate);
    // More life recovery on low life isn't scaled by flask effect, so PoB takes the flask
    // effect out of it here, before the effect multiplies everything.
    let low_life_more = q.more("FlaskLifeRecoveryLowLife");
    if low_life_more > 1.0 && lower == "life" {
        total *= (low_life_more - 1.0) / (1.0 + fx.effect_inc / 100.0) + 1.0;
    }
    let per_second = total / duration;
    let new = |name: &str| {
        Mod::new(name, ModType::Base, ModValue::Number(per_second)).with_source(&f.item.name)
    };
    let mut out = vec![new(&format!("{ty}Recovery"))];
    if q.flag(&format!("{ty}FlaskAppliesToEnergyShield")) {
        out.push(new("EnergyShieldRecovery"));
    }
    if q.flag(&format!("{ty}FlaskAppliesToLife")) {
        out.push(new("LifeRecovery"));
    }
    out
}

/// The player's buff groups from flasks, and the ones from life and mana flasks only (used when
/// utility flasks don't apply).
#[derive(Default)]
struct FlaskBuffs {
    all: Buffs,
    non_utility: Buffs,
}

/// PoB's `calcFlaskMods` for the player: scales one flask's buff mods and own mods by its
/// effect and merges them into the groups. Own mods are skipped in the recovery pass.
#[allow(clippy::too_many_arguments)]
fn flask_mods(
    q: &Q<'_>,
    fx: &FlaskEffects,
    f: &SlotFlask,
    occupied: &BTreeSet<u32>,
    buff_key: &str,
    buff_mods: &[Mod],
    mods: &[Mod],
    only_recovery: bool,
    out: &mut FlaskBuffs,
) {
    let base = f.item.base_name.as_deref().unwrap_or("");
    let magic = f.item.rarity == "MAGIC";
    let mut inc = fx.effect_inc + data_num(item_data(f, false), "effectInc");
    let type_effect = match base {
        "Iron Flask" => Some("IronFlaskEffect"),
        "Granite Flask" => Some("GraniteFlaskEffect"),
        "Ruby Flask" => Some("RubyFlaskEffect"),
        "Sapphire Flask" => Some("SapphireFlaskEffect"),
        "Topaz Flask" => Some("TopazFlaskEffect"),
        _ => None,
    };
    if let Some(name) = type_effect {
        inc += q.sum_cfg(ModType::Inc, &player_cfg(), &[name]);
    }
    let utility = !(f.life || f.mana);
    if magic && utility {
        inc += fx.effect_inc_magic;
    }
    // The Essence of Desolation belt mod: more effect for a magic flask with no flask next to it.
    if magic && fx.effect_inc_magic_no_adjacent != 0.0 {
        let adjacent =
            occupied.contains(&(f.slot.wrapping_sub(1))) || occupied.contains(&(f.slot + 1));
        if !adjacent {
            inc += fx.effect_inc_magic_no_adjacent;
        }
    }
    let effect = 1.0 + inc / 100.0;
    if !buff_mods.is_empty() {
        let src = scaled(buff_mods, effect);
        merge_buff(&src, &mut out.all, buff_key);
        if !utility {
            merge_buff(&src, &mut out.non_utility, buff_key);
        }
    }
    if !mods.is_empty() && !only_recovery {
        let src = scaled(mods, effect);
        let key = mods_key(f, mods);
        merge_buff(&src, &mut out.all, &key);
        if !utility {
            merge_buff(&src, &mut out.non_utility, &key);
        }
    }
}

/// PoB's `mergeFlasks` for the player: the flasks in use add their conditions and mods. With
/// `only_recovery`, only the life and mana recovery of flasks that keep their effect.
pub(crate) fn merge_flasks(env: &mut Env<'_>, fx: &FlaskEffects, only_recovery: bool) {
    // PoB orders the flasks by slot number, then item id; `gear.flasks` is in slot order.
    let occupied: BTreeSet<u32> = env.gear.flasks.iter().map(|f| f.slot).collect();
    let mut buffs = FlaskBuffs::default();
    let mut conditions: BTreeSet<String> = BTreeSet::new();
    let mut conditions_non_utility: BTreeSet<String> = BTreeSet::new();
    let (to_player, utility_off) = {
        let q = Q::player(env);
        let no_life_recovery = q.flag("CannotRecoverLifeOutsideLeech");
        for f in env.gear.flasks.iter().filter(|f| f.active) {
            if instant_recovery(&q, f) < 100.0 {
                conditions.insert("UsingFlask".into());
                conditions.insert(using_condition(f));
                if f.life || f.mana {
                    conditions_non_utility.insert("UsingFlask".into());
                    conditions_non_utility.insert(using_condition(f));
                }
                if f.life && !no_life_recovery {
                    conditions.insert("UsingLifeFlask".into());
                    conditions_non_utility.insert("UsingLifeFlask".into());
                }
                if f.mana {
                    conditions.insert("UsingManaFlask".into());
                    conditions_non_utility.insert("UsingManaFlask".into());
                }
            }
            if f.item.base_name.as_deref() == Some("Iron Flask") {
                let on_ward_break = q.sum(ModType::Base, &["IronFlaskChargesGeneratedOnWardBreak"]);
                if on_ward_break > 0.0 {
                    let data = item_data(f, false);
                    let gain = data_num(data, "gainMod")
                        * (1.0 + q.sum(ModType::Inc, &["FlaskChargesGained"]) / 100.0);
                    let used = data_num(data, "chargesUsed")
                        * (1.0 + q.sum(ModType::Inc, &["FlaskChargesUsed"]) / 100.0);
                    if on_ward_break * gain > used {
                        conditions.insert("UnbrokenWard".into());
                    }
                }
            }
            if only_recovery {
                if f.life && !no_life_recovery {
                    let rec = flask_recovery(&q, fx, "Life", f);
                    flask_mods(&q, fx, f, &occupied, "LifeFlask", &rec, &[], true, &mut buffs);
                }
                if f.mana {
                    let rec = flask_recovery(&q, fx, "Mana", f);
                    flask_mods(&q, fx, f, &occupied, "ManaFlask", &rec, &[], true, &mut buffs);
                }
                // TODO: the flasks' other mods for minions (`checkNonRecoveryFlasksForMinions`).
            } else {
                let mods = f.item.mods.as_ref();
                let buff_mods = mods.map(|m| m.buff_mods.as_slice()).unwrap_or_default();
                let own = mods.and_then(|m| m.slot_mods.first()).map(Vec::as_slice);
                let base = f.item.base_name.as_deref().unwrap_or("");
                let own = own.unwrap_or_default();
                flask_mods(&q, fx, f, &occupied, base, buff_mods, own, false, &mut buffs);
            }
        }
        (!q.flag("FlasksDoNotApplyToPlayer"), q.flag("UtilityFlasksDoNotApplyToPlayer"))
    };
    if to_player {
        let (conditions, groups) = if utility_off {
            (conditions_non_utility, buffs.non_utility)
        } else {
            (conditions, buffs.all)
        };
        for c in conditions {
            env.player.mod_db.conditions.insert(Var::new(&c), true);
        }
        for (_, mods) in groups {
            env.player.mod_db.add_list(mods);
        }
    }
    // TODO: flasks applying to minions (`FlasksApplyToMinion`, Quicksilver for allies, and
    // non-unique flasks applying to minions), once minions are set up.
}

/// PoB's `mergeTinctures`: the tinctures in use, up to the tincture limit, add their conditions
/// and mods. A tincture needs mana to burn (or Weeping Wounds instead).
pub(crate) fn merge_tinctures(env: &mut Env<'_>) {
    let mut buffs = Buffs::new();
    let mut conditions: BTreeSet<String> = BTreeSet::new();
    let ranged = {
        let q = Q::player(env);
        let not_burning = q.sum(ModType::Base, &["TincturesNotInflictManaBurn"]).min(100.0);
        let can_burn = q.flag("Condition:WeepingWoundsInsteadOfManaBurn")
            || (not_burning < 100.0 && env.player.get("ManaUnreserved").unwrap_or(0.0) > 0.0);
        if !can_burn {
            return;
        }
        let cfg = player_cfg();
        let effect_inc = q.sum_cfg(ModType::Inc, &cfg, &["TinctureEffect"]);
        let effect_inc_magic = q.sum_cfg(ModType::Inc, &cfg, &["MagicTinctureEffect"]);
        let mut limit = q.sum(ModType::Base, &["TinctureLimit"]);
        for f in env.gear.tinctures.iter().filter(|f| f.active) {
            if limit <= 0.0 {
                break;
            }
            limit -= 1.0;
            conditions.insert("UsingTincture".into());
            conditions.insert(using_condition(f));
            let mut inc = effect_inc + data_num(item_data(f, true), "effectInc");
            if f.item.rarity == "MAGIC" {
                inc += effect_inc_magic;
            }
            // PoB rounds the tincture effect multiplier down to two decimals.
            let quality = f.item.quality.unwrap_or(0.0);
            let effect = ((1.0 + inc / 100.0) * (1.0 + quality / 100.0) * 100.0).floor() / 100.0;
            let mods = f.item.mods.as_ref();
            let buff_mods = mods.map(|m| m.buff_mods.as_slice()).unwrap_or_default();
            if !buff_mods.is_empty() {
                let base = f.item.base_name.as_deref().unwrap_or("");
                merge_buff(&scaled(buff_mods, effect), &mut buffs, base);
            }
            let own = mods.and_then(|m| m.slot_mods.first()).map(Vec::as_slice);
            let own = own.unwrap_or_default();
            if !own.is_empty() {
                merge_buff(&scaled(own, effect), &mut buffs, &mods_key(f, own));
            }
        }
        q.flag("TinctureRangedWeapons")
    };
    for c in conditions {
        env.player.mod_db.conditions.insert(Var::new(&c), true);
    }
    // Melee buffs also apply to ranged weapons: PoB adds a copy with the flag swapped.
    let copies: Vec<Mod> = if ranged {
        (buffs.iter().flat_map(|(_, mods)| mods))
            .filter(|m| m.flags.contains(ModFlags::WeaponMelee))
            .map(|m| {
                let mut copy = m.clone();
                copy.flags = (copy.flags - ModFlags::WeaponMelee) | ModFlags::WeaponRanged;
                copy
            })
            .collect()
    } else {
        Vec::new()
    };
    for (_, mods) in buffs {
        env.player.mod_db.add_list(mods);
    }
    env.player.mod_db.add_list(copies);
}
