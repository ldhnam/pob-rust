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
//! The main skill's minion can get the flasks too: all of them, the non-unique ones, or only
//! Quicksilver flasks. Its copies are scaled by flask effect without the player-only mods.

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
    /// Flask effect for others (no `actor = "player"` config), for flasks on the minion.
    effect_inc_non_player: f64,
    effect_inc_magic_non_player: f64,
    /// The minion gets the flasks: all of them (`FlasksApplyToMinion`), Quicksilver flasks
    /// (`QuickSilverAppliesToAllies`), or non-unique ones (the minion's
    /// `ParentNonUniqueFlasksAppliedToYou`, from a link).
    to_minion: bool,
    quicksilver_to_allies: bool,
    non_unique_to_minion: bool,
}

impl FlaskEffects {
    /// Whether a flask also goes to the minion.
    fn reaches_minion(&self, f: &SlotFlask) -> bool {
        let unique = matches!(f.item.rarity.as_str(), "UNIQUE" | "RELIC");
        self.to_minion || self.quicksilver_to_allies || (self.non_unique_to_minion && !unique)
    }

    /// A link made non-unique flasks apply to the minion (for the recovery pass).
    pub(crate) fn set_non_unique_to_minion(&mut self) {
        self.non_unique_to_minion = true;
    }
}

/// Buff groups by key, in the order they were first made (PoB's tables of mod lists).
pub(crate) type Buffs = Vec<(String, Vec<Mod>)>;

/// The `{ actor = "player" }` config PoB reads flask and tincture effect with.
pub(crate) fn player_cfg() -> ModCfg {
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
            // PoB goes through the build's slots, whatever a comparison puts there.
            if !f.in_build {
                return false;
            }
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

/// The flask outputs PoB works out for its breakdowns, which it builds for the main and Calcs
/// tab calculations, not for those started for another skill (see docs/upstream-quirks.md,
/// Q46). Also the tincture ones.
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
    let has_minion = env.minion.is_some();
    let main_cfg = env.main_skill.as_ref().map(|m| m.cfg.clone()).unwrap_or_default();
    let main_flag = |name: &str| q.q().flag(Some(&main_cfg), &crate::tools::names(&[name]));
    let minion_flag = env.minion.as_ref().is_some_and(|m| {
        pob_mods::ModQuery::new(&m.actor.mod_db)
            .flag(None, &crate::tools::names(&["ParentNonUniqueFlasksAppliedToYou"]))
    });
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
        effect_inc_non_player: q.sum(ModType::Inc, &["FlaskEffect"]),
        effect_inc_magic_non_player: q.sum(ModType::Inc, &["MagicUtilityFlaskEffect"]),
        to_minion: has_minion && main_flag("FlasksApplyToMinion"),
        quicksilver_to_allies: has_minion && main_flag("QuickSilverAppliesToAllies"),
        non_unique_to_minion: minion_flag,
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
    /// The groups for the minion (PoB's `flaskBuffsNonPlayer`), and the same by flask base
    /// (`flaskBuffsPerBaseNonPlayer`).
    non_player: Buffs,
    per_base_non_player: BTreeMap<String, Buffs>,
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
    passes: MinionPass,
    out: &mut FlaskBuffs,
) {
    let base = f.item.base_name.as_deref().unwrap_or("");
    let magic = f.item.rarity == "MAGIC";
    let own_inc = data_num(item_data(f, false), "effectInc");
    let mut inc = fx.effect_inc + own_inc;
    let mut inc_non_player = fx.effect_inc_non_player + own_inc;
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
        inc_non_player += q.sum(ModType::Inc, &[name]);
    }
    let utility = !(f.life || f.mana);
    if magic && utility {
        inc += fx.effect_inc_magic;
        inc_non_player += fx.effect_inc_magic_non_player;
    }
    let effect_non_player = 1.0 + inc_non_player / 100.0;
    // The minion's copy (`(not onlyRecovery or checkNonRecoveryFlasksForMinions) and ...`).
    let to_minion = (!only_recovery || passes.check_minions) && fx.reaches_minion(f);
    // The Essence of Desolation belt mod: more effect for a magic flask with no flask next to it.
    if magic && f.slot != 0 && fx.effect_inc_magic_no_adjacent != 0.0 {
        let adjacent =
            occupied.contains(&(f.slot.wrapping_sub(1))) || occupied.contains(&(f.slot + 1));
        if !adjacent {
            inc += fx.effect_inc_magic_no_adjacent;
        }
    }
    let effect = 1.0 + inc / 100.0;
    let per_base = out.per_base_non_player.entry(base.to_string()).or_default();
    if !buff_mods.is_empty() {
        if !passes.only_minion {
            let src = scaled(buff_mods, effect);
            merge_buff(&src, &mut out.all, buff_key);
            if !utility {
                merge_buff(&src, &mut out.non_utility, buff_key);
            }
        }
        if to_minion {
            let src = scaled(buff_mods, effect_non_player);
            merge_buff(&src, &mut out.non_player, buff_key);
            merge_buff(&src, per_base, buff_key);
        }
    }
    if !mods.is_empty() {
        let key = mods_key(f, mods);
        if !only_recovery {
            let src = scaled(mods, effect);
            merge_buff(&src, &mut out.all, &key);
            if !utility {
                merge_buff(&src, &mut out.non_utility, &key);
            }
        }
        if to_minion {
            let src = scaled(mods, effect_non_player);
            merge_buff(&src, &mut out.non_player, &key);
            merge_buff(&src, per_base, &key);
        }
    }
}

/// Which minion copies a `flask_mods` call makes: `only_minion` skips the player's (PoB's
/// `onlyMinion`), `check_minions` makes the minion's in the recovery pass too
/// (`checkNonRecoveryFlasksForMinions`).
#[derive(Debug, Clone, Copy, Default)]
struct MinionPass {
    only_minion: bool,
    check_minions: bool,
}

/// PoB's `mergeFlasks` for the player: the flasks in use add their conditions and mods. With
/// `only_recovery`, only the life and mana recovery of flasks that keep their effect.
pub(crate) fn merge_flasks(env: &mut Env<'_>, fx: &FlaskEffects, only_recovery: bool) {
    // PoB's first pass checks the minion's flasks too; the recovery pass only when non-unique
    // flasks apply to the minion.
    let check_minions = !only_recovery || fx.non_unique_to_minion;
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
            let mods = f.item.mods.as_ref();
            let buff_mods = mods.map(|m| m.buff_mods.as_slice()).unwrap_or_default();
            let own = mods.and_then(|m| m.slot_mods.first()).map(Vec::as_slice);
            let base = f.item.base_name.as_deref().unwrap_or("");
            let own = own.unwrap_or_default();
            if only_recovery {
                let p = MinionPass { only_minion: false, check_minions };
                if f.life && !no_life_recovery {
                    let rec = flask_recovery(&q, fx, "Life", f);
                    flask_mods(&q, fx, f, &occupied, "LifeFlask", &rec, &[], true, p, &mut buffs);
                }
                if f.mana {
                    let rec = flask_recovery(&q, fx, "Mana", f);
                    flask_mods(&q, fx, f, &occupied, "ManaFlask", &rec, &[], true, p, &mut buffs);
                }
                if check_minions {
                    // The flask's other mods, for the minion only.
                    let p = MinionPass { only_minion: true, check_minions };
                    flask_mods(&q, fx, f, &occupied, base, buff_mods, own, true, p, &mut buffs);
                }
            } else {
                let p = MinionPass { only_minion: false, check_minions };
                flask_mods(&q, fx, f, &occupied, base, buff_mods, own, false, p, &mut buffs);
            }
        }
        (!q.flag("FlasksDoNotApplyToPlayer"), q.flag("UtilityFlasksDoNotApplyToPlayer"))
    };
    if to_player {
        // `std::mem::take` moves the groups out, leaving empty ones (the rest of `buffs` is
        // still needed for the minion).
        let (player_conditions, groups) = if utility_off {
            (&conditions_non_utility, std::mem::take(&mut buffs.non_utility))
        } else {
            (&conditions, std::mem::take(&mut buffs.all))
        };
        for c in player_conditions {
            env.player.mod_db.conditions.insert(Var::new(c), true);
        }
        for (_, mods) in groups {
            env.player.mod_db.add_list(mods);
        }
    }
    // The minion: every flask's conditions and copies, or only the Quicksilver flasks' with
    // "Quicksilver flasks apply to allies".
    let Some(minion) = env.minion.as_mut() else { return };
    let db = &mut minion.actor.mod_db;
    if fx.to_minion || fx.non_unique_to_minion {
        for c in &conditions {
            db.conditions.insert(Var::new(c), true);
        }
        for (_, mods) in buffs.non_player {
            db.add_list(mods);
        }
    } else if fx.quicksilver_to_allies
        && let Some(groups) = buffs.per_base_non_player.remove("Quicksilver Flask")
    {
        for c in ["UsingQuicksilverFlask", "UsingFlask"] {
            db.conditions.insert(Var::new(c), conditions.contains(c));
        }
        for (_, mods) in groups {
            db.add_list(mods);
        }
    }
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
