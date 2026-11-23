//! The passive tree: layout, node graph, allocation, path finding and tree URLs.
//!
//! The *passive tree* is the big web of nodes a character spends skill points on. This crate
//! ports Path of Building's tree code in two parts:
//! - [`layout`]: where each node sits and which connections are drawn ([`TreeLayout`]).
//! - [`spec`]: which nodes are allocated, shortest paths, point counts, masteries and the
//!   official tree URL format ([`TreeGraph`], [`PassiveSpec`]).
//! - [`import`]: other ways to load an allocation (PoE Planner links, saved node lists).
//! - [`stats`]: the mods each node's stat lines give ([`NodeStats`]).
//!
//! Jewel effects on the tree are not ported yet.

pub mod import;
pub mod layout;
pub mod spec;
pub mod stats;

pub use import::{ClassChoice, UnknownClass, poeplanner_tree_version};
pub use layout::{ConnectorShape, NodeKind, TreeGroup, TreeLayout, TreeNode};
pub use spec::{AllocCounts, PassiveSpec, Paths, TreeGraph, UrlError};
pub use stats::{NodeStats, mastery_effect_stats, process_stats, tree_node_stats};
