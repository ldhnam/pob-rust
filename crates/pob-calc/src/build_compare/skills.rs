//! The Skills view: the socket groups of both builds, matched by their gems (PoB's `DrawSkills`).
//!
//! Every pair of groups gets a score, the share of their gems that is in both, and the pairs are
//! taken from the best down, each group once. What is left over stands alone. Within a pair the
//! common gems come first, then those only one side has (`+`), then the ones it misses (`-`).

use std::collections::BTreeSet;

use pob_build::model::{Gem, Group, LoadContext, find_imbued_support_gem};
use pob_skills::SkillData;

use super::Side;
use crate::sidebar::colors::{NEGATIVE, POSITIVE};
use crate::tools::lua_sort;

/// Two groups next to each other; one of them can be missing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GroupPair {
    pub sides: [Option<GroupView>; 2],
}

/// A socket group: its title and its gems' lines.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GroupView {
    pub title: String,
    pub gems: Vec<String>,
}

/// A gem as the view shows it.
struct ShownGem {
    name: String,
    text: String,
}

/// A gem's skill, as PoB has it for display: `(skill's name, is a support)`. A gem only known by its
/// skill (granted by an item or a passive) has it too.
pub(super) fn skill_of<'d>(gem: &Gem, data: &'d SkillData) -> Option<&'d pob_data::raw::RawSkill> {
    let of_gem = gem.gem_id.as_deref().and_then(|id| data.gems.get(id));
    let id = of_gem.map(|g| g.granted_effect_id.as_str());
    data.skills.get(id.or(gem.skill_id.as_deref())?)
}

/// A gem's name. PoB only looks up the name of a skill that has no gem.
pub(super) fn gem_name<'g>(gem: &'g Gem, data: &'g SkillData) -> &'g str {
    let granted = skill_of(gem, data).filter(|_| gem.gem_id.is_none());
    granted.map_or(gem.name_spec.as_str(), |s| s.name.as_str())
}

/// The label of a socket group: the user's, else its active skills (PoB's `displayLabel`).
pub(super) fn label(group: &Group, data: &SkillData) -> String {
    if let Some(label) = group.label.as_ref().filter(|l| !l.trim().is_empty()) {
        return label.clone();
    }
    let active = |gem: &&Gem| gem.enabled;
    let skills = group.gems.iter().filter(active).filter_map(|gem| skill_of(gem, data));
    let names: Vec<&str> =
        skills.filter(|s| s.support != Some(true)).map(|s| s.name.as_str()).collect();
    if names.is_empty() { "<No active skills>".into() } else { names.join(", ") }
}

/// A group's gems, with its imbued support at the end.
fn gems(group: &Group, data: &SkillData) -> Vec<ShownGem> {
    let mut out: Vec<ShownGem> = group
        .gems
        .iter()
        .map(|gem| {
            let name = gem_name(gem, data).to_string();
            let quality = gem.quality.map(|q| format!("/{q}")).unwrap_or_default();
            ShownGem { text: format!("{}{name}^7 {}{quality}", gem.color, gem.level), name }
        })
        .collect();
    if let Some(written) = &group.imbued_support {
        let gem = find_imbued_support_gem(written, data);
        let skill = gem.and_then(|g| data.skills.get(&g.granted_effect_id));
        let name = skill.map_or(written.clone(), |s| s.name.clone());
        // PoB's `skillColorMap`, or its colour for gems.
        let colour = match skill.and_then(|s| s.color) {
            Some(1) => "^xE05030",
            Some(2) => "^x70FF70",
            Some(3) => "^x7070FF",
            Some(4) => "^xC8C8C8",
            _ => "^x1AA29B",
        };
        out.push(ShownGem { text: format!("{colour}{name}^7 1/0"), name });
    }
    out
}

/// The share of the gem names of two groups that is in both.
fn similarity(a: &BTreeSet<&str>, b: &BTreeSet<&str>) -> f64 {
    let all = a.union(b).count();
    if all == 0 { 0.0 } else { a.intersection(b).count() as f64 / all as f64 }
}

/// Which group goes next to which, as places in the two lists.
fn matches(names: &[Vec<BTreeSet<&str>>; 2]) -> Vec<[Option<usize>; 2]> {
    let mut scores = Vec::new();
    for (i, a) in names[0].iter().enumerate() {
        for (j, b) in names[1].iter().enumerate() {
            let score = similarity(a, b);
            if score > 0.0 {
                scores.push((i, j, score));
            }
        }
    }
    // Lua's sort isn't stable, so pairs with the same score come out in an order of its own.
    lua_sort(&mut scores, |a, b| a.2 > b.2);
    let mut used = [vec![false; names[0].len()], vec![false; names[1].len()]];
    let mut out = Vec::new();
    for (i, j, _) in scores {
        if !used[0][i] && !used[1][j] {
            (used[0][i], used[1][j]) = (true, true);
            out.push([Some(i), Some(j)]);
        }
    }
    let alone =
        |side: usize| (0..names[side].len()).filter(|i| !used[side][*i]).collect::<Vec<_>>();
    out.extend(alone(0).into_iter().map(|i| [Some(i), None]));
    out.extend(alone(1).into_iter().map(|j| [None, Some(j)]));
    out
}

/// The lines of the gems on one side of a pair; `theirs` is the other group, if there is one.
/// `order` lists the primary group's gems, whose order the common ones have on both sides.
fn gem_lines(own: &[ShownGem], theirs: Option<&[ShownGem]>, order: &[ShownGem]) -> Vec<String> {
    let has = |gems: &[ShownGem], name: &str| gems.iter().any(|g| g.name == name);
    let other = theirs.unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for common in order.iter().filter(|g| has(own, &g.name) && has(other, &g.name)) {
        if seen.insert(common.name.as_str()) {
            out.extend(own.iter().find(|g| g.name == common.name).map(|g| g.text.clone()));
        }
    }
    let additional = own.iter().filter(|g| !has(other, &g.name));
    out.extend(additional.map(|g| format!("{POSITIVE}+ {}", g.text)));
    let missing: BTreeSet<&str> =
        other.iter().map(|g| g.name.as_str()).filter(|name| !has(own, name)).collect();
    out.extend(missing.into_iter().map(|name| format!("{NEGATIVE}- {name}^7")));
    out
}

pub(super) fn group_pairs<'c>(
    primary: &Side<'_, 'c>,
    other: &Side<'_, 'c>,
    ctx: &LoadContext<'_>,
) -> Vec<GroupPair> {
    let data = &ctx.skills;
    let groups =
        [primary, other].map(|side| crate::skills::shown_groups(side.build, ctx, side.main));
    let gems: [Vec<Vec<ShownGem>>; 2] =
        groups.each_ref().map(|list| list.iter().map(|g| gems(g, data)).collect());
    let names = gems.each_ref().map(|list| {
        list.iter().map(|g| g.iter().map(|gem| gem.name.as_str()).collect()).collect::<Vec<_>>()
    });
    let view = |side: usize, places: &[Option<usize>; 2]| {
        let index = places[side]?;
        let group = &groups[side][index];
        let slot = group.slot.as_ref().map(|s| format!(" ({s})")).unwrap_or_default();
        let own = &gems[side][index];
        let theirs = places[1 - side].map(|i| gems[1 - side][i].as_slice());
        let order = places[0].map_or(&[][..], |i| &gems[0][i]);
        Some(GroupView {
            title: format!("^7{}{slot}", label(group, data)),
            gems: gem_lines(own, theirs, order),
        })
    };
    matches(&names)
        .iter()
        .map(|places| GroupPair { sides: [view(0, places), view(1, places)] })
        .collect()
}
