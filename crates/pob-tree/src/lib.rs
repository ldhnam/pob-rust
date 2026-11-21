//! Passive tree: layout, graph, allocation, pathing, jewels, URL codec.
//!
//! Implemented so far: [`layout`] (node positions and connections, as upstream's
//! `PassiveTree.lua` computes them).

pub mod layout;

pub use layout::{ConnectorShape, NodeKind, TreeGroup, TreeLayout, TreeNode};
