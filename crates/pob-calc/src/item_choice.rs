//! The choices in the popups that change an item (added mods, enchantments, anoints, corruption,
//! affixes): what each does for a stat, to sort them by, and the stat changes in their tooltips.
//! A port of the calculations in Path of Building's (PoB's) `ItemsTab.lua` and
//! `NotableDBControl.lua`.
//!
//! Each choice is tried on the shown item, and the build is calculated with that item in one
//! slot: the one the item is in, else the first one of its type ([`comparison_slot`]).

use std::sync::Arc;

use pob_build::model::{Build, LoadContext, TreeData};
use pob_items::ParsedItem;
use pob_items::choice::Choice;

use crate::compare::{Slots, compare_item, compare_outputs};
use crate::env::{CalcOverride, Env};
use crate::item_sort::{Progress, for_each_calculator};
use crate::output::MiscCalculator;
use crate::power::{Outputs, PowerStat, stat_value};
use crate::sidebar::NumberFormat;

/// The slot the shown item is compared in (PoB's `GetComparisonSlotNameForItem`): where it's
/// equipped, for a jewel else the first empty socket it fits, else the first slot of its type.
pub fn comparison_slot(calc: &MiscCalculator<'_>, item: &ParsedItem) -> String {
    let slots = Slots::new(calc);
    let shown = slots.shown();
    let equipped = shown.iter().find(|s| item.id.is_some() && s.current == item.id);
    let socket = || {
        let mut empty = shown.iter().filter(|s| s.current.is_none());
        let jewel = item.item_type.as_deref() == Some("Jewel");
        jewel.then(|| empty.find(|s| slots.fits(item, &s.name))).flatten()
    };
    if let Some(slot) = equipped.or_else(socket) {
        return slot.name.clone();
    }
    let slot = item.primary_slot(&calc.ctx.items);
    let swap = slots.second_set && matches!(slot.as_str(), "Weapon 1" | "Weapon 2");
    if swap { format!("{slot} Swap") } else { slot }
}

/// The slot an anoint is compared in: named after the item's type.
fn anoint_slot(calc: &MiscCalculator<'_>, item: &ParsedItem) -> String {
    Slots::new(calc).base(item).map_or_else(|| "Amulet".into(), |b| b.item_type.clone())
}

/// The build with the item in the slot.
fn with_item<'c>(
    calc: &MiscCalculator<'c>,
    slot: &str,
    item: ParsedItem,
    use_full_dps: bool,
) -> Env<'c> {
    let rep_slot = Some((slot.to_string(), Some(item)));
    calc.calc(CalcOverride { rep_slot, ..CalcOverride::default() }, use_full_dps)
}

/// The passive tree of the build.
fn tree(calc: &MiscCalculator<'_>) -> Option<Arc<TreeData>> {
    let tree = &calc.build.tree;
    let spec = tree.specs.get(tree.active_spec.saturating_sub(1))?;
    calc.ctx.tree(&spec.tree_version)
}

/// The value of the stat with each choice, or for anoints how much more it is than without one.
/// `None` when it wasn't calculated (cancelled, or no number).
pub fn choice_powers(
    build: &Build,
    ctx: &LoadContext<'_>,
    item: &ParsedItem,
    choices: &[&Choice],
    stat: &PowerStat,
    progress: &Progress,
) -> Vec<Option<f64>> {
    let full = stat.stat == Some("FullDPS");
    // Worked out once per calculator: the slot, the tree, and what an anoint is compared with.
    let prepare = |calc: &MiscCalculator<'_>| {
        let anoint = choices.iter().find_map(|c| match c {
            Choice::Anoint(slot, _) => Some(*slot),
            _ => None,
        });
        // PoB sorts implicits in the first slot of the item's type, wherever the item is.
        let implicit = choices.iter().any(|c| matches!(c, Choice::AddImplicit(..)));
        let Some(place) = anoint else {
            let first = || item.primary_slot(&ctx.items);
            return (if implicit { first() } else { comparison_slot(calc, item) }, 0.0);
        };
        let slot = anoint_slot(calc, item);
        let bare = item.with_choice(&ctx.items, None, &Choice::Anoint(place, None));
        let base = stat_value(&Outputs::of(&with_item(calc, &slot, bare, full)), stat);
        (slot, base)
    };
    for_each_calculator(build, ctx, choices, progress, prepare, |calc, (slot, base), choice| {
        let tree = tree(calc);
        let new = item.with_choice(&ctx.items, tree.as_ref().map(|t| &t.raw), choice);
        let value = stat_value(&Outputs::of(&with_item(calc, slot, new, full)), stat) - *base;
        (!value.is_nan()).then_some(value)
    })
}

/// The stat changes in a choice's tooltip.
pub fn compare_choice(
    calc: &MiscCalculator<'_>,
    item: &ParsedItem,
    choice: &Choice,
    nf: &NumberFormat,
) -> Vec<String> {
    let data = &calc.ctx.items;
    let tree = tree(calc);
    let mut new = item.with_choice(data, tree.as_ref().map(|t| &t.raw), choice);
    // It's another item than the equipped one.
    new.id = None;
    let changes = |slot: &str, new: ParsedItem, header: &str| {
        let before = with_item(calc, slot, item.clone(), true);
        let after = with_item(calc, slot, new, true);
        compare_outputs(calc.ctx, &before, &after, header, None, nf)
    };
    match choice {
        Choice::Explicit(_) | Choice::Implicit(_) => {
            changes(&comparison_slot(calc, item), new, "\nAdding this mod will give: ")
        }
        Choice::Anoint(_, name) => {
            let Some(name) = name else {
                let header = "^7Anointing nothing will give you: ";
                return changes(&anoint_slot(calc, item), new, header);
            };
            let nothing = |why: &str| vec![format!("^7Anointing {name} changes nothing{why}.")];
            if is_allocated(calc, tree.as_deref(), name) {
                return nothing(" because this node is already allocated on the tree");
            }
            if item.anoints(data).contains(name) {
                return nothing(" because this node is already anointed");
            }
            let header = format!("^7Anointing {name} will give you: ");
            let lines = changes(&anoint_slot(calc, item), new, &header);
            if lines.is_empty() { nothing("") } else { lines }
        }
        Choice::Corrupt(_)
        | Choice::Scourge(_)
        | Choice::AddImplicit(..)
        | Choice::Enchant(..)
        | Choice::Changed(_) => compare_item(calc, &new, Some(&comparison_slot(calc, item)), nf),
    }
}

/// Whether the notable that oils give under this name is allocated.
fn is_allocated(calc: &MiscCalculator<'_>, tree: Option<&TreeData>, name: &str) -> bool {
    let specs = &calc.build.tree;
    let Some(spec) = specs.specs.get(specs.active_spec.saturating_sub(1)) else { return false };
    let mut nodes = tree.into_iter().flat_map(|t| &t.raw.nodes);
    let node = nodes.find(|(_, n)| !n.recipe.is_empty() && n.name.as_deref() == Some(name));
    node.and_then(|(id, _)| id.parse().ok()).is_some_and(|id: u32| spec.spec.alloc.contains(&id))
}
