//! Other ways to load an allocation, besides the official tree link in `spec.rs`.
//!
//! - [`PassiveSpec::decode_poeplanner_url`] reads a PoE Planner link (poeplanner.com), a
//!   different binary format with little-endian numbers. [`poeplanner_tree_version`] reads only
//!   which tree version the link is for, so the caller can pick the right [`TreeGraph`].
//! - [`PassiveSpec::from_node_list`] loads a saved list of node ids, as a build file stores
//!   them. It ports Path of Building's `ImportFromNodeList`.

use std::collections::BTreeMap;

use crate::NodeKind;
use crate::spec::{PassiveSpec, RadiusJewel, TreeGraph, UrlError, base64_decode};

/// PoE Planner's tree version numbers and the PoB tree version each one means.
const POEPLANNER_VERSIONS: &[(u16, &str)] = &[
    (55, "3_30"),
    (54, "3_30_ruthless"),
    (51, "3_29"),
    (50, "3_29_ruthless"),
    (47, "3_28"),
    (46, "3_28_ruthless"),
    (45, "3_28_alternate"),
    (44, "3_28_ruthless_alternate"),
    (43, "3_27"),
    (42, "3_27_ruthless"),
    (37, "3_26"),
    (36, "3_26_ruthless"),
    (35, "3_25_alternate"),
    (34, "3_25_ruthless_alternate"),
    (33, "3_25"),
    (32, "3_25_ruthless"),
    (31, "3_24"),
    (30, "3_23_ruthless"),
    (29, "3_23"),
    (28, "3_22_ruthless"),
    (27, "3_22"),
    (26, "3_21"),
    (25, "3_20"),
    (24, "3_19"),
    (23, "3_18"),
    (22, "3_17"),
    (21, "3_16"),
    (19, "3_15"),
    (18, "3_14"),
    (17, "3_13"),
    (16, "3_12"),
    (15, "3_11"),
    (14, "3_10"),
    (13, "3_9"),
    (12, "3_8"),
    (11, "3_7"),
    (10, "3_6"),
    (3, "2_6"),
];

/// A PoE Planner link's bytes, read with PoB's 1-based positions.
///
/// PoB reads past the end as missing bytes; here they read as 0, so a truncated link gives an
/// empty allocation instead of an error.
struct PlannerBytes(Vec<u8>);

impl PlannerBytes {
    /// Decodes the last path segment of the link. Errors if it's too short to hold a tree.
    fn decode(url: &str) -> Result<PlannerBytes, UrlError> {
        let data = url.rsplit('/').next().unwrap_or(url).replace('-', "+").replace('_', "/");
        let b = base64_decode(&data).ok_or(UrlError::PlannerFormat)?;
        if b.len() < 15 {
            return Err(UrlError::PlannerFormat);
        }
        Ok(PlannerBytes(b))
    }

    /// The byte at 1-based position `i`.
    fn byte(&self, i: usize) -> u8 {
        i.checked_sub(1).and_then(|i| self.0.get(i)).copied().unwrap_or(0)
    }

    /// A little-endian 16-bit number starting at 1-based position `i`.
    fn u16(&self, i: usize) -> u16 {
        u16::from_le_bytes([self.byte(i), self.byte(i + 1)])
    }

    /// The tree version, or an error if PoB doesn't know it.
    fn tree_version(&self) -> Result<&'static str, UrlError> {
        let v = self.u16(7);
        POEPLANNER_VERSIONS
            .iter()
            .find(|(n, _)| *n == v)
            .map(|(_, name)| *name)
            .ok_or(UrlError::PlannerVersion)
    }
}

/// The PoB tree version (e.g. `"3_30"`) a PoE Planner link is for.
pub fn poeplanner_tree_version(url: &str) -> Result<&'static str, UrlError> {
    PlannerBytes::decode(url)?.tree_version()
}

/// How [`PassiveSpec::from_node_list`] picks the class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassChoice<'a> {
    /// Class index and ascendancy number, as a build file stores them.
    Ids { class_id: u8, ascend_id: u8 },
    /// A class name ("Marauder", no ascendancy) or an ascendancy id or name ("Juggernaut"),
    /// as an account import gives it.
    Name(&'a str),
}

/// [`PassiveSpec::from_node_list`] got a class name the tree doesn't have.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown class or ascendancy name '{0}'")]
pub struct UnknownClass(pub String);

impl TreeGraph {
    /// Finds a class by name, or an ascendancy by id or name: `(class index, ascendancy
    /// number)`, where 0 means no ascendancy. Like PoB's `classNameMap` and `ascendNameMap`.
    pub fn find_class(&self, name: &str) -> Option<(u8, u8)> {
        if let Some(c) = self.class_names.iter().position(|n| n == name) {
            return Some((c as u8, 0));
        }
        for (c, ids) in self.class_ascendancies.iter().enumerate() {
            let names = self.class_ascendancy_names.get(c);
            for (i, id) in ids.iter().enumerate() {
                let display = names.and_then(|n| n.get(i));
                if id == name || display.is_some_and(|d| d == name) {
                    return Some((c as u8, i as u8 + 1));
                }
            }
        }
        None
    }
}

impl PassiveSpec {
    /// Decodes a PoE Planner link, like PoB's `DecodePoePlannerURL`.
    ///
    /// The tree version in the link isn't checked against `graph`; use
    /// [`poeplanner_tree_version`] to choose the graph first. The bandit choice is ignored, as in
    /// PoB, and the bloodline is left unset (PoE Planner links don't hold one).
    ///
    /// The layout after a 6-byte header: tree version, class, ascendancy, bandit, then four
    /// counted lists of 16-bit numbers: nodes, cluster nodes (id minus 65536), ascendancy nodes,
    /// and `(mastery node, effect)` pairs.
    pub fn decode_poeplanner_url(graph: &TreeGraph, url: &str) -> Result<PassiveSpec, UrlError> {
        let b = PlannerBytes::decode(url)?;
        b.tree_version()?;
        let mut spec = PassiveSpec::new(graph, b.byte(9));
        spec.select_ascend(graph, b.byte(10));

        // Reads a counted list starting at 1-based `idx` and returns where the next list starts.
        // `width` is 2 for node ids, 4 for mastery pairs.
        let list = |idx: usize, width: usize| -> (Vec<Vec<u16>>, usize) {
            let count = b.u16(idx) as usize;
            let start = idx + 2;
            let items = (0..count)
                .map(|k| (0..width / 2).map(|w| b.u16(start + k * width + w * 2)).collect())
                .collect();
            (items, start + count * width)
        };
        let alloc_ids = |ids: &[Vec<u16>], offset: u32, spec: &mut PassiveSpec| {
            for id in ids {
                let id = u32::from(id[0]) + offset;
                if graph.nodes.contains_key(&id) {
                    spec.alloc.insert(id);
                }
            }
        };
        let (nodes, idx) = list(12, 2);
        alloc_ids(&nodes, 0, &mut spec);
        let (clusters, idx) = list(idx, 2);
        alloc_ids(&clusters, 65536, &mut spec);
        let (ascendancy, idx) = list(idx, 2);
        alloc_ids(&ascendancy, 0, &mut spec);
        // Unlike the official format, the mastery node comes first, and listing it allocates it.
        let (masteries, _) = list(idx, 4);
        for pair in masteries {
            let (node, effect) = (u32::from(pair[0]), u32::from(pair[1]));
            if graph.nodes.contains_key(&node) {
                spec.alloc.insert(node);
            }
            spec.select_decoded_mastery(graph, node, effect);
        }
        Ok(spec)
    }

    /// Loads a saved node list, like PoB's `ImportFromNodeList` (which build files and account
    /// imports use).
    ///
    /// - Mastery selections with an effect id of 65536 or more are ignored (the game's own ids
    ///   from account imports).
    /// - A mastery in `nodes` is allocated only if it has a selection.
    /// - Ids not in the graph go to [`PassiveSpec::subgraph_nodes`] (cluster jewel nodes).
    ///
    /// `jewels` are the ones in the sockets, so passives held by Intuitive Leap and the like stay.
    ///
    /// Then masteries are checked and disconnected nodes dropped ([`PassiveSpec::refresh`]).
    pub fn from_node_list(
        graph: &TreeGraph,
        class: ClassChoice<'_>,
        secondary_ascend_id: u8,
        nodes: &[u32],
        mastery_effects: &BTreeMap<u32, u32>,
        jewels: BTreeMap<u32, RadiusJewel>,
    ) -> Result<PassiveSpec, UnknownClass> {
        let (class_id, ascend_id) = match class {
            ClassChoice::Ids { class_id, ascend_id } => (class_id, ascend_id),
            ClassChoice::Name(name) => {
                graph.find_class(name).ok_or_else(|| UnknownClass(name.to_string()))?
            }
        };
        let mut spec = PassiveSpec::new(graph, class_id);
        spec.select_ascend(graph, ascend_id);
        spec.jewels = jewels;
        spec.select_secondary_ascend(graph, secondary_ascend_id);
        spec.mastery_effects =
            mastery_effects.iter().filter(|(_, e)| **e < 65536).map(|(n, e)| (*n, *e)).collect();
        for &id in nodes {
            match graph.nodes.get(&id) {
                Some(node) => {
                    if node.kind != NodeKind::Mastery || spec.mastery_effects.contains_key(&id) {
                        spec.alloc.insert(id);
                    }
                }
                None => spec.subgraph_nodes.push(id),
            }
        }
        spec.refresh(graph);
        Ok(spec)
    }
}
