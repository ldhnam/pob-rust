//! Node positions and connections for drawing the passive tree.
//!
//! This ports the layout parts of Path of Building's passive tree class: the load filters,
//! orbit angles (`CalcOrbitAngles`) and node positions (`ProcessNode`). [`TreeLayout::from_raw`]
//! turns a [`RawTree`] into positioned [`TreeNode`]s, [`TreeGroup`]s and drawn edges.
//! [`TreeLayout::connector`] says whether an edge is drawn as a line or an arc.
//!
//! Nodes sit in *groups*. Each group has a centre, and its nodes sit on circles around it
//! called *orbits*. A node's position comes from its group centre, orbit radius and slot angle.

use std::collections::{BTreeMap, HashMap};

use pob_data::raw::{RawTree, RawTreeNode};

use crate::cluster::Subgraph;

/// Old alternate ascendancies that PoB hides when it loads a tree.
const LEGACY_ALTERNATE_ASCENDANCIES: &[&str] = &["Warden", "Warlock", "Primalist"];

/// What a node is, for drawing and allocation rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeKind {
    Normal,
    Notable,
    Keystone,
    Mastery,
    JewelSocket,
    ClassStart,
    AscendancyStart,
}

/// A positioned node.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeNode {
    pub id: u32,
    pub name: String,
    pub kind: NodeKind,
    /// Position in tree units (the same space as PoB's `node.x`, `node.y`).
    pub x: f64,
    pub y: f64,
    pub group: u32,
    pub orbit: u32,
    pub stats: Vec<String>,
    pub reminder_text: Vec<String>,
    pub flavour_text: Vec<String>,
    pub ascendancy: Option<String>,
    /// Sprite key for the node icon.
    pub icon: Option<String>,
    /// Sprite key for masteries' inactive icon.
    pub inactive_icon: Option<String>,
    /// Sprite keys for an allocated mastery: its icon, and the picture behind it.
    pub active_icon: Option<String>,
    pub active_effect_image: Option<String>,
    pub is_blighted: bool,
    /// Grown by a Putrid Seed, which has its own frame for notables.
    pub is_grown: bool,
    /// For a jewel socket that takes cluster jewels: the largest size (0 small, 1 medium, 2 large).
    pub expansion_size: Option<u32>,
    /// Angle on its orbit (radians, clockwise from straight up), like PoB's `node.angle`.
    pub angle: f64,
    /// Whether PoB shows and uses this node (it's in PoB's `PassiveSpec.nodes`).
    ///
    /// False for proxy nodes, nodes in proxy groups and cluster jewel sub-sockets. Those only
    /// appear inside a socketed cluster jewel. Hidden nodes are positioned but not drawn.
    pub in_spec: bool,
}

/// A node group (a cluster of nodes sharing a centre).
#[derive(Debug, Clone, PartialEq)]
pub struct TreeGroup {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub orbits: Vec<u32>,
    /// Set when the group holds ascendancy nodes (PoB's `group.ascendancyName`).
    pub ascendancy: Option<String>,
    /// Set when the group holds an ascendancy start node (PoB's `group.isAscendancyStart`).
    pub is_ascendancy_start: bool,
    pub is_proxy: bool,
    /// The ring of a cluster jewel, which has other background pictures.
    pub is_cluster: bool,
}

/// How a connection is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConnectorShape {
    Line,
    /// Arc along an orbit: centre, radius, start angle and sweep (radians, clockwise from up).
    Arc {
        cx: f64,
        cy: f64,
        radius: f64,
        start: f64,
        sweep: f64,
    },
}

/// Positioned nodes and the connections between them.
#[derive(Debug, Clone)]
pub struct TreeLayout {
    pub nodes: Vec<TreeNode>,
    /// Index of each node in `nodes`, by node id.
    pub index: HashMap<u32, usize>,
    /// Connections as pairs of indices into `nodes` (each pair once, lower index first).
    pub edges: Vec<(usize, usize)>,
    /// Bounding box of node positions: (min_x, min_y, max_x, max_y).
    pub bounds: (f64, f64, f64, f64),
    /// Groups that contain at least one positioned node, by group id.
    pub groups: BTreeMap<u32, TreeGroup>,
    /// Orbit radii (tree units), by orbit index.
    pub orbit_radii: Vec<f64>,
}

impl TreeLayout {
    /// Computes the layout of a raw tree, applying PoB's load filters.
    ///
    /// Nodes without a group (so without a position) are skipped.
    pub fn from_raw(tree: &RawTree) -> TreeLayout {
        let skills_per_orbit = constant_list(tree, "skillsPerOrbit");
        let orbit_radii = constant_list(tree, "orbitRadii");
        let orbit_angles: Vec<Vec<f64>> =
            skills_per_orbit.iter().map(|&n| calc_orbit_angles(n as usize)).collect();
        // Only trees that have alternate ascendancies contain the old ones to filter out.
        let filter_legacy = !tree.alternate_ascendancies.is_empty();

        let mut nodes = Vec::new();
        for (key, raw) in &tree.nodes {
            if key == "root" || (filter_legacy && is_legacy_alternate(raw)) {
                continue;
            }
            // `let ... else`: bind both values if present, otherwise skip this node.
            let (Some(id), Some(group_id)) = (key.parse::<u32>().ok(), raw.group) else { continue };
            let Some(group) = tree.groups.get(&group_id.to_string()) else { continue };
            let orbit = raw.orbit.unwrap_or(0) as usize;
            let orbit_index = raw.orbit_index.unwrap_or(0) as usize;
            let (Some(angle), Some(&radius)) =
                (orbit_angles.get(orbit).and_then(|a| a.get(orbit_index)), orbit_radii.get(orbit))
            else {
                continue;
            };
            // Angles run clockwise from up, so x uses sin and y uses -cos (screen y points down).
            nodes.push(TreeNode {
                id,
                name: raw.name.clone().unwrap_or_default(),
                kind: node_kind(raw),
                x: group.x + angle.sin() * radius,
                y: group.y - angle.cos() * radius,
                group: group_id,
                orbit: orbit as u32,
                stats: raw.stats.clone(),
                reminder_text: raw.reminder_text.clone(),
                flavour_text: raw.flavour_text.clone(),
                ascendancy: raw.ascendancy_name.clone(),
                icon: raw.icon.clone(),
                inactive_icon: raw.inactive_icon.clone(),
                active_icon: raw.active_icon.clone(),
                active_effect_image: raw.active_effect_image.clone(),
                is_blighted: raw.is_blighted == Some(true),
                is_grown: false,
                expansion_size: raw.expansion_jewel.as_ref().map(|e| e.size),
                angle: *angle,
                in_spec: raw.is_proxy != Some(true)
                    && group.is_proxy != Some(true)
                    && raw.expansion_jewel.as_ref().is_none_or(|e| e.parent.is_none()),
            });
        }
        nodes.sort_by_key(|n| n.id);
        let index: HashMap<u32, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();

        // Collect each connection once, as (lower index, higher index), keeping only those PoB
        // draws.
        let mut edges = Vec::new();
        for n in &nodes {
            let raw = &tree.nodes[&n.id.to_string()];
            for other in raw.out.iter().chain(&raw.in_nodes) {
                let Some(&j) = other.parse::<u32>().ok().and_then(|o| index.get(&o)) else {
                    continue;
                };
                let i = index[&n.id];
                let (a, b) = (i.min(j), i.max(j));
                if a != b
                    && nodes[a].in_spec
                    && nodes[b].in_spec
                    && is_drawn_connection(&nodes[a], &nodes[b])
                {
                    edges.push((a, b));
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();

        let bounds = nodes.iter().fold(
            (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
            |(x0, y0, x1, y1), n| (x0.min(n.x), y0.min(n.y), x1.max(n.x), y1.max(n.y)),
        );
        let mut groups: BTreeMap<u32, TreeGroup> = BTreeMap::new();
        for n in nodes.iter().filter(|n| n.in_spec) {
            let raw = &tree.groups[&n.group.to_string()];
            let g = groups.entry(n.group).or_insert_with(|| TreeGroup {
                id: n.group,
                x: raw.x,
                y: raw.y,
                orbits: raw.orbits.clone(),
                ascendancy: None,
                is_ascendancy_start: false,
                is_proxy: raw.is_proxy == Some(true),
                is_cluster: false,
            });
            // As in PoB: a group takes the ascendancy of its nodes.
            if n.ascendancy.is_some() {
                g.ascendancy = n.ascendancy.clone();
            }
            if n.kind == NodeKind::AscendancyStart {
                g.is_ascendancy_start = true;
            }
        }
        TreeLayout { nodes, index, edges, bounds, groups, orbit_radii }
    }

    /// The layout with the passives of socketed cluster jewels: their nodes, groups and connections.
    /// The sockets in the rings are nodes of the tree that are hidden without a ring; they get
    /// their place in it.
    pub fn with_subgraphs(&self, tree: &RawTree, subgraphs: &[Subgraph]) -> TreeLayout {
        let skills_per_orbit = constant_list(tree, "skillsPerOrbit");
        let mut out = self.clone();
        for sg in subgraphs {
            let mut orbits: Vec<u32> = sg.nodes.iter().map(|n| n.orbit).collect();
            orbits.sort_unstable();
            orbits.dedup();
            let group = TreeGroup {
                // Subgraph ids are above all group ids.
                id: sg.id,
                x: sg.group_x,
                y: sg.group_y,
                orbits,
                ascendancy: None,
                is_ascendancy_start: false,
                is_proxy: false,
                is_cluster: true,
            };
            // What a Putrid Seed grows stays in groups of the tree, without a background.
            if !sg.grown {
                out.groups.insert(sg.id, group);
            }
            for n in &sg.nodes {
                let count = skills_per_orbit.get(n.orbit as usize).copied().unwrap_or(1.0);
                let angles = calc_orbit_angles(count as usize);
                let raw = tree.nodes.get(&n.id.to_string());
                let node = TreeNode {
                    id: n.id,
                    name: n.name.clone(),
                    kind: n.kind,
                    x: n.x,
                    y: n.y,
                    group: raw.and_then(|r| r.group).filter(|_| sg.grown).unwrap_or(sg.id),
                    orbit: n.orbit,
                    stats: n.stats.clone(),
                    reminder_text: Vec::new(),
                    flavour_text: Vec::new(),
                    ascendancy: None,
                    icon: n.icon.clone(),
                    inactive_icon: None,
                    active_icon: None,
                    active_effect_image: None,
                    is_blighted: false,
                    is_grown: sg.grown,
                    expansion_size: raw.and_then(|r| r.expansion_jewel.as_ref()).map(|e| e.size),
                    angle: angles.get(n.orbit_index as usize).copied().unwrap_or(0.0),
                    in_spec: true,
                };
                match out.index.get(&n.id) {
                    Some(&i) => out.nodes[i] = node,
                    None => {
                        out.index.insert(n.id, out.nodes.len());
                        out.nodes.push(node);
                    }
                }
            }
        }
        // `linked` has the socket the jewel is in too.
        for n in subgraphs.iter().flat_map(|sg| &sg.nodes) {
            for other in &n.linked {
                if let (Some(&a), Some(&b)) = (out.index.get(&n.id), out.index.get(other)) {
                    out.edges.push((a.min(b), a.max(b)));
                }
            }
        }
        out.edges.sort_unstable();
        out.edges.dedup();
        out
    }

    /// Shape of the connection between two nodes, like PoB's `BuildConnector`.
    ///
    /// When both nodes are on the same orbit of the same group (and not the centre, orbit 0),
    /// it's an arc along that orbit, going the short way round. Otherwise it's a straight line.
    pub fn connector(&self, a: usize, b: usize) -> ConnectorShape {
        let (na, nb) = (&self.nodes[a], &self.nodes[b]);
        if na.group != nb.group || na.orbit != nb.orbit || na.orbit == 0 {
            return ConnectorShape::Line;
        }
        let (Some(g), Some(&radius)) =
            (self.groups.get(&na.group), self.orbit_radii.get(na.orbit as usize))
        else {
            return ConnectorShape::Line;
        };
        let (mut start, mut end) = (na.angle, nb.angle);
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        let mut sweep = end - start;
        if sweep >= std::f64::consts::PI {
            // Go the short way round.
            start = end;
            sweep = std::f64::consts::TAU - sweep;
        }
        if sweep > std::f64::consts::PI {
            return ConnectorShape::Line;
        }
        ConnectorShape::Arc { cx: g.x, cy: g.y, radius, start, sweep }
    }

    /// Looks up a node by its id.
    pub fn node(&self, id: u32) -> Option<&TreeNode> {
        self.index.get(&id).map(|&i| &self.nodes[i])
    }
}

/// Angles (radians) of the node slots on an orbit, like PoB's `CalcOrbitAngles`.
pub fn calc_orbit_angles(nodes_in_orbit: usize) -> Vec<f64> {
    let degrees: Vec<f64> = match nodes_in_orbit {
        // Every 30 and 45 degrees (from the game's official tree export notes, version 3.17).
        16 => vec![
            0., 30., 45., 60., 90., 120., 135., 150., 180., 210., 225., 240., 270., 300., 315.,
            330.,
        ],
        // Every 10 and 45 degrees.
        40 => vec![
            0., 10., 20., 30., 40., 45., 50., 60., 70., 80., 90., 100., 110., 120., 130., 135.,
            140., 150., 160., 170., 180., 190., 200., 210., 220., 225., 230., 240., 250., 260.,
            270., 280., 290., 300., 310., 315., 320., 330., 340., 350.,
        ],
        // Evenly spaced. PoB's loop includes both ends (0 to n), so there are n + 1 entries.
        n => (0..=n).map(|i| 360.0 * i as f64 / n as f64).collect(),
    };
    degrees.into_iter().map(f64::to_radians).collect()
}

/// Reads a list of numbers from the tree's `constants` (e.g. `orbitRadii`), or an empty list.
fn constant_list(tree: &RawTree, key: &str) -> Vec<f64> {
    tree.constants
        .get(key)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
        .unwrap_or_default()
}

/// Whether the node belongs to one of the old alternate ascendancies that PoB hides (on trees
/// with bloodlines).
pub fn is_legacy_alternate(raw: &RawTreeNode) -> bool {
    raw.ascendancy_name.as_deref().is_some_and(is_legacy_ascendancy)
}

/// Whether an ascendancy (by id) is one of those.
pub fn is_legacy_ascendancy(id: &str) -> bool {
    LEGACY_ALTERNATE_ASCENDANCIES.contains(&id)
}

/// Node kind, checked in PoB's order: class start, ascendancy start, mastery, jewel socket,
/// keystone, notable, normal. The first match wins.
pub fn node_kind(raw: &RawTreeNode) -> NodeKind {
    let yes = |b: Option<bool>| b == Some(true);
    if raw.class_start_index.is_some() {
        NodeKind::ClassStart
    } else if yes(raw.is_ascendancy_start) {
        NodeKind::AscendancyStart
    } else if yes(raw.is_mastery) {
        NodeKind::Mastery
    } else if yes(raw.is_jewel_socket) {
        NodeKind::JewelSocket
    } else if yes(raw.is_keystone) {
        NodeKind::Keystone
    } else if yes(raw.is_notable) {
        NodeKind::Notable
    } else {
        NodeKind::Normal
    }
}

/// Whether PoB draws a connection. It skips connections to masteries and class starts, and
/// connections across the ascendancy boundary.
fn is_drawn_connection(a: &TreeNode, b: &TreeNode) -> bool {
    let hidden = |n: &TreeNode| matches!(n.kind, NodeKind::Mastery | NodeKind::ClassStart);
    !hidden(a) && !hidden(b) && a.ascendancy == b.ascendancy
}
