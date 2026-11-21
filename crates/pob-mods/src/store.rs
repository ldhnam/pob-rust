//! Mod storage (upstream `Classes/ModList.lua`, `Classes/ModDB.lua`, and the storage half of
//! `Classes/ModStore.lua`) and the flag matching every query uses.
//!
//! Upstream links stores with a `parent` pointer. Here a store doesn't own its parent; calls that
//! fall through to the parent (`replace_mod`, `convert_mod`) return the mod back when this store
//! had no match, and [`replace_mod_chain`] walks a child-to-parent list of stores.

use std::collections::HashMap;

use pob_types::{KeywordFlags, ModFlags, ModName, ModType, SkillTypes, StatKey, Var};

use crate::{Mod, ModValue, Tag};

/// The query configuration (upstream `cfg`): the flag filters every query uses, plus the skill
/// context `EvalMod` reads for tags. Fields are `None`/empty when upstream's `cfg` lacks them.
#[derive(Debug, Clone, Default)]
pub struct ModCfg {
    pub flags: ModFlags,
    pub keyword_flags: KeywordFlags,
    /// Only mods whose source kind (the part before `:`) equals this, e.g. `"Tree"`.
    pub source: Option<String>,
    /// `cfg.skillName` / `cfg.summonSkillName` (`SkillName` tags).
    pub skill_name: Option<String>,
    pub summon_skill_name: Option<String>,
    /// `cfg.skillTypes` (`SkillType` tags).
    pub skill_types: Option<SkillTypes>,
    /// `cfg.skillGrantedEffect.id` (`SkillId` tags).
    pub skill_id: Option<String>,
    /// `cfg.skillGrantedEffect.baseFlags` or `cfg.baseFlags` (`BaseFlag` tags), e.g. `"spell"`.
    pub base_flags: Option<Vec<String>>,
    /// `cfg.skillCond`: per-skill conditions checked by `Condition` tags.
    pub skill_cond: HashMap<Var, bool>,
    /// `cfg.skillDist` (`DistanceRamp`, `MeleeProximity`).
    pub skill_dist: Option<f64>,
    /// `cfg.skillPart` (`SkillPart`).
    pub skill_part: Option<u32>,
    /// `cfg.slotName` (`SlotName`, `SocketedIn`).
    pub slot_name: Option<String>,
    /// `cfg.socketNum`, `cfg.socketColor` and the gem colour counts (`SocketedIn`).
    pub socket_num: Option<u32>,
    pub socket_color: Option<String>,
    pub strength_gems: Option<f64>,
    pub dexterity_gems: Option<f64>,
    pub intelligence_gems: Option<f64>,
    /// `cfg.skillGem` (`SocketedIn` keyword checks, via [`crate::GemLookup::gem_is_type`]).
    pub skill_gem: Option<GemInfo>,
    /// `cfg.skillStats`: fallback values for `GetStat`.
    pub skill_stats: HashMap<StatKey, f64>,
    /// `cfg.actor` (`ActorCondition` without a variable), e.g. `"enemy"`.
    pub actor: Option<String>,
    /// `cfg.item`: the item an `ItemCondition` checks when the slot is empty.
    pub item: Option<std::sync::Arc<dyn crate::ItemView>>,
}

/// The gem a skill comes from, as `calcLib.gemIsType` sees it: its name and tags.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GemInfo {
    pub name: String,
    /// Gem tags that are set (e.g. `"fire"`, `"area"`, `"grants_active_skill"`).
    pub tags: Vec<String>,
}

/// Upstream `MatchKeywordFlags` (`Data/Global.lua`): a mod with no keyword flags matches any
/// query; otherwise it matches if the query has *any* of its keyword flags, or *all* of them when
/// the mod sets `KeywordFlag.MatchAll`.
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
    /// Whether this mod passes a query's flag, keyword flag and source filters (the condition
    /// shared by every `*Internal` query upstream, minus the name and type checks).
    pub fn matches(
        &self,
        flags: ModFlags,
        keyword_flags: KeywordFlags,
        source: Option<&str>,
    ) -> bool {
        // `band(flags, mod.flags) == mod.flags`: the query has every flag the mod needs.
        flags.contains(self.flags)
            && match_keyword_flags(keyword_flags, self.keyword_flags)
            && source.is_none_or(|s| self.source.kind() == s)
    }

    /// Upstream `modLib.compareModParams`: same name, type, flags, keyword flags and tags (the
    /// source and value are not compared).
    pub fn same_params(&self, other: &Mod) -> bool {
        self.name == other.name
            && self.ty == other.ty
            && self.flags == other.flags
            && self.keyword_flags == other.keyword_flags
            && self.tags == other.tags
    }

    /// The key `ReplaceMod`/`ConvertMod` match on: name, type, flags, keyword flags and source.
    fn same_slot(&self, other: &Mod) -> bool {
        self.name == other.name
            && self.ty == other.ty
            && self.flags == other.flags
            && self.keyword_flags == other.keyword_flags
            && self.source == other.source
    }
}

/// Storage shared by [`ModList`] and [`ModDb`] (upstream `ModStore` plus `AddMod`/`AddList`).
pub trait ModStorage {
    fn add_mod(&mut self, m: Mod);

    fn add_list(&mut self, mods: impl IntoIterator<Item = Mod>)
    where
        Self: Sized,
    {
        for m in mods {
            self.add_mod(m);
        }
    }

    /// Upstream `ReplaceModInternal`: replaces the first mod with the same name, type, flags,
    /// keyword flags and source. Returns the mod back if nothing here matched, so the caller can
    /// try the parent store.
    fn replace_mod_internal(&mut self, m: Mod) -> Option<Mod>;

    /// Upstream `ConvertModInternal`: replaces the first mod named `old_name` (with the new
    /// mod's type, flags, keyword flags and source) by `m`. Returns the mod back if nothing
    /// matched.
    fn convert_mod_internal(&mut self, old_name: ModName, m: Mod) -> Option<Mod>;

    /// Upstream `ModStore:ScaleAddMod(mod, scale, replace)`: adds the mod with its value scaled
    /// (rounded like upstream), or replaces the matching mod when `replace`. Unscalable mods
    /// (a `GlobalEffect` tag with `unscalable`) and `scale == 1` add the mod unchanged. With
    /// `replace`, a scaled mod with no match in this store is dropped (upstream also tries the
    /// parent; use [`replace_mod_chain`] for that).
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

    /// Upstream `ModStore:ScaleAddList(modList, scale, replace)`.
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

    fn conditions(&self) -> &HashMap<Var, bool>;
    fn conditions_mut(&mut self) -> &mut HashMap<Var, bool>;
    fn multipliers(&self) -> &HashMap<Var, f64>;
    fn multipliers_mut(&mut self) -> &mut HashMap<Var, f64>;
}

/// Upstream `ModStore:ReplaceMod` over a child-to-parent chain: replaces in the first store that
/// has a match, else adds to the first (child) store.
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

/// Upstream `ModStore:ConvertMod` over a child-to-parent chain.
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

/// Object-safe part of [`ModStorage`], for parent chains mixing lists and databases.
pub trait ModStorageDyn {
    fn add_dyn(&mut self, m: Mod);
    fn replace_dyn(&mut self, m: Mod) -> Option<Mod>;
    fn convert_dyn(&mut self, old_name: ModName, m: Mod) -> Option<Mod>;
}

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

/// Mods in a flat list, in insertion order (upstream `ModList`).
#[derive(Debug, Clone, Default)]
pub struct ModList {
    pub mods: Vec<Mod>,
    pub conditions: HashMap<Var, bool>,
    pub multipliers: HashMap<Var, f64>,
}

impl ModList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Upstream `ModList:MergeMod`: a `BASE`/`INC`/`MORE` mod with the same params as an existing
    /// one (see [`Mod::same_params`]) is added into it; anything else is appended unless
    /// `skip_non_additive`.
    pub fn merge_mod(&mut self, m: Mod, skip_non_additive: bool) {
        if matches!(m.ty, Some(ModType::Base | ModType::Inc | ModType::More)) {
            if let Some(existing) = self.mods.iter_mut().find(|e| e.same_params(&m)) {
                // Upstream copies the existing mod and adds the values (Lua `+`).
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

    pub fn iter(&self) -> impl Iterator<Item = &Mod> {
        self.mods.iter()
    }

    pub fn len(&self) -> usize {
        self.mods.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mods.is_empty()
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
            None => Some(m),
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

/// Mods bucketed by name (upstream `ModDB`). Within a name, mods keep insertion order.
#[derive(Debug, Clone, Default)]
pub struct ModDb {
    pub mods: HashMap<ModName, Vec<Mod>>,
    pub conditions: HashMap<Var, bool>,
    pub multipliers: HashMap<Var, f64>,
}

impl ModDb {
    pub fn new() -> Self {
        Self::default()
    }

    /// The mods named `name`, in insertion order.
    pub fn mods_named(&self, name: ModName) -> &[Mod] {
        self.mods.get(&name).map_or(&[], Vec::as_slice)
    }

    /// Upstream `ModDB:AddDB`: appends every mod of `other`.
    pub fn add_db(&mut self, other: &ModDb) {
        for (name, list) in &other.mods {
            self.mods.entry(*name).or_default().extend(list.iter().cloned());
        }
    }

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
        // Upstream skips mods that were themselves put in by a replace (`curMod.replaced`) and
        // marks the new mod, so one mod is replaced at most once per store (quirk Q12).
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
                // Moves the mod from the old name's bucket to the new name's.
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

/// Builds a mod the way upstream's `mod(name, type, value, ...)` helper does, for tests and
/// for code that creates mods directly.
impl Mod {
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
        }
    }

    pub fn with_flags(mut self, flags: ModFlags) -> Mod {
        self.flags = flags;
        self
    }

    pub fn with_keyword_flags(mut self, keyword_flags: KeywordFlags) -> Mod {
        self.keyword_flags = keyword_flags;
        self
    }

    pub fn with_source(mut self, source: &str) -> Mod {
        self.source = crate::ModSource::parse(source);
        self
    }

    /// Whether `ModDb::replace_mod_internal` put this mod in (upstream `mod.replaced`).
    pub fn is_replaced(&self) -> bool {
        self.replaced
    }

    /// Whether `ModDb::convert_mod_internal` put this mod in (upstream `mod.converted`).
    pub fn is_converted(&self) -> bool {
        self.converted
    }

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

/// The value scaling of upstream `ScaleAddMod`.
fn scale_mod_value(m: &mut Mod, scale: f64) {
    use crate::precision::{DEFAULT_HIGH_PRECISION, high_precision, round};
    use crate::{DataValue, ListValue};
    // A table value: scale the nested mod, or the field `keyOfScaledMod` names.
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
            // `m_modf(round(v * scale, 2))`: the integer part, toward zero.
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
