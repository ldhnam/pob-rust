//! Node positions and connections for drawing the tree (port of the layout parts of upstream
//! `Classes/PassiveTree.lua`: load filters, `CalcOrbitAngles`, `ProcessNode`).

use std::collections::HashMap;

use pob_data::raw::{RawTree, RawTreeNode};

/// Legacy alternate ascendancies upstream hides at load (PassiveTree.lua).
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
    /// Position in tree units (same space as upstream's `node.x`, `node.y`).
    pub x: f64,
    pub y: f64,
    pub group: u32,
    pub orbit: u32,
    pub stats: Vec<String>,
    pub reminder_text: Vec<String>,
    pub ascendancy: Option<String>,
    /// Sprite key for the node icon.
    pub icon: Option<String>,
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
}

impl TreeLayout {
    /// Computes the layout of a raw tree, applying upstream's load filters. Nodes without a group
    /// (no position) are skipped.
    pub fn from_raw(tree: &RawTree) -> TreeLayout {
        let skills_per_orbit = constant_list(tree, "skillsPerOrbit");
        let orbit_radii = constant_list(tree, "orbitRadii");
        let orbit_angles: Vec<Vec<f64>> =
            skills_per_orbit.iter().map(|&n| calc_orbit_angles(n as usize)).collect();
        let filter_legacy = !tree.alternate_ascendancies.is_empty();

        let mut nodes = Vec::new();
        for (key, raw) in &tree.nodes {
            if key == "root" || (filter_legacy && is_legacy_alternate(raw)) {
                continue;
            }
            let (Some(id), Some(group_id)) = (key.parse::<u32>().ok(), raw.group) else { continue };
            let Some(group) = tree.groups.get(&group_id.to_string()) else { continue };
            let orbit = raw.orbit.unwrap_or(0) as usize;
            let orbit_index = raw.orbit_index.unwrap_or(0) as usize;
            let (Some(angle), Some(&radius)) =
                (orbit_angles.get(orbit).and_then(|a| a.get(orbit_index)), orbit_radii.get(orbit))
            else {
                continue;
            };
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
                ascendancy: raw.ascendancy_name.clone(),
                icon: raw.icon.clone(),
            });
        }
        nodes.sort_by_key(|n| n.id);
        let index: HashMap<u32, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();

        let mut edges = Vec::new();
        for n in &nodes {
            let raw = &tree.nodes[&n.id.to_string()];
            for other in raw.out.iter().chain(&raw.in_nodes) {
                let Some(&j) = other.parse::<u32>().ok().and_then(|o| index.get(&o)) else {
                    continue;
                };
                let i = index[&n.id];
                let (a, b) = (i.min(j), i.max(j));
                if a != b && is_drawn_connection(&nodes[a], &nodes[b]) {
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
        TreeLayout { nodes, index, edges, bounds }
    }

    pub fn node(&self, id: u32) -> Option<&TreeNode> {
        self.index.get(&id).map(|&i| &self.nodes[i])
    }
}

/// Upstream `PassiveTreeClass:CalcOrbitAngles`: angles (radians) of node slots on an orbit.
pub fn calc_orbit_angles(nodes_in_orbit: usize) -> Vec<f64> {
    let degrees: Vec<f64> = match nodes_in_orbit {
        // Every 30 and 45 degrees (GGG skilltree-export README, 3.17).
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
        // Uniformly spaced; upstream loops `for i = 0, n` (inclusive), so there are n + 1 entries.
        n => (0..=n).map(|i| 360.0 * i as f64 / n as f64).collect(),
    };
    degrees.into_iter().map(f64::to_radians).collect()
}

fn constant_list(tree: &RawTree, key: &str) -> Vec<f64> {
    tree.constants
        .get(key)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
        .unwrap_or_default()
}

fn is_legacy_alternate(raw: &RawTreeNode) -> bool {
    raw.ascendancy_name.as_deref().is_some_and(|a| LEGACY_ALTERNATE_ASCENDANCIES.contains(&a))
}

fn node_kind(raw: &RawTreeNode) -> NodeKind {
    let yes = |b: Option<bool>| b == Some(true);
    if raw.class_start_index.is_some() {
        NodeKind::ClassStart
    } else if yes(raw.is_ascendancy_start) {
        NodeKind::AscendancyStart
    } else if yes(raw.is_keystone) {
        NodeKind::Keystone
    } else if yes(raw.is_mastery) {
        NodeKind::Mastery
    } else if yes(raw.is_jewel_socket) {
        NodeKind::JewelSocket
    } else if yes(raw.is_notable) {
        NodeKind::Notable
    } else {
        NodeKind::Normal
    }
}

/// Connections upstream doesn't draw: to masteries, to class starts, and across the
/// ascendancy boundary.
fn is_drawn_connection(a: &TreeNode, b: &TreeNode) -> bool {
    let hidden = |n: &TreeNode| matches!(n.kind, NodeKind::Mastery | NodeKind::ClassStart);
    !hidden(a) && !hidden(b) && a.ascendancy == b.ascendancy
}
