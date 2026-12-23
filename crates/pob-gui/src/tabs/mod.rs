//! The main-area tabs, one module per tab.
//!
//! Each tab module exposes a `ui` function that `app.rs` calls every frame while that tab is
//! selected. `tree_art` loads the passive tree's images for the Tree tab.

#[cfg(not(target_arch = "wasm32"))]
pub mod account_import;
pub mod buy_similar;
pub mod calcs;
pub mod compare_tab;
pub mod config;
pub mod import_export;
mod item_added;
mod item_browser;
mod item_choices;
mod item_corrupt;
mod item_craft;
mod item_enchant;
mod item_implicit;
mod item_sorting;
pub mod items;
pub mod notes;
pub mod party;
pub mod sets;
pub mod skills;
pub mod tree;
mod tree_art;
pub mod tree_jewels;
mod tree_mastery;
pub mod tree_timeless;
