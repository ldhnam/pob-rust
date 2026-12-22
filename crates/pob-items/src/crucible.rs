//! "Add Crucible mod...": the passive trees that weapons and shields got in the Crucible league.
//! An item has up to five nodes, each with a mod of its own (Path of Building's, PoB's,
//! `AddCrucibleModifierToDisplayItem`).

use std::collections::BTreeSet;

use pob_data::raw::RawTree;

use crate::item::{AffixInfo, ItemData, ModLine, ParsedItem};
use crate::spawn::SpawnRules;

/// A mod for crucible trees.
#[derive(Debug, Clone)]
pub struct CrucibleMod {
    pub info: AffixInfo,
    pub tier: f64,
    /// The nodes that can have it, from 1 to 5.
    nodes: Vec<usize>,
}

/// The mods for each node.
#[derive(Debug, Clone, Default)]
pub struct CrucibleChoices {
    /// Per node: the row's text, and the mod's place in [`ItemData::crucible`].
    pub nodes: [Vec<(String, usize)>; 5],
    /// Per node: the row of the mod the item has there.
    pub selected: [Option<usize>; 5],
}

/// Reads `crucible.json`, in the order of the mods' ids.
pub(crate) fn from_json(table: &serde_json::Value) -> Vec<CrucibleMod> {
    let mut mods: Vec<_> = table.as_object().into_iter().flatten().collect();
    mods.sort_by_key(|(id, _)| *id);
    mods.into_iter()
        .map(|(_, m)| CrucibleMod {
            info: AffixInfo::from_json(m),
            tier: m["tier"].as_f64().unwrap_or(0.0),
            nodes: (m["nodeLocation"].as_array().into_iter().flatten())
                .filter_map(|n| usize::try_from(n.as_u64()?).ok())
                .filter(|n| (1..=5).contains(n))
                .collect(),
        })
        .collect()
}

/// A line that allocates a passive has its id; this puts its name there.
pub(crate) fn with_passive_name(line: &str, tree: Option<&RawTree>) -> String {
    let named = || {
        let digits = line.split(|c: char| !c.is_ascii_digit()).find(|s| !s.is_empty())?;
        let node = tree?.nodes.get(digits)?;
        Some(format!("Allocates {}", node.name.as_ref()?))
    };
    let allocates = line.contains("Allocates");
    allocates.then(named).flatten().unwrap_or_else(|| line.to_string())
}

impl ParsedItem {
    /// Whether the item can have a crucible tree.
    pub fn takes_crucible_mods(&self, data: &ItemData) -> bool {
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        base.is_some_and(|b| b.weapon.is_some() || b.item_type == "Shield")
            || self.can_have_shield_crucible_tree == Some(true)
    }

    /// The mods each node can have. `tree` has the names of the passives some allocate.
    pub fn crucible_choices(&self, data: &ItemData, tree: Option<&RawTree>) -> CrucibleChoices {
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        let rules = SpawnRules::new(data, self, base, self.rare_like(data), []);
        let own: BTreeSet<&str> = self.crucible_mod_lines.iter().map(|l| l.line.as_str()).collect();
        let mut out = CrucibleChoices::default();
        let mut selected = [None; 5];
        for (place, m) in data.crucible.iter().enumerate() {
            if !rules.can_have(&m.info) {
                continue;
            }
            let lines: Vec<String> =
                m.info.lines.iter().map(|l| with_passive_name(l, tree)).collect();
            // PoB looks at the first two lines only.
            if !lines.is_empty()
                && lines.iter().take(2).all(|l| own.contains(l.as_str()))
                && let Some(&first) = m.nodes.first()
            {
                // The second node when the first is taken.
                let node = match m.nodes.get(1) {
                    Some(&second) if selected[first - 1].is_some() => second,
                    _ => first,
                };
                selected[node - 1] = Some(place);
            }
            let label = format!("{} - Tier: {}", lines.join("/"), m.tier);
            for node in &m.nodes {
                out.nodes[node - 1].push((label.clone(), place));
            }
        }
        for (list, (row, place)) in out.nodes.iter_mut().zip(out.selected.iter_mut().zip(selected))
        {
            // Mods that only come from merging two items go last.
            list.sort_by_key(|(_, p)| {
                data.crucible[*p].info.affix_type.as_deref() != Some("Spawn")
            });
            *row = place.and_then(|place| list.iter().position(|(_, p)| *p == place));
        }
        out
    }

    /// Gives the item these mods (places in [`ItemData::crucible`]) as its crucible tree.
    pub fn set_crucible(&mut self, data: &ItemData, tree: Option<&RawTree>, mods: &[usize]) {
        let mods = mods.iter().filter_map(|place| data.crucible.get(*place));
        let lines = mods.flat_map(|m| {
            m.info.lines.iter().map(|text| {
                let line = with_passive_name(text, tree);
                let mod_tags = m.info.mod_tags.clone();
                let mut line = ModLine { line, mod_tags, ..ModLine::default() };
                line.set("crucible");
                line
            })
        });
        self.crucible_mod_lines = lines.collect();
        self.rebuild(data);
    }
}
