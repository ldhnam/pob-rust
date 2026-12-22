//! "Add Implicit...": what Path of Building's (PoB's) popup offers for an item, and what it does
//! to it (`AddImplicitPopup.lua`).
//!
//! Armour with a Searing Exarch or Eater of Worlds influence can have their implicits, and a
//! unique can have a mod of another unique as its "vestigial" implicit. Anything can be typed in.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::choice::{Choice, ModText};
use crate::item::{AffixInfo, ItemData, ModLine, ParsedItem};
use crate::lua::gsub_str;
use crate::spawn::SpawnRules;

/// Where an implicit comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImplicitKind {
    Exarch,
    Eater,
    Vestigial,
}

impl ImplicitKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Exarch => "Searing Exarch",
            Self::Eater => "Eater of Worlds",
            Self::Vestigial => "Vestigial",
        }
    }

    /// The flag of its lines in item text: `{exarch}`.
    fn flag(self) -> &'static str {
        match self {
            Self::Exarch => "exarch",
            Self::Eater => "eater",
            Self::Vestigial => "vestigial",
        }
    }

    /// The choice whose changes the tooltip of a type of mods shows. PoB adds an eldritch mod to
    /// the item's lines there, even when it would replace one.
    pub fn tip(self, text: ModText) -> Choice {
        if self == Self::Vestigial { Choice::Implicit(text) } else { Choice::Explicit(text) }
    }
}

/// An implicit to choose.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplicitMod {
    /// The row's text, with colour codes.
    pub label: String,
    pub text: ModText,
    /// Vestigial: the unique the mod is from.
    pub unique: Option<String>,
}

/// Implicits that differ in their numbers only, or in when they work.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplicitGroup {
    /// The mod's text with `#` for its numbers.
    pub label: String,
    /// The mod the group's tooltip shows.
    pub shown: ModText,
    pub mods: Vec<ImplicitMod>,
}

/// A source with its mods.
#[derive(Debug, Clone, PartialEq)]
pub struct ImplicitSource {
    pub kind: ImplicitKind,
    pub groups: Vec<ImplicitGroup>,
}

impl ImplicitSource {
    /// Every mod as a choice, group by group, for sorting them.
    pub fn choices(&self) -> Vec<Choice> {
        let mods = self.groups.iter().flat_map(|g| &g.mods);
        mods.map(|m| Choice::AddImplicit(self.kind, m.text.clone())).collect()
    }

    /// The places of `order` (into [`Self::choices`]) by group: a group comes where its best mod
    /// is, with its mods in the order they have there.
    pub fn sorted(&self, order: &[usize]) -> Vec<Vec<usize>> {
        // The group of each choice.
        let groups = self.groups.iter().enumerate();
        let group_of: Vec<usize> =
            groups.flat_map(|(n, g)| std::iter::repeat_n(n, g.mods.len())).collect();
        let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
        for place in order {
            let Some(group) = group_of.get(*place) else { continue };
            match out.iter_mut().find(|(g, _)| g == group) {
                Some((_, places)) => places.push(*place),
                None => out.push((*group, vec![*place])),
            }
        }
        out.into_iter().map(|(_, places)| places).collect()
    }

    /// The group a choice is in.
    pub fn group_of(&self, place: usize) -> Option<&ImplicitGroup> {
        let mut left = place;
        self.groups.iter().find(|g| {
            let found = left < g.mods.len();
            left = left.saturating_sub(g.mods.len());
            found
        })
    }

    /// The mod of a choice.
    pub fn get(&self, place: usize) -> Option<&ImplicitMod> {
        self.groups.iter().flat_map(|g| &g.mods).nth(place)
    }
}

/// What vestigial implicits need (`vestigial.json`).
#[derive(Debug, Clone, Default)]
pub struct Vestigial {
    /// Mod id → the title of the unique it's from.
    mods: BTreeMap<String, String>,
    /// The item types that can have one.
    types: BTreeSet<String>,
    /// A unique's title in lower case → its item type, and whether it's in the core drop pool.
    uniques: BTreeMap<String, (String, bool)>,
}

pub(crate) fn from_json(v: &Value) -> Vestigial {
    let entries = |key: &str| v[key].as_object().into_iter().flatten();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    Vestigial {
        mods: entries("mods").map(|(id, title)| (id.clone(), text(title))).collect(),
        types: entries("types").map(|(ty, _)| ty.clone()).collect(),
        uniques: entries("uniques")
            .map(|(t, u)| (t.clone(), (text(&u["type"]), u["core"].as_bool() == Some(true))))
            .collect(),
    }
}

impl ParsedItem {
    /// Whether the item has an "Add Implicit..." button.
    pub fn can_add_implicit(&self) -> bool {
        let ty = self.item_type.as_deref().unwrap_or_default();
        let craftable = !matches!(ty, "Flask" | "Jewel")
            && matches!(self.rarity.as_str(), "NORMAL" | "MAGIC" | "RARE");
        !matches!(ty, "Tincture" | "Graft" | "Viscera")
            && (self.can_corrupt() || craftable)
            && self.implicits_cannot_be_changed != Some(true)
    }

    /// The sources for this item with their mods. Typing one in is always possible too.
    pub fn implicit_sources(&self, data: &ItemData) -> Vec<ImplicitSource> {
        let mut out = Vec::new();
        let title = self.title.as_deref().unwrap_or_default().to_lowercase();
        let ty = self.item_type.as_deref().unwrap_or_default();
        let table = &data.vestigial;
        if self.rarity == "UNIQUE"
            && table.uniques.get(&title).is_some_and(|(_, core)| *core)
            && table.types.contains(ty)
        {
            let groups = self.vestigial_mods(data, &title);
            out.push(ImplicitSource { kind: ImplicitKind::Vestigial, groups });
        }
        if !matches!(self.rarity.as_str(), "UNIQUE" | "RELIC")
            && matches!(ty, "Helmet" | "Body Armour" | "Gloves" | "Boots")
        {
            for (influence, kind) in
                [("cleansing", ImplicitKind::Exarch), ("tangle", ImplicitKind::Eater)]
            {
                if self.influences.iter().any(|i| i == influence) {
                    out.push(ImplicitSource { kind, groups: self.eldritch_mods(data, kind) });
                }
            }
        }
        out
    }

    /// The mods of other uniques of the item's type, each a group of its own.
    fn vestigial_mods(&self, data: &ItemData, title: &str) -> Vec<ImplicitGroup> {
        let table = &data.vestigial;
        let Some(pool) = data.item_mods.get("ItemExclusive") else { return Vec::new() };
        let mods = table.mods.iter().filter_map(|(id, unique)| {
            let from = unique.to_lowercase();
            let (ty, _) = table.uniques.get(&from)?;
            if Some(ty) != self.item_type.as_ref() || from == title {
                return None;
            }
            let info = pool.get(id)?;
            let label = format!("^xCBA5F1{}", info.lines.join("/"));
            let text = ModText::from(info);
            let row = ImplicitMod { label, text, unique: Some(unique.clone()) };
            let (label, shown) = (row.label.clone(), row.text.clone());
            Some(ImplicitGroup { label, shown, mods: vec![row] })
        });
        mods.collect()
    }

    fn eldritch_mods(&self, data: &ItemData, kind: ImplicitKind) -> Vec<ImplicitGroup> {
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        let rules = SpawnRules::new(data, self, base, None, []);
        let pool = self.affix_pool(data).into_iter().flatten();
        let own = |m: &AffixInfo| {
            m.affix_type.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(kind.flag()))
        };
        let mut mods: Vec<(&String, &AffixInfo)> =
            pool.filter(|(_, m)| own(m) && rules.can_spawn(m)).collect();
        mods.sort_by_key(|(id, _)| *id);
        // Mods that only work near a unique enemy or a boss are in the group of the plain ones.
        let mut groups: Vec<(String, Vec<(&String, &AffixInfo)>)> = Vec::new();
        for (id, m) in mods {
            let name = m.group.replace("PinnaclePresence", "").replace("UniquePresence", "");
            match groups.iter_mut().find(|(g, _)| *g == name) {
                Some((_, list)) => list.push((id, m)),
                None => groups.push((name, vec![(id, m)])),
            }
        }
        // PoB takes the first mod it comes across, in no fixed order (Q82); by id here.
        groups.sort_by(|(_, a), (_, b)| group_order(a[0].1, b[0].1));
        let groups = groups.into_iter().map(|(_, mut list)| {
            let shown = ModText::from(list[0].1);
            list.sort_by(|a, b| mod_order(*a, *b));
            let mods: Vec<ImplicitMod> = list
                .into_iter()
                .map(|(_, m)| ImplicitMod {
                    label: m.lines.join("/"),
                    text: m.into(),
                    unique: None,
                })
                .collect();
            let label = gsub_str(&mods[0].label, "%([%d%.]+%-[%d%.]+%)", "#", None);
            ImplicitGroup { label: gsub_str(&label, "[%d%.]+", "#", None), shown, mods }
        });
        groups.collect()
    }

    /// Puts an implicit on the item. An eldritch one replaces the one of its kind, and a vestigial
    /// one all implicits.
    pub fn add_implicit(&mut self, data: &ItemData, kind: ImplicitKind, text: &ModText) {
        let line = |text: &String, tags: &[String]| {
            let mut line =
                ModLine { line: text.clone(), mod_tags: tags.to_vec(), ..ModLine::default() };
            line.set(kind.flag());
            line
        };
        let new = text.lines.iter().map(|l| line(l, &text.tags));
        let lines = &mut self.implicit_mod_lines;
        let start = match kind {
            ImplicitKind::Vestigial => {
                lines.clear();
                0
            }
            // As many lines as the new mod has are replaced, whatever they are.
            _ => lines.iter().position(|l| l.has(kind.flag())).unwrap_or(lines.len()),
        };
        let end = (start + text.lines.len()).min(lines.len());
        lines.splice(start..end, new);
        self.rebuild(data);
    }

    /// Puts a typed-in implicit on the item.
    pub fn add_custom_implicit(&mut self, data: &ItemData, text: &str) {
        if !text.trim().is_empty() {
            let mut line = ModLine { line: text.to_string(), ..ModLine::default() };
            line.set("custom");
            self.implicit_mod_lines.push(line);
        }
        self.rebuild(data);
    }
}

/// By the stats of the lines, fewer lines first, then the highest level.
fn group_order(a: &AffixInfo, b: &AffixInfo) -> Ordering {
    for i in 0..a.lines.len().max(b.lines.len()) {
        let line = match (a.lines.get(i), b.lines.get(i)) {
            (None, _) => Ordering::Less,
            (_, None) => Ordering::Greater,
            _ => stat_order(a, b, i),
        };
        if line.is_ne() {
            return line;
        }
    }
    b.level.total_cmp(&a.level)
}

fn stat_order(a: &AffixInfo, b: &AffixInfo, line: usize) -> Ordering {
    let order = |m: &AffixInfo| m.stat_order.get(line).copied().unwrap_or(0.0);
    order(a).total_cmp(&order(b))
}

/// Within a group: the plain mods, those near a unique enemy, those near a boss; each by the first
/// line's stat and the number at the end of the mod's id.
fn mod_order((id_a, a): (&String, &AffixInfo), (id_b, b): (&String, &AffixInfo)) -> Ordering {
    let presence = |m: &AffixInfo| {
        if m.group.contains("PinnaclePresence") {
            2
        } else {
            u8::from(m.group.contains("UniquePresence"))
        }
    };
    let number = |id: &str| -> u32 {
        let digits = id.len() - id.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        id[id.len() - digits..].parse().unwrap_or(0)
    };
    (presence(a).cmp(&presence(b)))
        .then_with(|| stat_order(a, b, 0))
        .then_with(|| number(id_a).cmp(&number(id_b)))
        .then_with(|| id_a.cmp(id_b))
}
