//! Passive tree: layout, graph, allocation, pathing, jewels, URL codec.
//!
//! Implemented so far: [`layout`] (node positions and connections, as upstream's
//! `PassiveTree.lua` computes them) and [`spec`] (allocation, paths, tree URLs, as upstream's
//! `PassiveSpec.lua`).

pub mod layout;
pub mod spec;

pub use layout::{ConnectorShape, NodeKind, TreeGroup, TreeLayout, TreeNode};
pub use spec::{PassiveSpec, Paths, TreeGraph, UrlError};
