//! "Corrupt...": what Path of Building's (PoB's) popup offers for an item, and what it does to it.
//!
//! Corrupting replaces the item's implicits by up to a few new ones, or (scourge) gives it upsides
//! and downsides. A corrupted unique can instead have the numbers of its lines scaled by 0.78 to
//! 1.22.

use std::cmp::Ordering;

use crate::choice::{Choice, ModText};
use crate::item::{AffixInfo, DEFAULT_AFFIX_QUALITY, ItemData, ModLine, ParsedItem};
use crate::lua::gsub_str;
use crate::range::{Range, apply_range};
use crate::spawn::SpawnRules;

/// Where a corruption comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorruptSource {
    Corrupted,
    Scourge,
    /// The unique helmet, which can turn into another helmet and keep its implicits.
    Glimpse,
}

impl CorruptSource {
    pub fn name(self) -> &'static str {
        match self {
            Self::Corrupted => "Corrupted",
            Self::Scourge => "Scourge",
            Self::Glimpse => "Glimpse of Chaos",
        }
    }

    /// One of its mods on its own, for sorting the mods.
    pub fn choice(self, text: ModText) -> Choice {
        if self == CorruptSource::Scourge { Choice::Scourge(text) } else { Choice::Corrupt(text) }
    }
}

/// How far a corruption can scale a unique's numbers down; it goes as far up from 1.
const LOWEST_SCALE: f64 = 0.78;

/// The scale for a slider's place (0 to 1).
pub fn corrupt_scale(knob: f64) -> f64 {
    LOWEST_SCALE + crate::build::round(0.44 * knob, 2)
}

/// A slider's place for a scale.
pub fn corrupt_knob(scale: f64) -> f64 {
    (scale - LOWEST_SCALE) / 0.44
}

impl ParsedItem {
    pub fn can_corrupt(&self) -> bool {
        self.corruptible == Some(true)
    }

    /// The sources to choose from; the first is chosen at the start.
    pub fn corrupt_sources(&self) -> Vec<CorruptSource> {
        let mut sources = vec![CorruptSource::Corrupted, CorruptSource::Scourge];
        if self.item_type.as_deref() == Some("Helmet") {
            let title = self.title.as_deref().unwrap_or_default().to_ascii_lowercase();
            let is_glimpse = self.is_unique && title.contains("glimpse of chaos");
            sources.insert(if is_glimpse { 0 } else { 2 }, CorruptSource::Glimpse);
        }
        sources
    }

    /// How many implicits a source gives; 0 when the item's implicits can't be changed.
    pub fn corrupt_slots(&self, source: CorruptSource) -> usize {
        if source == CorruptSource::Scourge {
            return if self.is_unique { 4 } else { 3 };
        }
        if self.implicits_cannot_be_changed == Some(true) {
            return 0;
        }
        let max = self.mods.as_ref().and_then(|m| m.corrupt_implicit_count).unwrap_or(2.0);
        // PoB's popup has room for five.
        (max as usize).saturating_sub(self.corrupt_count_lines().count()).min(5)
    }

    /// The implicit that allows more corruption implicits. Corrupting leaves it alone.
    fn corrupt_count_lines(&self) -> impl Iterator<Item = &ModLine> {
        self.implicit_mod_lines.iter().flat_map(|line| {
            let mods = line.mods.iter().filter(|m| m.name.as_str() == "CorruptImplicitCount");
            mods.map(move |_| line)
        })
    }

    /// The mods for one of a source's implicits, in PoB's order. The first two of a scourge are
    /// upsides, the others downsides.
    pub fn corrupt_choices<'d>(
        &self,
        data: &'d ItemData,
        source: CorruptSource,
        slot: usize,
    ) -> Vec<&'d AffixInfo> {
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        let mut mods: Vec<(&String, &AffixInfo)> = if source == CorruptSource::Glimpse {
            let all = data.item_mods.get("ItemExclusive").into_iter().flatten();
            all.filter(|(id, _)| id.starts_with("UniqueSpecialCorruption")).collect()
        } else {
            let ty = match source {
                CorruptSource::Scourge if slot < 2 => "ScourgeUpside",
                CorruptSource::Scourge => "ScourgeDownside",
                _ => "Corrupted",
            };
            let rules = SpawnRules::new(data, self, base, None, []);
            let pool = self.affix_pool(data).into_iter().flatten();
            pool.filter(|(_, m)| m.affix_type.as_deref() == Some(ty) && rules.can_spawn(m))
                .collect()
        };
        // By text without its numbers, then level. PoB leaves the order of the rest to chance.
        let key = |m: &AffixInfo| {
            let mut text = m.lines.first().map(|l| l.to_ascii_lowercase()).unwrap_or_default();
            for (pattern, with) in [("%(.-%)", "$"), ("[%+%-%%]", ""), ("%d+", "$")] {
                text = gsub_str(&text, pattern, with, None);
            }
            text
        };
        mods.sort_by_cached_key(|(id, m)| (key(m), Level(m.level), *id));
        mods.into_iter().map(|(_, m)| m).collect()
    }

    /// Whether a mod can be chosen for a slot next to the ones chosen in the others: no two of a
    /// group. A scourge's upsides and downsides don't exclude each other.
    pub fn corrupt_allows(
        source: CorruptSource,
        slot: usize,
        chosen: &[Option<&AffixInfo>],
        choice: &AffixInfo,
    ) -> bool {
        let together = |other: usize| source != CorruptSource::Scourge || (other < 2) == (slot < 2);
        !chosen.iter().enumerate().any(|(other, m)| {
            other != slot && together(other) && m.is_some_and(|m| m.group == choice.group)
        })
    }

    /// Corrupts the item, with these mods if there are any.
    pub fn corrupt(&mut self, data: &ItemData, source: CorruptSource, mods: &[&AffixInfo]) {
        self.corrupted = Some(true);
        let scourge = source == CorruptSource::Scourge;
        let new = mods.iter().flat_map(|m| {
            m.lines.iter().map(|text| {
                let mod_tags = m.mod_tags.clone();
                let mut line = ModLine { line: text.clone(), mod_tags, ..ModLine::default() };
                if scourge {
                    line.set("scourge");
                }
                line
            })
        });
        let new: Vec<ModLine> = new.collect();
        if !new.is_empty() && scourge {
            self.scourge_mod_lines = new;
        } else if !new.is_empty() {
            let kept = self.corrupt_count_lines().last().cloned();
            self.implicit_mod_lines = kept.into_iter().chain(new).collect();
        }
        self.rebuild(data);
    }

    /// The lines of a unique whose numbers a corruption can scale: their place among the explicit
    /// lines, and the scale they have.
    pub fn corrupt_rolls(&self, data: &ItemData) -> Vec<(usize, f64)> {
        if !self.is_unique {
            return Vec::new();
        }
        let lines = self.explicit_mod_lines.iter().enumerate();
        lines
            .filter(|(_, line)| self.check_line(line))
            .filter(|(_, line)| scaled(line, data, 1.0) != scaled(line, data, 2.0))
            .map(|(i, line)| (i, line.corrupted_range.unwrap_or(1.0)))
            .collect()
    }

    /// One of [`Self::corrupt_rolls`]' lines with its numbers at a scale.
    pub fn corrupt_roll_text(&self, data: &ItemData, place: usize, scale: f64) -> String {
        self.explicit_mod_lines.get(place).map(|l| scaled(l, data, scale)).unwrap_or_default()
    }

    /// Corrupts the item with new scales for its lines.
    pub fn corrupt_with_rolls(&mut self, data: &ItemData, rolls: &[(usize, f64)]) {
        self.corrupted = Some(true);
        for (place, scale) in rolls {
            if let Some(line) = self.explicit_mod_lines.get_mut(*place) {
                line.corrupted_range = (*scale != 1.0).then_some(*scale);
            }
        }
        self.rebuild(data);
    }
}

/// A line at its roll, with its numbers scaled.
fn scaled(line: &ModLine, data: &ItemData, scale: f64) -> String {
    let range = line.range.as_ref().map_or(Range::All(DEFAULT_AFFIX_QUALITY), |r| r.to_range());
    apply_range(&line.line, &range, line.value_scalar, Some(scale), &data.scalability)
        .unwrap_or_else(|_| line.line.clone())
}

/// A level as a sort key: `f64` has no order of its own, because of NaN.
#[derive(PartialEq)]
struct Level(f64);

impl Eq for Level {}

impl PartialOrd for Level {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Level {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}
