//! "Add modifier...": mods put on an item next to its rolled affixes, from the crafting bench,
//! essences, beasts, fossils and so on, or typed in.
//!
//! [`ParsedItem::added_sources`] lists the sources and their mods as Path of Building's (PoB's)
//! popup does (`AddCustomModifierToDisplayItem`). An added mod is a line marked `{crafted}` (bench)
//! or `{custom}` (anything else), which [`ParsedItem::craft`] leaves alone.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use crate::item::{AffixInfo, ItemData, ModLine, ParsedItem};
use crate::modlist::is_zero_value_line;
use crate::spawn::SpawnRules;

/// Where added mods come from.
#[derive(Debug, Clone, PartialEq)]
pub struct AddedSource {
    pub name: &'static str,
    pub mods: Vec<AddedMod>,
}

/// A mod to choose in a source's list.
#[derive(Debug, Clone, PartialEq)]
pub struct AddedMod {
    /// The row's text, with colour codes.
    pub label: String,
    pub lines: Vec<String>,
    pub mod_tags: Vec<String>,
    /// From the crafting bench.
    pub crafted: bool,
}

/// What an added line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddedKind {
    /// From the crafting bench.
    Crafted,
    Custom,
    Crucible,
}

/// The sources in PoB's order: its id and name.
const SOURCES: [(&str, &str); 10] = [
    ("MASTER", "Crafting Bench"),
    ("ESSENCE", "Essence"),
    ("VEILED", "Veiled"),
    ("BEASTCRAFT", "Beastcraft"),
    ("NECROPOLIS", "Necropolis"),
    ("FOSSIL", "Fossil"),
    ("DELVE", "Delve Drop-restricted"),
    ("INCURSION", "Incursion Drop-restricted"),
    ("PREFIX", "Prefix"),
    ("SUFFIX", "Suffix"),
];

/// Whether only delve crafting (fossils) gives the mod.
pub(crate) fn is_delve(m: &AffixInfo) -> bool {
    matches!(m.affix.as_str(), "Subterranean" | "of the Underground")
}

impl ParsedItem {
    /// Whether the item can have added mods.
    pub fn takes_added_mods(&self, data: &ItemData) -> bool {
        matches!(self.rarity.as_str(), "MAGIC" | "RARE")
            || self.rare_like(data).is_some_and(|r| r.added_sources.is_some())
    }

    /// The sources that have mods for this item. Typing a mod in ("Custom") is always possible.
    pub fn added_sources(&self, data: &ItemData) -> Vec<AddedSource> {
        let ty = self.item_type.as_deref().unwrap_or_default();
        let only = self.rare_like(data).and_then(|r| r.added_sources.as_ref());
        let offered = |id: &str| {
            let fits = match id {
                _ if matches!(ty, "Tincture" | "Graft") => false,
                "MASTER" => ty != "Jewel",
                "ESSENCE" | "VEILED" | "BEASTCRAFT" => !matches!(ty, "Jewel" | "Flask"),
                "NECROPOLIS" => matches!(ty, "Helmet" | "Body Armour" | "Gloves" | "Boots"),
                "FOSSIL" | "DELVE" | "INCURSION" => !self.is_cluster_jewel && ty != "Flask",
                // A crafted item has its own lists for these.
                _ => self.crafted != Some(true),
            };
            fits && only.is_none_or(|only| only.contains(id))
        };
        let sources = SOURCES.iter().filter(|(id, _)| offered(id));
        sources
            .map(|(id, name)| AddedSource { name, mods: self.source_mods(data, id) })
            .filter(|source| !source.mods.is_empty())
            .collect()
    }

    /// One source's mods, in PoB's order.
    fn source_mods(&self, data: &ItemData, source: &str) -> Vec<AddedMod> {
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        let (Some(base), Some(pool)) = (base, self.affix_pool(data)) else { return Vec::new() };
        let rules = SpawnRules::new(data, self, Some(base), None, []);
        let ty = base.item_type.as_str();
        let row = |m: &AffixInfo, label: String| AddedMod {
            label,
            lines: m.lines.clone(),
            mod_tags: m.mod_tags.clone(),
            crafted: source == "MASTER",
        };
        let affix_type = |m: &AffixInfo| m.affix_type.clone().unwrap_or_default();
        let text = |m: &AffixInfo| m.lines.join("/");

        let table = |name: &str| data.item_mods.get(name).into_iter().flatten();
        let drops = |list: &std::collections::BTreeMap<String, Vec<String>>, name: &str| {
            let with_sub_type = base.sub_type.as_ref().map(|sub| format!("{ty}: {sub}"));
            let fits = |t: &String| t == ty || Some(t) == with_sub_type.as_ref();
            let mods = data.item_mods.get(name);
            list.iter()
                .filter(|(_, types)| types.iter().any(fits))
                .filter_map(|(id, _)| mods?.get_key_value(id))
                .collect::<Vec<_>>()
        };
        // These lists have prefixes first, then go by mod id.
        let mut by_id: Vec<(&String, &AffixInfo)> = match source {
            "MASTER" => {
                let slots = self.affix_slots().into_iter().filter_map(|s| self.affix(s));
                let groups: BTreeSet<&str> =
                    slots.filter_map(|a| Some(pool.get(&a.mod_id)?.group.as_str())).collect();
                let mods = data.master_mods.iter();
                let mut mods: Vec<&AffixInfo> = mods
                    .filter(|(m, types)| types.contains(ty) && !groups.contains(m.group.as_str()))
                    .map(|(m, _)| m)
                    .collect();
                mods.sort_by_key(|m| affix_type(m) != "Prefix");
                let label = |m: &AffixInfo| format!("{} ^8({})", text(m), affix_type(m));
                return mods.into_iter().map(|m| row(m, label(m))).collect();
            }
            "ESSENCE" => {
                let mods =
                    data.essences.iter().filter_map(|e| Some((e, pool.get(e.mods.get(ty)?)?)));
                let mut mods: Vec<_> = mods.collect();
                mods.sort_by(|(a, _), (b, _)| {
                    b.kind.total_cmp(&a.kind).then(b.tier.total_cmp(&a.tier))
                });
                let label = |name: &str, m: &AffixInfo| {
                    format!("{name}   ^8[{}] ({})", text(m), affix_type(m))
                };
                return mods.into_iter().map(|(e, m)| row(m, label(&e.name, m))).collect();
            }
            "PREFIX" | "SUFFIX" => {
                let of_type = |m: &AffixInfo| affix_type(m).to_uppercase() == source;
                let mods = pool.iter().filter(|(_, m)| of_type(m) && rules.can_spawn(m));
                let mut mods: Vec<_> = mods.collect();
                mods.sort_by(|(id_a, a), (id_b, b)| {
                    (a.stat_order.partial_cmp(&b.stat_order).unwrap_or(Ordering::Equal))
                        .then(b.level.total_cmp(&a.level))
                        // PoB leaves the order of the rest to chance.
                        .then_with(|| id_a.cmp(id_b))
                });
                let label = |m: &AffixInfo| format!("{}   ^8[{}]", m.affix, text(m));
                return mods.into_iter().map(|(_, m)| row(m, label(m))).collect();
            }
            "VEILED" => table("Veiled").filter(|(_, m)| rules.can_spawn(m)).collect(),
            "BEASTCRAFT" => table("Beastcraft").collect(),
            "NECROPOLIS" => {
                table("Necropolis").filter(|(_, m)| rules.necropolis_can_spawn(m)).collect()
            }
            "FOSSIL" => pool.iter().filter(|(_, m)| is_delve(m) && rules.can_spawn(m)).collect(),
            "DELVE" => drops(&data.delve_drops, "Delve"),
            _ => drops(&data.incursion_drops, "Explicit"),
        };
        by_id.sort_by_key(|(id, m)| (affix_type(m) != "Prefix", *id));
        let label = |m: &AffixInfo| format!("{} ({})", text(m), affix_type(m));
        by_id.into_iter().map(|(_, m)| row(m, label(m))).collect()
    }

    /// Puts a mod from [`Self::added_sources`] on the item.
    pub fn add_mod(&mut self, data: &ItemData, added: &AddedMod) {
        for text in &added.lines {
            let mod_tags = added.mod_tags.clone();
            let mut line = ModLine { line: text.clone(), mod_tags, ..ModLine::default() };
            line.set(if added.crafted { "crafted" } else { "custom" });
            self.explicit_mod_lines.push(line);
        }
        self.rebuild(data);
    }

    /// Puts a typed-in mod on the item.
    pub fn add_custom_mod(&mut self, data: &ItemData, text: &str) {
        if !text.trim().is_empty() {
            let mut line = ModLine { line: text.to_string(), ..ModLine::default() };
            line.set("custom");
            self.explicit_mod_lines.push(line);
        }
        self.rebuild(data);
    }

    /// The added lines: their place for [`Self::remove_added`], what they are, and their text at
    /// their roll. The places of crucible lines come after those of the explicit lines.
    pub fn added_lines(&self, data: &ItemData) -> Vec<(usize, AddedKind, String)> {
        let magic_or_rare = matches!(self.rarity.as_str(), "MAGIC" | "RARE");
        let has_crucible = !self.crucible_mod_lines.is_empty();
        if !magic_or_rare && !has_crucible && self.rare_like(data).is_none() {
            return Vec::new();
        }
        let lines = self.explicit_mod_lines.iter().chain(&self.crucible_mod_lines).enumerate();
        lines
            .filter_map(|(i, line)| {
                let kind = if line.has("crafted") {
                    AddedKind::Crafted
                } else if line.has("crucible") {
                    AddedKind::Crucible
                } else if line.has("custom") {
                    AddedKind::Custom
                } else {
                    return None;
                };
                Some((i, kind, self.rolled_line(line, data)))
            })
            .filter(|(_, _, text)| !is_zero_value_line(text))
            .collect()
    }

    pub fn remove_added(&mut self, data: &ItemData, place: usize) {
        if place < self.explicit_mod_lines.len() {
            self.explicit_mod_lines.remove(place);
        } else if place - self.explicit_mod_lines.len() < self.crucible_mod_lines.len() {
            self.crucible_mod_lines.remove(place - self.explicit_mod_lines.len());
        }
        self.rebuild(data);
    }
}
