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
//! Not ported: PoB's migration of cluster node ids saved by old versions, account import
//! matching, and Putrid Seed (Blightcore) subgraphs.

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
        ClusterJewels { jewels, notable_sort_order, orbit_offsets }
    }
}

/// A socketed cluster jewel, as the tree needs it (the jewel's `jewelData` fields and base).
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

/// The ring of nodes one cluster jewel adds.
#[derive(Debug, Clone, PartialEq)]
pub struct Subgraph {
    /// PoB's subgraph id (the base id of its nodes).
    pub id: u32,
    /// The socket holding the jewel.
    pub parent_socket: u32,
    /// The node linked to the socket.
    pub entrance: u32,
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

/// Builds the subgraphs of every allocated large socket holding a valid cluster jewel, and of
/// the sockets inside them (when allocated, or listed in `pending` saved allocations).
///
/// `jewels` maps a socket node id to its jewel.
pub fn build_subgraphs(
    tree: &RawTree,
    defs: &ClusterJewels,
    alloc: &BTreeSet<u32>,
    pending: &[u32],
    jewels: &BTreeMap<u32, ClusterJewelData>,
) -> Vec<Subgraph> {
    let info = TreeInfo::new(tree);
    let mut out = Vec::new();
    let mut sockets: Vec<u32> = jewels.keys().copied().collect();
    sockets.sort_unstable();
    for socket in sockets {
        let Some(node) = info.node(socket) else { continue };
        let Some(ej) = &node.expansion_jewel else { continue };
        let Some(jewel) = jewels.get(&socket) else { continue };
        if ej.size == 2 && ej.parent.is_none() && alloc.contains(&socket) && jewel.valid {
            build_one(&info, defs, socket, jewel, 0x10000, alloc, pending, jewels, &mut out);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build_one(
    info: &TreeInfo<'_>,
    defs: &ClusterJewels,
    parent_socket: u32,
    jewel: &ClusterJewelData,
    base_id: u32,
    alloc: &BTreeSet<u32>,
    pending: &[u32],
    jewels: &BTreeMap<u32, ClusterJewelData>,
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
            entrance,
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
    let mut sub_sockets: Vec<u32> = Vec::new();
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
        sub_sockets.push(sid);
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
    let order: Vec<u32> =
        (0..def.total_indicies).filter_map(|i| used.get(&i).map(|&d| drafts[d].id)).collect();
    finish(drafts, entrance, order, def.size != "Small", out);
    let this = out.len() - 1;

    // Smaller jewels in this ring's sockets. Linking a child's entrance also adds it to this
    // ring's socket node, as PoB's `linkNodes` does.
    for sid in sub_sockets {
        let (Some(j), true) = (jewels.get(&sid), alloc.contains(&sid) || pending.contains(&sid))
        else {
            continue;
        };
        if j.valid {
            let before = out.len();
            build_one(info, defs, sid, j, id, alloc, pending, jewels, out);
            if out.len() > before {
                let child_entrance = out[before].entrance;
                if let Some(n) = out[this].nodes.iter_mut().find(|n| n.id == sid) {
                    n.linked.push(child_entrance);
                }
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
            if let Some(socket) = graph.nodes.get_mut(&sg.parent_socket)
                && !socket.linked.contains(&sg.entrance)
            {
                socket.linked.push(sg.entrance);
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
        // Allocated nodes that aren't base tree nodes belong to old subgraphs.
        let old: Vec<u32> =
            self.alloc.iter().copied().filter(|id| !base.nodes.contains_key(id)).collect();
        for id in old {
            self.alloc.remove(&id);
            if !self.subgraph_nodes.contains(&id) {
                self.subgraph_nodes.push(id);
            }
        }
        let subgraphs = build_subgraphs(tree, defs, &self.alloc, &self.subgraph_nodes, jewels);
        let graph = base.with_subgraphs(&subgraphs);
        for id in std::mem::take(&mut self.subgraph_nodes) {
            if graph.nodes.contains_key(&id) {
                self.alloc.insert(id);
            }
        }
        self.refresh(&graph);
        (graph, subgraphs)
    }
}
