//! Passive tree allocation: which nodes a build has taken.
//!
//! This ports the core of Path of Building's passive spec class. [`TreeGraph`] is the graph of
//! nodes that can be allocated. [`PassiveSpec`] is one allocation: class, ascendancy and the
//! allocated nodes. It finds shortest paths ([`Paths`]), allocates and deallocates nodes,
//! counts points, and reads and writes the official tree URL format.
//!
//! Masteries: [`TreeGraph`] knows each mastery's effect options, and a spec keeps the selected
//! effect per mastery ([`PassiveSpec::refresh_masteries`], [`PassiveSpec::counts`]). Other ways
//! to load a tree (PoE Planner links, saved node lists) are in `import.rs`.
//!
//! Cluster jewel nodes come from `cluster.rs`, and the passives timeless jewels conquer from
//! `timeless.rs`.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use pob_data::raw::RawTree;

use crate::NodeKind;
use crate::layout::{is_legacy_alternate, is_legacy_ascendancy, node_kind};
use crate::radius::RadiusSets;

/// A node as the allocation logic sees it.
#[derive(Debug, Clone)]
pub struct GraphNode {
    pub id: u32,
    /// Display name (`dn` in PoB). Masteries of the same type share a name, e.g. "Life Mastery".
    pub name: String,
    pub kind: NodeKind,
    pub ascendancy: Option<String>,
    pub is_multiple_choice_option: bool,
    /// Neighbours, like PoB's `node.linked`: the tree's `out` and `in` lists, limited to nodes
    /// in the graph.
    pub linked: Vec<u32>,
    /// For a mastery: the effect ids it can be set to, in the tree's order. Empty otherwise.
    pub mastery_options: Vec<u32>,
}

/// The allocatable node graph of one tree version (PoB's `PassiveSpec.nodes`).
#[derive(Debug, Clone)]
pub struct TreeGraph {
    pub nodes: HashMap<u32, GraphNode>,
    /// Start node per class index.
    pub class_starts: Vec<u32>,
    /// Start node of each ascendancy, by ascendancy id.
    pub ascendancy_starts: HashMap<String, u32>,
    /// Each class's ascendancy ids. PoB numbers ascendancies from 1, so id 1 is index 0.
    pub class_ascendancies: Vec<Vec<String>>,
    /// Alternate (bloodline) ascendancy ids. As above, PoB's id 1 is index 0. The old ones that
    /// PoB takes out of newer trees are here too, so the others keep their number; their nodes
    /// aren't in the graph.
    pub alternate_ascendancies: Vec<String>,
    /// Class names by class index (e.g. "Marauder").
    pub class_names: Vec<String>,
    /// Each class's ascendancy display names, in the same order as `class_ascendancies`.
    pub class_ascendancy_names: Vec<Vec<String>>,
    /// Every mastery effect in the tree: effect id → its stat lines (PoB's
    /// `tree.masteryEffects`). Lines holding a newline are split in two, as PoB's
    /// `ProcessStats` does.
    pub mastery_effects: BTreeMap<u32, Vec<String>>,
    /// The nodes in each jewel radius of every socket and keystone.
    pub radius: RadiusSets,
}

impl TreeGraph {
    /// Builds the graph like PoB's `PassiveSpec:Init`.
    ///
    /// It keeps nodes that have a group, aren't proxies and aren't cluster jewel sub-sockets,
    /// after the tree's load filters.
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
            let kind = node_kind(raw);
            let mastery_options = if kind == NodeKind::Mastery {
                raw.mastery_effects.iter().map(|e| e.effect).collect()
            } else {
                Vec::new()
            };
            nodes.insert(
                id,
                GraphNode {
                    id,
                    name: raw.name.clone().unwrap_or_default(),
                    kind,
                    ascendancy: raw.ascendancy_name.clone(),
                    is_multiple_choice_option: raw.is_multiple_choice_option == Some(true),
                    linked: Vec::new(),
                    mastery_options,
                },
            );
        }
        // Second pass: link neighbours. The ids are copied out first, because we can't loop over
        // `nodes` while also changing it.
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
        // Mastery effects, from every mastery node in the tree. The first node that lists an
        // effect id decides its lines (PoB fills `tree.masteryEffects` the same way).
        let mut mastery_effects = BTreeMap::new();
        for raw in tree.nodes.values() {
            if node_kind(raw) != NodeKind::Mastery {
                continue;
            }
            for e in &raw.mastery_effects {
                mastery_effects.entry(e.effect).or_insert_with(|| {
                    e.stats.iter().flat_map(|l| l.split('\n')).map(str::to_string).collect()
                });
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
                .collect(),
            class_names: tree.classes.iter().map(|c| c.name.clone()).collect(),
            class_ascendancy_names: tree
                .classes
                .iter()
                .map(|c| c.ascendancies.iter().map(|a| a.name.clone()).collect())
                .collect(),
            mastery_effects,
            radius: RadiusSets::from_raw(tree),
        }
    }

    /// Whether a character can choose a bloodline in this tree.
    pub fn has_bloodlines(&self) -> bool {
        self.alternate_ascendancies.iter().any(|id| !is_legacy_ascendancy(id))
    }

    /// Whether the node is a class or ascendancy start node.
    pub(crate) fn is_start(&self, id: u32) -> bool {
        self.nodes
            .get(&id)
            .is_some_and(|n| matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart))
    }
}

/// Shortest paths from the allocated nodes (PoB's `node.pathDist` / `node.path`).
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
    /// Selected effect id of each mastery node, by node id.
    pub mastery_effects: BTreeMap<u32, u32>,
    /// Allocated ids that aren't in the graph, from a saved node list: cluster jewel subgraph
    /// nodes, which only exist once the jewels' subgraphs are built (PoB's
    /// `allocSubgraphNodes`).
    pub subgraph_nodes: Vec<u32>,
    /// Socketed jewels that change how the tree is allocated, by socket node id.
    pub jewels: BTreeMap<u32, RadiusJewel>,
}

/// What a socketed jewel does to allocation. Filled from the jewel item; only these effects
/// matter to the tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RadiusJewel {
    /// The jewel's radius (PoB's 1-based number, see [`crate::radius::JEWEL_RADII`]), if it has
    /// one.
    pub radius: Option<usize>,
    /// Passives in its radius can be allocated without being connected (Intuitive Leap,
    /// Thread of Hope).
    pub intuitive_leap_like: bool,
    /// Only keystones in its radius get that (PoB's `intuitiveLeapKeystoneOnly`).
    pub keystone_only: bool,
    /// Passives in the radius of these keystones can be allocated without being connected
    /// (Impossible Escape). Names in any letter case.
    pub impossible_escape_keystones: Vec<String>,
    /// The socket's effect grows with its distance from the class start (Split Personality).
    pub split_personality: bool,
}

/// Counts PoB keeps about an allocation (set at the end of its `BuildAllDependsAndPaths`).
/// Some mods scale with them, e.g. "per Mastery type allocated".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AllocCounts {
    /// Allocated masteries with a selected effect.
    pub masteries: u32,
    /// Those masteries per mastery name (the mastery "type").
    pub mastery_types: BTreeMap<String, u32>,
    /// Allocated notables, ascendancy notables included.
    pub notables: u32,
    pub keystones: u32,
}

/// Errors decoding a tree URL (with the same messages as PoB).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UrlError {
    #[error("Invalid tree link (unrecognised format)")]
    Format,
    #[error("Invalid tree link (unknown version number '{0}')")]
    Version(u32),
    #[error("Invalid tree link (bad class ID '{0}')")]
    Class(u8),
    /// A PoE Planner link that is too short or isn't base64.
    #[error("Invalid tree link (unrecognised format).")]
    PlannerFormat,
    /// A PoE Planner link with a tree version PoB doesn't know.
    #[error("Invalid tree version found in link.")]
    PlannerVersion,
}

impl PassiveSpec {
    /// A fresh spec for a class, with only the class start node allocated.
    pub fn new(graph: &TreeGraph, class_id: u8) -> PassiveSpec {
        let mut spec = PassiveSpec::default();
        spec.select_class(graph, class_id);
        spec
    }

    /// Switches class, like PoB's `SelectClass`: swaps the class start node and resets the
    /// ascendancy. Other allocated nodes are kept, as in PoB.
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

    /// Switches ascendancy, like PoB's `SelectAscendClass`: swaps the ascendancy start node.
    pub fn select_ascend(&mut self, graph: &TreeGraph, ascend_id: u8) {
        self.reset_ascend(graph);
        self.ascend_id = ascend_id;
        if let Some(start) = self.ascendancy_id(graph).and_then(|a| graph.ascendancy_starts.get(a))
        {
            self.alloc.insert(*start);
        }
    }

    /// Switches bloodline (secondary ascendancy), like PoB's `SelectSecondaryAscendClass`.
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

    /// Removes the current ascendancy's start node from the allocation.
    fn reset_ascend(&mut self, graph: &TreeGraph) {
        if let Some(start) = self.ascendancy_id(graph).and_then(|a| graph.ascendancy_starts.get(a))
        {
            self.alloc.remove(start);
        }
    }

    /// The selected ascendancy's id (e.g. `"Juggernaut"`).
    ///
    /// The lifetime `'g` says the returned `&String` borrows from `graph`, not from `self`.
    pub fn ascendancy_id<'g>(&self, graph: &'g TreeGraph) -> Option<&'g String> {
        let i = (self.ascend_id as usize).checked_sub(1)?;
        graph.class_ascendancies.get(self.class_id as usize)?.get(i)
    }

    /// The selected bloodline's id.
    pub fn secondary_ascendancy_id<'g>(&self, graph: &'g TreeGraph) -> Option<&'g String> {
        let i = (self.secondary_ascend_id as usize).checked_sub(1)?;
        graph.alternate_ascendancies.get(i)
    }

    /// Deallocates everything except start nodes, like PoB's `ResetNodes`.
    pub fn reset_nodes(&mut self, graph: &TreeGraph) {
        self.alloc.retain(|&id| graph.is_start(id));
        self.mastery_effects.clear();
    }

    /// Shortest paths from the allocated nodes, like PoB's `BuildAllDependsAndPaths`.
    ///
    /// It is a breadth-first search from every allocated node at once. Stepping onto an
    /// allocated node costs 0 points, any other node 1 (a "0-1 BFS"). Paths can't enter start
    /// nodes, leave a mastery, or cross between ascendancies. The one exception: from an
    /// allocated node (distance 0) a path may step into a non-ascendancy node.
    ///
    /// When several shortest paths tie, the one found depends on the start order. We start in
    /// node id order, so a tie can pick a different (equally short) path than PoB (see
    /// docs/upstream-quirks.md, Q7).
    pub fn paths(&self, graph: &TreeGraph) -> Paths {
        let mut dist: HashMap<u32, u32> = HashMap::new();
        let mut path: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut queue: VecDeque<u32> = VecDeque::new();
        // Paths start from allocated nodes, except ones held only by an Intuitive Leap-like
        // jewel: PoB doesn't path from those unless they also connect to the start.
        let connected = self.connected_to_start(graph);
        for &id in &self.alloc {
            if graph.nodes.contains_key(&id)
                && (connected.contains(&id) || !self.leap_held(graph, id))
            {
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
                    // 0-cost steps go to the front of the queue, so the queue stays sorted by
                    // distance.
                    if weight == 0 {
                        queue.push_front(other_id);
                    } else {
                        queue.push_back(other_id);
                    }
                    dist.insert(other_id, via);
                    // The new path is this node followed by the path to the node we came from.
                    let mut p = Vec::with_capacity(path[&id].len() + 1);
                    p.push(other_id);
                    p.extend_from_slice(&path[&id]);
                    path.insert(other_id, p);
                }
            }
        }
        Paths { dist, path }
    }

    /// Allocates the node and every node on its path, like PoB's `AllocNode`.
    ///
    /// Returns false if the node can't be reached.
    pub fn alloc_node(&mut self, graph: &TreeGraph, id: u32) -> bool {
        let paths = self.paths(graph);
        let Some(path) = paths.path.get(&id) else { return false };
        if self.leap_held(graph, id) {
            // In an Intuitive Leap-like radius: only the node itself is allocated.
            self.alloc.insert(id);
        } else {
            for &n in path {
                self.alloc.insert(n);
            }
        }
        // Multiple choice passives: only one option may be allocated. The options all hang off
        // one parent node, so drop every other option linked to that parent.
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

    /// The effects a mastery can be given: its options in the tree's order, without those another
    /// mastery has (PoB's `OpenMasteryPopup`).
    pub fn mastery_choices(&self, graph: &TreeGraph, id: u32) -> Vec<u32> {
        let taken =
            |effect: &u32| self.mastery_effects.iter().any(|(n, e)| e == effect && *n != id);
        let options = graph.nodes.get(&id).map_or(&[][..], |n| &n.mastery_options);
        options.iter().filter(|effect| !taken(effect)).copied().collect()
    }

    /// Gives a mastery an effect, and allocates it with its path if it isn't yet (PoB's
    /// `SaveMasteryPopup`). Returns false if it can't be reached.
    pub fn choose_mastery(&mut self, graph: &TreeGraph, id: u32, effect: u32) -> bool {
        if !self.alloc.contains(&id) && !self.alloc_node(graph, id) {
            return false;
        }
        self.mastery_effects.insert(id, effect);
        true
    }

    /// Deallocates the node, like PoB's `DeallocNode`, plus every node that only connected to
    /// a start node through it. Start nodes can't be deallocated.
    pub fn dealloc_node(&mut self, graph: &TreeGraph, id: u32) {
        if graph.is_start(id) || !self.alloc.remove(&id) {
            return;
        }
        self.mastery_effects.remove(&id);
        self.prune_orphans(graph);
    }

    /// Deallocates allocated nodes that no longer connect to a start node, like the pruning in
    /// PoB's `BuildAllDependsAndPaths`.
    ///
    /// A disconnected node is kept while an allocated socket holds an Intuitive Leap-like jewel
    /// whose radius contains it, or an Impossible Escape whose keystone radius contains it.
    /// Repeats until nothing changes, because removing a socket can release the nodes it held.
    pub fn prune_orphans(&mut self, graph: &TreeGraph) {
        loop {
            let connected = self.connected_to_start(graph);
            let lost: Vec<u32> = self
                .alloc
                .iter()
                .copied()
                .filter(|&n| {
                    graph.nodes.contains_key(&n)
                        && !connected.contains(&n)
                        && !self.leap_reaches(graph, n, false)
                })
                .collect();
            if lost.is_empty() {
                return;
            }
            for n in lost {
                self.alloc.remove(&n);
                self.mastery_effects.remove(&n);
            }
        }
    }

    /// Whether an allocated socket's jewel lets `id` be allocated without a connection.
    ///
    /// `strict` applies the rules PoB uses when building paths (no class starts, sockets or
    /// ascendancy nodes; "keystones only" jewels only count for keystones). Pruning uses the
    /// looser check PoB does there: just radius membership.
    fn leap_reaches(&self, graph: &TreeGraph, id: u32, strict: bool) -> bool {
        let Some(node) = graph.nodes.get(&id) else { return false };
        if strict
            && (matches!(node.kind, NodeKind::ClassStart | NodeKind::JewelSocket)
                || node.ascendancy.is_some())
        {
            return false;
        }
        self.jewels.iter().any(|(&socket, jewel)| {
            let Some(radius) = jewel.radius else { return false };
            if !self.alloc.contains(&socket) {
                return false;
            }
            let leap = jewel.intuitive_leap_like
                && !(strict && jewel.keystone_only && node.kind != NodeKind::Keystone)
                && graph.radius.socket(socket, radius).is_some_and(|set| set.contains(&id));
            let escape = jewel.impossible_escape_keystones.iter().any(|name| {
                graph.radius.keystone(name, radius).is_some_and(|set| set.contains(&id))
            });
            leap || escape
        })
    }

    /// Whether the node is held by an Intuitive Leap-like jewel (PoB's non-empty
    /// `intuitiveLeapLikesAffecting`).
    pub fn leap_held(&self, graph: &TreeGraph, id: u32) -> bool {
        self.leap_reaches(graph, id, true)
    }

    /// Allocated nodes between a socket and the class start, like PoB's
    /// `SetNodeDistanceToClassStart` (Split Personality counts these).
    ///
    /// 0 when the socket isn't allocated or doesn't connect to the start.
    pub fn distance_to_class_start(&self, graph: &TreeGraph, socket: u32) -> u32 {
        if !self.alloc.contains(&socket) || !self.connected_to_start(graph).contains(&socket) {
            return 0;
        }
        let Some(&target) = graph.class_starts.get(self.class_id as usize) else { return 0 };
        // Breadth-first search over allocated nodes, stopping at the class start.
        let mut dist: HashMap<u32, u32> = HashMap::from([(socket, 0)]);
        let mut queue = VecDeque::from([socket]);
        while let Some(id) = queue.pop_front() {
            let node = &graph.nodes[&id];
            let cur = dist[&id] + 1;
            for &other in &node.linked {
                if other == target {
                    return cur - 1;
                }
                let o = &graph.nodes[&other];
                if self.alloc.contains(&other)
                    && node.kind != NodeKind::Mastery
                    && !matches!(o.kind, NodeKind::ClassStart | NodeKind::AscendancyStart)
                    && !dist.contains_key(&other)
                {
                    dist.insert(other, cur);
                    queue.push_back(other);
                }
            }
        }
        0
    }

    /// The allocated nodes on a shortest path from `root` to the class start, both ends
    /// included, like PoB's `GetShortestPathToClassStart`. `None` if there is no such path.
    pub fn shortest_path_to_class_start(
        &self,
        graph: &TreeGraph,
        root: u32,
    ) -> Option<BTreeSet<u32>> {
        if !self.alloc.contains(&root) || !graph.nodes.contains_key(&root) {
            return None;
        }
        let target = *graph.class_starts.get(self.class_id as usize)?;
        let mut parent: HashMap<u32, u32> = HashMap::new();
        let mut queue = VecDeque::from([root]);
        while let Some(id) = queue.pop_front() {
            let node = &graph.nodes[&id];
            for &other in &node.linked {
                if other == target {
                    let mut path = BTreeSet::from([root, other]);
                    let mut cur = Some(id);
                    while let Some(c) = cur {
                        path.insert(c);
                        cur = parent.get(&c).copied();
                    }
                    return Some(path);
                }
                let o = &graph.nodes[&other];
                if self.alloc.contains(&other)
                    && node.kind != NodeKind::Mastery
                    && !matches!(o.kind, NodeKind::ClassStart | NodeKind::AscendancyStart)
                    && !parent.contains_key(&other)
                    && other != root
                {
                    parent.insert(other, id);
                    queue.push_back(other);
                }
            }
        }
        None
    }

    /// Allocated nodes that can reach an allocated start node through allocated nodes.
    ///
    /// Masteries can be reached but never passed through, as in PoB's path rules.
    pub fn connected_to_start(&self, graph: &TreeGraph) -> BTreeSet<u32> {
        // PoB's check in `BuildAllDependsAndPaths`: an allocated node is connected when one of
        // its own links (`node.linked`) is an allocated start, or an allocated node from which
        // `FindStartFromNode` reaches a start. Links are one-way: each node lists its tree
        // data's `out` and `in`. Current trees list both directions, but trees before game
        // version 3.10 only list `out`, so the direction matters.
        let alloc = |id: u32| self.alloc.contains(&id);
        let start = |id: u32| graph.is_start(id);
        // `FindStartFromNode` as a fixed point: `x` reaches a start through its links; a
        // mastery is never passed through, and an ascendancy node doesn't path out to the main
        // tree.
        let mut reach: BTreeSet<u32> = BTreeSet::new();
        loop {
            let mut changed = false;
            for &id in &self.alloc {
                if reach.contains(&id) {
                    continue;
                }
                let Some(node) = graph.nodes.get(&id) else { continue };
                let found = node.linked.iter().any(|&o| {
                    let Some(other) = graph.nodes.get(&o) else { return false };
                    alloc(o)
                        && !(node.ascendancy.is_some() && other.ascendancy.is_none())
                        && (start(o) || (node.kind != NodeKind::Mastery && reach.contains(&o)))
                });
                if found {
                    reach.insert(id);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.alloc
            .iter()
            .copied()
            .filter(|&id| {
                start(id)
                    || graph.nodes.get(&id).is_some_and(|node| {
                        node.linked.iter().any(|&o| alloc(o) && (start(o) || reach.contains(&o)))
                    })
            })
            .collect()
    }

    /// Points spent, like PoB's `CountAllocNodes`: `(main tree points, ascendancy points)`.
    ///
    /// Start nodes are free, and so are ascendancy multiple choice options.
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

    /// Brings the spec in line with PoB's `BuildAllDependsAndPaths`: checks mastery selections
    /// ([`PassiveSpec::refresh_masteries`]), then deallocates nodes that don't connect to a
    /// start ([`PassiveSpec::prune_orphans`]). Call it after loading or changing `alloc`,
    /// `mastery_effects` or `jewels` directly.
    pub fn refresh(&mut self, graph: &TreeGraph) {
        self.refresh_masteries(graph);
        self.prune_orphans(graph);
    }

    /// Checks mastery selections, like the end of PoB's `BuildAllDependsAndPaths`.
    ///
    /// A mastery keeps its selection only when it's allocated and the tree knows the effect.
    /// Otherwise the mastery is deallocated and its selection dropped. Call this after changing
    /// `alloc` or `mastery_effects` directly.
    pub fn refresh_masteries(&mut self, graph: &TreeGraph) {
        let bad: Vec<u32> = self
            .mastery_effects
            .iter()
            .filter(|(id, effect)| {
                graph.nodes.get(id).is_some_and(|n| n.kind == NodeKind::Mastery)
                    && !(graph.mastery_effects.contains_key(effect) && self.alloc.contains(id))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in bad {
            self.alloc.remove(&id);
            self.mastery_effects.remove(&id);
        }
    }

    /// Mastery, notable and keystone counts (see [`AllocCounts`]).
    ///
    /// Masteries count once [`PassiveSpec::refresh_masteries`] has run, as in PoB.
    pub fn counts(&self, graph: &TreeGraph) -> AllocCounts {
        let mut c = AllocCounts::default();
        for id in &self.alloc {
            let Some(node) = graph.nodes.get(id) else { continue };
            match node.kind {
                NodeKind::Mastery => {
                    let known = self
                        .mastery_effects
                        .get(id)
                        .is_some_and(|e| graph.mastery_effects.contains_key(e));
                    if known {
                        c.masteries += 1;
                        *c.mastery_types.entry(node.name.clone()).or_default() += 1;
                    }
                }
                NodeKind::Notable => c.notables += 1,
                NodeKind::Keystone => c.keystones += 1,
                _ => {}
            }
        }
        c
    }

    /// Encodes the spec as a tree URL, like PoB's `EncodeURL` (version 6 of the official
    /// format), without the site prefix.
    ///
    /// The bytes are: a 4-byte version, the class, the ascendancy byte (bloodline in bits 2-3,
    /// ascendancy in bits 0-1), then three counted lists: node ids (2 bytes each, at most 255),
    /// cluster jewel node ids (id minus 65536) and mastery `(effect, node)` pairs. The result is
    /// base64 with `-` and `_` in place of `+` and `/`, so it is safe in a URL. Start nodes are
    /// left out because the class and ascendancy imply them.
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

    /// Decodes a tree URL, like PoB's `DecodeURL`.
    ///
    /// Accepts a full tree link or just its last path segment, in format versions 1 to 6.
    /// Node ids that aren't in the graph are ignored.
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

        // Closure that reads 2-byte node ids and allocates the ones that exist. `spec` is passed
        // in rather than captured so it can also be changed between calls.
        let read_ids = |slice: &[u8], offset: u32, spec: &mut PassiveSpec| {
            for pair in slice.chunks_exact(2) {
                let id = u32::from(u16::from_be_bytes([pair[0], pair[1]])) + offset;
                if graph.nodes.contains_key(&id) {
                    spec.alloc.insert(id);
                }
            }
        };
        // PoB's Lua code uses 1-based byte offsets; these are the same positions as 0-based
        // slice bounds. From version 5 on, byte 6 holds the node count.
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
            spec.select_decoded_mastery(graph, node, effect);
        }
        Ok(spec)
    }
}

impl PassiveSpec {
    /// A mastery `(node, effect)` pair from a tree link, like PoB's `AllocateMasteryEffects`:
    /// a known effect is selected (if the node is allocated), and an unknown one deallocates
    /// the mastery.
    pub(crate) fn select_decoded_mastery(&mut self, graph: &TreeGraph, node: u32, effect: u32) {
        if graph.mastery_effects.contains_key(&effect) {
            if self.alloc.contains(&node) {
                self.mastery_effects.insert(node, effect);
            }
        } else {
            self.alloc.remove(&node);
        }
    }
}

/// The standard base64 alphabet.
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 encoding with `=` padding.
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

/// Lenient base64 decoding: padding is optional, as in PoB's decoder.
///
/// Returns `None` on a character outside the alphabet.
pub(crate) fn base64_decode(s: &str) -> Option<Vec<u8>> {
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
