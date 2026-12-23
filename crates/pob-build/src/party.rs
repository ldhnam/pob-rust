//! The party tab's data: a port of what Path of Building's `PartyTab` (`Classes/PartyTab.lua`)
//! saves, loads and imports.
//!
//! A build can hold what its party members give it, as seven texts ([`PartyBlock`]) saved under
//! `<Party>` as `<ImportedBuffs name="...">`. They come from the members' build codes: a build saved
//! with "Export Support" ticked also holds what it gives to others, as `<ExportedBuffs>`.
//! [`PartyTab::import`] copies those texts into the tab.
//!
//! What the texts say is up to the calculation (`pob_calc::party` reads them, and
//! `pob_calc::party_export` writes a build's own).

use std::ops::{Index, IndexMut};

use crate::xml::{self, Element, Node};
use crate::{BuildError, BuildFile};

/// One of the party tab's texts, in the order PoB saves them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartyBlock {
    MemberStats,
    Auras,
    Curses,
    Warcries,
    Links,
    EnemyConditions,
    EnemyMods,
}

impl PartyBlock {
    pub const ALL: [PartyBlock; 7] = [
        PartyBlock::MemberStats,
        PartyBlock::Auras,
        PartyBlock::Curses,
        PartyBlock::Warcries,
        PartyBlock::Links,
        PartyBlock::EnemyConditions,
        PartyBlock::EnemyMods,
    ];

    /// The block's name in a build file.
    pub fn name(self) -> &'static str {
        match self {
            PartyBlock::MemberStats => "PartyMemberStats",
            PartyBlock::Auras => "Aura",
            PartyBlock::Curses => "Curse",
            PartyBlock::Warcries => "Warcry Skills",
            PartyBlock::Links => "Link Skills",
            PartyBlock::EnemyConditions => "EnemyConditions",
            PartyBlock::EnemyMods => "EnemyMods",
        }
    }

    /// Its name in the destination list, which is also how the choice is saved.
    pub fn label(self) -> &'static str {
        match self {
            PartyBlock::MemberStats => "Party Member Stats",
            other => other.name(),
        }
    }
}

/// The party tab's texts, read and changed by block: `texts[PartyBlock::Auras]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartyTexts([String; 7]);

// The `Index` traits make `texts[block]` work.
impl Index<PartyBlock> for PartyTexts {
    type Output = String;

    fn index(&self, block: PartyBlock) -> &String {
        // An enum without data converts to its place in the list.
        &self.0[block as usize]
    }
}

impl IndexMut<PartyBlock> for PartyTexts {
    fn index_mut(&mut self, block: PartyBlock) -> &mut String {
        &mut self.0[block as usize]
    }
}

impl PartyTexts {
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(String::is_empty)
    }

    /// The texts of a `<Party>` section's elements called `element` (`ImportedBuffs` or
    /// `ExportedBuffs`).
    pub fn read(party: &Element, element: &str) -> PartyTexts {
        let mut out = PartyTexts::default();
        for (block, text) in blocks(party, element) {
            out[block] = text;
        }
        out
    }

    /// The elements that hold the texts, without the empty ones.
    fn elements<'t>(&'t self, element: &'t str) -> impl Iterator<Item = Node> + 't {
        PartyBlock::ALL.into_iter().filter(|b| !self[*b].is_empty()).map(move |block| {
            let mut e = Element::new(element);
            e.set_attr("name", block.name());
            e.set_text(&self[block]);
            Node::Element(e)
        })
    }
}

/// The blocks of a `<Party>` section in the file's order. PoB's XML reader drops the whitespace
/// around a text (Lua's `%s`), and its text boxes keep no control characters but tabs and line
/// breaks.
fn blocks(party: &Element, element: &str) -> Vec<(PartyBlock, String)> {
    let mut out = Vec::new();
    for e in party.elements().filter(|e| e.name == element) {
        let Some(name) = e.attr("name") else { continue };
        let Some(block) = PartyBlock::ALL.into_iter().find(|b| b.name() == name) else { continue };
        let text = e.text();
        let text = text.trim_matches(|c: char| matches!(c, ' ' | '\t'..='\r'));
        let keep = |c: &char| !c.is_ascii_control() || matches!(c, '\t' | '\n');
        out.push((block, text.chars().filter(keep).collect()));
    }
    out
}

/// What the party tab holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartyTab {
    pub texts: PartyTexts,
    /// The text that "Import" and "Clear" change; `None` is "All".
    pub destination: Option<PartyBlock>,
    /// "Import" adds to the texts instead of replacing them.
    pub append: bool,
    /// "Show Advanced Info": the texts themselves are shown.
    pub show_advanced: bool,
}

/// The curse text of a member without curses.
const NO_CURSES: &str = "--- Curse Limit ---\n1";

impl PartyTab {
    fn read(party: Option<&Element>) -> PartyTab {
        let Some(party) = party else { return PartyTab::default() };
        let on = |key: &str| party.attr(key) == Some("true");
        PartyTab {
            texts: PartyTexts::read(party, "ImportedBuffs"),
            destination: PartyBlock::ALL
                .into_iter()
                .find(|b| Some(b.label()) == party.attr("destination")),
            append: on("append"),
            show_advanced: on("ShowAdvanceTools"),
        }
    }

    /// Writes the tab into its section; `<ExportedBuffs>` stay.
    fn write(&self, party: &mut Element) {
        party.take_children("ImportedBuffs");
        party.children.retain(|c| matches!(c, Node::Element(_)));
        let exported = std::mem::take(&mut party.children);
        party.children = self.texts.elements("ImportedBuffs").chain(exported).collect();
        party.set_attr("destination", self.destination.map_or("All", PartyBlock::label));
        party.set_attr("append", self.append.to_string());
        party.set_attr("ShowAdvanceTools", self.show_advanced.to_string());
    }

    /// Whether "Import" and "Clear" change this text.
    fn covers(&self, block: PartyBlock) -> bool {
        self.destination.is_none_or(|d| d == block)
    }

    /// PoB's "Clear" button: empties the chosen texts.
    pub fn clear(&mut self) {
        for block in PartyBlock::ALL {
            if self.covers(block) {
                self.texts[block].clear();
            }
        }
    }

    /// PoB's "Import" button: takes the chosen texts from a party member's build. Returns whether
    /// the build has any: one saved without "Export Support" has none.
    ///
    /// With "Append" the new texts go after the old ones, except the curses, which replace them (but
    /// not when the member has none). An old link is lost even when the member has no link
    /// (see docs/upstream-quirks.md, Q102).
    pub fn import(&mut self, xml: &str) -> Result<bool, BuildError> {
        let root = xml::parse(xml)?;
        if root.name != "PathOfBuilding" {
            return Err(BuildError::Missing("PathOfBuilding"));
        }
        let mut old_curses = None;
        if self.append {
            if self.covers(PartyBlock::Curses) {
                old_curses = Some(std::mem::take(&mut self.texts[PartyBlock::Curses]));
            }
            if self.covers(PartyBlock::Links) {
                self.texts[PartyBlock::Links].clear();
            }
        } else {
            self.clear();
        }
        let Some(party) = root.child("Party") else { return Ok(false) };
        let exported = blocks(party, "ExportedBuffs");
        let any = !exported.is_empty();
        for (block, new) in exported {
            if !self.covers(block) {
                continue;
            }
            let text = &mut self.texts[block];
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&new);
            if block == PartyBlock::Curses
                && text == NO_CURSES
                && let Some(old) = &old_curses
            {
                text.clone_from(old);
            }
        }
        Ok(any)
    }
}

impl BuildFile {
    pub(crate) fn read_party(&self) -> PartyTab {
        PartyTab::read(self.root.child("Party"))
    }

    /// Writes the party tab, if it changed: an untouched file keeps its exact layout.
    pub(crate) fn write_party(&mut self, party: &PartyTab) {
        if self.read_party() != *party {
            party.write(self.root.child_or_insert("Party"));
        }
    }

    /// Whether "Export Support" is ticked: the build holds what it gives to its party.
    pub(crate) fn exports_party(&self) -> bool {
        self.root.child("Import").and_then(|i| i.attr("exportParty")) == Some("true")
    }

    pub(crate) fn set_exports_party(&mut self, on: bool) {
        if self.exports_party() != on {
            self.root.child_or_insert("Import").set_attr("exportParty", on.to_string());
        }
    }

    /// Puts what the build gives to its party into the document (`<ExportedBuffs>`), or takes it
    /// out. The app does this when it saves or makes a code: the texts need a calculation.
    pub fn set_exported_buffs(&mut self, texts: Option<&PartyTexts>) {
        if let Some(party) = self.root.child_mut("Party") {
            party.take_children("ExportedBuffs");
        }
        let Some(texts) = texts else { return };
        let tab = self.read_party();
        let party = self.root.child_or_insert("Party");
        tab.write(party);
        party.children.extend(texts.elements("ExportedBuffs"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(blocks: &[(&str, &str)]) -> String {
        let blocks: String = blocks
            .iter()
            .map(|(name, text)| format!("<ExportedBuffs name=\"{name}\">{text}</ExportedBuffs>"))
            .collect();
        format!("<PathOfBuilding><Build/><Party>{blocks}</Party></PathOfBuilding>")
    }

    /// Q102: with "Append", importing a member without a link drops the link that was there.
    #[test]
    fn append_drops_the_old_link() {
        let mut tab = PartyTab { append: true, ..PartyTab::default() };
        let with_link =
            member(&[("Aura", "a"), ("Curse", "--- Curse Limit ---\n2\nc"), ("Link Skills", "l")]);
        assert!(tab.import(&with_link).unwrap());
        assert_eq!(tab.texts[PartyBlock::Links], "l");
        assert!(tab.import(&member(&[("Aura", "b"), ("Curse", NO_CURSES)])).unwrap());
        assert_eq!(tab.texts[PartyBlock::Auras], "a\nb");
        assert_eq!(tab.texts[PartyBlock::Curses], "--- Curse Limit ---\n2\nc");
        assert_eq!(tab.texts[PartyBlock::Links], "");
    }

    #[test]
    fn a_build_without_exports_gives_nothing() {
        let mut tab = PartyTab::default();
        assert!(!tab.import("<PathOfBuilding><Build/></PathOfBuilding>").unwrap());
        assert!(tab.import("<Other/>").is_err());
    }
}
