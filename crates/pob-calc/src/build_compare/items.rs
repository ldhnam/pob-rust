//! The Items view: the items of both builds in each slot, then the jewels in the tree's sockets
//! (PoB's `DrawItems`).

use std::collections::BTreeSet;

use pob_build::model::{Build, ItemSetData, LoadContext, Spec};
use pob_items::ParsedItem;
use pob_items::side_by_side::{card, rarity_code};

use super::{Side, WARNING};
use crate::env::Env;
use crate::sidebar::colors::{NEGATIVE, POSITIVE};

/// A slot with the items both builds have in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemRow {
    /// The slot's name in the build's item set, or "Jewel <node id>" for a jewel socket.
    pub slot: String,
    /// The socket's node, for a jewel socket.
    pub node: Option<u32>,
    pub label: String,
    /// `None` for an empty slot.
    pub items: [Option<SlotItem>; 2],
    /// "(match)", "(different)", ... in its colour.
    pub difference: String,
    /// The primary build has no such slot (a third ring), so nothing can be equipped in it.
    pub missing: bool,
}

/// An item in a slot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotItem {
    pub id: u32,
    /// Its name in the colour of its rarity.
    pub name: String,
    /// Groups of lines: the name, the stats and the mods (see [`card`]).
    pub card: Vec<Vec<String>>,
    /// It is in a jewel socket that isn't allocated.
    pub unallocated: bool,
}

const BASE_SLOTS: [&str; 17] = [
    "Weapon 1",
    "Weapon 2",
    "Weapon 1 Swap",
    "Weapon 2 Swap",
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
const SOCKETED_SLOTS: [&str; 9] = [
    "Weapon 1",
    "Weapon 2",
    "Weapon 1 Swap",
    "Weapon 2 Swap",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Belt",
];

/// A build's active item set and tree.
pub(super) struct Gear<'s> {
    items: &'s std::collections::BTreeMap<u32, ParsedItem>,
    set: Option<&'s ItemSetData>,
    pub(super) spec: Option<&'s Spec>,
    pub(super) third_ring: bool,
}

impl<'s> Gear<'s> {
    pub(super) fn new(build: &'s Build, main: &Env<'_>) -> Self {
        let (items, tree) = (&build.items, &build.tree);
        Gear {
            items: &items.items,
            set: (items.item_sets.iter().find(|s| s.id == items.active_item_set))
                .or_else(|| items.item_sets.first()),
            spec: tree.specs.get(tree.active_spec.saturating_sub(1)),
            third_ring: crate::tools::Q::player(main).flag("AdditionalRingSlot"),
        }
    }

    pub(super) fn in_slot(&self, slot: &str) -> Option<&'s ParsedItem> {
        self.items.get(&self.set?.slots.get(slot)?.item_id)
    }

    pub(super) fn jewel(&self, node: u32) -> Option<&'s ParsedItem> {
        self.items.get(self.spec?.jewels.get(&node)?)
    }

    pub(super) fn allocated(&self, node: u32) -> bool {
        self.spec.is_some_and(|s| s.spec.alloc.contains(&node))
    }

    /// Whether the build's Items tab shows an abyssal socket: the item has it, and a weapon is in
    /// the weapon set in use.
    pub(super) fn shows_socket(&self, slot: &str, number: u32) -> bool {
        let second = self.set.and_then(|s| s.use_second_weapon_set).unwrap_or(false);
        let in_use = !slot.starts_with("Weapon") || slot.ends_with(" Swap") == second;
        in_use && self.in_slot(slot).is_some_and(|i| i.abyssal_socket_count >= number)
    }
}

/// The label PoB's Items tab has for a jewel socket of the open build, whose allocated sockets are
/// numbered. `sockets` are those of the newest tree: the tab has a slot for each.
pub(super) fn socket_label(gear: &Gear<'_>, sockets: &[u32], node: u32) -> String {
    if !sockets.contains(&node) {
        format!("Jewel {node}")
    } else if gear.allocated(node) {
        let before = sockets.iter().filter(|s| **s < node && gear.allocated(**s)).count();
        format!("Socket #{}", before + 1)
    } else {
        "Socket".into()
    }
}

/// The jewel sockets of the newest tree.
pub(super) fn sockets(ctx: &LoadContext<'_>) -> Vec<u32> {
    let tree = ctx.tree(&ctx.latest_tree);
    tree.map(|t| pob_build::sockets::tree_sockets(&t.raw)).unwrap_or_default()
}

/// The slots of [`SOCKETED_SLOTS`]' abyssal sockets that `shown` accepts.
pub(super) fn abyssal_slots(shown: impl Fn(&str, u32) -> bool) -> Vec<String> {
    let numbers = |slot| (1..=6).map(move |n| (slot, n));
    let slots = SOCKETED_SLOTS.into_iter().flat_map(numbers).filter(|(slot, n)| shown(slot, *n));
    slots.map(|(slot, n)| format!("{slot} Abyssal Socket {n}")).collect()
}

fn difference(items: [Option<&ParsedItem>; 2]) -> String {
    match items {
        [None, None] => "^8(both empty)".into(),
        [Some(a), Some(b)] if a.name == b.name => format!("{POSITIVE}(match)"),
        [None, _] => format!("{NEGATIVE}(missing)"),
        [_, None] => "^x80A080(extra)".into(),
        _ => format!("{WARNING}(different)"),
    }
}

pub(super) fn item_rows(
    primary: &Side<'_, '_>,
    other: &Side<'_, '_>,
    ctx: &LoadContext<'_>,
) -> Vec<ItemRow> {
    let gear = [Gear::new(primary.build, primary.main), Gear::new(other.build, other.main)];
    let row = |slot: String, label: String, items: [Option<&ParsedItem>; 2], node: Option<u32>| {
        let view = |side: usize| {
            let item = items[side]?;
            Some(SlotItem {
                id: item.id.unwrap_or(0),
                name: format!("{}{}", rarity_code(&item.rarity), item.name),
                card: card(item, items[1 - side], &ctx.items),
                unallocated: node.is_some_and(|n| !gear[side].allocated(n)),
            })
        };
        let missing = slot == "Ring 3" && !gear[0].third_ring;
        let items_of = [view(0), view(1)];
        ItemRow { slot, node, label, items: items_of, difference: difference(items), missing }
    };

    let mut slots: Vec<String> = BASE_SLOTS.iter().map(|s| s.to_string()).collect();
    if gear.iter().any(|g| g.third_ring) {
        // PoB puts it before the first ring.
        slots.insert(9, "Ring 3".into());
    }
    slots.extend(abyssal_slots(|slot, n| gear.iter().any(|g| g.shows_socket(slot, n))));
    let mut rows: Vec<ItemRow> = slots
        .into_iter()
        .map(|slot| {
            let items = gear.each_ref().map(|g| g.in_slot(&slot));
            row(slot.clone(), slot, items, None)
        })
        .collect();

    let sockets = sockets(ctx);
    let used: BTreeSet<u32> =
        gear.iter().filter_map(|g| g.spec).flat_map(|s| s.jewels.keys().copied()).collect();
    for node in used {
        let items = gear.each_ref().map(|g| g.jewel(node));
        if items.iter().all(Option::is_none) {
            continue;
        }
        let label = socket_label(&gear[0], &sockets, node);
        rows.push(row(format!("Jewel {node}"), label, items, Some(node)));
    }
    rows
}
