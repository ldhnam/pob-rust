//! Items: the item model for builds. Early stage, partly built.
//!
//! So far it holds an [`Item`] as raw text (exactly as Path of Building stores it), reads the
//! item header ([`parse_header`] gives an [`ItemHeader`] with rarity, name and base), and knows
//! the equipment [`SLOTS`], which items fit where ([`slot_accepts`]) and [`ItemSet`]s.
//! [`range`] turns mod lines with roll ranges into the line for one roll. [`parse_item`] reads
//! item text ([`ParsedItem`]), [`ParsedItem::build_raw`] writes it back, and
//! [`ParsedItem::build_mod_list`] (or [`load_item`] for both steps) turns its mod lines into
//! mod lists and item stats ([`modlist`]). [`ParsedItem::from_game_json`] reads an item from the
//! game's own JSON (character imports). [`ParsedItem::craft`] writes an item's lines from
//! its chosen affixes ([`craft`] also has new items and which affixes they can get), [`edit`]
//! has the changes the Items tab's controls make, [`added`] the mods from the crafting bench and
//! other sources, [`enchant`] enchantments and anoints, [`corrupt`] corruption, [`implicit`] "Add
//! Implicit...", [`crucible`] crucible trees, [`choice`] an item with one of these tried on, [`side_by_side`] an
//! item next to another build's, and [`db`] is the item browser: PoB's uniques and rare templates with its filters.

pub mod added;
mod build;
pub mod choice;
pub mod cluster;
pub mod corrupt;
pub mod craft;
pub mod crucible;
pub mod db;
pub mod edit;
pub mod enchant;
mod game_item;
mod generated;
pub mod implicit;
pub mod item;
mod lua;
pub mod modlist;
mod parse;
pub mod range;
pub mod side_by_side;
mod spawn;
mod view;

pub use item::{ItemData, ModLine, ParsedItem};
pub use modlist::ItemMods;
pub use parse::{
    ItemTextError, MAX_ITEM_LINES, MAX_ITEM_TEXT_BYTES, check_item_text, escape_ggg_string,
    load_item, load_item_checked, parse_item, parse_item_checked, parse_item_onto, sanitise_text,
};

use std::collections::BTreeMap;

/// Equipment slots, in PoB's order.
pub const SLOTS: &[&str] = &[
    "Weapon 1",
    "Weapon 2",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Belt",
    "Flask 1",
    "Flask 2",
    "Flask 3",
    "Flask 4",
    "Flask 5",
];

/// Item rarity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rarity {
    Normal,
    Magic,
    Rare,
    Unique,
    Relic,
}

impl Rarity {
    /// The name in item text, e.g. `RARE`.
    pub fn key(self) -> &'static str {
        match self {
            Rarity::Normal => "NORMAL",
            Rarity::Magic => "MAGIC",
            Rarity::Rare => "RARE",
            Rarity::Unique => "UNIQUE",
            Rarity::Relic => "RELIC",
        }
    }

    /// Parses a rarity name, ignoring case and surrounding spaces (e.g. `" Rare"`).
    pub fn parse(s: &str) -> Option<Rarity> {
        Some(match s.trim().to_ascii_uppercase().as_str() {
            "NORMAL" => Rarity::Normal,
            "MAGIC" => Rarity::Magic,
            "RARE" => Rarity::Rare,
            "UNIQUE" => Rarity::Unique,
            "RELIC" => Rarity::Relic,
            _ => return None,
        })
    }
}

/// An item in a build: its id and text (exactly as PoB stores it).
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: u32,
    pub text: String,
}

/// The first lines of an item: rarity, name and base type.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemHeader {
    pub rarity: Rarity,
    /// Item name (for normal and magic items this is the full first line).
    pub name: String,
    /// Base type, e.g. "Rusted Sword".
    pub base: String,
}

/// Parses the header of item text.
///
/// The header is `Rarity: X`, then the name line, then (for rare, unique and relic items) the
/// base line. Normal and magic items have no base line: the base is the longest known base name
/// inside the name line, since magic names add affixes around it. If none matches, the base is
/// the whole name. The game's Ctrl+C format works too (an `Item Class:` line and `--------`
/// separators are skipped).
///
/// `bases` is any iterable of base names (`impl IntoIterator`). The lifetime `'a` ties those
/// `&str`s to wherever the caller keeps the names.
pub fn parse_header<'a>(
    text: &str,
    bases: impl IntoIterator<Item = &'a str>,
) -> Option<ItemHeader> {
    let mut lines = text
        .lines()
        .map(|l| strip_tags(l.trim()))
        .filter(|l| !l.is_empty() && !l.starts_with("Item Class:") && !l.starts_with("--------"));
    let rarity = Rarity::parse(lines.next()?.strip_prefix("Rarity:")?)?;
    let name = lines.next()?.to_string();
    let base = match rarity {
        Rarity::Rare | Rarity::Unique | Rarity::Relic => lines.next()?.to_string(),
        Rarity::Normal | Rarity::Magic => bases
            .into_iter()
            .filter(|b| name.contains(b))
            .max_by_key(|b| b.len())
            .map_or_else(|| name.clone(), str::to_string),
    };
    Some(ItemHeader { rarity, name, base })
}

/// Removes PoB's leading `{tag}` prefixes from an item text line.
///
/// For example `{variant:1}{range:0.5}+10 to Strength` becomes `+10 to Strength`.
pub fn strip_tags(line: &str) -> &str {
    let mut rest = line;
    while let Some(after) = rest.strip_prefix('{') {
        match after.find('}') {
            Some(end) => rest = &after[end + 1..],
            None => break,
        }
    }
    rest.trim_start()
}

/// Whether an equipment slot can hold an item of this type (PoB's item type names, such as
/// `"Bow"` or `"Body Armour"`).
pub fn slot_accepts(slot: &str, item_type: &str) -> bool {
    const WEAPONS: &[&str] = &[
        "One Handed Sword",
        "Thrusting One Handed Sword",
        "One Handed Axe",
        "One Handed Mace",
        "Sceptre",
        "Dagger",
        "Rune Dagger",
        "Claw",
        "Wand",
        "Two Handed Sword",
        "Two Handed Axe",
        "Two Handed Mace",
        "Staff",
        "Warstaff",
        "Bow",
        "Fishing Rod",
    ];
    match slot {
        "Weapon 1" => WEAPONS.contains(&item_type),
        "Weapon 2" => {
            WEAPONS.contains(&item_type) || item_type == "Shield" || item_type == "Quiver"
        }
        "Helmet" | "Body Armour" | "Gloves" | "Boots" | "Amulet" | "Belt" => item_type == slot,
        "Ring 1" | "Ring 2" => item_type == "Ring",
        s if s.starts_with("Flask") => item_type == "Flask" || item_type == "Tincture",
        _ => false,
    }
}

/// A set of equipped items (PoB's `<ItemSet>` in build XML).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ItemSet {
    pub id: u32,
    pub title: String,
    /// Item id in each slot, by slot name.
    pub slots: BTreeMap<String, u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASES: &[&str] = &["Rusted Sword", "Sword", "Driftwood Wand", "Plate Vest"];

    #[test]
    fn headers() {
        let rare = "Rarity: RARE\nLoath Sanctuary\nVaal Spirit Shield\nItem Level: 83";
        let h = parse_header(rare, BASES.iter().copied()).unwrap();
        assert_eq!(
            (h.rarity, h.name.as_str(), h.base.as_str()),
            (Rarity::Rare, "Loath Sanctuary", "Vaal Spirit Shield")
        );

        let magic = "Rarity: MAGIC\nHeavy Rusted Sword of the Brute";
        let h = parse_header(magic, BASES.iter().copied()).unwrap();
        assert_eq!(h.base, "Rusted Sword", "longest matching base");

        let normal = "Rarity: NORMAL\nDriftwood Wand";
        assert_eq!(parse_header(normal, BASES.iter().copied()).unwrap().base, "Driftwood Wand");

        let game_copy =
            "Item Class: Body Armours\nRarity: Unique\nKaom's Heart\nGlorious Plate\n--------";
        let h = parse_header(game_copy, BASES.iter().copied()).unwrap();
        assert_eq!((h.rarity, h.base.as_str()), (Rarity::Unique, "Glorious Plate"));

        assert!(parse_header("not an item", BASES.iter().copied()).is_none());

        // Unique text from PoB's data: variant tags on the base line.
        let unique = "Rarity: UNIQUE\nAllelopathy\n{variant:1}Sorcerer Gloves\n{variant:2}Fingerless Silk Gloves";
        assert_eq!(parse_header(unique, BASES.iter().copied()).unwrap().base, "Sorcerer Gloves");
        assert_eq!(strip_tags("{variant:1}{range:0.5}+10 to Strength"), "+10 to Strength");
    }

    #[test]
    fn slots() {
        assert!(slot_accepts("Weapon 1", "Bow"));
        assert!(slot_accepts("Weapon 2", "Shield"));
        assert!(!slot_accepts("Weapon 1", "Shield"));
        assert!(slot_accepts("Ring 2", "Ring"));
        assert!(slot_accepts("Flask 3", "Flask"));
        assert!(slot_accepts("Flask 3", "Tincture"));
        assert!(slot_accepts("Body Armour", "Body Armour"));
        assert!(!slot_accepts("Helmet", "Gloves"));
    }
}
