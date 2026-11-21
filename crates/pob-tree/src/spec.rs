//! Passive tree allocation: the node graph, path finding, allocation/deallocation, point counts
//! and the official tree URL format (port of the core of upstream `Classes/PassiveSpec.lua`).
//!
//! Not yet ported: cluster jewel subgraphs, Intuitive Leap-like jewels, timeless jewel
//! conquests, mastery effect selection UI (effects are kept and encoded).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use pob_data::raw::RawTree;

use crate::NodeKind;
use crate::layout::{is_legacy_alternate, node_kind};

/// A node as the allocation logic sees it.
#[derive(Debug, Clone)]
pub struct GraphNode {
    pub id: u32,
    pub kind: NodeKind,
    pub ascendancy: Option<String>,
    pub is_multiple_choice_option: bool,
    /// Neighbours (upstream `node.linked`: the tree's `out` and `in` lists, limited to spec nodes).
    pub linked: Vec<u32>,
}

/// The allocatable node graph of one tree version (upstream `PassiveSpec.nodes`).
#[derive(Debug, Clone)]
pub struct TreeGraph {
    pub nodes: HashMap<u32, GraphNode>,
    /// Start node per class index.
    pub class_starts: Vec<u32>,
    /// Ascendancy id → start node.
    pub ascendancy_starts: HashMap<String, u32>,
    /// Per class index, its ascendancy ids (upstream ascend class ids 1.. map to index 0..).
    pub class_ascendancies: Vec<Vec<String>>,
    /// Alternate (bloodline) ascendancy ids; secondary ascend class ids 1.. map to index 0..
    pub alternate_ascendancies: Vec<String>,
}

impl TreeGraph {
    /// Builds the graph like upstream `PassiveSpec:Init`: nodes with a group, not proxies, not
    /// cluster sub-sockets, after the tree's load filters.
    pub fn from_raw(tree: &RawTree) -> TreeGraph {
        let filter_legacy = !tree.alternate_ascendancies.is_empty();
        let mut nodes = HashMap::new();
        for (key, raw) in &tree.nodes {
            let Ok(id) = key.parse::<u32>() else { continue };
            if filter_legacy && is_legacy_alternate(raw) {
                continue;
            }
            let Some(group) = raw.group.and_then(|g| tree.groups.get(&g.to_string())) else {
                continue;
            };
            let sub_socket = raw.expansion_jewel.as_ref().is_some_and(|e| e.parent.is_some());
            if raw.is_proxy == Some(true) || group.is_proxy == Some(true) || sub_socket {
                continue;
            }
            nodes.insert(
                id,
                GraphNode {
                    id,
                    kind: node_kind(raw),
                    ascendancy: raw.ascendancy_name.clone(),
                    is_multiple_choice_option: raw.is_multiple_choice_option == Some(true),
                    linked: Vec::new(),
                },
            );
        }
        let ids: Vec<u32> = nodes.keys().copied().collect();
        for id in ids {
            let raw = &tree.nodes[&id.to_string()];
            let linked: Vec<u32> = raw
                .out
                .iter()
                .chain(&raw.in_nodes)
                .filter_map(|o| o.parse::<u32>().ok())
                .filter(|o| nodes.contains_key(o))
                .collect();
            nodes.get_mut(&id).expect("present").linked = linked;
        }
        let mut class_starts = vec![0; tree.classes.len()];
        let mut ascendancy_starts = HashMap::new();
        for (key, raw) in &tree.nodes {
            let Ok(id) = key.parse::<u32>() else { continue };
            if !nodes.contains_key(&id) {
                continue;
            }
            if let Some(i) = raw.class_start_index {
                if let Some(slot) = class_starts.get_mut(i as usize) {
                    *slot = id;
                }
            } else if raw.is_ascendancy_start == Some(true) {
                if let Some(a) = &raw.ascendancy_name {
                    ascendancy_starts.insert(a.clone(), id);
                }
            }
        }
        TreeGraph {
            nodes,
            class_starts,
            ascendancy_starts,
            class_ascendancies: tree
                .classes
                .iter()
                .map(|c| c.ascendancies.iter().map(|a| a.id.clone()).collect())
                .collect(),
            alternate_ascendancies: tree
                .alternate_ascendancies
                .iter()
                .map(|a| a.id.clone())
                .filter(|id| !["Warden", "Warlock", "Primalist"].contains(&id.as_str()))
                .collect(),
        }
    }

    fn is_start(&self, id: u32) -> bool {
        self.nodes
            .get(&id)
            .is_some_and(|n| matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart))
    }
}

/// Shortest paths from the allocated nodes (upstream `node.pathDist` / `node.path`).
#[derive(Debug, Clone, Default)]
pub struct Paths {
    /// Passive points needed to reach a node (0 = allocated). Unreachable nodes are absent.
    pub dist: HashMap<u32, u32>,
    /// Nodes to allocate to reach a node: the node first, back towards the allocated tree.
    pub path: HashMap<u32, Vec<u32>>,
}

/// An allocation of the passive tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PassiveSpec {
    /// Class index (`classStartIndex`).
    pub class_id: u8,
    /// Ascendancy: 0 = none, else 1-based index into the class's ascendancies.
    pub ascend_id: u8,
    /// Bloodline: 0 = none, else 1-based index into the alternate ascendancies.
    pub secondary_ascend_id: u8,
    /// Allocated node ids (including the class and ascendancy start nodes).
    pub alloc: BTreeSet<u32>,
    /// Mastery node id → selected effect id.
    pub mastery_effects: BTreeMap<u32, u32>,
}

/// Errors decoding a tree URL (same messages as upstream).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UrlError {
    #[error("Invalid tree link (unrecognised format)")]
    Format,
    #[error("Invalid tree link (unknown version number '{0}')")]
    Version(u32),
    #[error("Invalid tree link (bad class ID '{0}')")]
    Class(u8),
}

impl PassiveSpec {
    /// A fresh spec for a class: only the class start node allocated (upstream `SelectClass`).
    pub fn new(graph: &TreeGraph, class_id: u8) -> PassiveSpec {
        let mut spec = PassiveSpec::default();
        spec.select_class(graph, class_id);
        spec
    }

    /// Upstream `SelectClass`: swaps the class start node and resets the ascendancy. Other
    /// allocated nodes are kept (as upstream does).
    pub fn select_class(&mut self, graph: &TreeGraph, class_id: u8) {
        if let Some(&old) = graph.class_starts.get(self.class_id as usize) {
            self.alloc.remove(&old);
        }
        self.reset_ascend(graph);
        self.class_id = class_id;
        if let Some(&start) = graph.class_starts.get(class_id as usize) {
            self.alloc.insert(start);
        }
        self.ascend_id = 0;
    }

    /// Upstream `SelectAscendClass`: swaps the ascendancy start node.
    pub fn select_ascend(&mut self, graph: &TreeGraph, ascend_id: u8) {
        self.reset_ascend(graph);
        self.ascend_id = ascend_id;
        if let Some(start) = self.ascendancy_id(graph).and_then(|a| graph.ascendancy_starts.get(a))
        {
            self.alloc.insert(*start);
        }
    }

    /// Upstream `SelectSecondaryAscendClass` (bloodlines).
    pub fn select_secondary_ascend(&mut self, graph: &TreeGraph, id: u8) {
        if let Some(start) =
            self.secondary_ascendancy_id(graph).and_then(|a| graph.ascendancy_starts.get(a))
        {
            self.alloc.remove(start);
        }
        self.secondary_ascend_id = id;
        if let Some(start) =
            self.secondary_ascendancy_id(graph).and_then(|a| graph.ascendancy_starts.get(a))
        {
            self.alloc.insert(*start);
        }
    }

    fn reset_ascend(&mut self, graph: &TreeGraph) {
        if let Some(start) = self.ascendancy_id(graph).and_then(|a| graph.ascendancy_starts.get(a))
        {
            self.alloc.remove(start);
        }
    }

    /// The selected ascendancy's id (e.g. `"Juggernaut"`).
    pub fn ascendancy_id<'g>(&self, graph: &'g TreeGraph) -> Option<&'g String> {
        let i = (self.ascend_id as usize).checked_sub(1)?;
        graph.class_ascendancies.get(self.class_id as usize)?.get(i)
    }

    /// The selected bloodline's id.
    pub fn secondary_ascendancy_id<'g>(&self, graph: &'g TreeGraph) -> Option<&'g String> {
        let i = (self.secondary_ascend_id as usize).checked_sub(1)?;
        graph.alternate_ascendancies.get(i)
    }

    /// Upstream `ResetNodes`: deallocates everything except start nodes.
    pub fn reset_nodes(&mut self, graph: &TreeGraph) {
        self.alloc.retain(|&id| graph.is_start(id));
        self.mastery_effects.clear();
    }

    /// Shortest paths from the allocated nodes: upstream's multi-source 0-1 BFS
    /// (`BuildAllDependsAndPaths`). Allocated nodes cost 0, others 1. Paths can't pass through
    /// start nodes, leave a mastery, or cross between ascendancies (except leaving the start of
    /// the tree into a non-ascendancy node at distance 0).
    pub fn paths(&self, graph: &TreeGraph) -> Paths {
        let mut dist: HashMap<u32, u32> = HashMap::new();
        let mut path: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut queue: VecDeque<u32> = VecDeque::new();
        for &id in &self.alloc {
            if graph.nodes.contains_key(&id) {
                dist.insert(id, 0);
                path.insert(id, Vec::new());
                queue.push_back(id);
            }
        }
        while let Some(id) = queue.pop_front() {
            let node = &graph.nodes[&id];
            let node_dist = dist[&id];
            for &other_id in &node.linked {
                let other = &graph.nodes[&other_id];
                let weight = u32::from(!self.alloc.contains(&other_id));
                let via = node_dist + weight;
                let can_traverse = node.kind != NodeKind::Mastery
                    && !matches!(other.kind, NodeKind::ClassStart | NodeKind::AscendancyStart)
                    && (node.ascendancy == other.ascendancy
                        || (node_dist == 0 && other.ascendancy.is_none()));
                if can_traverse && via < dist.get(&other_id).copied().unwrap_or(u32::MAX) {
                    if weight == 0 {
                        queue.push_front(other_id);
                    } else {
                        queue.push_back(other_id);
                    }
                    dist.insert(other_id, via);
                    let mut p = Vec::with_capacity(path[&id].len() + 1);
                    p.push(other_id);
                    p.extend_from_slice(&path[&id]);
                    path.insert(other_id, p);
                }
            }
        }
        Paths { dist, path }
    }

    /// Upstream `AllocNode`: allocates the node and every node on its path. Returns false if the
    /// node can't be reached.
    pub fn alloc_node(&mut self, graph: &TreeGraph, id: u32) -> bool {
        let paths = self.paths(graph);
        let Some(path) = paths.path.get(&id) else { return false };
        for &n in path {
            self.alloc.insert(n);
        }
        // Multiple choice passives: only one option may be allocated.
        if let Some(node) = graph.nodes.get(&id).filter(|n| n.is_multiple_choice_option) {
            if let Some(&parent) = node.linked.first() {
                for &opt in &graph.nodes[&parent].linked {
                    if opt != id && graph.nodes[&opt].is_multiple_choice_option {
                        self.alloc.remove(&opt);
                    }
                }
            }
        }
        true
    }

    /// Upstream `DeallocNode`: deallocates the node and every node that only connected to a
    /// start node through it.
    pub fn dealloc_node(&mut self, graph: &TreeGraph, id: u32) {
        if graph.is_start(id) || !self.alloc.remove(&id) {
            return;
        }
        self.mastery_effects.remove(&id);
        let connected = self.connected_to_start(graph);
        let lost: Vec<u32> =
            self.alloc.iter().copied().filter(|n| !connected.contains(n)).collect();
        for n in lost {
            self.alloc.remove(&n);
            self.mastery_effects.remove(&n);
        }
    }

    /// Allocated nodes that can reach an allocated start node through allocated nodes (masteries
    /// are reached but never passed through, as in upstream path rules).
    fn connected_to_start(&self, graph: &TreeGraph) -> BTreeSet<u32> {
        let mut seen: BTreeSet<u32> =
            self.alloc.iter().copied().filter(|&n| graph.is_start(n)).collect();
        let mut queue: VecDeque<u32> = seen.iter().copied().collect();
        while let Some(id) = queue.pop_front() {
            let Some(node) = graph.nodes.get(&id) else { continue };
            if node.kind == NodeKind::Mastery {
                continue;
            }
            for &o in &node.linked {
                if self.alloc.contains(&o) && !graph.is_start(o) && seen.insert(o) {
                    queue.push_back(o);
                }
            }
        }
        seen
    }

    /// Upstream `CountAllocNodes`: (main tree points used, ascendancy points used).
    pub fn count_alloc(&self, graph: &TreeGraph) -> (u32, u32) {
        let (mut used, mut asc) = (0, 0);
        for id in &self.alloc {
            let Some(n) = graph.nodes.get(id) else { continue };
            if matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart) {
                continue;
            }
            if n.ascendancy.is_some() {
                if !n.is_multiple_choice_option {
                    asc += 1;
                }
            } else {
                used += 1;
            }
        }
        (used, asc)
    }

    /// Upstream `EncodeURL` (version 6 of the official format), without a prefix.
    pub fn encode_url(&self, graph: &TreeGraph) -> String {
        let mut bytes =
            vec![0, 0, 0, 6, self.class_id, (self.secondary_ascend_id << 2) | self.ascend_id];
        let mut nodes = Vec::new();
        let mut clusters = Vec::new();
        let mut masteries = Vec::new();
        for &id in &self.alloc {
            let is_start = graph.is_start(id);
            if !is_start && id < 65536 && nodes.len() / 2 < 255 {
                nodes.extend_from_slice(&(id as u16).to_be_bytes());
                if let Some(&effect) = self.mastery_effects.get(&id) {
                    masteries.extend_from_slice(&(effect as u16).to_be_bytes());
                    masteries.extend_from_slice(&(id as u16).to_be_bytes());
                }
            } else if id >= 65536 {
                clusters.extend_from_slice(&((id - 65536) as u16).to_be_bytes());
            }
        }
        bytes.push((nodes.len() / 2) as u8);
        bytes.extend(nodes);
        bytes.push((clusters.len() / 2) as u8);
        bytes.extend(clusters);
        bytes.push((masteries.len() / 4) as u8);
        bytes.extend(masteries);
        base64_encode(&bytes).replace('+', "-").replace('/', "_")
    }

    /// Upstream `DecodeURL`: accepts a full tree link or just its last path segment, versions 1-6.
    pub fn decode_url(graph: &TreeGraph, url: &str) -> Result<PassiveSpec, UrlError> {
        let data = url.rsplit('/').next().unwrap_or(url).replace('-', "+").replace('_', "/");
        let b = base64_decode(&data).ok_or(UrlError::Format)?;
        if b.len() < 6 {
            return Err(UrlError::Format);
        }
        let ver = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        if ver > 6 {
            return Err(UrlError::Version(ver));
        }
        let class_id = b[4];
        if class_id as usize >= graph.class_starts.len() {
            return Err(UrlError::Class(class_id));
        }
        let asc_byte = if ver >= 4 { b[5] } else { 0 };
        let mut spec = PassiveSpec::new(graph, class_id);
        spec.select_ascend(graph, asc_byte & 3);
        spec.select_secondary_ascend(graph, (asc_byte & 12) >> 2);

        let read_ids = |slice: &[u8], offset: u32, spec: &mut PassiveSpec| {
            for pair in slice.chunks_exact(2) {
                let id = u32::from(u16::from_be_bytes([pair[0], pair[1]])) + offset;
                if graph.nodes.contains_key(&id) {
                    spec.alloc.insert(id);
                }
            }
        };
        // 1-based upstream offsets converted to 0-based slices.
        let nodes_start = if ver >= 4 { 7 } else { 6 };
        let nodes_end = if ver >= 5 {
            (6 + 2 * b.get(6).copied().unwrap_or(0) as usize + 1).min(b.len())
        } else {
            b.len()
        };
        read_ids(b.get(nodes_start..nodes_end).unwrap_or(&[]), 0, &mut spec);
        if ver < 5 {
            return Ok(spec);
        }
        let cluster_count = b.get(nodes_end).copied().unwrap_or(0) as usize;
        let cluster_end = (nodes_end + 1 + 2 * cluster_count).min(b.len());
        read_ids(b.get(nodes_end + 1..cluster_end).unwrap_or(&[]), 65536, &mut spec);
        if ver < 6 {
            return Ok(spec);
        }
        let mastery_count = b.get(cluster_end).copied().unwrap_or(0) as usize;
        let mastery_end = (cluster_end + 1 + 4 * mastery_count).min(b.len());
        for quad in b.get(cluster_end + 1..mastery_end).unwrap_or(&[]).chunks_exact(4) {
            let effect = u32::from(u16::from_be_bytes([quad[0], quad[1]]));
            let node = u32::from(u16::from_be_bytes([quad[2], quad[3]]));
            if spec.alloc.contains(&node) {
                spec.mastery_effects.insert(node, effect);
            }
        }
        Ok(spec)
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Lenient base64 decode (padding optional, like upstream's decoder).
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        if c == b'=' {
            break;
        }
        let v = B64.iter().position(|&x| x == c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"\x00\x00\x00\x06\x03\x01"] {
            let enc = base64_encode(data);
            assert_eq!(base64_decode(&enc).unwrap(), data);
        }
        assert_eq!(base64_encode(b"\x00\x00\x00\x06\x01\x01"), "AAAABgEB");
    }
}
