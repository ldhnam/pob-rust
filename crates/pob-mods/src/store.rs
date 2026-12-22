//! Mod storage, and the flag matching that every query uses.
//!
//! A *mod* (modifier) is one effect, like "+10 to Strength". [`ModList`] keeps mods in one flat
//! list; [`ModDb`] buckets them by name for faster lookups. Both implement [`ModStorage`] (add,
//! replace, convert, scale). [`ModCfg`] is the query configuration, and [`Mod::matches`] plus
//! [`match_keyword_flags`] decide whether a mod passes a query's filters. This ports Path of
//! Building's `ModList` and `ModDB` classes and the storage half of `ModStore`.
//!
//! In PoB each store points to a parent store. Here a store doesn't own its parent. Calls that
//! fall through to the parent (replace, convert) hand the mod back when this store had no
//! match, and [`replace_mod_chain`] / [`convert_mod_chain`] walk a child-to-parent list.

// Quicker than the standard hash; the keys are small numbers (interned names).
use pob_types::{KeywordFlags, ModFlags, ModName, ModType, SkillTypes, StatKey, Var};
use rustc_hash::FxHashMap as HashMap;

use crate::{Mod, ModValue, Tag};

/// The query configuration (PoB's `cfg`): the filters every query uses, plus the skill context
/// that tags read.
///
/// Fields are `None` or empty when PoB's `cfg` doesn't set them. The comments name the tags
/// that read each field.
#[derive(Debug, Clone, Default)]
pub struct ModCfg {
    /// The query's mod flags. A mod matches only if all its flags are in here.
    pub flags: ModFlags,
    /// The query's keyword flags (see [`match_keyword_flags`]).
    pub keyword_flags: KeywordFlags,
    /// Only mods whose source kind (the part before `:`) equals this, e.g. `"Tree"`.
    pub source: Option<String>,
    /// The skill's name, and the summoned minion skill's name (`SkillName` tags).
    pub skill_name: Option<String>,
    pub summon_skill_name: Option<String>,
    /// The skill's types (`SkillType` tags).
    pub skill_types: Option<SkillTypes>,
    /// The skill's granted effect id (`SkillId` tags).
    pub skill_id: Option<String>,
    /// The skill's base flags, e.g. `"spell"` (`BaseFlag` tags).
    pub base_flags: Option<Vec<String>>,
    /// Per-skill conditions, checked by `Condition` tags next to the store's own.
    pub skill_cond: HashMap<Var, bool>,
    /// Distance to the target (`DistanceRamp`, `MeleeProximity`).
    pub skill_dist: Option<f64>,
    /// The selected skill part (`SkillPart`).
    pub skill_part: Option<u32>,
    /// The item slot the skill or item is in (`SlotName`, `SocketedIn`).
    pub slot_name: Option<String>,
    /// The gem's socket number, socket colour, and the counts of red, green and blue gems
    /// in the item (`SocketedIn`).
    pub socket_num: Option<u32>,
    pub socket_color: Option<String>,
    pub strength_gems: Option<f64>,
    pub dexterity_gems: Option<f64>,
    pub intelligence_gems: Option<f64>,
    /// The skill's gem (`SocketedIn` keyword checks, via [`gem_is_type`](crate::gem_is_type)).
    pub skill_gem: Option<GemInfo>,
    /// Fallback stat values for [`ModQuery::get_stat`](crate::ModQuery::get_stat).
    pub skill_stats: HashMap<StatKey, f64>,
    /// Which actor the query is for, e.g. `"enemy"` (`ActorCondition` without a variable).
    pub actor: Option<String>,
    /// The item an `ItemCondition` checks when the slot is empty. `Arc` is a shared,
    /// thread-safe pointer, so cloning the config doesn't copy the item.
    pub item: Option<std::sync::Arc<dyn crate::ItemView>>,
}

/// The gem a skill comes from, as [`gem_is_type`](crate::gem_is_type) sees it: name and tags.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GemInfo {
    pub name: String,
    /// Gem tags that are set (e.g. `"fire"`, `"area"`, `"grants_active_skill"`).
    pub tags: Vec<String>,
}

/// Whether a mod's keyword flags pass a query's (PoB's `MatchKeywordFlags`).
///
/// A mod with no keyword flags matches any query. Otherwise it matches if the query has *any*
/// of its keyword flags, or *all* of them when the mod sets `MatchAll`. The `MatchAll` bit
/// itself is ignored on both sides.
pub fn match_keyword_flags(query: KeywordFlags, mod_flags: KeywordFlags) -> bool {
    let match_all = mod_flags.contains(KeywordFlags::MatchAll);
    let mod_masked = mod_flags.difference(KeywordFlags::MatchAll);
    let query_masked = query.difference(KeywordFlags::MatchAll);
    if match_all {
        query_masked.contains(mod_masked)
    } else {
        mod_masked.is_empty() || query_masked.intersects(mod_masked)
    }
}

impl Mod {
    /// Whether this mod passes a query's flag, keyword flag and source filters.
    ///
    /// Every PoB query runs this check; the name and type checks are done separately.
    pub fn matches(
        &self,
        flags: ModFlags,
        keyword_flags: KeywordFlags,
        source: Option<&str>,
    ) -> bool {
        // The query must have every flag the mod needs.
        flags.contains(self.flags)
            && match_keyword_flags(keyword_flags, self.keyword_flags)
            && source.is_none_or(|s| self.source.kind() == s)
    }

    /// Same name, type, flags, keyword flags and tags (PoB's `modLib.compareModParams`).
    /// The source and value are not compared.
    pub fn same_params(&self, other: &Mod) -> bool {
        self.name == other.name
            && self.ty == other.ty
            && self.flags == other.flags
            && self.keyword_flags == other.keyword_flags
            && self.tags == other.tags
    }

    /// The fields a replace matches on: name, type, flags, keyword flags and source.
    fn same_slot(&self, other: &Mod) -> bool {
        self.name == other.name
            && self.ty == other.ty
            && self.flags == other.flags
            && self.keyword_flags == other.keyword_flags
            && self.source == other.source
    }
}

/// Write access shared by [`ModList`] and [`ModDb`] (PoB's `ModStore` plus `AddMod`/`AddList`).
pub trait ModStorage {
    /// Appends one mod.
    fn add_mod(&mut self, m: Mod);

    /// Appends every mod in `mods`.
    ///
    /// `where Self: Sized` leaves this generic method out of `dyn ModStorage`, since a trait
    /// object can't have generic methods. The same applies to the scale methods below.
    fn add_list(&mut self, mods: impl IntoIterator<Item = Mod>)
    where
        Self: Sized,
    {
        for m in mods {
            self.add_mod(m);
        }
    }

    /// Replaces the first mod with the same name, type, flags, keyword flags and source.
    ///
    /// Returns the mod back if nothing here matched, so the caller can try the parent store.
    /// Ports PoB's `ReplaceModInternal`.
    fn replace_mod_internal(&mut self, m: Mod) -> Option<Mod>;

    /// Replaces the first mod named `old_name` that has `m`'s type, flags, keyword flags and
    /// source with `m` (which may have a new name).
    ///
    /// Returns the mod back if nothing matched. Ports PoB's `ConvertModInternal`.
    fn convert_mod_internal(&mut self, old_name: ModName, m: Mod) -> Option<Mod>;

    /// Adds the mod with its value multiplied by `scale`, or replaces the matching mod when
    /// `replace` is set (PoB's `ScaleAddMod`).
    ///
    /// The value is rounded the way PoB rounds it. Unscalable mods (a `GlobalEffect` tag with
    /// `unscalable`) and `scale == 1` are added unchanged, even with `replace`. With `replace`,
    /// a scaled mod with no match in this store is dropped. PoB also tries the parent; use
    /// [`replace_mod_chain`] for that.
    fn scale_add_mod(&mut self, m: Mod, scale: f64, replace: bool)
    where
        Self: Sized,
    {
        let unscalable =
            m.tags.iter().any(|t| matches!(t, Tag::GlobalEffect { unscalable: true, .. }));
        if scale == 1.0 || unscalable {
            self.add_mod(m);
            return;
        }
        let mut scaled = m;
        scale_mod_value(&mut scaled, scale);
        if replace {
            let _dropped = self.replace_mod_internal(scaled);
        } else {
            self.add_mod(scaled);
        }
    }

    /// Calls [`scale_add_mod`](Self::scale_add_mod) for each mod (PoB's `ScaleAddList`).
    /// With `scale == 1` every mod is simply added.
    fn scale_add_list(&mut self, mods: impl IntoIterator<Item = Mod>, scale: f64, replace: bool)
    where
        Self: Sized,
    {
        if scale == 1.0 {
            self.add_list(mods);
        } else {
            for m in mods {
                self.scale_add_mod(m, scale, replace);
            }
        }
    }

    /// Conditions set directly on this store, e.g. `LowLife = true`.
    fn conditions(&self) -> &HashMap<Var, bool>;
    /// Mutable access to [`conditions`](Self::conditions).
    fn conditions_mut(&mut self) -> &mut HashMap<Var, bool>;
    /// Multipliers set directly on this store, e.g. `PowerCharge = 3`.
    fn multipliers(&self) -> &HashMap<Var, f64>;
    /// Mutable access to [`multipliers`](Self::multipliers).
    fn multipliers_mut(&mut self) -> &mut HashMap<Var, f64>;
}

/// Replaces a mod across a child-to-parent chain of stores (PoB's `ReplaceMod`).
///
/// Replaces in the first store that has a match; if none does, adds `m` to the first (child)
/// store.
pub fn replace_mod_chain(chain: &mut [&mut dyn ModStorageDyn], m: Mod) {
    let mut pending = Some(m);
    for store in chain.iter_mut() {
        match pending.take() {
            Some(m) => pending = store.replace_dyn(m),
            None => return,
        }
    }
    if let (Some(m), Some(first)) = (pending, chain.first_mut()) {
        first.add_dyn(m);
    }
}

/// Converts a mod across a child-to-parent chain of stores (PoB's `ConvertMod`).
///
/// Works like [`replace_mod_chain`], matching on `old_name` instead of `m`'s name.
pub fn convert_mod_chain(chain: &mut [&mut dyn ModStorageDyn], old_name: ModName, m: Mod) {
    let mut pending = Some(m);
    for store in chain.iter_mut() {
        match pending.take() {
            Some(m) => pending = store.convert_dyn(old_name, m),
            None => return,
        }
    }
    if let (Some(m), Some(first)) = (pending, chain.first_mut()) {
        first.add_dyn(m);
    }
}

/// The object-safe part of [`ModStorage`], so a chain (`&mut dyn ModStorageDyn`) can mix
/// lists and databases.
pub trait ModStorageDyn {
    fn add_dyn(&mut self, m: Mod);
    fn replace_dyn(&mut self, m: Mod) -> Option<Mod>;
    fn convert_dyn(&mut self, old_name: ModName, m: Mod) -> Option<Mod>;
}

// A blanket impl: every type that implements `ModStorage` gets `ModStorageDyn` for free.
impl<T: ModStorage> ModStorageDyn for T {
    fn add_dyn(&mut self, m: Mod) {
        self.add_mod(m);
    }
    fn replace_dyn(&mut self, m: Mod) -> Option<Mod> {
        self.replace_mod_internal(m)
    }
    fn convert_dyn(&mut self, old_name: ModName, m: Mod) -> Option<Mod> {
        self.convert_mod_internal(old_name, m)
    }
}

/// Mods in one flat list, in insertion order (PoB's `ModList`).
///
/// Cheap to build and append to; queries scan the whole list.
///
/// A list can lie on top of a base list it owns, which queries read as its parent. An active
/// skill needs this: PoB keeps the mods it gains during a calculation in a second list above
/// the skill's own. It shows in the numbers, because `More` rounds each list by itself.
#[derive(Debug, Clone, Default)]
pub struct ModList {
    pub mods: Vec<Mod>,
    pub conditions: HashMap<Var, bool>,
    pub multipliers: HashMap<Var, f64>,
    /// The list below this one, if any (see [`ModList::start_layer`]). `Box` because a struct
    /// can't directly contain itself.
    pub base: Option<Box<ModList>>,
}

impl ModList {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts a new, empty list on top of this one, which becomes its base (PoB's
    /// `new("ModList"):ModList(baseSkillModList)`). A list that already has a base loses what
    /// was above it, as when PoB calculates a skill again.
    pub fn start_layer(&mut self) {
        // `take` moves a value out and leaves an empty one in its place.
        let base = self.base.take().unwrap_or_else(|| Box::new(std::mem::take(self)));
        *self = ModList { base: Some(base), ..Self::default() };
    }

    /// Merges a mod into the list (PoB's `ModList:MergeMod`).
    ///
    /// A `BASE`, `INC` or `MORE` mod with the same params as an existing one (see
    /// [`Mod::same_params`]) has its value added to that mod. Anything else is appended,
    /// unless `skip_non_additive` is set.
    pub fn merge_mod(&mut self, m: Mod, skip_non_additive: bool) {
        if matches!(m.ty, Some(ModType::Base | ModType::Inc | ModType::More)) {
            if let Some(existing) = self.mods.iter_mut().find(|e| e.same_params(&m)) {
                // PoB copies the existing mod and adds the values. Only numbers can be added.
                if let (ModValue::Number(a), ModValue::Number(b)) = (&mut existing.value, &m.value)
                {
                    *a += *b;
                }
                return;
            }
        }
        if !skip_non_additive {
            self.add_mod(m);
        }
    }

    /// All mods, in insertion order: the base's first, if there is one.
    pub fn iter(&self) -> impl Iterator<Item = &Mod> {
        self.base.iter().flat_map(|b| &b.mods).chain(&self.mods)
    }

    /// Number of mods, the base's included.
    pub fn len(&self) -> usize {
        self.iter().count()
    }

    /// True if neither the list nor its base has mods.
    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }
}

impl ModStorage for ModList {
    fn add_mod(&mut self, m: Mod) {
        self.mods.push(m);
    }

    fn replace_mod_internal(&mut self, m: Mod) -> Option<Mod> {
        match self.mods.iter_mut().find(|cur| m.same_slot(cur)) {
            Some(slot) => {
                *slot = m;
                None
            }
            None => match &mut self.base {
                Some(base) => base.replace_mod_internal(m),
                None => Some(m),
            },
        }
    }

    fn convert_mod_internal(&mut self, old_name: ModName, m: Mod) -> Option<Mod> {
        let found = self.mods.iter_mut().find(|cur| {
            cur.name == old_name
                && m.ty == cur.ty
                && m.flags == cur.flags
                && m.keyword_flags == cur.keyword_flags
                && m.source == cur.source
        });
        match found {
            Some(slot) => {
                *slot = m;
                None
            }
            None => match &mut self.base {
                Some(base) => base.convert_mod_internal(old_name, m),
                None => Some(m),
            },
        }
    }

    fn conditions(&self) -> &HashMap<Var, bool> {
        &self.conditions
    }
    fn conditions_mut(&mut self) -> &mut HashMap<Var, bool> {
        &mut self.conditions
    }
    fn multipliers(&self) -> &HashMap<Var, f64> {
        &self.multipliers
    }
    fn multipliers_mut(&mut self) -> &mut HashMap<Var, f64> {
        &mut self.multipliers
    }
}

/// Mods grouped by name (PoB's `ModDB`). Within a name, mods keep insertion order.
///
/// Queries look up only the names they ask for instead of scanning every mod.
#[derive(Debug, Clone, Default)]
pub struct ModDb {
    pub mods: HashMap<ModName, Vec<Mod>>,
    pub conditions: HashMap<Var, bool>,
    pub multipliers: HashMap<Var, f64>,
}

impl ModDb {
    /// An empty database.
    pub fn new() -> Self {
        Self::default()
    }

    /// The mods named `name`, in insertion order.
    pub fn mods_named(&self, name: ModName) -> &[Mod] {
        self.mods.get(&name).map_or(&[], Vec::as_slice)
    }

    /// Appends a copy of every mod in `other` (PoB's `ModDB:AddDB`).
    pub fn add_db(&mut self, other: &ModDb) {
        for (name, list) in &other.mods {
            self.mods.entry(*name).or_default().extend(list.iter().cloned());
        }
    }

    /// All mods. Names come in no fixed order (it's a `HashMap`); within a name, insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &Mod> {
        self.mods.values().flatten()
    }
}

impl ModStorage for ModDb {
    fn add_mod(&mut self, m: Mod) {
        self.mods.entry(m.name).or_default().push(m);
    }

    fn replace_mod_internal(&mut self, mut m: Mod) -> Option<Mod> {
        let list = self.mods.entry(m.name).or_default();
        // PoB skips mods that were themselves put in by a replace and marks the new mod, so a
        // mod is replaced at most once per store (see docs/upstream-quirks.md, Q12). `ModList`
        // has no such check.
        match list.iter_mut().find(|cur| m.same_slot(cur) && !cur.replaced) {
            Some(slot) => {
                m.replaced = true;
                *slot = m;
                None
            }
            None => Some(m),
        }
    }

    fn convert_mod_internal(&mut self, old_name: ModName, mut m: Mod) -> Option<Mod> {
        let Some(old) = self.mods.get_mut(&old_name) else { return Some(m) };
        let found = old.iter().position(|cur| {
            cur.name == old_name
                && m.ty == cur.ty
                && m.flags == cur.flags
                && m.keyword_flags == cur.keyword_flags
                && m.source == cur.source
                && !cur.converted
        });
        match found {
            Some(i) => {
                // Moves the mod from the old name's bucket to the end of the new name's, and
                // marks it so later converts skip it (Q12, as above).
                old.remove(i);
                m.converted = true;
                self.mods.entry(m.name).or_default().push(m);
                None
            }
            None => Some(m),
        }
    }

    fn conditions(&self) -> &HashMap<Var, bool> {
        &self.conditions
    }
    fn conditions_mut(&mut self) -> &mut HashMap<Var, bool> {
        &mut self.conditions
    }
    fn multipliers(&self) -> &HashMap<Var, f64> {
        &self.multipliers
    }
    fn multipliers_mut(&mut self) -> &mut HashMap<Var, f64> {
        &mut self.multipliers
    }
}

/// Constructors and builder-style setters, for tests and for code that creates mods directly.
impl Mod {
    /// A mod with no flags, source or tags, like PoB's `mod(name, type, value)` helper.
    ///
    /// `impl Into<ModName>` lets callers pass a `&str` or a `ModName`; `impl Into<ModValue>`
    /// accepts an `f64` or a `bool` (see the `From` impls below).
    pub fn new(name: impl Into<ModName>, ty: ModType, value: impl Into<ModValue>) -> Mod {
        Mod {
            name: name.into(),
            ty: Some(ty),
            value: value.into(),
            flags: ModFlags::empty(),
            keyword_flags: KeywordFlags::empty(),
            source: crate::ModSource::Unset,
            tags: Vec::new(),
            replaced: false,
            converted: false,
            source_slot: None,
        }
    }

    /// Sets the mod flags.
    pub fn with_flags(mut self, flags: ModFlags) -> Mod {
        self.flags = flags;
        self
    }

    /// Sets the keyword flags.
    pub fn with_keyword_flags(mut self, keyword_flags: KeywordFlags) -> Mod {
        self.keyword_flags = keyword_flags;
        self
    }

    /// Sets the source from a PoB source string, e.g. `"Tree:47175"`.
    pub fn with_source(mut self, source: &str) -> Mod {
        self.source = crate::ModSource::parse(source);
        self
    }

    /// Sets the source, and the nested mod's too when this mod wraps one (`{ mod = ... }`),
    /// like PoB's `modLib.setSource`.
    pub fn set_source(&mut self, source: crate::ModSource) {
        if let ModValue::List(list) = &mut self.value
            && let crate::ListValue::Mod(payload) = list.as_mut()
        {
            payload.inner.source = source.clone();
        }
        self.source = source;
    }

    /// Whether a [`ModDb`] replace put this mod in.
    pub fn is_replaced(&self) -> bool {
        self.replaced
    }

    /// Whether a [`ModDb`] convert put this mod in.
    pub fn is_converted(&self) -> bool {
        self.converted
    }

    /// Appends a tag.
    pub fn with_tag(mut self, tag: Tag) -> Mod {
        self.tags.push(tag);
        self
    }
}

impl From<f64> for ModValue {
    fn from(v: f64) -> Self {
        ModValue::Number(v)
    }
}

impl From<bool> for ModValue {
    fn from(v: bool) -> Self {
        ModValue::Bool(v)
    }
}

/// Multiplies a mod's value by `scale` and rounds it the way PoB's `ScaleAddMod` does.
fn scale_mod_value(m: &mut Mod, scale: f64) {
    use crate::precision::{DEFAULT_HIGH_PRECISION, high_precision, round};
    use crate::{DataValue, ListValue};
    // A `LIST` value: scale the nested mod, or the field that `keyOfScaledMod` names (rounded
    // to 2 decimals). Other list shapes are left alone.
    if let ModValue::List(l) = &mut m.value {
        match &mut **l {
            ListValue::Mod(p) => return scale_mod_value_number(&mut p.inner, scale),
            ListValue::Data(d) => {
                if d.key_of_scaled_mod.as_deref() == Some("value")
                    && let Some(DataValue::Number(n)) = &mut d.value
                {
                    *n = round(*n * scale, 2);
                }
            }
            ListValue::Explode(e) => match e.key_of_scaled_mod.as_str() {
                "amount" => e.amount = round(e.amount * scale, 2),
                "chance" => e.chance = round(e.chance * scale, 2),
                _ => {}
            },
            _ => {}
        }
        return;
    }
    scale_mod_value_number(m, scale);

    // A number: high-precision mods, and any value with decimals, are rounded down to that
    // many digits. Whole numbers are rounded to 2 decimals and then cut to an integer.
    fn scale_mod_value_number(m: &mut Mod, scale: f64) {
        let ModValue::Number(v) = &mut m.value else { return };
        let precision =
            m.ty.and_then(|t| high_precision(m.name, t))
                .or((v.floor() != *v).then_some(DEFAULT_HIGH_PRECISION));
        *v = match precision {
            Some(p) => {
                let power = 10f64.powi(p as i32);
                (*v * scale * power).floor() / power
            }
            // PoB keeps the integer part of `round(v * scale, 2)`, cutting toward zero.
            None => round(*v * scale, 2).trunc(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_flags_match_any_unless_match_all() {
        let (hit, attack, spell) = (KeywordFlags::Hit, KeywordFlags::Attack, KeywordFlags::Spell);
        // A mod without keyword flags matches every query.
        assert!(match_keyword_flags(KeywordFlags::empty(), KeywordFlags::empty()));
        assert!(match_keyword_flags(hit, KeywordFlags::empty()));
        // Otherwise any shared flag is enough...
        assert!(match_keyword_flags(hit | attack, attack | spell));
        assert!(!match_keyword_flags(hit, attack | spell));
        assert!(!match_keyword_flags(KeywordFlags::empty(), attack));
        // ...unless the mod has MatchAll: then the query needs all of them.
        let all = attack | spell | KeywordFlags::MatchAll;
        assert!(!match_keyword_flags(attack, all));
        assert!(match_keyword_flags(attack | spell | hit, all));
        // MatchAll alone matches anything; MatchAll in the query is ignored.
        assert!(match_keyword_flags(KeywordFlags::empty(), KeywordFlags::MatchAll));
        assert!(!match_keyword_flags(KeywordFlags::MatchAll, attack));
    }

    #[test]
    fn mod_flags_must_all_be_in_the_query() {
        let m =
            Mod::new("Damage", ModType::Inc, 10.0).with_flags(ModFlags::Attack | ModFlags::Melee);
        assert!(m.matches(
            ModFlags::Attack | ModFlags::Melee | ModFlags::Hit,
            KeywordFlags::empty(),
            None
        ));
        assert!(!m.matches(ModFlags::Attack, KeywordFlags::empty(), None));
        let plain = Mod::new("Damage", ModType::Inc, 10.0);
        assert!(plain.matches(ModFlags::empty(), KeywordFlags::empty(), None));
        assert!(plain.matches(ModFlags::Spell, KeywordFlags::empty(), None));
    }

    #[test]
    fn source_filter_compares_the_kind() {
        let tree = Mod::new("Life", ModType::Base, 10.0).with_source("Tree:47175");
        assert!(tree.matches(ModFlags::empty(), KeywordFlags::empty(), Some("Tree")));
        assert!(!tree.matches(ModFlags::empty(), KeywordFlags::empty(), Some("Item")));
        let unset = Mod::new("Life", ModType::Base, 10.0);
        assert!(!unset.matches(ModFlags::empty(), KeywordFlags::empty(), Some("Tree")));
        assert!(unset.matches(ModFlags::empty(), KeywordFlags::empty(), None));
    }

    #[test]
    fn db_keeps_insertion_order_per_name() {
        let mut db = ModDb::new();
        db.add_list([
            Mod::new("Life", ModType::Base, 1.0),
            Mod::new("Mana", ModType::Base, 2.0),
            Mod::new("Life", ModType::Base, 3.0),
        ]);
        let life: Vec<f64> = db
            .mods_named(ModName::new("Life"))
            .iter()
            .filter_map(|m| m.value.as_number())
            .collect();
        assert_eq!(life, [1.0, 3.0]);
        let mut other = ModDb::new();
        other.add_db(&db);
        other.add_db(&db);
        assert_eq!(other.mods_named(ModName::new("Life")).len(), 4);
    }
}
