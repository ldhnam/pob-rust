//! Two builds next to each other: the rows of Path of Building's (PoB's) Compare tab
//! (`Classes/CompareTab.lua`), with PoB's colour codes in the texts.
//!
//! [`compare`] takes the open build (the *primary* one) and another build, both calculated, and
//! returns a [`Comparison`]:
//! - `stats`: the sidebar's stats of both and their difference;
//! - `groups`: the socket groups, each next to the one of the other build that has the most gems in
//!   common with it ([`skills`]);
//! - `items`: every slot and jewel socket with both items ([`items`]);
//! - `calcs`: the Calcs tab's rows, with a mark on those that are the same in both ([`calcs`]);
//! - `config_relevant`: which options matter to one of the builds. The options themselves can be
//!   edited while they are compared, so [`config_rows`] sorts them when they are drawn.
//!
//! [`power_report`] calculates what each passive, item, gem and option of the other build would
//! give to the primary one ([`power`]).
//!
//! In the arrays with two entries the primary build comes first.

mod calcs;
mod config;
mod items;
mod power;
mod skills;
mod stats;

use std::collections::BTreeMap;

use pob_build::model::{Build, LoadContext};
use pob_build::xml::{Element, Node};
use serde_json::Value;

use crate::calc_sections::CalcSection;
use crate::config_view::ConfigEntry;
use crate::env::Env;

pub use calcs::{CalcsRow, CalcsSection, CalcsSub, only_different};
pub use config::{ConfigRow, ConfigSection, config_rows};
pub use items::{ItemRow, SlotItem};
pub use power::{Categories, Category, PowerRow, SortBy, power_report, sort_power_rows};
pub use skills::{GroupPair, GroupView};
pub use stats::StatRow;

/// The colour of the second build's names and values.
pub(crate) const WARNING: &str = crate::sidebar::colors::WARNING;

/// One of the two builds with its main calculation and the Calcs tab's.
pub struct Side<'s, 'c> {
    pub build: &'s Build,
    pub main: &'s Env<'c>,
    pub calcs: &'s Env<'c>,
}

/// What the Compare tab shows of two builds. It borrows nothing, so a thread can make it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Comparison {
    pub stats: Vec<StatRow>,
    pub groups: Vec<GroupPair>,
    pub items: Vec<ItemRow>,
    pub calcs: Vec<CalcsSection>,
    /// Per option of `config_view::config_entries`: it matters to one of the builds.
    pub config_relevant: Vec<bool>,
}

/// Changes the second build the way PoB does before it calculates it: without a party, and with the
/// Calcs tab on the main skill and its choices (skill part, stages, ...).
pub fn prepare(build: &mut Build) {
    build.kept_sections.retain(|section| section.name != "Party");
    let main = build.main_socket_group;
    if build.kept_sections.iter().all(|section| section.name != "Calcs") {
        build.kept_sections.push(Element::new("Calcs"));
    }
    for section in build.kept_sections.iter_mut().filter(|s| s.name == "Calcs") {
        section.children.retain(
            |child| !matches!(child, Node::Element(e) if e.attr("name") == Some("skill_number")),
        );
        let mut input = Element::new("Input");
        input.set_attr("name", "skill_number");
        input.set_attr("number", main.to_string());
        section.children.push(Node::Element(input));
    }
    let active = build.skills.active_skill_set;
    let set = build.skills.sets.iter_mut().find(|s| s.id == active);
    if let Some(group) = set.and_then(|s| s.groups.get_mut(main.wrapping_sub(1))) {
        group.main_active_skill_calcs = group.main_active_skill;
        for gem in &mut group.gems {
            gem.skill_part_calcs = gem.skill_part;
            gem.skill_stage_count_calcs = gem.skill_stage_count;
            gem.skill_mine_count_calcs = gem.skill_mine_count;
            gem.skill_minion_calcs.clone_from(&gem.skill_minion);
            gem.skill_minion_item_set_calcs = gem.skill_minion_item_set;
            gem.skill_minion_skill_calcs = gem.skill_minion_skill;
        }
    }
}

/// Compares two calculated builds. `'c` is how long the game data and both builds live.
pub fn compare<'c>(
    primary: &Side<'_, 'c>,
    other: &Side<'_, 'c>,
    ctx: &LoadContext<'_>,
    sections: &[CalcSection],
    entries: &[ConfigEntry],
) -> Comparison {
    let tables: &BTreeMap<String, Value> = &ctx.game.tables;
    Comparison {
        stats: stats::stat_rows(primary.main, other.main, tables),
        groups: skills::group_pairs(primary, other, ctx),
        items: items::item_rows(primary, other, ctx),
        calcs: calcs::calcs_sections(primary.calcs, other.calcs, sections),
        config_relevant: config::relevant(primary.main, other.main, entries),
    }
}
