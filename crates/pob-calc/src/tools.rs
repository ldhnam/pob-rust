//! Helpers shared by the calc stages: a port of the parts of PoB's `CalcTools.lua`
//! (`calcLib`) and `Common.lua` the calculations use, plus short forms of mod queries.

use std::collections::BTreeMap;

use pob_mods::{ActorRef, Mod, ModCfg, ModQuery, ModStorage, ModValue, Tag};
use pob_types::{ModFlags, ModName, ModType};
use serde_json::Value;

use crate::env::{Actor, CalcActor, Env};

/// PoB's `round(x)`: half up.
pub(crate) fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// PoB's `roundSymmetric(x)`: half away from zero.
pub(crate) fn round_symmetric(x: f64) -> f64 {
    if x >= 0.0 { (x + 0.5).floor() } else { (x - 0.5).ceil() }
}

/// PoB's `calcLib.getConvertedModTags(mod, multiplier, minionMods)`: a mod's tags copied for a
/// converted mod. A total limit (`limitTotal`) is scaled by `multiplier`, and with
/// `minion_mods`, a `parent` actor condition becomes a plain condition.
pub(crate) fn converted_tags(tags: &[Tag], multiplier: f64, minion_mods: bool) -> Vec<Tag> {
    tags.iter()
        .map(|t| match t {
            Tag::ActorCondition { actor: Some(ActorRef::Parent), var, .. } if minion_mods => {
                Tag::Condition { actor: None, var: *var, var_list: None, neg: false }
            }
            _ => {
                let mut copy = t.clone();
                if let Tag::Multiplier { limit_total: true, limit, .. }
                | Tag::PerStat { limit_total: true, limit, .. } = &mut copy
                {
                    // Lua would fail on a missing limit here; keep it missing.
                    *limit = limit.map(|l| l * multiplier);
                }
                copy
            }
        })
        .collect()
}

/// PoB's `round(x, dec)`: half up at `dec` decimal places.
pub(crate) fn round_dec(x: f64, dec: i32) -> f64 {
    let mult = 10f64.powi(dec);
    (x * mult + 0.5).floor() / mult
}

/// PoB's `floor(x, dec)`: down at `dec` decimal places, with a small nudge against float error.
pub(crate) fn floor_dec(x: f64, dec: i32) -> f64 {
    let mult = 10f64.powi(dec);
    (x * mult + 0.0001).floor() / mult
}

/// Lua's `table.sort`: LuaJIT's quicksort, step for step. It isn't stable, so where PoB's order of
/// equal entries matters, only the same steps give the same order. `less(a, b)`: `a` goes first.
pub(crate) fn lua_sort<T>(list: &mut [T], mut less: impl FnMut(&T, &T) -> bool) {
    fn sort<T>(a: &mut [T], mut l: usize, mut u: usize, less: &mut impl FnMut(&T, &T) -> bool) {
        while l < u {
            if less(&a[u], &a[l]) {
                a.swap(l, u);
            }
            if u - l == 1 {
                break;
            }
            // Lua counts from 1, which changes where the middle is.
            let middle = (l + u + 2) / 2 - 1;
            if less(&a[middle], &a[l]) {
                a.swap(middle, l);
            } else if less(&a[u], &a[middle]) {
                a.swap(middle, u);
            }
            if u - l == 2 {
                break;
            }
            // The pivot waits next to the end.
            let pivot = u - 1;
            a.swap(middle, pivot);
            let (mut i, mut j) = (l, u - 1);
            loop {
                i += 1;
                while i < pivot && less(&a[i], &a[pivot]) {
                    i += 1;
                }
                j -= 1;
                while j > l && less(&a[pivot], &a[j]) {
                    j -= 1;
                }
                if j < i {
                    break;
                }
                a.swap(i, j);
            }
            a.swap(pivot, i);
            // The smaller part by itself, the larger one in the next round.
            if i - l < u - i {
                if i > l {
                    sort(a, l, i - 1, less);
                }
                l = i + 1;
            } else {
                sort(a, i + 1, u, less);
                u = i - 1;
            }
        }
    }
    if let Some(last) = list.len().checked_sub(1) {
        sort(list, 0, last, &mut less);
    }
}

/// Mod names from strings.
pub(crate) fn names(list: &[&str]) -> Vec<ModName> {
    list.iter().map(|n| ModName::new(n)).collect()
}

/// Queries on one actor's mod database, with its enemy linked (PoB's `modDB:Sum(...)` etc.).
pub(crate) struct Q<'e> {
    pub(crate) actor: CalcActor<'e>,
}

impl<'e> Q<'e> {
    /// An actor's queries, with its outputs (for stat tags) and its enemy.
    pub(crate) fn new(actor: &'e Actor, enemy: &'e Actor) -> Q<'e> {
        Q { actor: CalcActor::of(actor, enemy) }
    }

    /// The player's queries (the minion's while it is calculated, with the player as parent).
    pub(crate) fn player(env: &'e Env<'_>) -> Q<'e> {
        Q { actor: CalcActor::for_env(env) }
    }

    /// The enemy's queries (its enemy is the player).
    pub(crate) fn enemy(env: &'e Env<'_>) -> Q<'e> {
        Q { actor: CalcActor::enemy_for_env(env) }
    }

    /// A full query, for configs and the less common query kinds.
    pub(crate) fn q(&self) -> ModQuery<'_> {
        ModQuery::new(self.actor.db).with_actor(&self.actor)
    }

    pub(crate) fn sum(&self, ty: ModType, list: &[&str]) -> f64 {
        self.q().sum(ty, None, &names(list))
    }

    pub(crate) fn sum_cfg(&self, ty: ModType, cfg: &ModCfg, list: &[&str]) -> f64 {
        self.q().sum(ty, Some(cfg), &names(list))
    }

    pub(crate) fn more(&self, name: &str) -> f64 {
        self.q().more(None, &names(&[name]))
    }

    pub(crate) fn more_of(&self, list: &[&str]) -> f64 {
        self.q().more(None, &names(list))
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        self.q().flag(None, &names(&[name]))
    }

    /// PoB's `Flag(nil, a, b, ...)`: any of the names.
    pub(crate) fn flag_any(&self, list: &[&str]) -> bool {
        self.q().flag(None, &names(list))
    }

    pub(crate) fn override_number(&self, name: &str) -> Option<f64> {
        self.q().override_number(None, &names(&[name]))
    }

    pub(crate) fn max(&self, name: &str) -> Option<f64> {
        self.q().max(None, &names(&[name]))
    }

    /// PoB's `calcLib.val`: base × (1 + increased/100) × more, or 0 without a base.
    pub(crate) fn val(&self, name: &str) -> f64 {
        let base = self.sum(ModType::Base, &[name]);
        if base == 0.0 {
            0.0
        } else {
            base * (1.0 + self.sum(ModType::Inc, &[name]) / 100.0) * self.more(name)
        }
    }

    /// PoB's `calcLib.mod(modDB, nil, ...)`: (1 + increased/100) × more over the names.
    pub(crate) fn modv(&self, list: &[&str]) -> f64 {
        (1.0 + self.sum(ModType::Inc, list) / 100.0) * self.more_of(list)
    }
}

/// A constant from PoB's `data.misc`.
pub(crate) fn misc(tables: &BTreeMap<String, Value>, key: &str) -> f64 {
    tables.get("data_misc.json").and_then(|m| m.get(key)).and_then(Value::as_f64).unwrap_or(0.0)
}

/// PoB's `modDB:NewMod(name, type, value, source, flags)`.
pub(crate) fn new_mod(
    actor: &mut Actor,
    name: &str,
    ty: ModType,
    value: f64,
    source: &str,
    flags: ModFlags,
) {
    let m = Mod::new(ModName::new(name), ty, ModValue::Number(value))
        .with_source(source)
        .with_flags(flags);
    actor.mod_db.add_mod(m);
}

/// [`new_mod`] without flags.
pub(crate) fn add(actor: &mut Actor, name: &str, ty: ModType, value: f64, source: &str) {
    new_mod(actor, name, ty, value, source, ModFlags::empty());
}

/// PoB's `modDB:ReplaceMod`: replace the matching mod, or add it.
pub(crate) fn replace_mod(actor: &mut Actor, m: Mod) {
    if let Some(m) = actor.mod_db.replace_mod_internal(m) {
        actor.mod_db.add_mod(m);
    }
}
