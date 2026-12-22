//! Which affixes can roll on an item: Path of Building's (PoB's) `GetModSpawnWeight` and
//! `CanHaveMod`.
//!
//! Each affix lists tags with weights ("ring" 1000, "default" 0). The first tag the item has
//! decides: 0 means never. An item's tags come from its base, its influences ("ring_shaper")
//! and the affixes it has already.

use std::collections::BTreeSet;

use pob_data::raw::RawItemBase;

use crate::item::{AffixInfo, ItemData, ParsedItem, RareLikeUnique};
use crate::lua::lfind;

/// Influences: PoB's key and the `<display> Item` line that sets it. The first six are PoB's
/// "default" influences.
pub(crate) const INFLUENCES: &[(&str, &str)] = &[
    ("shaper", "Shaper Item"),
    ("elder", "Elder Item"),
    ("adjudicator", "Warlord Item"),
    ("basilisk", "Hunter Item"),
    ("crusader", "Crusader Item"),
    ("eyrie", "Redeemer Item"),
    ("cleansing", "Searing Exarch Item"),
    ("tangle", "Eater of Worlds Item"),
];

/// An item to check affixes for, with what the checks need looked up once.
pub(crate) struct SpawnRules<'a> {
    item: &'a ParsedItem,
    rare_like: Option<&'a RareLikeUnique>,
    has_base: bool,
    /// The base's tags, and the tags its influences add.
    base_tags: BTreeSet<&'a str>,
    influence_tags: BTreeSet<&'a str>,
    /// Tags that count as the item's own on top.
    include: BTreeSet<&'a str>,
}

impl<'a> SpawnRules<'a> {
    /// `extra` are tags from the item's other affixes and its cluster jewel type.
    pub(crate) fn new(
        data: &'a ItemData,
        item: &'a ParsedItem,
        base: Option<&'a RawItemBase>,
        rare_like: Option<&'a RareLikeUnique>,
        extra: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let tags = base.into_iter().flat_map(|b| &b.tags);
        let base_tags = tags.filter(|(_, on)| **on).map(|(t, _)| t.as_str()).collect();
        let influence_tags = INFLUENCES
            .iter()
            .filter(|(key, _)| item.influences.iter().any(|i| i == key))
            .filter_map(|(key, _)| base?.influence_tags.get(*key).map(String::as_str))
            .collect();
        let mut include: BTreeSet<&str> = extra.into_iter().collect();
        let title = item.title.as_deref().unwrap_or_default();
        if data.caster_crucible_uniques.contains(title) {
            include.insert("caster_unique_weapon");
        }
        if data.minion_crucible_uniques.contains(title) {
            include.insert("minion_unique_weapon");
        }
        SpawnRules { item, rare_like, has_base: base.is_some(), base_tags, influence_tags, include }
    }

    /// PoB's `GetModSpawnWeight`: how often the mod rolls (0 = never). `in_base` says whether
    /// the base has a tag.
    fn weight(
        &self,
        m: &AffixInfo,
        include: &BTreeSet<&str>,
        exclude: Option<&str>,
        in_base: impl Fn(&str) -> bool,
    ) -> f64 {
        let it = self.item;
        // An item without a base has no weights.
        if !self.has_base {
            return 0.0;
        }
        if it.restrict_tag == Some(true) {
            for key in &m.mod_tags {
                let blocked = match key.as_str() {
                    "caster" => it.no_caster == Some(true),
                    "attack" => it.no_attack == Some(true),
                    _ => false,
                };
                if blocked {
                    return 0.0;
                }
            }
        }
        if it.restrict_damage_type == Some(true) {
            let only = [
                ("fire", it.only_fire_damage),
                ("cold", it.only_cold_damage),
                ("lightning", it.only_lightning_damage),
                ("chaos", it.only_chaos_damage),
                ("physical", it.only_physical_damage),
            ];
            let required = only.iter().any(|(_, on)| *on == Some(true));
            let restricted =
                |k: &String| only.iter().any(|(e, on)| *e == k.as_str() && *on != Some(true));
            if required && m.mod_tags.iter().any(restricted) {
                return 0.0;
            }
        }
        let influenced = |key: &str| self.influence_tags.contains(key);
        let applies = |key: &str| {
            (in_base(key) || include.contains(key) || influenced(key)) && exclude != Some(key)
        };
        let mut weight = 0.0;
        for (i, key) in m.weight_key.iter().enumerate() {
            if applies(key) {
                let elevated = influenced(key) && lfind(&m.affix, "Elevated", false);
                weight =
                    if elevated { 1000.0 } else { m.weight_val.get(i).copied().unwrap_or(0.0) };
                break;
            }
        }
        for (i, key) in m.weight_multiplier_key.iter().enumerate() {
            if applies(key) {
                weight = weight * m.weight_multiplier_val.get(i).copied().unwrap_or(0.0) / 100.0;
                break;
            }
        }
        weight
    }

    /// PoB's `GetModSpawnWeight` with only the item's base and influences: whether it's over 0.
    pub(crate) fn can_spawn(&self, m: &AffixInfo) -> bool {
        self.weight(m, &BTreeSet::new(), None, |key| self.base_tags.contains(key)) > 0.0
    }

    /// PoB's `GetNecropolisModSpawnWeight` over 0: these mods name the base's tags in their way.
    pub(crate) fn necropolis_can_spawn(&self, m: &AffixInfo) -> bool {
        let own = |key: &String| self.base_tags.contains(key.replace("necropolis_", "").as_str());
        let first = m.weight_key.iter().position(own);
        first.is_some_and(|i| m.weight_val.get(i).is_some_and(|w| *w > 0.0))
    }

    /// PoB's `CanHaveMod`: whether the mod can roll on this item.
    pub(crate) fn can_have(&self, m: &AffixInfo) -> bool {
        let it = self.item;
        let own = |key: &str| self.base_tags.contains(key);
        if let Some(bases) = self.rare_like.and_then(|r| r.valid_base_tags.as_ref()) {
            // Some uniques use modifiers from another item type.
            return bases
                .iter()
                .any(|tags| self.weight(m, &self.include, None, |k| tags.contains(k)) > 0.0);
        }
        if it.can_have_only_support_skills_crucible_tree == Some(true) {
            return m
                .weight_key
                .iter()
                .position(|k| k == "crucible_unique_staff")
                .is_some_and(|i| m.weight_val.get(i).is_some_and(|w| *w != 0.0));
        } else if it.can_have_shield_crucible_tree == Some(true) {
            let include = BTreeSet::from(["crucible_unique_helmet", "shield"]);
            return self.weight(m, &include, None, own) > 0.0;
        } else if it.can_have_two_handed_sword_crucible_tree == Some(true) {
            let include = BTreeSet::from(["two_hand_weapon"]);
            return self.weight(m, &include, Some("one_hand_weapon"), own) > 0.0;
        }
        self.weight(m, &self.include, None, own) > 0.0
    }
}
