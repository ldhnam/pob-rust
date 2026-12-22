//! The item browser: PoB's unique items and rare templates, with its filters (a port of
//! `Classes/ItemDBControl.lua` and the item lists `Modules/Main.lua` loads).
//!
//! [`ItemDb`] holds one list, sorted by name. [`DbFilter`] holds the filters' choices as places
//! in the lists the drop-downs show ([`SLOTS`], [`ItemDb::types`], [`SOURCES`], ...), and
//! [`ItemDb::matching`] gives the items that pass.

use std::collections::BTreeMap;

use pob_data::GameData;

use crate::item::{ItemData, ModLine, ParsedItem};
use crate::lua::gmatch_all;
use crate::parse::load_item;

/// Slot choices.
pub const SLOTS: [&str; 18] = [
    "Any slot",
    "Weapon 1",
    "Weapon 2",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring",
    "Belt",
    "Jewel",
    "Flask",
    "Graft 1",
    "Graft 2",
    "Head",
    "Body",
    "Arm",
    "Leg",
];
/// The first type choices, before the list's own item types.
const TYPES: [&str; 5] =
    ["Any type", "Armour", "Jewellery", "One Handed Melee", "Two Handed Melee"];
/// The first league choices, before the league names.
const LEAGUES: [&str; 2] = ["Any league", "No league"];
/// Requirement choices.
pub const REQUIREMENTS: [&str; 4] =
    ["Any requirements", "Current level", "Current attributes", "Current useable"];
/// Where a unique comes from. The first choice hides the ones that can't be had any more.
pub const SOURCES: [&str; 8] = [
    "Obtainable",
    "Any source",
    "Unobtainable",
    "Vendor Recipe",
    "Upgraded",
    "Boss Item",
    "Corruption",
    "Core Drop Pool",
];
/// Where the search looks.
pub const SEARCH_MODES: [&str; 3] = ["Anywhere", "Names", "Modifiers"];

const ONE_HANDED_MELEE: [&str; 7] = [
    "Claw",
    "Dagger",
    "One Handed Axe",
    "One Handed Mace",
    "One Handed Sword",
    "Sceptre",
    "Thrusting One Handed Sword",
];
const TWO_HANDED_MELEE: [&str; 5] =
    ["Staff", "Fishing Rod", "Two Handed Axe", "Two Handed Mace", "Two Handed Sword"];

/// The filters' choices, as places in their lists. The default is PoB's: obtainable items of
/// any kind.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DbFilter {
    /// In [`SLOTS`].
    pub slot: usize,
    /// In [`ItemDb::types`].
    pub item_type: usize,
    /// In [`ItemDb::leagues`] (uniques only, like the next two).
    pub league: usize,
    /// In [`REQUIREMENTS`].
    pub requirement: usize,
    /// In [`SOURCES`].
    pub source: usize,
    /// Text to look for. `a|b` finds either, and brackets group: `(fire|cold) damage`.
    pub search: String,
    /// In [`SEARCH_MODES`].
    pub search_mode: usize,
}

/// The character's level and attributes, for the requirement filter.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DbCharacter {
    pub level: f64,
    pub str: f64,
    pub dex: f64,
    pub int: f64,
}

/// One list of the item browser.
#[derive(Debug, Clone, Default)]
pub struct ItemDb {
    /// Sorted by name, without a leading "The".
    pub items: Vec<ParsedItem>,
    /// The type filter's choices.
    pub types: Vec<String>,
    /// The league filter's choices.
    pub leagues: Vec<String>,
    /// The list has the league, requirement and source filters.
    pub unique: bool,
}

impl ItemDb {
    /// PoB's unique items.
    pub fn uniques(game: &GameData, data: &ItemData) -> ItemDb {
        let texts = game.uniques.values().flatten();
        Self::new(texts.map(|t| load_item(t, Some("UNIQUE"), true, data)), true)
    }

    /// PoB's rare templates: common rare items with typical affixes.
    pub fn rares(game: &GameData, data: &ItemData) -> ItemDb {
        let texts = game.tables.get("rares.json").and_then(|v| v.as_array());
        let texts = texts.into_iter().flatten().filter_map(|t| t.as_str());
        let items = texts.map(|text| {
            let mut item = load_item(text, Some("RARE"), true, data);
            if item.crafted == Some(true) {
                let base = item.base_name.as_ref().and_then(|b| data.bases.get(b));
                if item.implicit_mod_lines.is_empty()
                    && let Some(base) = base
                    && let Some(implicit) = &base.implicit
                {
                    let lines = implicit.lines().filter(|l| !l.is_empty()).enumerate();
                    item.implicit_mod_lines = lines
                        .map(|(i, line)| ModLine {
                            line: line.to_string(),
                            mod_tags: base.implicit_mod_types.get(i).cloned().unwrap_or_default(),
                            ..ModLine::default()
                        })
                        .collect();
                }
                item.craft(data);
            }
            item
        });
        Self::new(items, false)
    }

    /// Every base as a plain item. PoB has no such list; it makes plain items by crafting.
    pub fn bases(data: &ItemData) -> ItemDb {
        let shown = data.bases.iter().filter(|(_, b)| b.hidden != Some(true));
        let texts = shown.map(|(name, _)| format!("Rarity: NORMAL\n{name}"));
        Self::new(texts.map(|t| load_item(&t, None, false, data)), false)
    }

    /// The item's text, with its rarity (PoB's lists leave it out).
    pub fn text(item: &ParsedItem) -> String {
        if item.raw.starts_with("Rarity:") {
            item.raw.clone()
        } else {
            format!("Rarity: {}\n{}", item.rarity, item.raw.trim())
        }
    }

    fn new(items: impl Iterator<Item = ParsedItem>, unique: bool) -> ItemDb {
        // PoB keeps one item per name.
        let by_name: BTreeMap<String, ParsedItem> =
            items.filter(|i| i.base_name.is_some()).map(|i| (i.name.clone(), i)).collect();
        let mut items: Vec<ParsedItem> = by_name.into_values().collect();
        let key = |i: &ParsedItem| i.name.strip_prefix("The ").unwrap_or(&i.name).to_string();
        items.sort_by_cached_key(key);
        // `BTreeMap` keys are sorted and unique; the values aren't needed.
        let mut types = BTreeMap::new();
        let mut leagues = BTreeMap::new();
        for item in &items {
            types.insert(item.item_type.clone().unwrap_or_default(), ());
            for c in gmatch_all(item.league.as_deref().unwrap_or_default(), " ?([%w ]+),?") {
                leagues.insert(c[0].clone(), ());
            }
        }
        let list = |first: &[&str], rest: BTreeMap<String, ()>| {
            first.iter().map(|s| (*s).to_string()).chain(rest.into_keys()).collect()
        };
        ItemDb { items, types: list(&TYPES, types), leagues: list(&LEAGUES, leagues), unique }
    }

    /// The places in [`Self::items`] of the items that pass the filters, in the list's order.
    pub fn matching(
        &self,
        filter: &DbFilter,
        character: &DbCharacter,
        data: &ItemData,
    ) -> Vec<usize> {
        let search = Search::new(&filter.search);
        let passes = |item: &ParsedItem| {
            self.slot_and_type(item, filter, data)
                && (!self.unique || self.unique_filters(item, filter, character))
                && search.as_ref().is_none_or(|s| s.finds(item, filter.search_mode, data))
        };
        (0..self.items.len()).filter(|i| passes(&self.items[*i])).collect()
    }

    fn slot_and_type(&self, item: &ParsedItem, filter: &DbFilter, data: &ItemData) -> bool {
        if filter.slot > 0 {
            let wanted = SLOTS[filter.slot];
            let slot = item.primary_slot(data);
            // "Ring" also takes "Ring 1".
            let kind = slot.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end();
            if slot != wanted && kind != wanted {
                return false;
            }
        }
        let ty = item.item_type.as_deref().unwrap_or_default();
        match self.types.get(filter.item_type).map_or("Any type", String::as_str) {
            "Any type" => true,
            "Armour" => {
                let base = item.base_name.as_ref().and_then(|b| data.bases.get(b));
                base.is_some_and(|b| b.armour.is_some())
            }
            "Jewellery" => matches!(ty, "Amulet" | "Ring" | "Belt"),
            "One Handed Melee" => ONE_HANDED_MELEE.contains(&ty),
            "Two Handed Melee" => TWO_HANDED_MELEE.contains(&ty),
            wanted => ty == wanted,
        }
    }

    /// The league, source and requirement filters, which only the unique list has.
    fn unique_filters(&self, item: &ParsedItem, filter: &DbFilter, c: &DbCharacter) -> bool {
        let league_ok = match self.leagues.get(filter.league).map_or("Any league", String::as_str) {
            "Any league" => true,
            "No league" => item.league.is_none(),
            wanted => item.league.as_ref().is_some_and(|l| l.contains(wanted)),
        };
        let source = item.source.as_deref().unwrap_or_default();
        let obtainable =
            source != "No longer obtainable" && item.league.as_deref() != Some("Race Events");
        let source_ok = match SOURCES[filter.source] {
            "Obtainable" => obtainable,
            "Unobtainable" => !obtainable,
            "Vendor Recipe" => source == "Vendor Recipe",
            "Upgraded" => source.contains("Upgraded from"),
            "Boss Item" => source.contains("Drops from unique"),
            "Corruption" => source.contains("Vaal Orb"),
            "Core Drop Pool" => item.source.is_none(),
            _ => true,
        };
        let level_ok = item.requirements.level.is_none_or(|l| l <= c.level);
        let attributes_ok = item
            .mods
            .as_ref()
            .is_none_or(|m| m.str_mod <= c.str && m.dex_mod <= c.dex && m.int_mod <= c.int);
        let requirement_ok = match REQUIREMENTS[filter.requirement] {
            "Current level" => level_ok,
            "Current attributes" => attributes_ok,
            "Current useable" => level_ok && attributes_ok,
            _ => true,
        };
        league_ok && source_ok && requirement_ok
    }
}

/// A search text, split into its alternatives.
pub(crate) struct Search {
    /// Any of these is a match.
    patterns: Vec<String>,
    /// The same without spaces, for the names of the mods.
    mod_name_patterns: Vec<String>,
}

impl Search {
    /// `None` for a blank text, which finds everything.
    pub(crate) fn new(text: &str) -> Option<Search> {
        let text = text.to_ascii_lowercase();
        if text.trim().is_empty() {
            return None;
        }
        // Everything Lua's patterns give a meaning is taken literally, but for brackets and `|`.
        let mut pattern = String::new();
        for c in text.chars() {
            if "-.+[]$^%?*".contains(c) {
                pattern.push('%');
            }
            pattern.push(c);
        }
        Some(Search {
            mod_name_patterns: or_patterns(&pattern.replace(' ', "")),
            patterns: or_patterns(&pattern),
        })
    }

    /// Whether a lower-case text has it.
    pub(crate) fn finds_text(&self, text: &str) -> bool {
        any_match(&self.patterns, text)
    }

    /// Whether the item's name or mods have the text, by the search mode.
    fn finds(&self, item: &ParsedItem, mode: usize, data: &ItemData) -> bool {
        let mode = SEARCH_MODES[mode];
        let explicit = &item.explicit_mod_lines;
        if mode != "Modifiers" {
            let mut name = item.name.to_ascii_lowercase();
            if explicit.iter().any(|m| m.new_mod_id.is_some()) {
                name.insert_str(0, "foulborn ");
            }
            if any_match(&self.patterns, &name) {
                return true;
            }
        }
        if mode == "Names" {
            return false;
        }
        let plain = item.enchant_mod_lines.iter().chain(&item.implicit_mod_lines);
        if plain.into_iter().any(|m| any_match(&self.patterns, &m.line.to_ascii_lowercase())) {
            return true;
        }
        let in_explicit = explicit.iter().any(|m| {
            let mut line = m.line.clone();
            // The other side of a Foulborn line counts too.
            let other = m.new_mod_id.as_ref().and_then(|id| {
                ["ItemExclusive", "Foulborn"]
                    .iter()
                    .find_map(|t| data.item_mods.get(*t).and_then(|mods| mods.get(id)))
            });
            if let Some(other) = other {
                line.push_str(&other.lines.join(" "));
            }
            any_match(&self.patterns, &line.to_ascii_lowercase())
        });
        in_explicit
            || item
                .mods
                .iter()
                .flat_map(|m| &m.base_mods)
                .any(|m| any_match(&self.mod_name_patterns, &m.name.as_str().to_ascii_lowercase()))
    }
}

/// Whether one of the patterns is in `text`. A pattern Lua can't read (an open bracket) finds
/// nothing, as in PoB.
fn any_match(patterns: &[String], text: &str) -> bool {
    patterns
        .iter()
        .any(|p| matches!(pob_lua_pattern::match_(text.as_bytes(), p.as_bytes(), 1), Ok(Some(_))))
}

/// The alternatives of a search pattern (PoB's `string.matchOrPattern`): `(a|b) c` gives `a c`
/// and `b c`.
fn or_patterns(pattern: &str) -> Vec<String> {
    // The bracketed groups, by place, each with its own alternatives.
    let mut groups: Vec<(usize, usize, Vec<String>)> = Vec::new();
    let mut from = 0;
    while let Some(open) = pattern[from..].find('(').map(|i| i + from) {
        let mut depth = 0;
        let close = pattern[open..].char_indices().find_map(|(i, c)| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            (depth == 0).then_some(open + i)
        });
        let Some(close) = close else {
            // An open bracket without its partner is no group.
            from = open + 1;
            continue;
        };
        groups.push((open, close, or_patterns(&pattern[open + 1..close])));
        from = close + 1;
    }
    let mut built = vec![pattern[..groups.first().map_or(pattern.len(), |g| g.0)].to_string()];
    for (i, (_, close, options)) in groups.iter().enumerate() {
        let end = groups.get(i + 1).map_or(pattern.len(), |g| g.0);
        let rest = &pattern[close + 1..end];
        built = built
            .iter()
            .flat_map(|b| options.iter().map(move |o| format!("{b}{o}{rest}")))
            .collect();
    }
    let mut out: Vec<String> = Vec::new();
    for option in built.iter().flat_map(|b| b.split('|')).filter(|o| !o.is_empty()) {
        if !out.iter().any(|o| o == option) {
            out.push(option.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::or_patterns;

    #[test]
    fn search_alternatives() {
        assert_eq!(or_patterns("life"), ["life"]);
        assert_eq!(or_patterns("fire|cold"), ["fire", "cold"]);
        assert_eq!(or_patterns("(fire|cold) damage"), ["fire damage", "cold damage"]);
        assert_eq!(or_patterns("a (b|(c|d) e)"), ["a b", "a c e", "a d e"]);
        assert_eq!(or_patterns("(open"), ["(open"]);
    }
}
