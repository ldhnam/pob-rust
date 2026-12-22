//! Crafting: which affixes an item can have, and an item's text from the chosen ones.
//!
//! A crafted item stores its affixes by mod id, each with a roll (`Prefix: {range:0.5}Id`).
//! - [`ItemData::base_types`] and [`ItemData::new_item`] are Path of Building's (PoB's) "Craft
//!   item..." popup: an empty item on a base.
//! - [`ParsedItem::affix_choices`] is what PoB offers for one prefix or suffix (its
//!   `UpdateAffixControl`): the tiers of a mod are one [`AffixGroup`], and a slider over the
//!   group picks the tier and the roll ([`AffixGroup::roll`]).
//! - [`ParsedItem::craft`] is PoB's `Item:Craft`: it looks the ids up and writes their lines,
//!   the name and the level requirement, then reads the item's text again as PoB does.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::Rarity;
use crate::item::{
    Affix, AffixInfo, DEFAULT_AFFIX_QUALITY, ItemData, ModLine, ParsedItem, RareLikeUnique,
    RollRange,
};
use crate::lua::{gmatch_all, gsub_fn, gsub_str, lfind, lmatch, tonumber};
use crate::parse::{affix_table, parse_item_onto, sort_crafted_lines};
use crate::range::apply_range;
use crate::spawn::SpawnRules;

/// One roll range in a mod line, such as `(10-20)`.
const RANGE: &str = "%(%-?[%d%.]+%-%-?[%d%.]+%)";

/// One of an item's places for an affix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AffixSlot {
    /// In the item's prefixes, else in its suffixes.
    pub prefix: bool,
    /// The place in that list, from 0.
    pub index: usize,
}

/// A row of an affix choice: the tiers of one mod, lowest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AffixGroup {
    /// The mod's text; with several tiers its numbers are `#`.
    pub label: String,
    pub mods: Vec<String>,
    /// There is something to choose with the slider: a roll, or a tier.
    pub has_range: bool,
}

impl AffixGroup {
    /// The mod that stands for the group when it's compared or sorted: the middle tier.
    pub fn middle(&self) -> &str {
        // PoB's `1 + round((#list - 1) * 0.5)`, from 0.
        &self.mods[self.mods.len() / 2]
    }

    /// The mod id and its roll at a place of the group's slider (0 to 1), which goes through
    /// the tiers one after another.
    pub fn roll(&self, value: f64, pool: &HashMap<String, AffixInfo>) -> (String, f64) {
        let count = self.mods.len();
        let (index, mut range) = if count > 1 {
            let scaled = value * count as f64;
            let index = scaled.ceil().max(1.0);
            (index as usize, scaled - index + 1.0)
        } else {
            (1, value)
        };
        if self.flips(index, pool) {
            range = 1.0 - range;
        }
        (self.mods[index - 1].clone(), range)
    }

    /// PoB's `verifyRange`: whether a tier (from 1) rolls the other way. A mod whose text lists
    /// the higher number first does, so that the values keep going in one direction from tier to
    /// tier. PoB doesn't look at the next tier when it's the last one (see
    /// docs/upstream-quirks.md, Q79).
    fn flips(&self, index: usize, pool: &HashMap<String, AffixInfo>) -> bool {
        let tier = |i: usize| self.mods.get(i - 1).and_then(|id| pool.get(id));
        if index > 1 {
            flip_range(tier(index - 1), tier(index))
        } else {
            index + 1 < self.mods.len() && flip_range(tier(index), tier(index + 1))
        }
    }

    /// Where the slider's knob is for an affix: the place that [`Self::roll`] gives it from.
    pub fn knob(&self, affix: &Affix, pool: &HashMap<String, AffixInfo>) -> f64 {
        let index = self.mods.iter().position(|m| *m == affix.mod_id).unwrap_or(0);
        let mut affix = affix.clone();
        if self.flips(index + 1, pool)
            && let Some(RollRange::One(r)) = &mut affix.range
        {
            *r = 1.0 - *r;
        }
        self.slider(&affix)
    }

    /// The place PoB's slider gets for an affix of this group. As in PoB, a roll that [`Self::roll`]
    /// turned around is not turned back.
    pub fn slider(&self, affix: &Affix) -> f64 {
        // With nothing to choose the slider is hidden and stays in the middle.
        if !self.has_range {
            return DEFAULT_AFFIX_QUALITY;
        }
        let index = self.mods.iter().position(|m| *m == affix.mod_id).unwrap_or(0);
        let mut range = match &affix.range {
            Some(RollRange::One(r)) => *r,
            Some(RollRange::Each(all)) => all.first().copied().unwrap_or(DEFAULT_AFFIX_QUALITY),
            None => DEFAULT_AFFIX_QUALITY,
        }
        .clamp(0.0, 1.0);
        // The end of one tier is the start of the next; stay in this one.
        if range == 0.0 && index > 0 {
            range = 1e-4;
        }
        (index as f64 + range) / self.mods.len() as f64
    }
}

/// PoB's `flipRange`: whether the second mod's highest value is right before the first one's
/// lowest, so that the rolls have to go the other way to be continuous.
fn flip_range(a: Option<&AffixInfo>, b: Option<&AffixInfo>) -> bool {
    let ends = |m: Option<&AffixInfo>| -> Option<(f64, f64)> {
        let found = m?.lines.iter().find_map(|l| lmatch(l, "%((%d[%d%.]*)%-(%d[%d%.]*)%)"))?;
        Some((tonumber(&found[0])?, tonumber(&found[1])?))
    };
    let (Some((min_a, max_a)), Some((min_b, max_b))) = (ends(a), ends(b)) else { return false };
    if [min_a, max_a, min_b, max_b].iter().any(|v| v.fract() != 0.0) {
        return false;
    }
    let step = if min_a < min_b { 1.0 } else { -1.0 };
    min_a + step == max_b
}

impl ItemData {
    /// The types of base to craft on ("Ring", "Body Armour: Evasion"), each with its bases,
    /// highest level first (PoB's `itemBaseTypeList` and `itemBaseLists`).
    pub fn base_types(&self) -> BTreeMap<String, Vec<&str>> {
        let mut types: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for (name, base) in self.bases.iter().filter(|(_, b)| b.hidden != Some(true)) {
            let ty = match &base.sub_type {
                Some(sub) => format!("{}: {sub}", base.item_type),
                None => base.item_type.clone(),
            };
            types.entry(ty).or_default().push(name);
        }
        for list in types.values_mut() {
            // Stable, so bases of one level stay in the order of their names.
            list.sort_by_key(|name| std::cmp::Reverse(self.bases[*name].req.level.unwrap_or(1)));
        }
        types
    }

    /// A new item on a base (PoB's "Craft item..." popup). Magic and rare items can then get
    /// affixes. `title` is for rare items and better.
    pub fn new_item(&self, base_name: &str, rarity: Rarity, title: &str) -> Option<ParsedItem> {
        let base = self.bases.get(base_name)?;
        let (ty, sub_type) = (base.item_type.as_str(), base.sub_type.as_deref());
        let rarity = match rarity {
            _ if ty == "Viscera" => Rarity::Normal,
            // These can't be rare.
            Rarity::Rare
                if base.flask.is_some()
                    || (ty == "Jewel" && sub_type == Some("Charm"))
                    || ty == "Tincture" =>
            {
                Rarity::Magic
            }
            other => other,
        };
        let titled = !matches!(rarity, Rarity::Normal | Rarity::Magic);
        let no_quality = matches!(ty, "Amulet" | "Belt" | "Jewel" | "Quiver" | "Ring" | "Graft");
        let mut item = ParsedItem {
            name: base_name.to_string(),
            base_name: Some(base_name.to_string()),
            rarity: rarity.key().to_string(),
            quality: (!no_quality).then_some(0.0),
            title: titled.then(|| {
                if title.trim().is_empty() { "New Item".to_string() } else { title.to_string() }
            }),
            ..ParsedItem::default()
        };
        if matches!(rarity, Rarity::Magic | Rarity::Rare) {
            item.crafted = Some(true);
        }
        let implicits = base.implicit.as_deref().unwrap_or_default().lines();
        for (i, line) in implicits.filter(|l| !l.is_empty()).enumerate() {
            item.implicit_mod_lines.push(ModLine {
                line: line.to_string(),
                mod_tags: base.implicit_mod_types.get(i).cloned().unwrap_or_default(),
                ..ModLine::default()
            });
        }
        item.normalise_quality(self);
        item.rebuild(self);
        Some(item)
    }
}

impl ParsedItem {
    /// The unique this item is, when that unique is crafted like a rare item.
    pub(crate) fn rare_like<'d>(&self, data: &'d ItemData) -> Option<&'d RareLikeUnique> {
        data.rare_like_uniques.get(&self.title.as_ref()?.to_lowercase())
    }

    /// PoB's `BuildAndParseRaw`: writes the item's text, reads it again and builds the mod
    /// lists. What the text doesn't hold carries over from this item.
    pub fn rebuild(&mut self, data: &ItemData) {
        let raw = self.build_raw();
        *self = parse_item_onto(std::mem::take(self), &raw, None, false, data);
        self.build_mod_list(data);
    }

    /// How many prefixes and suffixes the item can have.
    fn affix_limits(&self) -> [usize; 2] {
        [&self.prefixes, &self.suffixes]
            .map(|l| l.limit.unwrap_or(self.affix_limit / 2.0).max(0.0) as usize)
    }

    /// The item's places for affixes: the prefixes, then the suffixes.
    pub fn affix_slots(&self) -> Vec<AffixSlot> {
        let [prefixes, suffixes] = self.affix_limits();
        let slots = |prefix, count| (0..count).map(move |index| AffixSlot { prefix, index });
        slots(true, prefixes).chain(slots(false, suffixes)).collect()
    }

    /// The affix in a place, if one is chosen.
    pub fn affix(&self, slot: AffixSlot) -> Option<&Affix> {
        let list = if slot.prefix { &self.prefixes } else { &self.suffixes };
        list.list.get(slot.index).filter(|a| a.mod_id != "None")
    }

    /// What can go in one place next to the item's other affixes (PoB's `UpdateAffixControl`),
    /// sorted by stat, then by level.
    pub fn affix_choices(&self, data: &ItemData, slot: AffixSlot) -> Vec<AffixGroup> {
        let Some(pool) = self.affix_pool(data) else { return Vec::new() };
        let rare_like = self.rare_like(data);
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        // The other affixes exclude their groups and add their tags.
        let (mut groups, mut tags) = (BTreeSet::new(), Vec::new());
        for other in self.affix_slots().into_iter().filter(|s| *s != slot) {
            let Some(m) = self.affix(other).and_then(|a| pool.get(&a.mod_id)) else { continue };
            if !rare_like.is_some_and(|r| r.allow_duplicate_groups) {
                groups.insert(m.group.as_str());
            }
            tags.extend(m.tags.iter().map(String::as_str));
        }
        let cluster = self.base_name.as_deref().and_then(|b| data.cluster_jewels.get(b));
        let skill = cluster.zip(self.cluster_jewel_skill.as_ref());
        tags.extend(skill.and_then(|(c, id)| c.skills.get(id)).map(|s| s.tag.as_str()));

        let rules = SpawnRules::new(data, self, base, rare_like, tags);
        let any_type = slot.prefix && rare_like.is_some_and(|r| r.ignore_mod_type);
        let ty = if slot.prefix { "Prefix" } else { "Suffix" };
        let chosen = self.affix(slot).map(|a| &a.mod_id);
        let mut found: Vec<(&String, &AffixInfo, bool)> = Vec::new();
        for (id, m) in pool {
            // Mods that only delve crafting gives are in "Add modifier...".
            let delve = crate::added::is_delve(m);
            if !(any_type || m.affix_type.as_deref() == Some(ty))
                || groups.contains(m.group.as_str())
                || delve
            {
                continue;
            }
            let can_have = rules.can_have(m);
            // The chosen affix stays even if it can't roll any more.
            if can_have || Some(id) == chosen {
                found.push((id, m, !can_have));
            }
        }
        found.sort_by(|(id_a, a, _), (id_b, b, _)| {
            (a.stat_order.partial_cmp(&b.stat_order).unwrap_or(Ordering::Equal))
                .then(a.level.total_cmp(&b.level))
                .then_with(|| id_a.cmp(id_b))
        });

        // Neighbours with the same stats are the tiers of one mod.
        let mut out: Vec<AffixGroup> = Vec::new();
        let mut last: Option<&[f64]> = None;
        for (id, m, retained) in found {
            if last != Some(&m.stat_order) {
                let label = m.lines.join("/");
                let has_range = lfind(&label, RANGE, false);
                out.push(AffixGroup { label, mods: Vec::new(), has_range });
                last = Some(&m.stat_order);
            }
            let Some(group) = out.last_mut() else { continue };
            if retained && self.is_cluster_jewel {
                group.label = format!("^8[Retained] {}", group.label);
            }
            group.mods.push(id.clone());
            if group.mods.len() == 2 {
                let label = gsub_str(&group.label, RANGE, "#", None);
                group.label = gsub_str(&label, "%-?%d+%.?%d*", "#", None);
                group.has_range = true;
            }
        }
        out
    }

    /// Puts an affix in a place (`None` empties it) and crafts the item again. A fractured
    /// affix's place stays fractured.
    pub fn set_affix(&mut self, data: &ItemData, slot: AffixSlot, affix: Option<(String, f64)>) {
        let list = if slot.prefix { &mut self.prefixes } else { &mut self.suffixes };
        let none = Affix { mod_id: "None".into(), range: None, fractured: false };
        while list.list.len() <= slot.index {
            list.list.push(none.clone());
        }
        let place = &mut list.list[slot.index];
        let fractured = place.fractured;
        *place = match affix {
            Some((mod_id, range)) => {
                Affix { mod_id, range: Some(RollRange::One(range)), fractured }
            }
            None => Affix { fractured, ..none },
        };
        self.craft(data);
    }

    /// The affixes this item can have by mod id (PoB's `self.affixes`), before their spawn
    /// weights are looked at.
    pub fn affix_pool<'d>(&self, data: &'d ItemData) -> Option<&'d HashMap<String, AffixInfo>> {
        let base = data.bases.get(self.base_name.as_deref()?)?;
        if let Some(rare_like) = self.rare_like(data) {
            return match &rare_like.affix_table {
                Some(table) => data.item_mods.get(table),
                None => Some(&rare_like.affixes),
            };
        }
        data.item_mods.get(affix_table(base))
    }

    /// Writes the explicit lines of the chosen prefixes and suffixes (PoB's `Item:Craft`).
    /// Bench-crafted and custom lines stay, after the affixes' lines. The mod lists are built
    /// again too.
    pub fn craft(&mut self, data: &ItemData) {
        let Some(pool) = self.affix_pool(data) else { return };
        let rare_like = self.rare_like(data).is_some();
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        let mut kept = std::mem::take(&mut self.explicit_mod_lines);
        kept.retain(|m| {
            m.has("crafted")
                || m.has("custom")
                || rare_like && !(m.has("prefix") || m.has("suffix"))
        });
        self.name_prefix.clear();
        self.name_suffix.clear();
        let mut level = base.and_then(|b| b.req.level).map(f64::from);
        let mut lines: Vec<ModLine> = Vec::new();
        let limits = self.affix_limits();
        for (list, slots) in [&self.prefixes, &self.suffixes].into_iter().zip(limits) {
            for affix in list.list.iter().take(slots) {
                let Some(m) = pool.get(&affix.mod_id) else { continue };
                let flag = match m.affix_type.as_deref() {
                    Some("Prefix") => {
                        self.name_prefix = format!("{} {}", m.affix, self.name_prefix);
                        Some("prefix")
                    }
                    Some("Suffix") => {
                        self.name_suffix = format!("{} {}", self.name_suffix, m.affix);
                        Some("suffix")
                    }
                    _ => None,
                };
                level = Some(level.unwrap_or(0.0).max((m.level * 0.8).floor()));
                let roll = affix.range.clone().unwrap_or(RollRange::One(DEFAULT_AFFIX_QUALITY));
                for (i, text) in m.lines.iter().enumerate() {
                    let line = apply_range(text, &roll.to_range(), None, None, &data.scalability)
                        .unwrap_or_else(|_| text.clone());
                    let order = m.stat_order.get(i).copied();
                    // Two affixes with the same stat (such as pure and hybrid life) share a line.
                    if order.is_some()
                        && let Some(same) = lines.iter_mut().find(|l| l.order == order)
                    {
                        same.line = add_numbers(&same.line, &line);
                        continue;
                    }
                    let mut ml =
                        ModLine { line, order, mod_tags: m.mod_tags.clone(), ..ModLine::default() };
                    for flag in flag.into_iter().chain(affix.fractured.then_some("fractured")) {
                        ml.set(flag);
                    }
                    lines.push(ml);
                }
            }
        }
        self.requirements.level = level;
        lines.append(&mut kept);
        sort_crafted_lines(&mut lines);
        self.explicit_mod_lines = lines;
        self.rebuild(data);
    }
}

/// `line` with each whole number raised by the number at the same place in `other`.
fn add_numbers(line: &str, other: &str) -> String {
    let others = gmatch_all(other, "%d+");
    let mut i = 0;
    gsub_fn(line, "%d+", None, |c| {
        let add: f64 = others.get(i)?[0].parse().ok()?;
        i += 1;
        let n: f64 = crate::lua::cap(&c[0]).parse().ok()?;
        Some(pob_modparser::lua_rt::fmt_num(n + add))
    })
}
