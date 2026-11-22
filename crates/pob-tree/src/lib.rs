//! The passive tree: layout, node graph, allocation, path finding and tree URLs.
//!
//! The *passive tree* is the big web of nodes a character spends skill points on. This crate
//! ports Path of Building's tree code in two parts:
//! - [`layout`]: where each node sits and which connections are drawn ([`TreeLayout`]).
//! - [`spec`]: which nodes are allocated, shortest paths, point counts and the official tree
//!   URL format ([`TreeGraph`], [`PassiveSpec`]).
//!
//! Jewel effects on the tree are not ported yet.

pub mod layout;
pub mod spec;

pub use layout::{ConnectorShape, NodeKind, TreeGroup, TreeLayout, TreeNode};
pub use spec::{PassiveSpec, Paths, TreeGraph, UrlError};
