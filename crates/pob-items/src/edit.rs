//! Changes to an item from the Items tab's controls: quality, catalyst, influences, sockets
//! and links, variants and rolls.
//!
//! Each does what Path of Building's (PoB's) control does: change the item, then write its
//! text and read it again ([`ParsedItem::rebuild`]).

use std::collections::BTreeSet;

use crate::craft::AffixSlot;
use crate::item::{AffixInfo, ItemData, ModLine, ParsedItem, RollRange, Socket};
use crate::range::apply_range;
use crate::spawn::INFLUENCES;

/// PoB's names for the influences, in its order: (key, name). The last two are for armour.
pub const INFLUENCE_NAMES: [(&str, &str); 8] = [
    ("shaper", "Shaper"),
    ("elder", "Elder"),
    ("adjudicator", "Warlord"),
    ("basilisk", "Hunter"),
    ("crusader", "Crusader"),
    ("eyrie", "Redeemer"),
    ("cleansing", "Searing Exarch"),
    ("tangle", "Eater of Worlds"),
];

/// PoB's catalyst choices; the item stores the place in this list (0 is none).
pub const CATALYST_NAMES: [&str; 13] = [
    "Catalyst",
    "Abrasive (Attack)",
    "Accelerating (Speed)",
    "Dextral (Suffix)",
    "Fertile (Life & Mana)",
    "Imbued (Caster)",
    "Intrinsic (Attribute)",
    "Noxious (Physical & Chaos Damage)",
    "Prismatic (Resistance)",
    "Sinistral (Prefix)",
    "Tempering (Defense)",
    "Turbulent (Elemental)",
    "Unstable (Critical)",
];

/// A mod line with a roll to choose, or that can become Foulborn: which of the item's line lists it
/// is in, and where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeLine {
    pub(crate) list: &'static str,
    pub(crate) index: usize,
    /// Whether it has a roll.
    pub slider: bool,
}

/// One variant choice of an item.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantChoice {
    /// The names to choose from.
    pub options: Vec<String>,
    /// The chosen one's place in `options`.
    pub selected: Option<usize>,
    kind: VariantKind,
    /// For a variant group: the variant number of each option.
    ids: Vec<usize>,
}

/// What a [`VariantChoice`] sets.
#[derive(Debug, Clone, Copy, PartialEq)]
enum VariantKind {
    /// The game version, for items whose variants are in groups.
    Version,
    /// The main variant (0) or an alternate one (1 to 5).
    Variant(usize),
    Group(usize),
}

impl ParsedItem {
    /// The influences this item's controls offer: the last two only on armour pieces.
    pub fn influence_choices(&self) -> &'static [(&'static str, &'static str)] {
        let armour = matches!(
            self.item_type.as_deref(),
            Some("Helmet" | "Body Armour" | "Gloves" | "Boots")
        );
        let all = armour || self.can_have_eldritch_influence == Some(true);
        if all { &INFLUENCE_NAMES } else { &INFLUENCE_NAMES[..6] }
    }

    /// Sets the item's influences by key, in place of the ones it has.
    pub fn set_influences(&mut self, data: &ItemData, keys: &[&str]) {
        let all = self.has_elder_shaper_and_all_conqueror_influences == Some(true);
        self.reselect_affixes(data, |item| {
            item.influences = INFLUENCES
                .iter()
                .enumerate()
                .filter(|(i, (key, _))| if all { *i < 6 } else { keys.contains(key) })
                .map(|(_, (key, _))| (*key).to_string())
                .collect();
        });
    }

    pub fn set_quality(&mut self, data: &ItemData, quality: u32) {
        self.quality = Some(f64::from(quality));
        self.rebuild(data);
    }

    /// Whether the item can have a catalyst (PoB shows the choice only then).
    pub fn takes_catalyst(&self) -> bool {
        (self.crafted == Some(true) || self.mods.as_ref().is_some_and(|m| m.has_mod_tags))
            && matches!(self.item_type.as_deref(), Some("Amulet" | "Ring" | "Belt"))
    }

    /// Sets the catalyst, a place in [`CATALYST_NAMES`]. A new one has 20% quality.
    pub fn set_catalyst(&mut self, data: &ItemData, catalyst: usize) {
        self.reselect_affixes(data, |item| {
            item.catalyst = (catalyst > 0).then_some(catalyst);
            item.catalyst_quality = item.catalyst.map(|_| item.catalyst_quality.unwrap_or(20.0));
        });
    }

    pub fn set_catalyst_quality(&mut self, data: &ItemData, quality: u32) {
        self.reselect_affixes(data, |item| item.catalyst_quality = Some(f64::from(quality)));
    }

    /// Changes something the affixes depend on, then chooses every affix again as PoB does: it
    /// calls each affix control with its current row and slider.
    fn reselect_affixes(&mut self, data: &ItemData, change: impl FnOnce(&mut ParsedItem)) {
        // The chosen affix of a place, rolled again from its slider.
        let reroll = |item: &ParsedItem, slot: AffixSlot| -> Option<(String, f64)> {
            let affix = item.affix(slot)?;
            let pool = item.affix_pool(data)?;
            let choices = item.affix_choices(data, slot);
            let group = choices.iter().find(|g| g.mods.contains(&affix.mod_id))?;
            Some(group.roll(group.slider(affix), pool))
        };
        let slots = if self.crafted == Some(true) { self.affix_slots() } else { Vec::new() };
        // The first control still has the rows from before the change.
        let first = slots.first().and_then(|s| reroll(self, *s));
        change(self);
        for (i, slot) in slots.into_iter().enumerate() {
            let affix = if i == 0 { first.clone() } else { reroll(self, slot) };
            self.set_affix(data, slot, affix);
        }
        self.rebuild(data);
    }

    /// How many sockets have a colour to choose (abyssal ones don't).
    pub fn coloured_sockets(&self) -> usize {
        self.sockets.len().saturating_sub(self.abyssal_socket_count as usize)
    }

    /// The most sockets with a colour that the item can have.
    pub fn socket_limit(&self) -> usize {
        self.mods.as_ref().map_or(0, |m| m.selectable_socket_count.max(0.0) as usize)
    }

    /// Sets a socket's colour: `R`, `G`, `B` or `W`.
    pub fn set_socket_colour(&mut self, data: &ItemData, socket: usize, colour: &str) {
        if let Some(s) = self.sockets.get_mut(socket) {
            s.color = colour.to_string();
            self.rebuild(data);
        }
    }

    /// Whether a socket is linked to the next one.
    pub fn linked(&self, socket: usize) -> bool {
        let group = |i: usize| self.sockets.get(i).map(|s| s.group);
        group(socket).is_some() && group(socket) == group(socket + 1)
    }

    /// Links a socket to the next one, or cuts the link.
    pub fn set_link(&mut self, data: &ItemData, socket: usize, link: bool) {
        if link == self.linked(socket) || socket + 1 >= self.sockets.len() {
            return;
        }
        for s in &mut self.sockets[socket + 1..] {
            s.group = if link { s.group.saturating_sub(1) } else { s.group + 1 };
        }
        self.rebuild(data);
    }

    /// Adds a socket after the last coloured one, not linked to it.
    pub fn add_socket(&mut self, data: &ItemData) {
        let at = self.coloured_sockets();
        if at >= self.socket_limit() {
            return;
        }
        let group = at.checked_sub(1).map_or(0, |last| self.sockets[last].group + 1);
        let color = self.default_socket_color.clone().unwrap_or_default();
        self.sockets.insert(at, Socket { color, group });
        for s in &mut self.sockets[at + 1..] {
            s.group += 1;
        }
        self.rebuild(data);
    }

    /// The item's variant choices, as PoB's controls list them: the version and up to six
    /// variant groups, or the variant and its alternates.
    pub fn variant_choices(&self) -> Vec<VariantChoice> {
        let mut out = Vec::new();
        let names = self.variant_list.clone().unwrap_or_default();
        let place = |v: Option<f64>| v.map(|v| (v as usize).saturating_sub(1));
        if !self.uses_variant_groups {
            let alternates = [
                (self.has_alt_variant, self.variant_alt),
                (self.has_alt_variant2, self.variant_alt2),
                (self.has_alt_variant3, self.variant_alt3),
                (self.has_alt_variant4, self.variant_alt4),
                (self.has_alt_variant5, self.variant_alt5),
            ];
            let main = std::iter::once((Some(names.len() > 1), self.variant));
            for (i, (shown, value)) in main.chain(alternates).enumerate() {
                if shown == Some(true) {
                    let (options, selected) = (names.clone(), place(value));
                    let kind = VariantKind::Variant(i);
                    out.push(VariantChoice { options, selected, kind, ids: Vec::new() });
                }
            }
            return out;
        }
        if let Some(options) = self.version_list.clone().filter(|v| v.len() > 1) {
            let selected = place(self.selected_version);
            out.push(VariantChoice { options, selected, kind: VariantKind::Version, ids: vec![] });
        }
        let groups = self.variant_groups.keys().filter(|g| !self.group_options(**g).is_empty());
        for &group in groups.take(6) {
            // What another group has chosen isn't offered again.
            let taken: Vec<usize> = (self.variant_group_selections.iter())
                .filter(|(g, v)| **g != group && self.option_eligible(**g, **v))
                .map(|(_, v)| *v)
                .collect();
            let mut ids = self.group_options(group);
            ids.retain(|v| !taken.contains(v));
            let chosen = self.variant_group_selections.get(&group);
            out.push(VariantChoice {
                options: ids.iter().map(|v| names[*v - 1].clone()).collect(),
                selected: ids.iter().position(|v| Some(v) == chosen),
                kind: VariantKind::Group(group),
                ids,
            });
        }
        out
    }

    /// Takes one option of a variant choice.
    pub fn choose_variant(&mut self, data: &ItemData, choice: &VariantChoice, option: usize) {
        let number = Some((option + 1) as f64);
        match choice.kind {
            VariantKind::Version => {
                self.selected_version = number;
                self.normalise_variant_selections();
            }
            VariantKind::Group(group) => {
                let Some(id) = choice.ids.get(option) else { return };
                self.variant_group_selections.insert(group, *id);
                self.normalise_variant_selections();
            }
            VariantKind::Variant(0) => self.variant = number,
            VariantKind::Variant(1) => self.variant_alt = number,
            VariantKind::Variant(2) => self.variant_alt2 = number,
            VariantKind::Variant(3) => self.variant_alt3 = number,
            VariantKind::Variant(4) => self.variant_alt4 = number,
            VariantKind::Variant(_) => self.variant_alt5 = number,
        }
        self.rebuild(data);
    }

    /// The lines that have a roll to choose or a Foulborn version, with their text and roll (0 to
    /// 1).
    pub fn range_lines(&self) -> Vec<(RangeLine, &str, f64)> {
        let places = self.mods.iter().flat_map(|m| &m.range_lines);
        places
            .filter_map(|place| {
                let line = self.lines_of(place.list).get(place.index)?;
                let range = match &line.range {
                    Some(RollRange::One(r)) => *r,
                    Some(RollRange::Each(all)) => all.first().copied().unwrap_or(0.5),
                    None => 0.5,
                };
                Some((*place, line.line.as_str(), range))
            })
            .collect()
    }

    /// Sets the roll of one of [`Self::range_lines`].
    pub fn set_range(&mut self, data: &ItemData, place: RangeLine, range: f64) {
        if let Some(line) = self.lines_of_mut(place.list).get_mut(place.index) {
            line.range = Some(RollRange::One(range));
            self.rebuild(data);
        }
    }

    /// Whether a line is Foulborn; `None` if it has no Foulborn version.
    pub fn foulborn_line(&self, place: RangeLine) -> Option<bool> {
        let line = self.lines_of(place.list).get(place.index)?;
        (line.mod_id.is_some() && line.new_mod_id.is_some()).then(|| line.has("mutated"))
    }

    /// Turns a line's mod into its Foulborn version, or back (PoB's `MutateMod`).
    pub fn switch_foulborn(&mut self, data: &ItemData, place: RangeLine) {
        let Some(line) = self.lines_of(place.list).get(place.index).cloned() else { return };
        let foulborn = !line.has("mutated");
        let table = if foulborn { "Foulborn" } else { "ItemExclusive" };
        let (Some(id), Some(new_id)) = (&line.mod_id, &line.new_mod_id) else { return };
        let Some(info) = data.item_mods.get(table).and_then(|t| t.get(new_id)) else { return };
        // A mod can be several lines, all of which the new one replaces.
        let (mut first, mut kept) = (None, Vec::new());
        for old in std::mem::take(&mut self.explicit_mod_lines) {
            if old.mod_id.as_ref() == Some(id) && self.check_line(&old) {
                first.get_or_insert((kept.len(), old));
            } else {
                kept.push(old);
            }
        }
        if let Some((at, old)) = first {
            let mut new = ModLine {
                line: info.lines.join("\n"),
                mod_tags: info.mod_tags.clone(),
                variant_list: old.variant_list,
                version_list: old.version_list,
                variant_group_list: old.variant_group_list,
                mod_group: Some(new_id.clone()),
                ..ModLine::default()
            };
            if foulborn {
                new.set("mutated");
            }
            kept.insert(at, new);
        }
        self.explicit_mod_lines = kept;
        self.rebuild(data);
    }

    /// What an affix place is called: some uniques don't tell prefixes from suffixes.
    pub fn affix_label(&self, data: &ItemData, slot: AffixSlot) -> &'static str {
        if self.rare_like(data).is_some_and(|r| r.ignore_mod_type) {
            "Explicit"
        } else if slot.prefix {
            "Prefix"
        } else {
            "Suffix"
        }
    }

    /// A mod line's text at its roll.
    pub fn rolled_line(&self, line: &ModLine, data: &ItemData) -> String {
        let rolled = line.range.as_ref().and_then(|r| {
            let (scalar, base) = (line.value_scalar, line.corrupted_range);
            apply_range(&line.line, &r.to_range(), scalar, base, &data.scalability).ok()
        });
        rolled.unwrap_or_else(|| line.line.clone())
    }

    /// An affix's mod, from the item's affix pool.
    pub fn affix_info<'d>(&self, data: &'d ItemData, mod_id: &str) -> Option<&'d AffixInfo> {
        self.affix_pool(data)?.get(mod_id)
    }
}

/// Variant groups: each group picks one of its eligible variants, and no two the same one.
impl ParsedItem {
    pub(crate) fn normalise_variant_selections(&mut self) {
        self.selected_version = match self.version_list.as_ref().map(Vec::len).filter(|n| *n > 0) {
            Some(n) => Some(self.selected_version.unwrap_or(n as f64).min(n as f64).max(1.0)),
            None => None,
        };
        let groups: Vec<usize> = self.variant_groups.keys().copied().collect();
        self.variant_group_selections.retain(|g, _| groups.contains(g));
        let mut used = BTreeSet::new();
        let mut needs = Vec::new();
        for &g in &groups {
            if self.group_options(g).is_empty() {
                continue;
            }
            let sel = self.variant_group_selections.get(&g).copied();
            match sel {
                Some(s) if self.option_eligible(g, s) && !used.contains(&s) => {
                    used.insert(s);
                }
                _ => needs.push(g),
            }
        }
        for g in needs {
            let pick = self.group_options(g).into_iter().find(|v| !used.contains(v));
            match pick {
                Some(v) => {
                    self.variant_group_selections.insert(g, v);
                    used.insert(v);
                }
                None => {
                    self.variant_group_selections.remove(&g);
                }
            }
        }
    }

    pub(crate) fn option_eligible(&self, group: usize, variant: usize) -> bool {
        let versions = self.variant_groups.get(&group).and_then(|g| g.get(&variant));
        versions.is_some_and(|vs| {
            vs.contains(&0) || self.selected_version.is_some_and(|s| vs.contains(&(s as usize)))
        })
    }

    pub(crate) fn group_options(&self, group: usize) -> Vec<usize> {
        let n = self.variant_list.as_ref().map_or(0, Vec::len);
        (1..=n).filter(|&v| self.option_eligible(group, v)).collect()
    }
}
