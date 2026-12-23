//! Cluster jewel subgraphs: the passives a cluster jewel adds to the tree, a port of Path of
//! Building's `BuildClusterJewelGraphs` and `BuildSubgraph`.
//!
//! A *cluster jewel* in a large jewel socket grows a small ring of new nodes: jewel sockets,
//! notables, small passives and (for some) a mastery or a single keystone. Sockets inside the
//! ring can hold smaller cluster jewels, which grow rings of their own.
//!
//! The tree data has a hidden *proxy group* for every cluster socket: its position, and the
//! sub-sockets that the rings use. [`build_subgraphs`] lays out each ring on its proxy group
//! (node ids encode the socket and position, as in PoB), and [`TreeGraph::with_subgraphs`]
//! adds the rings to the allocatable graph. [`PassiveSpec::build_cluster_graphs`] does both and
//! re-allocates saved cluster nodes.
//!
//! A *Putrid Seed* in a large socket grows passives too, but fixed ones: hidden *proxy* nodes of the
//! tree around the socket, four of which allocate the notables the jewel is anointed with.
//!
//! Before its version 2 of these ids, PoB numbered some ring nodes by another position.
//! [`PassiveSpec::convert_cluster_graphs`] loads a build saved that way.
//!
//! Not ported: matching the rings of an imported account.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pob_data::raw::RawTree;
use serde_json::Value;

use crate::NodeKind;
use crate::layout::calc_orbit_angles;
use crate::spec::{GraphNode, PassiveSpec, TreeGraph};
use crate::stats::{NodeStats, process_stats};

/// One cluster jewel base (PoB's `data.clusterJewels.jewels[base]`).
#[derive(Debug, Clone, Default)]
pub struct ClusterJewelDef {
    /// `Small`, `Medium` or `Large`.
    pub size: String,
    /// 0, 1 or 2.
    pub size_index: u32,
    /// Positions in the cluster template (12 for medium and large, 6 for small).
    pub total_indicies: u32,
    pub socket_indicies: Vec<u32>,
    pub notable_indicies: Vec<u32>,
    pub small_indicies: Vec<u32>,
    pub skills: BTreeMap<String, ClusterSkill>,
}

/// What the small passives of a cluster jewel grant.
#[derive(Debug, Clone, Default)]
pub struct ClusterSkill {
    pub name: String,
    pub icon: Option<String>,
    pub stats: Vec<String>,
    /// Clusters with this set get a mastery node in the middle.
    pub mastery_icon: Option<String>,
}

/// PoB's cluster jewel data: the bases, notable sort order and proxy orbit offsets.
#[derive(Debug, Clone, Default)]
pub struct ClusterJewels {
    pub jewels: BTreeMap<String, ClusterJewelDef>,
    /// Notable name → sort key (notables are placed in this order).
    pub notable_sort_order: HashMap<String, f64>,
    /// Proxy node id → size index → orbit offset of the cluster's first position.
    pub orbit_offsets: HashMap<u32, HashMap<u32, u32>>,
    /// Putrid Seed: node id → which of the jewel's added notables it allocates, from 1.
    pub grown_notables: HashMap<u32, usize>,
}

impl ClusterJewels {
    /// Reads `cluster_jewels.json` (as loaded into `GameData::tables`).
    pub fn from_json(v: &Value) -> ClusterJewels {
        let nums = |v: &Value| -> Vec<u32> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_u64())
                .map(|x| x as u32)
                .collect()
        };
        let mut jewels = BTreeMap::new();
        for (base, j) in v["jewels"].as_object().into_iter().flatten() {
            let mut skills = BTreeMap::new();
            for (id, s) in j["skills"].as_object().into_iter().flatten() {
                skills.insert(
                    id.clone(),
                    ClusterSkill {
                        name: s["name"].as_str().unwrap_or_default().to_string(),
                        icon: s["icon"].as_str().map(String::from),
                        stats: s["stats"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect(),
                        mastery_icon: s["masteryIcon"].as_str().map(String::from),
                    },
                );
            }
            jewels.insert(
                base.clone(),
                ClusterJewelDef {
                    size: j["size"].as_str().unwrap_or_default().to_string(),
                    size_index: j["sizeIndex"].as_u64().unwrap_or(0) as u32,
                    total_indicies: j["totalIndicies"].as_u64().unwrap_or(0) as u32,
                    socket_indicies: nums(&j["socketIndicies"]),
                    notable_indicies: nums(&j["notableIndicies"]),
                    small_indicies: nums(&j["smallIndicies"]),
                    skills,
                },
            );
        }
        let notable_sort_order = v["notableSortOrder"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, x)| Some((k.clone(), x.as_f64()?)))
            .collect();
        let mut orbit_offsets = HashMap::new();
        for (proxy, offsets) in v["orbitOffsets"].as_object().into_iter().flatten() {
            let Ok(proxy) = proxy.parse::<u32>() else { continue };
            let map = offsets
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, x)| Some((k.parse().ok()?, x.as_u64()? as u32)))
                .collect();
            orbit_offsets.insert(proxy, map);
        }
        let grown_notables = v["blightcoreNotableIndex"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, n)| Some((id.parse().ok()?, n.as_u64()? as usize)))
            .collect();
        ClusterJewels { jewels, notable_sort_order, orbit_offsets, grown_notables }
    }
}

/// A socketed cluster jewel or Putrid Seed, as the tree needs it (the jewel's `jewelData` fields and base).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClusterJewelData {
    /// The jewel's base name, e.g. "Large Cluster Jewel".
    pub base: String,
    /// A keystone cluster: just this keystone.
    pub keystone: Option<String>,
    pub notables: Vec<String>,
    /// The small passives' skill id.
    pub skill: Option<String>,
    pub socket_count: Option<u32>,
    pub socket_count_override: Option<u32>,
    pub node_count: Option<u32>,
    pub nothingness_count: Option<u32>,
    /// Extra stat lines every small passive gets.
    pub added_mods: Vec<String>,
    /// "Added Small Passive Skills have N% increased Effect".
    pub inc_effect: Option<f64>,
    /// PoB's `clusterJewelValid`: only valid jewels grow a subgraph.
    pub valid: bool,
    /// For a Putrid Seed, the notables it is anointed with, in lower case (PoB's
    /// `blightcoreNotables`); the other fields are for cluster jewels.
    pub grows: Option<Vec<String>>,
}

/// A node of a cluster subgraph.
#[derive(Debug, Clone, PartialEq)]
pub struct SubgraphNode {
    pub id: u32,
    pub kind: NodeKind,
    pub name: String,
    pub stats: Vec<String>,
    pub icon: Option<String>,
    pub orbit: u32,
    pub orbit_index: u32,
    pub x: f64,
    pub y: f64,
    /// Neighbours, in the order PoB links them.
    pub linked: Vec<u32>,
    /// The node's mods (its stat lines, plus the jewel's small passive effect).
    pub mods: NodeStats,
}

/// The nodes one jewel adds: a cluster jewel's ring, or what a Putrid Seed grows.
#[derive(Debug, Clone, PartialEq)]
pub struct Subgraph {
    /// PoB's subgraph id: the base id of a ring's nodes, or the socket for a Putrid Seed.
    pub id: u32,
    /// The socket holding the jewel.
    pub parent_socket: u32,
    /// The nodes linked to the socket: one for a ring.
    pub entrances: Vec<u32>,
    /// Grown by a Putrid Seed. These nodes keep their own groups of the tree.
    pub grown: bool,
    pub group_x: f64,
    pub group_y: f64,
    pub nodes: Vec<SubgraphNode>,
}

/// Converts a position between cluster template sizes, like PoB's `TranslateClusterOrbitIndex`
/// (12↔16 is the 3.17 export change; 6↔16 is used for old nested clusters).
pub fn translate_orbit_index(src: u32, src_n: u32, dest_n: u32) -> u32 {
    const T12_16: [u32; 12] = [0, 1, 3, 4, 5, 7, 8, 9, 11, 12, 13, 15];
    const T16_12: [u32; 16] = [0, 1, 1, 2, 3, 4, 4, 5, 6, 7, 7, 8, 9, 10, 10, 11];
    const T6_16: [u32; 6] = [0, 3, 5, 8, 11, 13];
    const T16_6: [u32; 16] = [0, 0, 0, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 5];
    let table: Option<&[u32]> = match (src_n, dest_n) {
        _ if src_n == dest_n => return src,
        (12, 16) => Some(&T12_16),
        (16, 12) => Some(&T16_12),
        (6, 16) => Some(&T6_16),
        (16, 6) => Some(&T16_6),
        _ => None,
    };
    match table {
        Some(t) => t.get(src as usize).copied().unwrap_or(0),
        None => src * dest_n / src_n,
    }
}

/// PoB's `itemLib.getClusterJewelNotableIndices`: the template positions notables take.
fn notable_indices(
    def: &ClusterJewelDef,
    jewel: &ClusterJewelData,
    notable_count: usize,
) -> Vec<u32> {
    let socket_count = jewel.socket_count_override.or(jewel.socket_count).unwrap_or(0);
    let node_count = jewel
        .node_count
        .unwrap_or(socket_count + notable_count as u32 + jewel.nothingness_count.unwrap_or(0));
    let sockets: BTreeSet<u32> = if def.size == "Large" && socket_count == 1 {
        BTreeSet::from([6])
    } else {
        def.socket_indicies.iter().take(socket_count as usize).copied().collect()
    };
    let mut out = Vec::new();
    for &index in &def.notable_indicies {
        if out.len() == notable_count {
            break;
        }
        let mut index = index;
        if def.size == "Medium" {
            if socket_count == 0 && notable_count == 2 {
                index = match index {
                    6 => 4,
                    10 => 8,
                    i => i,
                };
            } else if node_count == 4 {
                index = match index {
                    10 => 9,
                    2 => 3,
                    i => i,
                };
            }
        }
        if !sockets.contains(&index) {
            out.push(index);
        }
    }
    out.sort_unstable();
    out
}

/// Where a notable of a cluster jewel is, seen from the ring's entrance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotablePosition {
    /// In the half of the ring next to the entrance.
    Front,
    Back,
    /// A small jewel's passives are in a row.
    End,
}

impl ClusterJewels {
    /// The jewel's notables in the order of their places, each with its position (PoB's
    /// `itemLib.getClusterJewelNotablePositions`). None for a keystone, or when a notable isn't
    /// known.
    pub fn notable_positions(&self, jewel: &ClusterJewelData) -> Vec<(String, NotablePosition)> {
        let Some(def) = self.jewels.get(&jewel.base).filter(|_| jewel.keystone.is_none()) else {
            return Vec::new();
        };
        let order = |name: &String| Some((*self.notable_sort_order.get(name)?, name.clone()));
        let Some(mut names) = jewel.notables.iter().map(order).collect::<Option<Vec<_>>>() else {
            return Vec::new();
        };
        names.sort_by(|a, b| a.0.total_cmp(&b.0));
        let places = notable_indices(def, jewel, names.len());
        let quarter = def.total_indicies / 4;
        let position = |place: u32| match def.size.as_str() {
            "Small" => NotablePosition::End,
            _ if place > quarter && place < 3 * quarter => NotablePosition::Back,
            _ => NotablePosition::Front,
        };
        names.into_iter().zip(places).map(|((_, name), place)| (name, position(place))).collect()
    }
}

/// The cluster jewel notables and keystones by name (PoB's `tree.clusterNodeMap`): the tree's
/// notables and keystones without a group, which only cluster jewels place on the tree.
///
/// Of nodes sharing a name (two are called "Evil Eye") the lowest id stays: PoB keeps the last
/// one its walk in hash order meets, which is that one.
pub fn cluster_node_map(tree: &RawTree) -> BTreeMap<String, u32> {
    let mut ids: Vec<(u32, &pob_data::raw::RawTreeNode)> =
        tree.nodes.iter().filter_map(|(k, n)| Some((k.parse().ok()?, n))).collect();
    ids.sort_by_key(|(id, _)| *id);
    let mut map = BTreeMap::new();
    for (id, n) in ids {
        let kind = crate::layout::node_kind(n);
        if n.group.is_none() && matches!(kind, NodeKind::Notable | NodeKind::Keystone) {
            map.entry(n.name.clone().unwrap_or_default()).or_insert(id);
        }
    }
    map
}

/// A notable by its lowercase name (PoB's `tree.notableMap`). Some names appear on several
/// nodes; PoB prefers one in a group (on the tree) and takes the others only when no node has
/// the name yet (cluster jewel notables have no group).
pub fn notable_by_name(tree: &RawTree, name: &str) -> Option<u32> {
    let mut found: Option<(u32, bool)> = None;
    for (key, raw) in &tree.nodes {
        let Ok(id) = key.parse::<u32>() else { continue };
        if crate::layout::node_kind(raw) != NodeKind::Notable
            || raw.ascendancy_name.is_some()
            || raw.name.as_deref().map(str::to_lowercase).as_deref() != Some(name)
        {
            continue;
        }
        let in_group = raw.group.is_some();
        match found {
            None => found = Some((id, in_group)),
            Some((_, false)) if in_group => found = Some((id, true)),
            _ => {}
        }
    }
    found.map(|(id, _)| id)
}

/// A cluster jewel notable or keystone by its name, as in [`cluster_node_map`].
pub fn cluster_passive<'t>(
    tree: &'t RawTree,
    name: &str,
) -> Option<(u32, &'t pob_data::raw::RawTreeNode)> {
    let kinds = [NodeKind::Notable, NodeKind::Keystone];
    let named = tree.nodes.iter().filter(|(_, n)| {
        n.group.is_none()
            && n.name.as_deref() == Some(name)
            && kinds.contains(&crate::layout::node_kind(n))
    });
    named.filter_map(|(id, n)| Some((id.parse().ok()?, n))).min_by_key(|(id, _)| *id)
}

/// What [`build_subgraphs`] reads from the tree data.
struct TreeInfo<'a> {
    tree: &'a RawTree,
    skills_per_orbit: Vec<u32>,
    orbit_radii: Vec<f64>,
    /// Cluster-only notables and keystones (nodes without a group), by name.
    cluster_nodes: HashMap<String, u32>,
}

impl<'a> TreeInfo<'a> {
    fn new(tree: &'a RawTree) -> TreeInfo<'a> {
        let list = |key: &str| -> Vec<f64> {
            tree.constants
                .get(key)
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_f64())
                .collect()
        };
        let cluster_nodes = cluster_node_map(tree).into_iter().collect();
        TreeInfo {
            tree,
            skills_per_orbit: list("skillsPerOrbit").into_iter().map(|x| x as u32).collect(),
            orbit_radii: list("orbitRadii"),
            cluster_nodes,
        }
    }

    fn node(&self, id: u32) -> Option<&'a pob_data::raw::RawTreeNode> {
        self.tree.nodes.get(&id.to_string())
    }

    /// The socket in `group` with this expansion index (PoB's `FindClusterSocket`).
    fn cluster_socket(&self, group: u32, index: u32) -> Option<u32> {
        let group = self.tree.groups.get(&group.to_string())?;
        group.nodes.iter().filter_map(|id| id.parse::<u32>().ok()).find(|&id| {
            self.node(id).and_then(|n| n.expansion_jewel.as_ref()).is_some_and(|e| e.index == index)
        })
    }

    /// The group whose sockets old builds used for a ring smaller than its socket (PoB's
    /// `BuildLegacyProxyGroup`): it went down through the nested groups to that size.
    fn old_proxy_group(&self, group: u32, socket_size: u32, ring_size: u32) -> u32 {
        let (mut group, mut size) = (group, socket_size);
        // PoB stops after four steps, in case the data goes round in circles.
        for _ in 0..4 {
            if ring_size >= size {
                break;
            }
            let socket = self.cluster_socket(group, 1).or_else(|| self.cluster_socket(group, 0));
            let inner = socket.and_then(|id| self.node(id)?.expansion_jewel.as_ref());
            let Some(inner) = inner else { break };
            let proxy = inner.proxy.parse().ok().and_then(|id| self.node(id)?.group);
            let Some(next) = proxy else { break };
            (group, size) = (next, inner.size);
        }
        group
    }

    /// A node's position on its group's orbit (PoB's `ProcessNode`).
    fn position(&self, gx: f64, gy: f64, orbit: u32, index: u32) -> (f64, f64) {
        let count = self.skills_per_orbit.get(orbit as usize).copied().unwrap_or(1) as usize;
        let angle = calc_orbit_angles(count).get(index as usize).copied().unwrap_or(0.0);
        let r = self.orbit_radii.get(orbit as usize).copied().unwrap_or(0.0);
        (gx + angle.sin() * r, gy - angle.cos() * r)
    }
}

/// A node being built, before positions and links.
struct Draft {
    id: u32,
    kind: NodeKind,
    name: String,
    stats: Vec<String>,
    icon: Option<String>,
    orbit: u32,
    orbit_index: u32,
    /// The template position (mastery nodes have none).
    template_index: Option<u32>,
}

/// What decides which sockets grow something: the jewels, and the allocated nodes.
struct Sockets<'a> {
    alloc: &'a BTreeSet<u32>,
    /// Allocations of nodes that don't exist yet: saved ones, and those `game` adds.
    pending: Vec<u32>,
    jewels: &'a BTreeMap<u32, ClusterJewelData>,
    /// Only while a build with old node numbers is loaded.
    old: Option<OldNumbers>,
    /// Only while a character is imported.
    game: Option<&'a GameClusters>,
}

/// The cluster jewel rings of a character, as the game describes them. The game numbers their
/// passives in its own way, so a passive is found by its ring and its place in the ring.
#[derive(Debug, Clone, Default)]
pub struct GameClusters {
    /// By the ring's proxy node, which says where in the tree the ring is.
    rings: BTreeMap<u32, Vec<GameNode>>,
}

#[derive(Debug, Clone)]
struct GameNode {
    orbit_index: u32,
    keystone: bool,
    mastery: bool,
    allocated: bool,
}

impl GameClusters {
    /// Reads `jewel_data` (what each socketed jewel does to the tree) and `hashes_ex` (the
    /// allocated passives of the rings) of a character's `passives`. What doesn't fit is left out.
    pub fn from_json(passives: &serde_json::Value) -> GameClusters {
        // A number, or a number in a text (the keys of a JSON object always are texts).
        let id = |v: &serde_json::Value| match v {
            serde_json::Value::String(text) => text.parse::<u32>().ok(),
            v => v.as_u64()?.try_into().ok(),
        };
        let ids = |v: &serde_json::Value| -> BTreeSet<u32> {
            v.as_array().into_iter().flatten().filter_map(id).collect()
        };
        let allocated = ids(&passives["hashes_ex"]);
        let mut rings = BTreeMap::new();
        for jewel in passives["jewel_data"].as_object().into_iter().flat_map(|o| o.values()) {
            let graph = &jewel["subgraph"];
            for (group, about) in graph["groups"].as_object().into_iter().flatten() {
                let Some(proxy) = id(&about["proxy"]) else { continue };
                let members = ids(&about["nodes"]);
                let nodes = graph["nodes"].as_object().into_iter().flatten();
                let nodes =
                    nodes.filter(|(_, n)| n["group"].as_str() == Some(group)).map(|(k, n)| {
                        let taken = |id| members.contains(&id) && allocated.contains(&id);
                        GameNode {
                            orbit_index: id(&n["orbitIndex"]).unwrap_or(0),
                            keystone: n["isKeystone"] == true,
                            mastery: n["isMastery"] == true,
                            allocated: k.parse().is_ok_and(taken),
                        }
                    });
                rings.entry(proxy).or_insert_with(|| nodes.collect());
            }
        }
        GameClusters { rings }
    }

    /// Whether the character has the passive at this place in a ring (PoB's
    /// `addToAllocatedSubgraphNodes`).
    fn has(&self, proxy: u32, node: &SubgraphNode) -> bool {
        let ring = self.rings.get(&proxy).into_iter().flatten();
        ring.into_iter()
            .find(|n| {
                (node.kind == NodeKind::Keystone && n.keystone)
                    || (n.orbit_index == node.orbit_index && !n.mastery)
            })
            .is_some_and(|n| n.allocated)
    }
}

/// The nodes whose number changed (PoB's `legacyClusterNodeMap` and its reverse).
#[derive(Default)]
struct OldNumbers {
    /// Sockets with any jewel in the saved build.
    filled: BTreeSet<u32>,
    to_new: BTreeMap<u32, u32>,
    to_old: BTreeMap<u32, u32>,
}

impl OldNumbers {
    fn add(&mut self, old: u32, new: u32) {
        self.to_new.insert(old, new);
        self.to_old.insert(new, old);
    }
}

impl Sockets<'_> {
    fn taken(&self, socket: u32) -> bool {
        self.alloc.contains(&socket) || self.pending.contains(&socket)
    }

    /// Marks the passives of a new ring that the imported character has.
    fn add_game_nodes(&mut self, proxy: u32, ring: Option<&Subgraph>) {
        let (Some(game), Some(ring)) = (self.game, ring) else { return };
        for node in &ring.nodes {
            if !self.pending.contains(&node.id) && game.has(proxy, node) {
                self.pending.push(node.id);
            }
        }
    }

    /// The jewel in a socket; in a build with old numbers it can be under the socket's old one
    /// (PoB's `GetSocketedJewel`).
    fn jewel(&self, socket: u32) -> Option<&ClusterJewelData> {
        let old = self.old.as_ref().filter(|old| !old.filled.contains(&socket));
        let saved = old.and_then(|old| old.to_old.get(&socket)).unwrap_or(&socket);
        self.jewels.get(saved)
    }
}

/// Builds the subgraphs of every allocated large socket holding a valid cluster jewel or a Putrid
/// Seed, and of the sockets inside the rings (when allocated, or listed in `pending` saved
/// allocations).
///
/// `jewels` maps a socket node id to its jewel.
pub fn build_subgraphs(
    tree: &RawTree,
    defs: &ClusterJewels,
    alloc: &BTreeSet<u32>,
    pending: &[u32],
    jewels: &BTreeMap<u32, ClusterJewelData>,
) -> Vec<Subgraph> {
    let pending = pending.to_vec();
    build_all(tree, defs, &mut Sockets { alloc, pending, jewels, old: None, game: None })
}

fn build_all(tree: &RawTree, defs: &ClusterJewels, sockets: &mut Sockets<'_>) -> Vec<Subgraph> {
    let info = TreeInfo::new(tree);
    let mut out = Vec::new();
    // The jewels are a map, so this goes by socket id.
    for (&socket, jewel) in sockets.jewels {
        let Some(node) = info.node(socket).filter(|_| sockets.alloc.contains(&socket)) else {
            continue;
        };
        let large =
            node.expansion_jewel.as_ref().is_some_and(|e| e.size == 2 && e.parent.is_none());
        if let Some(notables) = &jewel.grows {
            out.extend(grow_putrid_seed(&info, defs, socket, notables));
        } else if large && jewel.valid {
            build_one(&info, defs, socket, jewel, 0x10000, sockets, &mut out);
        }
    }
    out
}

/// The passives a Putrid Seed grows around its socket (PoB's `BuildBlightcoreSubgraph`). They are
/// nodes of the tree data that share a `proxyKey`; `None` for a socket that has none.
fn grow_putrid_seed(
    info: &TreeInfo<'_>,
    defs: &ClusterJewels,
    socket: u32,
    notables: &[String],
) -> Option<Subgraph> {
    let links = |id: u32| {
        let raw = info.node(id);
        let ids = raw.into_iter().flat_map(|n| n.out.iter().chain(&n.in_nodes));
        ids.filter_map(|o| o.parse::<u32>().ok())
    };
    let key =
        |id: u32| info.node(id)?.proxy_key.as_deref().filter(|key| key.starts_with("Blightcore"));
    let own = links(socket).find_map(key)?;
    let mut ids: Vec<u32> = info.tree.nodes.keys().filter_map(|id| id.parse().ok()).collect();
    ids.retain(|id| key(*id) == Some(own));
    ids.sort_unstable();
    let mut nodes = Vec::new();
    for &id in &ids {
        let raw = info.node(id)?;
        // A node without an anointed notable stays a "Mycelial Growth".
        let anointed = defs.grown_notables.get(&id).and_then(|n| notables.get(n.checked_sub(1)?));
        let notable = anointed.and_then(|name| notable_by_name(info.tree, name));
        let notable = notable.and_then(|id| info.node(id));
        let name = notable.unwrap_or(raw).name.clone().unwrap_or_default();
        let stats =
            if notable.is_some() { vec![format!("Allocates {name}")] } else { raw.stats.clone() };
        let mods = process_stats(id, &stats, None);
        let group = info.tree.groups.get(&raw.group?.to_string())?;
        let (orbit, orbit_index) = (raw.orbit.unwrap_or(0), raw.orbit_index.unwrap_or(0));
        let (x, y) = info.position(group.x, group.y, orbit, orbit_index);
        let mut linked: Vec<u32> =
            links(id).filter(|other| *other == socket || ids.contains(other)).collect();
        linked.sort_unstable();
        linked.dedup();
        nodes.push(SubgraphNode {
            id,
            kind: crate::layout::node_kind(raw),
            name,
            stats: mods.lines.clone(),
            icon: notable.unwrap_or(raw).icon.clone(),
            orbit,
            orbit_index,
            x,
            y,
            linked,
            mods,
        });
    }
    let entrances = nodes.iter().filter(|n| n.linked.contains(&socket)).map(|n| n.id).collect();
    let raw = info.node(socket)?;
    let group = info.tree.groups.get(&raw.group?.to_string())?;
    let (group_x, group_y) =
        info.position(group.x, group.y, raw.orbit.unwrap_or(0), raw.orbit_index.unwrap_or(0));
    Some(Subgraph {
        id: socket,
        parent_socket: socket,
        entrances,
        grown: true,
        group_x,
        group_y,
        nodes,
    })
}

fn build_one(
    info: &TreeInfo<'_>,
    defs: &ClusterJewels,
    parent_socket: u32,
    jewel: &ClusterJewelData,
    base_id: u32,
    sockets: &mut Sockets<'_>,
    out: &mut Vec<Subgraph>,
) {
    let Some(def) = defs.jewels.get(&jewel.base) else { return };
    let Some(ej) = info.node(parent_socket).and_then(|n| n.expansion_jewel.as_ref()) else {
        return;
    };
    // Node ids: bits 0-3 position, 4-5 size, 6-8 large socket index, 9-10 medium socket
    // index, and bit 16 set so they never clash with tree node ids.
    let mut id = base_id;
    if ej.size == 2 {
        id += ej.index << 6;
    } else if ej.size == 1 {
        id += ej.index << 9;
    }
    let node_id = id + (def.size_index << 4);
    let Ok(proxy_id) = ej.proxy.parse::<u32>() else { return };
    let Some(proxy) = info.node(proxy_id) else { return };
    let Some(proxy_group) = proxy.group else { return };
    let Some(group) = info.tree.groups.get(&proxy_group.to_string()) else { return };
    let (gx, gy) = (group.x, group.y);

    let mut drafts: Vec<Draft> = Vec::new();
    let finish = |drafts: Vec<Draft>,
                  entrance: u32,
                  index_order: Vec<u32>,
                  close_loop: bool,
                  out: &mut Vec<Subgraph>| {
        let mut nodes: Vec<SubgraphNode> = drafts
            .into_iter()
            .map(|d| {
                let (x, y) = info.position(gx, gy, d.orbit, d.orbit_index);
                let keystone = (d.kind == NodeKind::Keystone).then_some(d.name.as_str());
                let mut mods = process_stats(d.id, &d.stats, keystone);
                if let Some(effect) = jewel.inc_effect
                    && d.kind == NodeKind::Normal
                {
                    mods.mods.push(pob_mods::Mod::new(
                        "PassiveSkillEffect",
                        pob_types::ModType::Inc,
                        pob_mods::ModValue::Number(effect),
                    ));
                }
                SubgraphNode {
                    id: d.id,
                    kind: d.kind,
                    name: d.name,
                    stats: mods.lines.clone(),
                    icon: d.icon,
                    orbit: d.orbit,
                    orbit_index: d.orbit_index,
                    x,
                    y,
                    linked: Vec::new(),
                    mods,
                }
            })
            .collect();
        let link = |nodes: &mut Vec<SubgraphNode>, a: u32, b: u32| {
            if let Some(n) = nodes.iter_mut().find(|n| n.id == a) {
                n.linked.push(b);
            }
            if let Some(n) = nodes.iter_mut().find(|n| n.id == b) {
                n.linked.push(a);
            }
        };
        // Neighbouring template positions are linked, and medium and large rings are closed.
        for pair in index_order.windows(2) {
            link(&mut nodes, pair[1], pair[0]);
        }
        if close_loop && index_order.len() > 1 {
            let (first, last) = (index_order[0], index_order[index_order.len() - 1]);
            link(&mut nodes, first, last);
        }
        if let Some(n) = nodes.iter_mut().find(|n| n.id == entrance) {
            n.linked.push(parent_socket);
        }
        out.push(Subgraph {
            id: node_id,
            parent_socket,
            entrances: vec![entrance],
            grown: false,
            group_x: gx,
            group_y: gy,
            nodes,
        });
    };

    if let Some(name) = &jewel.keystone {
        // A keystone cluster is a single keystone node.
        let Some(&kid) = info.cluster_nodes.get(name) else { return };
        let k = info.node(kid).expect("cluster node exists");
        drafts.push(Draft {
            id: node_id,
            kind: NodeKind::Keystone,
            name: k.name.clone().unwrap_or_default(),
            stats: k.stats.clone(),
            icon: k.icon.clone(),
            orbit: 0,
            orbit_index: 1,
            template_index: None,
        });
        finish(drafts, node_id, Vec::new(), false, out);
        sockets.add_game_nodes(proxy_id, out.last());
        return;
    }

    let node_orbit = def.size_index + 1;
    let mut notables: Vec<(f64, u32)> = Vec::new();
    for name in &jewel.notables {
        // Old trees may lack a notable: then PoB skips the whole subgraph.
        let Some(&nid) = info.cluster_nodes.get(name) else { return };
        let dn = info.node(nid).and_then(|n| n.name.clone()).unwrap_or_default();
        let Some(&order) = defs.notable_sort_order.get(&dn) else { return };
        notables.push((order, nid));
    }
    notables.sort_by(|a, b| a.0.total_cmp(&b.0));
    let nothing = ClusterSkill {
        name: "Nothingness".into(),
        icon: Some("Art/2DArt/SkillIcons/passives/MasteryBlank.png".into()),
        ..ClusterSkill::default()
    };
    let skill = jewel.skill.as_ref().and_then(|s| def.skills.get(s)).unwrap_or(&nothing);
    let socket_count = jewel.socket_count_override.or(jewel.socket_count).unwrap_or(0);
    let notable_count = notables.len() as u32;
    let node_count = jewel
        .node_count
        .unwrap_or(socket_count + notable_count + jewel.nothingness_count.unwrap_or(0));
    let small_count = node_count.saturating_sub(socket_count + notable_count);
    if let Some(icon) = &skill.mastery_icon {
        drafts.push(Draft {
            id: node_id + 12,
            kind: NodeKind::Mastery,
            name: "Nothingness".into(),
            stats: Vec::new(),
            icon: Some(icon.clone()),
            orbit: 0,
            orbit_index: 0,
            template_index: None,
        });
    }
    let mut used: BTreeMap<u32, usize> = BTreeMap::new(); // template index → draft index
    // The sockets with their expansion index.
    let mut sub_sockets: Vec<(u32, u32)> = Vec::new();
    let mut make_socket = |drafts: &mut Vec<Draft>,
                           used: &mut BTreeMap<u32, usize>,
                           index: u32,
                           jewel_index: u32|
     -> bool {
        let Some(sid) = info.cluster_socket(proxy_group, jewel_index) else { return false };
        let s = info.node(sid).expect("socket exists");
        used.insert(index, drafts.len());
        drafts.push(Draft {
            id: sid,
            kind: NodeKind::JewelSocket,
            name: s.name.clone().unwrap_or_default(),
            stats: Vec::new(),
            icon: s.icon.clone(),
            orbit: node_orbit,
            orbit_index: index,
            template_index: Some(index),
        });
        sub_sockets.push((sid, jewel_index));
        true
    };
    if def.size == "Large" && socket_count == 1 {
        // Large clusters always put a single socket at position 6.
        if !make_socket(&mut drafts, &mut used, 6, 1) {
            return;
        }
    } else {
        let jewel_order = [0, 2, 1];
        for i in 0..socket_count as usize {
            let (Some(&index), Some(&ji)) = (def.socket_indicies.get(i), jewel_order.get(i)) else {
                return;
            };
            if !make_socket(&mut drafts, &mut used, index, ji) {
                return;
            }
        }
    }
    let notable_positions = notable_indices(def, jewel, notables.len());
    for (i, (_, nid)) in notables.iter().enumerate() {
        let Some(&index) = notable_positions.get(i) else { break };
        let n = info.node(*nid).expect("notable exists");
        used.insert(index, drafts.len());
        drafts.push(Draft {
            id: node_id + index,
            kind: NodeKind::Notable,
            name: n.name.clone().unwrap_or_default(),
            stats: n.stats.clone(),
            icon: n.icon.clone(),
            orbit: node_orbit,
            orbit_index: index,
            template_index: Some(index),
        });
    }
    let mut small_positions = Vec::new();
    for &index in &def.small_indicies {
        if small_positions.len() as u32 == small_count {
            break;
        }
        let mut index = index;
        if def.size == "Medium" {
            if node_count == 5 && index == 4 {
                index = 3;
            } else if node_count == 4 {
                index = match index {
                    8 => 9,
                    4 => 3,
                    i => i,
                };
            }
        }
        if !used.contains_key(&index) {
            small_positions.push(index);
        }
    }
    for &index in small_positions.iter().take(small_count as usize) {
        used.insert(index, drafts.len());
        let mut stats = skill.stats.clone();
        stats.extend(jewel.added_mods.iter().cloned());
        drafts.push(Draft {
            id: node_id + index,
            kind: NodeKind::Normal,
            name: skill.name.clone(),
            stats,
            icon: skill.icon.clone(),
            orbit: node_orbit,
            orbit_index: index,
            template_index: Some(index),
        });
    }
    // Old builds have the sockets of a smaller ring under other ids.
    if let Some(old) = &mut sockets.old {
        let group = info.old_proxy_group(proxy_group, ej.size, def.size_index);
        for (new, index) in &sub_sockets {
            if let Some(id) = info.cluster_socket(group, *index) {
                old.add(id, *new);
            }
        }
    }
    let Some(&entrance_draft) = used.get(&0) else { return };
    let entrance = drafts[entrance_draft].id;
    // From cluster template positions to the tree's orbit positions.
    let skills_per_orbit =
        info.skills_per_orbit.get(def.size_index as usize + 1).copied().unwrap_or(16);
    let start = defs
        .orbit_offsets
        .get(&proxy_id)
        .and_then(|m| m.get(&def.size_index))
        .copied()
        .unwrap_or(0);
    for d in drafts.iter_mut() {
        if let Some(t) = d.template_index {
            d.orbit_index = translate_orbit_index(
                (t + start) % def.total_indicies,
                def.total_indicies,
                skills_per_orbit,
            );
        }
    }
    if let Some(old) = &mut sockets.old {
        // PoB used to turn the ring by the proxy node's own position.
        let slots = info.skills_per_orbit.get(proxy.orbit.unwrap_or(0) as usize).copied();
        let slots = slots.unwrap_or(1);
        let total = def.total_indicies;
        let turn = translate_orbit_index(proxy.orbit_index.unwrap_or(0), slots, total);
        let mut old_ids = BTreeMap::new();
        let mut new_ids = BTreeMap::new();
        for (template, draft) in &used {
            let draft = &drafts[*draft];
            old_ids
                .insert(translate_orbit_index((template + turn) % total, total, slots), draft.id);
            let place = translate_orbit_index(draft.orbit_index, skills_per_orbit, total);
            new_ids.insert(translate_orbit_index(place, total, slots), draft.id);
        }
        for (place, id) in old_ids {
            if let Some(new) = new_ids.get(&place).filter(|new| **new != id) {
                old.add(id, *new);
            }
        }
    }
    let order: Vec<u32> =
        (0..def.total_indicies).filter_map(|i| used.get(&i).map(|&d| drafts[d].id)).collect();
    finish(drafts, entrance, order, def.size != "Small", out);
    let this = out.len() - 1;
    sockets.add_game_nodes(proxy_id, out.last());

    // Smaller jewels in this ring's sockets. Linking a child's entrance also adds it to this
    // ring's socket node, as PoB's `linkNodes` does.
    for (sid, _) in sub_sockets {
        // Cloned, as building the ring changes `sockets`.
        let jewel = sockets.jewel(sid).filter(|j| j.valid && sockets.taken(sid)).cloned();
        let Some(jewel) = jewel else { continue };
        let before = out.len();
        build_one(info, defs, sid, &jewel, id, sockets, out);
        if out.len() > before {
            let child_entrance = out[before].entrances[0];
            if let Some(n) = out[this].nodes.iter_mut().find(|n| n.id == sid) {
                n.linked.push(child_entrance);
            }
        }
    }
}

impl TreeGraph {
    /// The graph with cluster subgraphs added: their nodes, links within each ring, and each
    /// entrance linked to its socket.
    pub fn with_subgraphs(&self, subgraphs: &[Subgraph]) -> TreeGraph {
        let mut graph = self.clone();
        for sg in subgraphs {
            for n in &sg.nodes {
                graph.nodes.insert(
                    n.id,
                    GraphNode {
                        id: n.id,
                        name: n.name.clone(),
                        kind: n.kind,
                        ascendancy: None,
                        is_multiple_choice_option: false,
                        linked: n.linked.clone(),
                        mastery_options: Vec::new(),
                    },
                );
            }
        }
        for sg in subgraphs {
            let Some(socket) = graph.nodes.get_mut(&sg.parent_socket) else { continue };
            for entrance in &sg.entrances {
                if !socket.linked.contains(entrance) {
                    socket.linked.push(*entrance);
                }
            }
        }
        graph
    }
}

impl PassiveSpec {
    /// Rebuilds cluster jewel subgraphs, like PoB's `BuildClusterJewelGraphs`.
    ///
    /// Cluster nodes allocated now, and saved ones in [`PassiveSpec::subgraph_nodes`], are
    /// allocated again if their subgraph still exists; the rest are dropped. Returns the graph
    /// with the subgraphs added (use it for this spec from now on) and the subgraphs.
    pub fn build_cluster_graphs(
        &mut self,
        base: &TreeGraph,
        tree: &RawTree,
        defs: &ClusterJewels,
        jewels: &BTreeMap<u32, ClusterJewelData>,
    ) -> (TreeGraph, Vec<Subgraph>) {
        self.rebuild(base, tree, defs, jewels, None, None)
    }

    /// [`Self::build_cluster_graphs`] for an imported character: also allocates the passives it
    /// has in the rings.
    pub fn import_cluster_graphs(
        &mut self,
        base: &TreeGraph,
        tree: &RawTree,
        defs: &ClusterJewels,
        jewels: &BTreeMap<u32, ClusterJewelData>,
        game: &GameClusters,
    ) -> (TreeGraph, Vec<Subgraph>) {
        self.rebuild(base, tree, defs, jewels, None, Some(game))
    }

    /// [`Self::build_cluster_graphs`] for a build saved with old node numbers (before
    /// `clusterHashFormatVersion` 2): allocated nodes and jewels in the rings move to their new
    /// numbers. `items` has the item id of the jewel in each socket.
    pub fn convert_cluster_graphs(
        &mut self,
        base: &TreeGraph,
        tree: &RawTree,
        defs: &ClusterJewels,
        jewels: &BTreeMap<u32, ClusterJewelData>,
        items: &mut BTreeMap<u32, u32>,
    ) -> (TreeGraph, Vec<Subgraph>) {
        self.rebuild(base, tree, defs, jewels, Some(items), None)
    }

    fn rebuild(
        &mut self,
        base: &TreeGraph,
        tree: &RawTree,
        defs: &ClusterJewels,
        jewels: &BTreeMap<u32, ClusterJewelData>,
        old_items: Option<&mut BTreeMap<u32, u32>>,
        game: Option<&GameClusters>,
    ) -> (TreeGraph, Vec<Subgraph>) {
        // Allocated nodes that aren't base tree nodes belong to old subgraphs.
        let old: Vec<u32> =
            self.alloc.iter().copied().filter(|id| !base.nodes.contains_key(id)).collect();
        for id in old {
            self.alloc.remove(&id);
            if !self.subgraph_nodes.contains(&id) {
                self.subgraph_nodes.push(id);
            }
        }
        let mut sockets = Sockets {
            alloc: &self.alloc,
            pending: std::mem::take(&mut self.subgraph_nodes),
            jewels,
            game,
            old: old_items.as_ref().map(|items| OldNumbers {
                filled: items.keys().copied().collect(),
                ..OldNumbers::default()
            }),
        };
        let subgraphs = build_all(tree, defs, &mut sockets);
        let (numbers, pending) = (sockets.old, sockets.pending);
        self.subgraph_nodes = pending;
        let graph = base.with_subgraphs(&subgraphs);
        if let (Some(items), Some(numbers)) = (old_items, numbers) {
            self.renumber(&graph, &numbers.to_new, items);
        }
        for id in std::mem::take(&mut self.subgraph_nodes) {
            if graph.nodes.contains_key(&id) {
                self.alloc.insert(id);
            }
        }
        self.refresh(&graph);
        (graph, subgraphs)
    }

    /// Moves allocated nodes and jewels to their new numbers (PoB's `ApplyLegacyClusterNodeRemap`).
    fn renumber(
        &mut self,
        graph: &TreeGraph,
        to_new: &BTreeMap<u32, u32>,
        items: &mut BTreeMap<u32, u32>,
    ) {
        let new = |id: u32| {
            to_new.get(&id).copied().filter(|new| graph.nodes.contains_key(new)).unwrap_or(id)
        };
        for id in &mut self.subgraph_nodes {
            *id = new(*id);
        }
        // An old socket id can be a node of the tree itself, which isn't kept aside.
        for (&old, &id) in to_new {
            if old != id && graph.nodes.contains_key(&id) && self.alloc.remove(&old) {
                self.subgraph_nodes.push(id);
            }
        }
        *items = std::mem::take(items).into_iter().map(|(id, item)| (new(id), item)).collect();
        let jewels = std::mem::take(&mut self.jewels);
        self.jewels = jewels.into_iter().map(|(id, jewel)| (new(id), jewel)).collect();
    }
}
