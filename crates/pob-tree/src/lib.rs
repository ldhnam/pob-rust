//! The passive tree: layout, node graph, allocation, path finding and tree URLs.
//!
//! The *passive tree* is the big web of nodes a character spends skill points on. This crate
//! ports Path of Building's tree code in two parts:
//! - [`layout`]: where each node sits and which connections are drawn ([`TreeLayout`]).
//! - [`spec`]: which nodes are allocated, shortest paths, point counts, masteries and the
//!   official tree URL format ([`TreeGraph`], [`PassiveSpec`]).
//! - [`import`]: other ways to load an allocation (PoE Planner links, saved node lists).
//! - [`stats`]: the mods each node's stat lines give ([`NodeStats`]).
//! - [`radius`]: the nodes inside each jewel radius of every socket and keystone.
//! - [`cluster`]: the passives cluster jewels add (subgraphs).
//! - [`timeless`]: the passives timeless jewels conquer.
//!
//! Jewels that change allocation (Intuitive Leap, Thread of Hope, Impossible Escape, Split
//! Personality) are part of [`spec`].

pub mod cluster;
pub mod import;
pub mod layout;
pub mod radius;
pub mod spec;
pub mod stats;
pub mod timeless;

pub use cluster::{
    ClusterJewelData, ClusterJewels, GameClusters, NotablePosition, Subgraph, SubgraphNode,
    build_subgraphs, cluster_node_map, cluster_passive, notable_by_name,
};
pub use import::{ClassChoice, UnknownClass, poeplanner_tree_version};
pub use layout::{ConnectorShape, NodeKind, TreeGroup, TreeLayout, TreeNode};
pub use radius::{JEWEL_RADII, JewelRadius, OLD_JEWEL_RADII, RadiusSets, radii_of};
pub use spec::{AllocCounts, PassiveSpec, Paths, RadiusJewel, TreeGraph, UrlError};
pub use stats::{NodeStats, NodeStatsTable, mastery_effect_stats, process_stats, tree_node_stats};
