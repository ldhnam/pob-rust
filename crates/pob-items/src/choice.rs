//! An item with one of a popup's choices tried on it, for sorting the choices by a stat and for
//! the stat changes in their tooltips.
//!
//! A [`Choice`] owns its texts, so it can go to another thread or be kept as part of a request.

use pob_data::raw::RawTree;

use crate::added::AddedMod;
use crate::crucible::with_passive_name;
use crate::implicit::ImplicitKind;
use crate::item::{AffixInfo, ItemData, ModLine, ParsedItem};

/// A mod's lines and tags.
#[derive(Debug, Clone, PartialEq)]
pub struct ModText {
    pub lines: Vec<String>,
    pub tags: Vec<String>,
}

// `From` lets callers write `info.into()`.
impl From<&AffixInfo> for ModText {
    fn from(m: &AffixInfo) -> Self {
        Self { lines: m.lines.clone(), tags: m.mod_tags.clone() }
    }
}

impl From<&AddedMod> for ModText {
    fn from(m: &AddedMod) -> Self {
        Self { lines: m.lines.clone(), tags: m.mod_tags.clone() }
    }
}

/// What to try on an item.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// A mod next to the explicit ones: an affix or an added mod.
    Explicit(ModText),
    /// A mod in place of the implicits.
    Implicit(ModText),
    /// The item corrupted, with only this mod as its implicit.
    Corrupt(ModText),
    /// The same for a scourge mod.
    Scourge(ModText),
    /// An implicit of "Add Implicit...".
    AddImplicit(ImplicitKind, ModText),
    /// An enchantment in a slot.
    Enchant(usize, String),
    /// A notable anointed in a slot, or the slot's anoint taken off.
    Anoint(usize, Option<String>),
    /// The item as a popup would leave it (its text).
    Changed(String),
}

impl ParsedItem {
    /// A copy of the item with the choice. `tree` has the names of the passives some mods
    /// allocate.
    pub fn with_choice(
        &self,
        data: &ItemData,
        tree: Option<&RawTree>,
        choice: &Choice,
    ) -> ParsedItem {
        let mut new = self.clone();
        match choice {
            Choice::Explicit(m) => new.explicit_mod_lines.extend(mod_lines(m, tree)),
            Choice::Implicit(m) => new.implicit_mod_lines = mod_lines(m, tree),
            Choice::Corrupt(m) => {
                new.corrupted = Some(true);
                new.implicit_mod_lines = mod_lines(m, None);
            }
            Choice::Scourge(m) => {
                new.corrupted = Some(true);
                new.scourge_mod_lines = mod_lines(m, None);
                new.scourge_mod_lines.iter_mut().for_each(|line| line.set("scourge"));
            }
            // These build the item themselves.
            Choice::AddImplicit(kind, m) => {
                new.add_implicit(data, *kind, m);
                return new;
            }
            Choice::Enchant(slot, text) => {
                new.enchant(data, *slot, Some(text));
                return new;
            }
            Choice::Anoint(slot, name) => {
                new.anoint(data, *slot, name.as_deref());
                return new;
            }
            Choice::Changed(text) => {
                return crate::load_item_checked(text, None, false, data).unwrap_or(new);
            }
        }
        new.rebuild(data);
        new
    }
}

fn mod_lines(m: &ModText, tree: Option<&RawTree>) -> Vec<ModLine> {
    let line = |text: &String| ModLine {
        line: with_passive_name(text, tree),
        mod_tags: m.tags.clone(),
        ..ModLine::default()
    };
    m.lines.iter().map(line).collect()
}
