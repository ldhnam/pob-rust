//! Enchantments and anoints: what Path of Building's (PoB's) "Change Enchantment..." and
//! "Anoint..." popups offer for an item, and what they do to it.
//!
//! An item's enchantments are lines of their own ([`ParsedItem::enchant_mod_lines`]). An anoint is
//! one too: "Allocates" and a notable's name. Some items take more than one, each with its own
//! button; `slot` counts those from 0.

use std::collections::{BTreeMap, BTreeSet};

use pob_data::GameData;
use pob_data::raw::RawTree;

use crate::db::Search;
use crate::item::{ItemData, ModLine, ParsedItem};

/// Enchantments by source id (see [`SOURCES`]).
pub type EnchantSources = BTreeMap<String, Vec<String>>;

/// The enchantments of an item type.
#[derive(Debug, Clone, PartialEq)]
pub enum Enchantments {
    Plain(EnchantSources),
    /// Helmets: each skill has its own.
    BySkill(BTreeMap<String, EnchantSources>),
}

/// Where enchantments come from, in PoB's order: its id and name (`data.enchantmentSource`).
const SOURCES: [(&str, &str); 10] = [
    ("ENKINDLING", "Enkindling Orb"),
    ("INSTILLING", "Instilling Orb"),
    ("RUNESMITH", "Runecraft Bench"),
    ("HEIST", "Heist"),
    ("HARVEST", "Harvest"),
    ("DEDICATION", "Dedication to the Goddess"),
    ("ENDGAME", "Eternal Labyrinth"),
    ("MERCILESS", "Merciless Labyrinth"),
    ("CRUEL", "Cruel Labyrinth"),
    ("NORMAL", "Normal Labyrinth"),
];

/// Reads `enchantments.json`.
pub(crate) fn from_json(table: &serde_json::Value) -> BTreeMap<String, Enchantments> {
    let sources = |v: &serde_json::Value| -> EnchantSources {
        let lists = v.as_object().into_iter().flatten();
        lists
            .map(|(id, list)| {
                let lines = list.as_array().into_iter().flatten();
                (id.clone(), lines.filter_map(|l| Some(l.as_str()?.to_string())).collect())
            })
            .collect()
    };
    let types = table.as_object().into_iter().flatten();
    types
        .map(|(ty, v)| {
            let plain = SOURCES.iter().any(|(id, _)| v.get(id).is_some());
            let enchantments = if plain {
                Enchantments::Plain(sources(v))
            } else {
                let skills = v.as_object().into_iter().flatten();
                Enchantments::BySkill(skills.map(|(k, v)| (k.clone(), sources(v))).collect())
            };
            (ty.clone(), enchantments)
        })
        .collect()
}

impl Enchantments {
    /// The skills to choose from: those in `used`, or every skill when `all` is set or none of the
    /// used ones has an enchantment. Empty for items whose enchantments don't go by skill.
    pub fn skills(&self, used: &BTreeSet<&str>, all: bool) -> Vec<&str> {
        let Self::BySkill(skills) = self else { return Vec::new() };
        let all = all || !self.has_any(used);
        skills.keys().map(String::as_str).filter(|s| all || used.contains(s)).collect()
    }

    /// Whether one of these skills has an enchantment of its own.
    pub fn has_any(&self, used: &BTreeSet<&str>) -> bool {
        matches!(self, Self::BySkill(skills) if used.iter().any(|s| skills.contains_key(*s)))
    }

    /// The sources' names, each with its enchantments. `skill` only matters for helmets.
    pub fn sources(&self, skill: Option<&str>) -> Vec<(&'static str, &[String])> {
        let sources = match self {
            Self::Plain(sources) => Some(sources),
            Self::BySkill(skills) => skill.and_then(|s| skills.get(s)),
        };
        let Some(sources) = sources else { return Vec::new() };
        SOURCES
            .iter()
            .filter_map(|(id, name)| Some((*name, sources.get(*id)?.as_slice())))
            .collect()
    }
}

/// The names of the active skills these gems grant (Vaal and hybrid gems grant two).
pub fn skill_names<'a, 'g>(
    data: &'a GameData,
    gem_ids: impl IntoIterator<Item = &'g str>,
) -> BTreeSet<&'a str> {
    gem_ids
        .into_iter()
        .filter_map(|id| data.gems.get(id))
        .flat_map(|gem| [Some(&gem.granted_effect_id), gem.secondary_granted_effect_id.as_ref()])
        .filter_map(|id| data.skills.get(id?))
        .filter(|skill| skill.support != Some(true))
        .map(|skill| skill.name.as_str())
        .collect()
}

/// A passive that oils can put on an item.
#[derive(Debug, Clone, PartialEq)]
pub struct Notable {
    pub name: String,
    pub lines: Vec<String>,
}

/// A tree's passives with an oil recipe, by name.
pub fn anoint_notables(tree: &RawTree) -> Vec<Notable> {
    let nodes = tree.nodes.values().filter(|n| !n.recipe.is_empty());
    let mut notables: Vec<Notable> = nodes
        .map(|n| Notable {
            name: n.name.clone().unwrap_or_default(),
            lines: n.stats.iter().flat_map(|s| s.split('\n')).map(str::to_string).collect(),
        })
        .collect();
    notables.sort_by(|a, b| a.name.cmp(&b.name));
    notables
}

/// The places of the notables with the text in their name or lines. `mode` is a place in
/// [`crate::db::SEARCH_MODES`].
pub fn search_notables(notables: &[Notable], text: &str, mode: usize) -> Vec<usize> {
    let search = Search::new(text);
    let found = |n: &Notable| {
        let Some(search) = &search else { return true };
        let finds = |text: &str| search.finds_text(&text.to_ascii_lowercase());
        (mode != 2 && finds(&n.name)) || (mode != 1 && n.lines.iter().any(|l| finds(l)))
    };
    notables.iter().enumerate().filter(|(_, n)| found(n)).map(|(i, _)| i).collect()
}

impl ParsedItem {
    /// The enchantments this item can have.
    pub fn enchantments<'a>(&self, data: &'a ItemData) -> Option<&'a Enchantments> {
        let base = data.bases.get(self.base_name.as_deref()?)?;
        let key = match base.item_type.as_str() {
            "Flask" => "UtilityFlask",
            _ if base.weapon.is_some() => "Weapon",
            ty => ty,
        };
        data.enchantments.get(key)
    }

    /// The slots that have a "Change Enchantment..." button now.
    pub fn enchant_slots(&self, data: &ItemData) -> Vec<usize> {
        if self.enchantments(data).is_none() {
            return Vec::new();
        }
        let second = self.can_have_two_enchants == Some(true) && !self.enchant_mod_lines.is_empty();
        if second { vec![0, 1] } else { vec![0] }
    }

    /// Puts an enchantment in a slot, or takes it off with `None`. One written as two lines
    /// ("a/b") replaces all enchantments.
    pub fn enchant(&mut self, data: &ItemData, slot: usize, enchantment: Option<&str>) {
        let several = self.can_have_two_enchants == Some(true);
        let lines = &mut self.enchant_mod_lines;
        match enchantment {
            None if several => {
                if slot < lines.len() {
                    lines.remove(slot);
                }
            }
            // One enchantment can be several lines.
            None => lines.clear(),
            Some(text) => {
                let mut parts = text.split('/').filter(|p| !p.is_empty());
                if let (Some(first), Some(second)) = (parts.next(), parts.next()) {
                    *lines = vec![crafted(first), crafted(second)];
                } else {
                    if !several {
                        lines.truncate(1);
                    }
                    replace(lines, slot, text);
                }
            }
        }
        self.rebuild(data);
    }

    /// Whether oils work on the item: on amulets, and on items that say so.
    pub fn is_anointable(&self, data: &ItemData) -> bool {
        self.base_name.as_deref().and_then(|b| data.bases.get(b)).is_some_and(|base| {
            base.cannot_be_anointed != Some(true)
                && base.sub_type.as_deref() != Some("Talisman")
                && (self.can_be_anointed == Some(true) || base.item_type == "Amulet")
        })
    }

    /// The slots that have an "Anoint..." button now: one more than the item has enchantments, up
    /// to what it can have.
    pub fn anoint_slots(&self, data: &ItemData) -> Vec<usize> {
        if !self.is_anointable(data) {
            return Vec::new();
        }
        let allowed = [
            Some(true),
            self.can_have_two_enchants,
            self.can_have_three_enchants,
            self.can_have_four_enchants,
        ];
        let used = self.enchant_mod_lines.len();
        (0..4).filter(|slot| allowed[*slot] == Some(true) && used >= *slot).collect()
    }

    /// How many more anoints the item can take (PoB's `getMissingAnointCount`).
    pub fn missing_anoints(&self, data: &ItemData) -> usize {
        if !self.is_anointable(data) {
            return 0;
        }
        let max = if self.can_have_four_enchants == Some(true) {
            4
        } else if self.can_have_three_enchants == Some(true) {
            3
        } else if self.can_have_two_enchants == Some(true) {
            2
        } else {
            1
        };
        max - self.anoints(data).len().min(max)
    }

    /// The names of the anointed notables (PoB's `getAnoint`). A Putrid Seed's are in lower case.
    pub fn anoints(&self, data: &ItemData) -> Vec<String> {
        let blightcore = self.is_blightcore(data);
        let lines = [
            &self.enchant_mod_lines,
            &self.scourge_mod_lines,
            &self.implicit_mod_lines,
            &self.explicit_mod_lines,
            &self.crucible_mod_lines,
        ];
        lines
            .into_iter()
            .flatten()
            .filter_map(|m| {
                // Lua's `line:find("Allocates ([a-zA-Z ]+)")`: "Allocates " and a letter or space.
                let allocates = m.line.match_indices("Allocates ").find_map(|(i, s)| {
                    let rest = &m.line[i + s.len()..];
                    rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == ' ').then_some(rest)
                });
                if let Some(name) = allocates {
                    return Some(name.to_string());
                }
                let lower = blightcore.then(|| m.line.to_ascii_lowercase())?;
                let name = lower.strip_prefix("1 added passive skill is ")?;
                (!name.is_empty()).then(|| name.to_string())
            })
            .collect()
    }

    /// Anoints a notable in a slot, or takes the slot's anoint off with `None`.
    pub fn anoint(&mut self, data: &ItemData, slot: usize, notable: Option<&str>) {
        // A Putrid Seed grows its passives instead.
        let start = if self.is_blightcore(data) { "1 Added Passive Skill is" } else { "Allocates" };
        let lines = &mut self.enchant_mod_lines;
        match notable {
            Some(name) => replace(lines, slot, &format!("{start} {name}")),
            None if slot < lines.len() => {
                lines.remove(slot);
            }
            None => {}
        }
        self.rebuild(data);
    }

    /// The text of the anoint popup's button.
    pub fn anoint_label(&self, data: &ItemData, slot: usize, notable: Option<&str>) -> String {
        match (notable, self.anoints(data).get(slot)) {
            (Some(name), _) => format!("Anoint {name}"),
            (None, Some(current)) => format!("Remove {current}"),
            (None, None) => "No Anoint".to_string(),
        }
    }

    fn is_blightcore(&self, data: &ItemData) -> bool {
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        base.is_some_and(|b| b.sub_type.as_deref() == Some("Blightcore"))
    }
}

/// An enchantment line; PoB marks them as crafted.
fn crafted(text: &str) -> ModLine {
    let mut line = ModLine { line: text.to_string(), ..ModLine::default() };
    line.set("crafted");
    line
}

/// Puts a line in a slot, in place of the one there.
fn replace(lines: &mut Vec<ModLine>, slot: usize, text: &str) {
    if slot < lines.len() {
        lines.remove(slot);
    }
    lines.insert(slot.min(lines.len()), crafted(text));
}
