//! Items as mod tags see them: "if Corrupted", "if there are no Life Modifiers on other Equipped
//! Items" and the other conditions on equipped items (PoB's `ItemCondition` tag).
//!
//! The mod system only knows the [`ItemView`] trait; this file implements it for [`ParsedItem`].

use pob_lua_pattern::str::{find, gsub};
use pob_mods::ItemView;

use crate::ParsedItem;
use crate::generated::item_tags::{EXCLUDED, Rows, SPECIAL};

/// The patterns for some words and an item slot (none for most).
fn patterns(rows: Rows, words: &str, slot: &str) -> &'static [&'static str] {
    rows.iter().find(|(w, s, _)| *w == words && *s == slot).map_or(&[], |(_, _, list)| *list)
}

/// Whether a Lua pattern matches somewhere in `line` (never, if the pattern is malformed).
fn matches(line: &str, pattern: &str) -> bool {
    find(line, pattern).is_ok_and(|m| m.is_some())
}

impl ItemView for ParsedItem {
    fn name(&self) -> &str {
        &self.name
    }
    fn rarity(&self) -> &str {
        &self.rarity
    }
    fn item_type(&self) -> &str {
        self.item_type.as_deref().unwrap_or("")
    }
    fn corrupted(&self) -> bool {
        self.corrupted == Some(true)
    }
    fn shaper(&self) -> bool {
        self.influences.iter().any(|i| i == "shaper")
    }
    fn elder(&self) -> bool {
        self.influences.iter().any(|i| i == "elder")
    }

    /// PoB's `Item:FindModifierSubstring`: whether one of the item's mod lines has the words,
    /// like "life". "explicit evasion" only looks at the explicit lines. PoB keeps lists of
    /// lines that have the words but don't count for a slot, and of lines that count without
    /// them.
    fn find_modifier_substring(&self, substring: &str, slot: &str) -> bool {
        let (words, explicit) =
            gsub(substring, "explicit ", "").unwrap_or_else(|_| (substring.to_string(), 0));
        let mut lists = vec![&self.explicit_mod_lines];
        if explicit == 0 {
            lists.extend([
                &self.enchant_mod_lines,
                &self.scourge_mod_lines,
                &self.implicit_mod_lines,
                &self.crucible_mod_lines,
            ]);
        }
        let excluded = patterns(EXCLUDED, &words, slot);
        let special = patterns(SPECIAL, &words, slot);
        let meta = format!("{words} modifier");
        lists.into_iter().flatten().any(|ml| {
            if ml.has("disabled") || !self.check_line(ml) {
                return false;
            }
            let line = ml.line.to_lowercase();
            // A line about modifiers ("no Life Modifiers on ...") isn't such a modifier itself.
            let found = matches(&line, &words)
                && !matches(&line, &meta)
                && !excluded.iter().any(|p| matches(&line, p));
            found || special.iter().any(|p| matches(&line, p))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ModLine;

    fn item(lines: &[&str], implicits: &[&str]) -> ParsedItem {
        let list = |lines: &[&str]| {
            lines.iter().map(|l| ModLine { line: (*l).to_string(), ..ModLine::default() }).collect()
        };
        ParsedItem {
            explicit_mod_lines: list(lines),
            implicit_mod_lines: list(implicits),
            ..ParsedItem::default()
        }
    }

    #[test]
    fn finds_modifiers_like_pob() {
        let has = |i: &ParsedItem, words: &str, slot: &str| i.find_modifier_substring(words, slot);
        let ring = item(&["+70 to maximum Life"], &["+20% to Evasion Rating"]);
        assert!(has(&ring, "life", "ring 1"));
        assert!(has(&ring, "evasion", "ring 1"));
        assert!(!has(&ring, "explicit evasion", "ring 1"));
        // Lines about modifiers, and lines on the slot's exclusion list, don't count.
        let line = "+700 to maximum Life if there are no Life Modifiers on other Equipped Items";
        assert!(!has(&item(&[line], &[]), "life", "body armour"));
        let low = item(&["20% increased Damage when on Low Life"], &[]);
        assert!(!has(&low, "life", "amulet"));
        assert!(has(&low, "life", "flask 1"));
        // Lines that count without the words.
        assert!(has(&item(&["Vaal Pact"], &[]), "life", "body armour"));
        assert!(!has(&item(&["Vaal Pact"], &[]), "life", "helmet"));
    }
}
