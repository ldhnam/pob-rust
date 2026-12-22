//! Jewel radius: which nodes are within each radius of a jewel socket or a keystone.
//!
//! A jewel in a socket can affect the passives around it. How far it reaches is one of PoB's
//! radius sizes (Small, Medium, Large, ...) or a ring between two distances (Thread of Hope).
//! PoB precomputes, for every socket and every keystone, the nodes inside each radius. Radius
//! numbers here are PoB's: they start at 1, and index 0 of the lists is radius 1.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pob_data::raw::RawTree;

use crate::NodeKind;
use crate::layout::{TreeLayout, is_legacy_alternate, node_kind};

/// One jewel radius: nodes whose distance from the centre is between `inner` and `outer`
/// (inclusive) are inside it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JewelRadius {
    pub inner: f64,
    pub outer: f64,
    pub label: &'static str,
    /// The colour (red, green, blue) PoB draws it in.
    pub colour: [u8; 3],
}

/// Radius sizes for trees from 3.16 on (PoB's `data.jewelRadii["3_16"]`).
pub const JEWEL_RADII: [JewelRadius; 10] = [
    JewelRadius { inner: 0.0, outer: 960.0, label: "Small", colour: [0xbb, 0x66, 0x00] },
    JewelRadius { inner: 0.0, outer: 1440.0, label: "Medium", colour: [0x66, 0xff, 0xcc] },
    JewelRadius { inner: 0.0, outer: 1800.0, label: "Large", colour: [0x22, 0x22, 0xcc] },
    JewelRadius { inner: 0.0, outer: 2400.0, label: "Very Large", colour: [0xc1, 0x00, 0xff] },
    JewelRadius { inner: 0.0, outer: 2880.0, label: "Massive", colour: [0x0b, 0x93, 0x00] },
    JewelRadius { inner: 960.0, outer: 1320.0, label: "Variable", colour: [0xd3, 0x54, 0x00] },
    JewelRadius { inner: 1320.0, outer: 1680.0, label: "Variable", colour: [0x66, 0xff, 0xcc] },
    JewelRadius { inner: 1680.0, outer: 2040.0, label: "Variable", colour: [0x22, 0x22, 0xcc] },
    JewelRadius { inner: 2040.0, outer: 2400.0, label: "Variable", colour: [0xc1, 0x00, 0xff] },
    JewelRadius { inner: 2400.0, outer: 2880.0, label: "Variable", colour: [0x0b, 0x93, 0x00] },
];

/// Radius sizes for older trees (PoB's `data.jewelRadii["3_15"]`). The two sizes in the middle
/// don't exist, so a ring has a lower number here than in [`JEWEL_RADII`] although jewels keep
/// the new number (see docs/upstream-quirks.md, Q72).
pub const OLD_JEWEL_RADII: [JewelRadius; 8] = [
    JewelRadius { inner: 0.0, outer: 800.0, label: "Small", colour: [0xbb, 0x66, 0x00] },
    JewelRadius { inner: 0.0, outer: 1200.0, label: "Medium", colour: [0x66, 0xff, 0xcc] },
    JewelRadius { inner: 0.0, outer: 1500.0, label: "Large", colour: [0x22, 0x22, 0xcc] },
    JewelRadius { inner: 850.0, outer: 1100.0, label: "Variable", colour: [0xd3, 0x54, 0x00] },
    JewelRadius { inner: 1150.0, outer: 1400.0, label: "Variable", colour: [0x66, 0xff, 0xcc] },
    JewelRadius { inner: 1450.0, outer: 1700.0, label: "Variable", colour: [0x22, 0x22, 0xcc] },
    JewelRadius { inner: 1750.0, outer: 2000.0, label: "Variable", colour: [0xc1, 0x00, 0xff] },
    JewelRadius { inner: 1750.0, outer: 2000.0, label: "Variable", colour: [0xc1, 0x00, 0xff] },
];

/// The radius sizes of a tree: 3.16 changed them. Older trees have no name in their data.
pub fn radii_of(tree: &RawTree) -> &'static [JewelRadius] {
    if tree.tree.is_empty() { &OLD_JEWEL_RADII } else { &JEWEL_RADII }
}

/// The nodes inside each radius of every jewel socket and keystone.
#[derive(Debug, Clone, Default)]
pub struct RadiusSets {
    /// Socket node id → one node set per radius (index 0 is radius 1).
    pub sockets: BTreeMap<u32, Vec<BTreeSet<u32>>>,
    /// Keystone name in lower case → (keystone node id, one node set per radius).
    pub keystones: BTreeMap<String, (u32, Vec<BTreeSet<u32>>)>,
}

impl RadiusSets {
    /// Computes the sets like PoB's tree loading does.
    ///
    /// Nodes count when they have a position, aren't the centre, aren't blighted, proxies, in a
    /// proxy group, or masteries. Around keystones PoB also means to skip jewel sockets, but it
    /// checks a field the tree data doesn't have (`isSocket`), so sockets are included there
    /// (see docs/upstream-quirks.md, Q19).
    pub fn from_raw(tree: &RawTree) -> RadiusSets {
        let layout = TreeLayout::from_raw(tree);
        let filter_legacy = !tree.alternate_ascendancies.is_empty();
        // Trees up to 3.9 mark masteries with another field, which PoB forgets here, so it
        // counts them (see docs/upstream-quirks.md, Q73). Those trees have no list of sockets.
        let counts_masteries = tree.jewel_slots.is_empty();
        // Candidate nodes with their positions, by id.
        let mut candidates: HashMap<u32, (f64, f64)> = HashMap::new();
        for n in &layout.nodes {
            let Some(raw) = tree.nodes.get(&n.id.to_string()) else { continue };
            let group_proxy =
                raw.group.and_then(|g| tree.groups.get(&g.to_string())).and_then(|g| g.is_proxy);
            if raw.is_blighted == Some(true)
                || raw.is_proxy == Some(true)
                || group_proxy == Some(true)
                || (raw.is_mastery == Some(true) && !counts_masteries)
            {
                continue;
            }
            candidates.insert(n.id, (n.x, n.y));
        }
        let positions: HashMap<u32, (f64, f64)> =
            layout.nodes.iter().map(|n| (n.id, (n.x, n.y))).collect();
        let radii = radii_of(tree);
        let within = |centre: u32| -> Vec<BTreeSet<u32>> {
            let mut sets = vec![BTreeSet::new(); radii.len()];
            let Some(&(cx, cy)) = positions.get(&centre) else { return sets };
            for (&id, &(x, y)) in &candidates {
                if id == centre {
                    continue;
                }
                let dist_sq = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                for (set, r) in sets.iter_mut().zip(radii) {
                    if dist_sq <= r.outer * r.outer && r.inner * r.inner <= dist_sq {
                        set.insert(id);
                    }
                }
            }
            sets
        };
        let mut out = RadiusSets::default();
        for (key, raw) in &tree.nodes {
            let Ok(id) = key.parse::<u32>() else { continue };
            if filter_legacy && is_legacy_alternate(raw) {
                continue;
            }
            match node_kind(raw) {
                NodeKind::JewelSocket if raw.name.as_deref() != Some("Charm Socket") => {
                    out.sockets.insert(id, within(id));
                }
                // Keystones without a position (cluster jewel keystones) have empty sets. When
                // two keystones share a name, the one on the tree wins.
                NodeKind::Keystone => {
                    let name = raw.name.clone().unwrap_or_default().to_lowercase();
                    let placed = positions.contains_key(&id);
                    let keep = out
                        .keystones
                        .get(&name)
                        .is_none_or(|(old, _)| placed && !positions.contains_key(old));
                    if keep {
                        out.keystones.insert(name, (id, within(id)));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The nodes in radius `radius` (PoB's 1-based number) of a socket, if both exist.
    pub fn socket(&self, socket: u32, radius: usize) -> Option<&BTreeSet<u32>> {
        self.sockets.get(&socket)?.get(radius.checked_sub(1)?)
    }

    /// The nodes in radius `radius` of a keystone, found by name in any letter case.
    pub fn keystone(&self, name: &str, radius: usize) -> Option<&BTreeSet<u32>> {
        self.keystones.get(&name.to_lowercase())?.1.get(radius.checked_sub(1)?)
    }
}
