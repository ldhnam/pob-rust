//! The mod query engine: [`ModQuery`] and the [`ModRead`] trait it reads stores through.
//!
//! A *mod* (modifier) is one effect, like "+10 to Strength". Queries answer questions such as
//! "what is the total BASE Life?" (`sum`), "what is the MORE multiplier?" (`more`) or "is this
//! flag set?" (`flag`). They port Path of Building's `ModStore` query methods (`Sum`, `More`,
//! `Flag`, `Override`, `List`, `Tabulate`, `Max`, `Min`, `HasMod`).
//!
//! In PoB a store links to a parent store and every query recurses into it. A [`ModQuery`] is
//! a read-only view over that child-to-parent chain ("layers"); queries walk the layers in the
//! same order. Tags are evaluated against the whole view, as PoB evaluates them against the
//! store the query started on.

use std::ops::ControlFlow;

// Quicker than the standard hash; the keys are small numbers (interned names).
use pob_types::{KeywordFlags, ModFlags, ModName, ModType, StatKey, Var};
use rustc_hash::FxHashMap as HashMap;

use crate::precision::{high_precision, round};
use crate::{Actor, GemLookup, Mod, ModCfg, ModDb, ModList, ModValue};

/// Running totals for tags with a global limit, keyed by the tag's `globalLimitKey`.
///
/// One table lives for one query, so mods sharing a key can't add up past the cap together.
pub type GlobalLimits = HashMap<String, f64>;

/// Read access to one store, for queries.
///
/// The trait is *object-safe* (usable as `dyn ModRead`), so one chain can mix [`ModList`]s
/// and [`ModDb`]s.
pub trait ModRead {
    /// Calls `f` on every mod named `name`, in insertion order, until `f` returns `Break`.
    ///
    /// The `'s` lifetime ties the `&Mod` that `f` receives to `self`, so callers may keep those
    /// references while the store is borrowed. `&mut dyn FnMut` takes any closure without
    /// making this method generic (generic methods would break object safety).
    fn for_each_named<'s>(&'s self, name: ModName, f: &mut dyn FnMut(&'s Mod) -> ControlFlow<()>);
    /// The condition `var` set directly on this store, if any.
    fn condition(&self, var: Var) -> Option<bool>;
    /// The multiplier `var` set directly on this store, if any.
    fn multiplier(&self, var: Var) -> Option<f64>;
    /// Whether queries on this store track global limits. PoB does this for `ModDB` queries
    /// only, not `ModList` ones.
    fn uses_global_limits(&self) -> bool;
    /// The store below this one that it owns (see [`ModList::start_layer`]), if any. A query
    /// reads it right after this one.
    fn base_store(&self) -> Option<&dyn ModRead> {
        None
    }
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
    fn base_store(&self) -> Option<&dyn ModRead> {
        self.base.as_deref().map(|b| b as &dyn ModRead)
    }
}

/// One `Tabulate` row: the evaluated value and the mod it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct TabulateRow<'a> {
    pub value: ModValue,
    pub m: &'a Mod,
}

/// A read-only query view over a store and its parents.
///
/// It can also carry the actor that owns the store (needed by tags that read stats or other
/// actors) and gem data lookups. It holds only references, so it is cheap to build and clone.
/// `'a` is how long those borrowed stores, actor and lookups live.
#[derive(Clone)]
pub struct ModQuery<'a> {
    layers: Vec<&'a dyn ModRead>,
    actor: Option<&'a dyn Actor>,
    gems: Option<&'a dyn GemLookup>,
}

/// Lua truthiness: everything except `nil` and `false` counts as true, even 0.
/// (`nil` is the `None` case, handled by callers.)
fn truthy(v: &ModValue) -> bool {
    !matches!(v, ModValue::Bool(false))
}

impl<'a> ModQuery<'a> {
    /// A view over `store` alone (and its base, if it has one), with no actor or gem lookups.
    pub fn new(store: &'a dyn ModRead) -> Self {
        ModQuery { layers: Vec::with_capacity(3), actor: None, gems: None }.with_parent(store)
    }

    /// Attaches the actor that owns this store.
    pub fn with_actor(mut self, actor: &'a dyn Actor) -> Self {
        self.actor = Some(actor);
        self
    }

    /// Attaches gem data lookups (for `SkillName` tags with `includeTransfigured`).
    pub fn with_gems(mut self, gems: &'a dyn GemLookup) -> Self {
        self.gems = Some(gems);
        self
    }

    /// The attached actor, if any.
    pub fn actor(&self) -> Option<&'a dyn Actor> {
        self.actor
    }

    /// The attached gem lookups, or else the process-wide ones (see
    /// [`install_gem_lookup`](crate::install_gem_lookup)).
    pub(crate) fn gems(&self) -> Option<&'a dyn GemLookup> {
        // A closure (not the bare function) so the `'static` reference can shorten to `'a`.
        self.gems.or_else(|| crate::actor::global_gem_lookup().map(|g| g as &'a dyn GemLookup))
    }

    /// Reads a stat, like PoB's `GetStat`.
    ///
    /// Tries the actor's special cases, then the actor's output, then the config's
    /// `skill_stats`, and falls back to 0.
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

    /// Adds the next parent store (and its base) to the end of the chain.
    pub fn with_parent(mut self, parent: &'a dyn ModRead) -> Self {
        let mut next = Some(parent);
        while let Some(store) = next {
            self.layers.push(store);
            next = store.base_store();
        }
        self
    }

    /// The stores in the chain, child first.
    pub fn layers(&self) -> &[&'a dyn ModRead] {
        &self.layers
    }

    /// The flag and source filters from `cfg` (no filtering when `cfg` is `None`).
    fn filters(cfg: Option<&ModCfg>) -> (ModFlags, KeywordFlags, Option<&str>) {
        cfg.map_or((ModFlags::empty(), KeywordFlags::empty(), None), |c| {
            (c.flags, c.keyword_flags, c.source.as_deref())
        })
    }

    /// Calls `f(layer index, mod)` for each matching mod until `f` returns `Break`.
    ///
    /// A mod matches if its name is in `names`, it has type `ty` (any type when `None`), and it
    /// passes the `cfg` filters. Order: layer by layer, and names in order within a layer.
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
                // The closure can only stop `for_each_named`; `stop` tells us to stop the
                // outer loops too.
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

    /// The value a matching mod contributes: evaluated through its tags if it has any, else
    /// its plain value. `None` means a tag didn't match.
    fn value_of(
        &self,
        m: &Mod,
        cfg: Option<&ModCfg>,
        limits: Option<&mut GlobalLimits>,
    ) -> Option<ModValue> {
        if m.tags.is_empty() { Some(m.value.clone()) } else { self.eval_mod(m, cfg, limits) }
    }

    /// Adds up the values of matching mods of type `ty` (PoB's `Sum`).
    pub fn sum(&self, ty: ModType, cfg: Option<&ModCfg>, names: &[ModName]) -> f64 {
        let mut result = 0.0;
        let mut limits: Vec<Option<GlobalLimits>> = self.fresh_limits();
        self.scan(names, Some(ty), cfg, |li, m| {
            let v = self.value_of(m, cfg, limits[li].as_mut());
            // A failed tag counts as 0, as in PoB. Lua would fail on a non-number; we count
            // it as 0 too.
            result += v.and_then(|v| v.as_number()).unwrap_or(0.0);
            ControlFlow::Continue(())
        });
        result
    }

    /// Multiplies matching `MORE` mods together (PoB's `More`). 10% more is a factor of 1.1.
    ///
    /// Within a layer, each name's product is rounded to 2 decimals. If a mod seen so far is
    /// listed in the high-precision table, the running result is instead rounded *down* to
    /// that many digits. The layers' results are then multiplied together.
    pub fn more(&self, cfg: Option<&ModCfg>, names: &[ModName]) -> f64 {
        let (flags, kw, source) = Self::filters(cfg);
        let mut total = 1.0;
        for layer in &self.layers {
            let mut limits = layer.uses_global_limits().then(GlobalLimits::default);
            let mut result = 1.0;
            // PoB declares this once per layer, so the precision carries over between names.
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

    /// Whether any matching `FLAG` mod is set (PoB's `Flag`).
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

    /// The first matching `OVERRIDE` value, child stores first (PoB's `Override`).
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

    /// The values of all matching `LIST` mods, in order (PoB's `List`).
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

    /// Matching mods with their values (PoB's `Tabulate`), used to show breakdowns.
    ///
    /// Zero values are skipped, except on `OVERRIDE` mods. `ty = None` matches every type.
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

    /// The largest matching `MAX` value above 0, or `None` (PoB's `Max`).
    ///
    /// PoB starts from `nil` and compares with "max or 0", so values at or below 0 never win
    /// (see docs/upstream-quirks.md, Q13).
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

    /// The smallest matching `MIN` value, or `None` (PoB's `Min`).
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

    /// Whether any mod of type `ty` matches (PoB's `HasMod`). Tags are not evaluated.
    pub fn has_mod(&self, ty: ModType, cfg: Option<&ModCfg>, names: &[ModName]) -> bool {
        let mut found = false;
        self.scan(names, Some(ty), cfg, |_, _| {
            found = true;
            ControlFlow::Break(())
        });
        found
    }

    /// Runs the query that fits `ty` (PoB's `Combine`): `more` for `MORE`, `flag` for `FLAG`,
    /// and so on, with `sum` for every other type.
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

    /// Whether condition `var` holds (PoB's `GetCondition`).
    ///
    /// True if any layer sets it, or (unless `no_mod`) a `Condition:<var>` flag mod is set.
    pub fn get_condition(&self, var: Var, cfg: Option<&ModCfg>, no_mod: bool) -> bool {
        self.layers.iter().any(|l| l.condition(var) == Some(true))
            || (!no_mod && self.flag(cfg, &[ModName::new(&format!("Condition:{var}"))]))
    }

    /// The value of multiplier `var` (PoB's `GetMultiplier`).
    ///
    /// A `Multiplier:<var>` override wins. Otherwise it is the multipliers set on every layer
    /// plus `Multiplier:<var>` BASE mods. With `no_mod`, only the values set on layers count.
    pub fn get_multiplier(&self, var: Var, cfg: Option<&ModCfg>, no_mod: bool) -> f64 {
        let name = ModName::new(&format!("Multiplier:{var}"));
        if !no_mod && let Some(v) = self.override_value(cfg, &[name]) {
            // PoB returns the override as is; a non-number would break its callers, so we
            // turn it into 0.
            return v.as_number().unwrap_or(0.0);
        }
        let set: f64 = self.layers.iter().map(|l| l.multiplier(var).unwrap_or(0.0)).sum();
        set + if no_mod { 0.0 } else { self.sum(ModType::Base, cfg, &[name]) }
    }

    /// One empty global-limit table per layer, or `None` for layers that don't use them.
    fn fresh_limits(&self) -> Vec<Option<GlobalLimits>> {
        self.layers.iter().map(|l| l.uses_global_limits().then(GlobalLimits::default)).collect()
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

    /// Mods added after `start_layer` are rounded apart from the ones before it.
    #[test]
    fn more_rounds_each_layer() {
        let mut list = ModList::new();
        list.add_mod(Mod::new("Damage", ModType::More, 35.0));
        let mut flat = list.clone();
        flat.add_mod(Mod::new("Damage", ModType::More, -30.0));
        assert_eq!(flat.query().more(None, &names(&["Damage"])), 0.95);

        list.start_layer();
        list.add_mod(Mod::new("Damage", ModType::More, -30.0));
        assert_eq!(list.query().more(None, &names(&["Damage"])), 0.7 * 1.35);
        assert_eq!(list.len(), 2);
        // A replaced mod is looked for in the base too.
        assert!(list.replace_mod_internal(Mod::new("Damage", ModType::More, 10.0)).is_none());
        assert_eq!(list.len(), 2);
        // Starting again drops what the calculation added.
        list.start_layer();
        assert_eq!(list.query().more(None, &names(&["Damage"])), 1.35);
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
