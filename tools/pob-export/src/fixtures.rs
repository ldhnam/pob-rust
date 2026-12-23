//! The test fixtures: what PoB does with builds, items and mod lines, recorded for our tests.
//!
//! Each file in `fixtures/` is one dataset of the same name, and uses nothing from the others
//! (what they share is in `fixture_shared.rs`). `cargo xtask check --changed` relies on that: when
//! only one of these files changed, it compares only that fixture with PoB.

use crate::datasets::Dataset;

mod active_skills;
mod apply_range;
mod build_load;
mod build_save;
mod buy_similar;
mod calc_calculator;
mod calc_output;
mod calc_setup;
mod change_compare;
mod character_import;
mod compare_power;
mod compare_tab;
mod config_apply;
mod gem_sort;
mod item_added;
mod item_choices;
mod item_cluster;
mod item_compare;
mod item_corrupt;
mod item_craft;
mod item_crucible;
mod item_db;
mod item_edit;
mod item_enchant;
mod item_implicit;
mod item_sort;
mod items_game;
mod items_mods;
mod items_parse;
mod jewelfuncs;
mod mastery_choices;
mod modcache;
mod modstore;
mod node_compare;
mod node_power;
mod offence_parts;
mod offence_skills;
mod offence_supports;
mod party;
mod sets;
mod skill_stats;
mod skills_gems;
mod timeless_search;
mod tree_clusters;
mod tree_jewels;
mod tree_masteries;
mod tree_positions;
mod tree_sockets;
mod tree_spec;
mod tree_stats;

/// Names each dataset after its module, so a file's name always says which fixture it makes.
macro_rules! fixtures {
    ($($name:ident),* $(,)?) => {
        &[$(Dataset { name: stringify!($name), export: $name::export }),*]
    };
}

/// All fixtures, in export order.
pub const FIXTURES: &[Dataset] = fixtures![
    modcache,
    tree_positions,
    tree_spec,
    modstore,
    jewelfuncs,
    tree_masteries,
    tree_stats,
    tree_jewels,
    apply_range,
    items_parse,
    items_game,
    items_mods,
    item_db,
    item_craft,
    item_edit,
    item_added,
    item_enchant,
    item_implicit,
    item_corrupt,
    item_crucible,
    tree_clusters,
    skills_gems,
    build_load,
    build_save,
    sets,
    character_import,
    config_apply,
    calc_setup,
    skill_stats,
    active_skills,
    offence_skills,
    offence_supports,
    offence_parts,
    calc_output,
    calc_calculator,
    node_power,
    gem_sort,
    item_sort,
    item_choices,
    item_cluster,
    item_compare,
    node_compare,
    mastery_choices,
    timeless_search,
    party,
    change_compare,
    compare_tab,
    compare_power,
    buy_similar,
    tree_sockets,
];
