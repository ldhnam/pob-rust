//! Mod queries (upstream `ModStore:Sum/More/Flag/Override/List/Tabulate/Max/Min/HasMod` and the
//! `*Internal` methods of `ModList`/`ModDB`), over a store and its parents.
//!
//! Upstream links a store to its parent and every query recurses into it. A [`ModQuery`] is a
//! read-only view over a child-to-parent chain of stores ("layers"); queries walk the layers in
//! order, the way upstream recurses. `EvalMod` (tags) is evaluated against the whole view, as
//! upstream evaluates against the store the query started on.

use std::collections::HashMap;
use std::ops::ControlFlow;

use pob_types::{KeywordFlags, ModFlags, ModName, ModType, StatKey, Var};

use crate::precision::{high_precision, round};
use crate::{Actor, GemLookup, Mod, ModCfg, ModDb, ModList, ModValue};

/// Upstream's per-query `globalLimits` table (`EvalMod` caps tag scaling by `globalLimitKey`).
pub type GlobalLimits = HashMap<String, f64>;

/// Read access to one store, for queries (object-safe so a chain can mix lists and databases).
pub trait ModRead {
    /// Calls `f` on every mod named `name`, in insertion order, until it breaks.
    fn for_each_named<'s>(&'s self, name: ModName, f: &mut dyn FnMut(&'s Mod) -> ControlFlow<()>);
    fn condition(&self, var: Var) -> Option<bool>;
    fn multiplier(&self, var: Var) -> Option<f64>;
    /// Upstream passes a `globalLimits` table to `EvalMod` from `ModDB` queries only.
    fn uses_global_limits(&self) -> bool;
}

impl ModRead for ModDb {
    fn for_each_named<'s>(&'s self, name: ModName, f: &mut dyn FnMut(&'s Mod) -> ControlFlow<()>) {
        for m in self.mods_named(name) {
            if f(m).is_break() {
                return;
            }
        }
    }
    fn condition(&self, var: Var) -> Option<bool> {
        self.conditions.get(&var).copied()
    }
    fn multiplier(&self, var: Var) -> Option<f64> {
        self.multipliers.get(&var).copied()
    }
    fn uses_global_limits(&self) -> bool {
        true
    }
}

impl ModRead for ModList {
    fn for_each_named<'s>(&'s self, name: ModName, f: &mut dyn FnMut(&'s Mod) -> ControlFlow<()>) {
        for m in self.mods.iter().filter(|m| m.name == name) {
            if f(m).is_break() {
                return;
            }
        }
    }
    fn condition(&self, var: Var) -> Option<bool> {
        self.conditions.get(&var).copied()
    }
    fn multiplier(&self, var: Var) -> Option<f64> {
        self.multipliers.get(&var).copied()
    }
    fn uses_global_limits(&self) -> bool {
        false
    }
}

/// One `Tabulate` row: the evaluated value and the mod it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct TabulateRow<'a> {
    pub value: ModValue,
    pub m: &'a Mod,
}

/// A query view over a store and its parents, optionally attached to an actor (upstream
/// `modDB.actor`) for `EvalMod`/`GetStat`, and to gem data lookups.
#[derive(Clone)]
pub struct ModQuery<'a> {
    layers: Vec<&'a dyn ModRead>,
    actor: Option<&'a dyn Actor>,
    gems: Option<&'a dyn GemLookup>,
}

/// Lua truthiness: everything except `nil` and `false`.
fn truthy(v: &ModValue) -> bool {
    !matches!(v, ModValue::Bool(false))
}

impl<'a> ModQuery<'a> {
    pub fn new(store: &'a dyn ModRead) -> Self {
        ModQuery { layers: vec![store], actor: None, gems: None }
    }

    /// Attaches the actor whose `modDB` this is (upstream `modDB.actor`).
    pub fn with_actor(mut self, actor: &'a dyn Actor) -> Self {
        self.actor = Some(actor);
        self
    }

    /// Attaches gem data lookups (for `SkillName` tags with `includeTransfigured`).
    pub fn with_gems(mut self, gems: &'a dyn GemLookup) -> Self {
        self.gems = Some(gems);
        self
    }

    pub fn actor(&self) -> Option<&'a dyn Actor> {
        self.actor
    }

    pub(crate) fn gems(&self) -> Option<&'a dyn GemLookup> {
        self.gems
    }

    /// Upstream `GetStat(stat, cfg)`: the actor's special cases, else `actor.output[stat]`,
    /// else `cfg.skillStats[stat]`, else 0.
    pub fn get_stat(&self, stat: StatKey, cfg: Option<&ModCfg>) -> f64 {
        if let Some(actor) = self.actor {
            if let Some(v) = actor.special_stat(stat, cfg) {
                return v;
            }
            if let Some(v) = actor.output(stat) {
                return v;
            }
        }
        cfg.and_then(|c| c.skill_stats.get(&stat).copied()).unwrap_or(0.0)
    }

    /// Adds the next parent (upstream `store.parent`).
    pub fn with_parent(mut self, parent: &'a dyn ModRead) -> Self {
        self.layers.push(parent);
        self
    }

    pub fn layers(&self) -> &[&'a dyn ModRead] {
        &self.layers
    }

    fn filters(cfg: Option<&ModCfg>) -> (ModFlags, KeywordFlags, Option<&str>) {
        cfg.map_or((ModFlags::empty(), KeywordFlags::empty(), None), |c| {
            (c.flags, c.keyword_flags, c.source.as_deref())
        })
    }

    /// Calls `f(layer, mod)` for each mod named in `names` that has type `ty` (any type when
    /// `None`) and passes the cfg filters, layer by layer, names in order within a layer.
    fn scan(
        &self,
        names: &[ModName],
        ty: Option<ModType>,
        cfg: Option<&ModCfg>,
        mut f: impl FnMut(usize, &'a Mod) -> ControlFlow<()>,
    ) {
        let (flags, kw, source) = Self::filters(cfg);
        for (li, layer) in self.layers.iter().enumerate() {
            for name in names {
                let mut stop = false;
                layer.for_each_named(*name, &mut |m: &'a Mod| {
                    if (ty.is_none() || m.ty == ty)
                        && m.matches(flags, kw, source)
                        && f(li, m).is_break()
                    {
                        stop = true;
                        return ControlFlow::Break(());
                    }
                    ControlFlow::Continue(())
                });
                if stop {
                    return;
                }
            }
        }
    }

    /// The value a matching mod contributes: `EvalMod` if it has tags, else its value.
    fn value_of(
        &self,
        m: &Mod,
        cfg: Option<&ModCfg>,
        limits: Option<&mut GlobalLimits>,
    ) -> Option<ModValue> {
        if m.tags.is_empty() { Some(m.value.clone()) } else { self.eval_mod(m, cfg, limits) }
    }

    /// Upstream `Sum(modType, cfg, ...)`.
    pub fn sum(&self, ty: ModType, cfg: Option<&ModCfg>, names: &[ModName]) -> f64 {
        let mut result = 0.0;
        let mut limits: Vec<Option<GlobalLimits>> = self.fresh_limits();
        self.scan(names, Some(ty), cfg, |li, m| {
            let v = self.value_of(m, cfg, limits[li].as_mut());
            // `EvalMod(...) or 0`; Lua would fail on a non-number, we count it as 0.
            result += v.and_then(|v| v.as_number()).unwrap_or(0.0);
            ControlFlow::Continue(())
        });
        result
    }

    /// Upstream `More(cfg, ...)`: each name's mods multiply, and the product is rounded to 2
    /// decimals (or to the mod's `highPrecisionMods` digits) per name, then per layer.
    pub fn more(&self, cfg: Option<&ModCfg>, names: &[ModName]) -> f64 {
        let (flags, kw, source) = Self::filters(cfg);
        let mut total = 1.0;
        for layer in &self.layers {
            let mut limits = layer.uses_global_limits().then(GlobalLimits::new);
            let mut result = 1.0;
            // Declared once per layer upstream, so it carries over between names.
            let mut precision: Option<u32> = None;
            for name in names {
                let mut product = 1.0;
                layer.for_each_named(*name, &mut |m: &Mod| {
                    if m.ty == Some(ModType::More) && m.matches(flags, kw, source) {
                        let v = self.value_of(m, cfg, limits.as_mut());
                        product *= 1.0 + v.and_then(|v| v.as_number()).unwrap_or(0.0) / 100.0;
                        let hp = high_precision(m.name, ModType::More);
                        precision = match precision {
                            Some(p) => Some(p.max(hp.unwrap_or(p))),
                            None => hp,
                        };
                    }
                    ControlFlow::Continue(())
                });
                result = match precision {
                    Some(p) => {
                        let power = 10f64.powi(p as i32);
                        (result * product * power).floor() / power
                    }
                    None => result * round(product, 2),
                };
            }
            total *= result;
        }
        total
    }

    /// Upstream `Flag(cfg, ...)`: whether any matching `FLAG` mod is set.
    pub fn flag(&self, cfg: Option<&ModCfg>, names: &[ModName]) -> bool {
        let mut found = false;
        self.scan(names, Some(ModType::Flag), cfg, |_, m| {
            if self.value_of(m, cfg, None).as_ref().is_some_and(truthy) {
                found = true;
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });
        found
    }

    /// Upstream `Override(cfg, ...)`: the first matching `OVERRIDE` value.
    pub fn override_value(&self, cfg: Option<&ModCfg>, names: &[ModName]) -> Option<ModValue> {
        let mut found = None;
        self.scan(names, Some(ModType::Override), cfg, |_, m| match self.value_of(m, cfg, None) {
            Some(v) if truthy(&v) => {
                found = Some(v);
                ControlFlow::Break(())
            }
            _ => ControlFlow::Continue(()),
        });
        found
    }

    /// [`override_value`](Self::override_value) as a number.
    pub fn override_number(&self, cfg: Option<&ModCfg>, names: &[ModName]) -> Option<f64> {
        self.override_value(cfg, names).and_then(|v| v.as_number())
    }

    /// Upstream `List(cfg, ...)`: the values of matching `LIST` mods.
    pub fn list(&self, cfg: Option<&ModCfg>, names: &[ModName]) -> Vec<ModValue> {
        let mut out = Vec::new();
        self.scan(names, Some(ModType::List), cfg, |_, m| {
            if let Some(v) = self.value_of(m, cfg, None).filter(truthy) {
                out.push(v);
            }
            ControlFlow::Continue(())
        });
        out
    }

    /// Upstream `Tabulate(modType, cfg, ...)`: matching mods with their values, skipping zero
    /// values (except `OVERRIDE` mods). `ty = None` matches every type.
    pub fn tabulate(
        &self,
        ty: Option<ModType>,
        cfg: Option<&ModCfg>,
        names: &[ModName],
    ) -> Vec<TabulateRow<'a>> {
        let mut out = Vec::new();
        let mut limits = self.fresh_limits();
        self.scan(names, ty, cfg, |li, m| {
            if let Some(v) = self.value_of(m, cfg, limits[li].as_mut()).filter(truthy) {
                let zero = matches!(v, ModValue::Number(n) if n == 0.0);
                if !zero || m.ty == Some(ModType::Override) {
                    out.push(TabulateRow { value: v, m });
                }
            }
            ControlFlow::Continue(())
        });
        out
    }

    /// Upstream `Max(cfg, ...)`: the largest `MAX` value above 0, or `None` (upstream starts
    /// from `nil` and compares with `max or 0`).
    pub fn max(&self, cfg: Option<&ModCfg>, names: &[ModName]) -> Option<f64> {
        let mut max: Option<f64> = None;
        for row in self.tabulate(Some(ModType::Max), cfg, names) {
            if let Some(v) = self.value_of(row.m, cfg, None).and_then(|v| v.as_number())
                && v > max.unwrap_or(0.0)
            {
                max = Some(v);
            }
        }
        max
    }

    /// Upstream `Min(cfg, ...)`: the smallest `MIN` value.
    pub fn min(&self, cfg: Option<&ModCfg>, names: &[ModName]) -> Option<f64> {
        let mut min: Option<f64> = None;
        for row in self.tabulate(Some(ModType::Min), cfg, names) {
            if let Some(v) = self.value_of(row.m, cfg, None).and_then(|v| v.as_number())
                && min.is_none_or(|m| v < m)
            {
                min = Some(v);
            }
        }
        min
    }

    /// Upstream `HasMod(modType, cfg, ...)`: whether any mod matches (tags are not evaluated).
    pub fn has_mod(&self, ty: ModType, cfg: Option<&ModCfg>, names: &[ModName]) -> bool {
        let mut found = false;
        self.scan(names, Some(ty), cfg, |_, _| {
            found = true;
            ControlFlow::Break(())
        });
        found
    }

    /// Upstream `Combine(modType, cfg, ...)`.
    pub fn combine(&self, ty: ModType, cfg: Option<&ModCfg>, names: &[ModName]) -> Combined {
        match ty {
            ModType::More => Combined::Number(self.more(cfg, names)),
            ModType::Flag => Combined::Bool(self.flag(cfg, names)),
            ModType::Override => Combined::Value(self.override_value(cfg, names)),
            ModType::List => Combined::List(self.list(cfg, names)),
            ModType::Max => Combined::Value(self.max(cfg, names).map(ModValue::Number)),
            _ => Combined::Number(self.sum(ty, cfg, names)),
        }
    }

    /// Upstream `GetCondition(var, cfg, noMod)`: set on any layer, or (unless `no_mod`) a
    /// `Condition:<var>` flag mod.
    pub fn get_condition(&self, var: Var, cfg: Option<&ModCfg>, no_mod: bool) -> bool {
        self.layers.iter().any(|l| l.condition(var) == Some(true))
            || (!no_mod && self.flag(cfg, &[ModName::new(&format!("Condition:{var}"))]))
    }

    /// Upstream `GetMultiplier(var, cfg, noMod)`: a `Multiplier:<var>` override, else the
    /// multipliers set on every layer plus `Multiplier:<var>` base mods.
    pub fn get_multiplier(&self, var: Var, cfg: Option<&ModCfg>, no_mod: bool) -> f64 {
        let name = ModName::new(&format!("Multiplier:{var}"));
        if !no_mod && let Some(v) = self.override_value(cfg, &[name]) {
            // Upstream returns the override as is; a non-number would break its callers.
            return v.as_number().unwrap_or(0.0);
        }
        let set: f64 = self.layers.iter().map(|l| l.multiplier(var).unwrap_or(0.0)).sum();
        set + if no_mod { 0.0 } else { self.sum(ModType::Base, cfg, &[name]) }
    }

    fn fresh_limits(&self) -> Vec<Option<GlobalLimits>> {
        self.layers.iter().map(|l| l.uses_global_limits().then(GlobalLimits::new)).collect()
    }
}

/// The result of [`ModQuery::combine`].
#[derive(Debug, Clone, PartialEq)]
pub enum Combined {
    Number(f64),
    Bool(bool),
    Value(Option<ModValue>),
    List(Vec<ModValue>),
}

impl ModDb {
    /// A query view over this store alone (add parents with [`ModQuery::with_parent`]).
    pub fn query(&self) -> ModQuery<'_> {
        ModQuery::new(self)
    }
}

impl ModList {
    /// A query view over this store alone (add parents with [`ModQuery::with_parent`]).
    pub fn query(&self) -> ModQuery<'_> {
        ModQuery::new(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ModStorage;

    fn names(n: &[&str]) -> Vec<ModName> {
        n.iter().map(|s| ModName::new(s)).collect()
    }

    #[test]
    fn parents_are_queried_after_the_store() {
        let mut parent = ModDb::new();
        parent.add_mod(Mod::new("Life", ModType::Base, 10.0));
        parent.add_mod(Mod::new("Speed", ModType::Override, 1.0));
        let mut child = ModList::new();
        child.add_mod(Mod::new("Life", ModType::Base, 5.0));
        child.add_mod(Mod::new("Speed", ModType::Override, 2.0));
        let q = child.query().with_parent(&parent);
        assert_eq!(q.sum(ModType::Base, None, &names(&["Life"])), 15.0);
        // The first match wins, and the child comes first.
        assert_eq!(q.override_number(None, &names(&["Speed"])), Some(2.0));
        assert_eq!(parent.query().override_number(None, &names(&["Speed"])), Some(1.0));
    }

    #[test]
    fn more_rounds_per_name_and_precision_carries_over() {
        let mut db = ModDb::new();
        db.add_list([
            Mod::new("Damage", ModType::More, 33.333),
            Mod::new("SupportManaMultiplier", ModType::More, 15.5),
        ]);
        let q = db.query();
        // Two decimals by default: 1.33333 -> 1.33.
        assert_eq!(q.more(None, &names(&["Damage"])), 1.33);
        // SupportManaMultiplier keeps 4 digits, and so does every name after it.
        assert_eq!(q.more(None, &names(&["SupportManaMultiplier", "Damage"])), 1.5399);
        assert_eq!(q.more(None, &names(&["Damage", "SupportManaMultiplier"])), 1.5361);
    }

    #[test]
    fn max_ignores_values_at_or_below_zero() {
        let mut db = ModDb::new();
        db.add_list([Mod::new("Cap", ModType::Max, -5.0), Mod::new("Cap", ModType::Max, -1.0)]);
        assert_eq!(db.query().max(None, &names(&["Cap"])), None);
        db.add_mod(Mod::new("Cap", ModType::Max, 4.0));
        assert_eq!(db.query().max(None, &names(&["Cap"])), Some(4.0));
        db.add_list([Mod::new("Floor", ModType::Min, 3.0), Mod::new("Floor", ModType::Min, -2.0)]);
        assert_eq!(db.query().min(None, &names(&["Floor"])), Some(-2.0));
    }

    #[test]
    fn conditions_and_multipliers_combine_layers_and_mods() {
        let mut parent = ModDb::new();
        parent.conditions.insert(Var::new("LowLife"), true);
        parent.multipliers.insert(Var::new("Rage"), 4.0);
        let mut child = ModDb::new();
        child.multipliers.insert(Var::new("Rage"), 3.0);
        child.add_mod(Mod::new("Multiplier:Rage", ModType::Base, 10.0));
        child.add_mod(Mod::new("Condition:Onslaught", ModType::Flag, true));
        let q = child.query().with_parent(&parent);
        assert!(q.get_condition(Var::new("LowLife"), None, false));
        assert!(q.get_condition(Var::new("Onslaught"), None, false));
        assert!(!q.get_condition(Var::new("Onslaught"), None, true));
        assert_eq!(q.get_multiplier(Var::new("Rage"), None, false), 17.0);
        assert_eq!(q.get_multiplier(Var::new("Rage"), None, true), 7.0);
        child.add_mod(Mod::new("Multiplier:Rage", ModType::Override, 0.0));
        // An override wins, even 0 (truthy in Lua).
        assert_eq!(child.query().get_multiplier(Var::new("Rage"), None, false), 0.0);
    }
}
