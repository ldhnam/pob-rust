//! Crafting: an item's explicit lines from its chosen prefixes and suffixes (PoB's
//! `Item:Craft`).
//!
//! A crafted item stores its affixes by mod id, each with a roll (`Prefix: {range:0.5}Id`).
//! [`ParsedItem::craft`] looks the ids up and writes their lines, the name and the level
//! requirement, then reads the item's text again as PoB does.

use std::collections::HashMap;

use crate::item::{AffixInfo, DEFAULT_AFFIX_QUALITY, ItemData, ModLine, ParsedItem, RollRange};
use crate::lua::{gmatch_all, gsub_fn};
use crate::parse::{affix_table, parse_item_onto, sort_crafted_lines};
use crate::range::apply_range;

impl ParsedItem {
    /// The affixes this item can have by mod id (PoB's `self.affixes`), before their spawn
    /// weights are looked at.
    pub fn affix_pool<'d>(&self, data: &'d ItemData) -> Option<&'d HashMap<String, AffixInfo>> {
        let base = data.bases.get(self.base_name.as_deref()?)?;
        let title = self.title.as_ref().map(|t| t.to_lowercase());
        if let Some(rare_like) = title.and_then(|t| data.rare_like_uniques.get(&t)) {
            return match &rare_like.affix_table {
                Some(table) => data.item_mods.get(table),
                None => Some(&rare_like.affixes),
            };
        }
        data.item_mods.get(affix_table(base))
    }

    /// Writes the explicit lines of the chosen prefixes and suffixes (PoB's `Item:Craft`).
    /// Bench-crafted and custom lines stay, after the affixes' lines. The mod lists are built
    /// again too.
    pub fn craft(&mut self, data: &ItemData) {
        let Some(pool) = self.affix_pool(data) else { return };
        let rare_like = self
            .title
            .as_ref()
            .is_some_and(|t| data.rare_like_uniques.contains_key(&t.to_lowercase()));
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        let mut kept = std::mem::take(&mut self.explicit_mod_lines);
        kept.retain(|m| {
            m.has("crafted")
                || m.has("custom")
                || rare_like && !(m.has("prefix") || m.has("suffix"))
        });
        self.name_prefix.clear();
        self.name_suffix.clear();
        let mut level = base.and_then(|b| b.req.level).map(f64::from);
        let mut lines: Vec<ModLine> = Vec::new();
        for list in [&self.prefixes, &self.suffixes] {
            let slots = list.limit.unwrap_or(self.affix_limit / 2.0).max(0.0) as usize;
            for affix in list.list.iter().take(slots) {
                let Some(m) = pool.get(&affix.mod_id) else { continue };
                let flag = match m.affix_type.as_deref() {
                    Some("Prefix") => {
                        self.name_prefix = format!("{} {}", m.affix, self.name_prefix);
                        Some("prefix")
                    }
                    Some("Suffix") => {
                        self.name_suffix = format!("{} {}", self.name_suffix, m.affix);
                        Some("suffix")
                    }
                    _ => None,
                };
                level = Some(level.unwrap_or(0.0).max((m.level * 0.8).floor()));
                let roll = affix.range.clone().unwrap_or(RollRange::One(DEFAULT_AFFIX_QUALITY));
                for (i, text) in m.lines.iter().enumerate() {
                    let line = apply_range(text, &roll.to_range(), None, None, &data.scalability)
                        .unwrap_or_else(|_| text.clone());
                    let order = m.stat_order.get(i).copied();
                    // Two affixes with the same stat (such as pure and hybrid life) share a line.
                    if order.is_some()
                        && let Some(same) = lines.iter_mut().find(|l| l.order == order)
                    {
                        same.line = add_numbers(&same.line, &line);
                        continue;
                    }
                    let mut ml =
                        ModLine { line, order, mod_tags: m.mod_tags.clone(), ..ModLine::default() };
                    for flag in flag.into_iter().chain(affix.fractured.then_some("fractured")) {
                        ml.set(flag);
                    }
                    lines.push(ml);
                }
            }
        }
        self.requirements.level = level;
        lines.append(&mut kept);
        sort_crafted_lines(&mut lines);
        self.explicit_mod_lines = lines;
        // PoB's `BuildAndParseRaw`. What the text doesn't hold carries over from this item.
        let raw = self.build_raw();
        *self = parse_item_onto(std::mem::take(self), &raw, None, false, data);
        self.build_mod_list(data);
    }
}

/// `line` with each whole number raised by the number at the same place in `other`.
fn add_numbers(line: &str, other: &str) -> String {
    let others = gmatch_all(other, "%d+");
    let mut i = 0;
    gsub_fn(line, "%d+", None, |c| {
        let add: f64 = others.get(i)?[0].parse().ok()?;
        i += 1;
        let n: f64 = crate::lua::cap(&c[0]).parse().ok()?;
        Some(pob_modparser::lua_rt::fmt_num(n + add))
    })
}
