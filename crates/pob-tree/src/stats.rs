//! Node mods: turns a passive node's stat lines into mods, like Path of Building's
//! `PassiveTree:ProcessStats`.
//!
//! Each stat line goes through the mod parser (`pob-modparser`). A line the parser can't read
//! fully is retried joined with the lines after it, because some stats are split over several
//! lines in the tree data. The resulting mods get the source `Tree:<node id>`.
//!
//! [`tree_node_stats`] does this for every node of a tree, and [`mastery_effect_stats`] for
//! every mastery effect (a mastery takes its effect's lines once one is selected).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use pob_data::raw::RawTree;
use pob_modparser::{ParseStats, Parsed, parse_line};
use pob_mods::{ListValue, Mod, ModSource, ModValue};
use pob_types::{ModType, NodeId};

use crate::NodeKind;
use crate::layout::{is_legacy_alternate, node_kind};
use crate::spec::{PassiveSpec, TreeGraph};

/// What a node's stat lines parsed to.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NodeStats {
    /// The stat lines, with any line that holds a newline split in two (PoB's `node.sd`).
    pub lines: Vec<String>,
    /// Per line, whether the parser read all of it (PoB's `node.mods[i]` has a list and nothing
    /// left over). The tooltip marks the others as not supported.
    pub supported: Vec<bool>,
    /// The mods from every line that parsed fully, in line order (PoB's `node.modList`).
    pub mods: Vec<Mod>,
    /// Some line didn't parse at all (PoB's `node.unknown`).
    pub unknown: bool,
    /// Some line parsed with text left over; its mods are dropped (PoB's `node.extra`).
    pub extra: bool,
    /// For a keystone: `Keystone = <name>`, which the calc uses to apply the keystone once
    /// (PoB's `node.keystoneMod`).
    pub keystone: Option<Mod>,
}

impl NodeStats {
    /// The stat lines as PoB's tooltip shows them, with its colour codes: blue, or red with a note
    /// for those the parser couldn't read.
    pub fn tooltip_lines(&self) -> Vec<String> {
        let line = |(i, line): (usize, &String)| {
            if line == " " || self.supported.get(i) == Some(&true) {
                format!("^x8888FF{line}")
            } else {
                format!("^xF05050{line} ^8(Not supported in PoB yet)")
            }
        };
        self.lines.iter().enumerate().map(line).collect()
    }
}

/// One line's parse result: the mods (if the parser recognised the line) and leftover text.
type LineResult = (Option<Vec<Mod>>, Option<String>);

fn parse(line: &str) -> LineResult {
    let mut stats = ParseStats::default();
    match parse_line(line, &mut stats) {
        Ok(Parsed { mods, extra }) => (mods, extra),
        // A transpiled function failed; PoB would raise an error here. Treat it as unknown.
        Err(_) => (None, None),
    }
}

/// Parses one node's stat lines, like PoB's `ProcessStats(node)`.
///
/// `id` is used for the mods' source. `keystone_name` is the node's name when it's a keystone.
pub fn process_stats(id: u32, stats: &[String], keystone_name: Option<&str>) -> NodeStats {
    process_stats_with(ModSource::Tree(NodeId(id)), &id.to_string(), stats, keystone_name)
}

/// [`process_stats`] for a node whose id isn't a number: a tattoo, which PoB processes with its
/// own id (e.g. `AscendancyAssassin19`), so its mods' source is `Tree:<that id>`.
pub fn process_stats_named(id: &str, stats: &[String], keystone_name: Option<&str>) -> NodeStats {
    process_stats_with(ModSource::parse(&format!("Tree:{id}")), id, stats, keystone_name)
}

/// [`process_stats`] with the source to give the mods (`id` is used for the keystone's).
fn process_stats_with(
    source: ModSource,
    id: &str,
    stats: &[String],
    keystone_name: Option<&str>,
) -> NodeStats {
    let mut out = NodeStats { lines: stats.to_vec(), ..NodeStats::default() };
    // Parse results by line index. A line that was joined onto an earlier one gets an empty,
    // "combined" entry so the loop skips it.
    let mut results: BTreeMap<usize, LineResult> = BTreeMap::new();
    let mut i = 0;
    while i < out.lines.len() {
        // Split a line holding newlines in place, as PoB does when it reaches it. Empty parts
        // are dropped, like Lua's `gmatch("[^\n]+")`.
        if out.lines[i].contains('\n') {
            let parts: Vec<String> =
                out.lines[i].split('\n').filter(|p| !p.is_empty()).map(str::to_string).collect();
            out.lines.splice(i..=i, parts);
            if i >= out.lines.len() {
                break;
            }
        }
        let line = out.lines[i].clone();
        let (mut list, mut extra) = parse(&line);
        if list.is_none() || extra.is_some() {
            // Try joining this line with one or more of the following lines. If no join parses
            // fully, `list` and `extra` keep the result of the last (longest) attempt, as in PoB.
            let mut end = i + 1;
            while end < out.lines.len() {
                let comb = std::iter::once(line.as_str())
                    .chain(out.lines[i + 1..=end].iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(" ");
                (list, extra) = parse(&comb);
                if list.is_some() && extra.is_none() {
                    for ci in i + 1..=end {
                        results.insert(ci, (Some(Vec::new()), None));
                    }
                    break;
                }
                end += 1;
            }
        }
        if list.is_none() {
            out.unknown = true;
        } else if extra.is_some() {
            out.extra = true;
        }
        results.insert(i, (list, extra));
        i += 1;
        while results.contains_key(&i) {
            i += 1;
        }
    }
    out.supported = vec![false; out.lines.len()];
    for (line, (list, extra)) in results {
        if let (Some(list), None) = (list, extra) {
            out.supported[line] = true;
            for mut m in list {
                m.set_source(source.clone());
                out.mods.push(m);
            }
        }
    }
    // PoB builds this source as "Tree" .. id, without the colon of the other tree sources.
    out.keystone = keystone_name.map(|name| {
        Mod::new("Keystone", ModType::List, ModValue::List(Box::new(ListValue::Str(name.into()))))
            .with_source(&format!("Tree{id}"))
    });
    out
}

/// Node mods for every node of a tree that has stat lines, by node id.
///
/// Covers the same nodes as PoB's tree: all of them, including nodes outside the allocatable
/// graph (cluster jewel notables, proxies), minus the fake `root` node and, on trees with
/// bloodlines, the legacy alternate ascendancies PoB removes.
pub fn tree_node_stats(tree: &RawTree) -> BTreeMap<u32, NodeStats> {
    let table = NodeStatsTable::new(tree);
    let ids = table.nodes.keys().copied();
    ids.filter_map(|id| Some((id, table.get(tree, id)?.clone()))).collect()
}

/// The same as [`tree_node_stats`], but each node's lines are parsed when it is first asked for.
/// A build needs a hundred or two of the three thousand nodes.
#[derive(Debug)]
pub struct NodeStatsTable {
    /// Every node with stat lines. `OnceLock` is a cell that is filled once, by whichever thread
    /// comes first.
    nodes: BTreeMap<u32, OnceLock<NodeStats>>,
    /// The classes whose start is next to a normal node, by its id: some mods check for the
    /// `Condition:ConnectedTo<Class>Start` it gets. "Next to" means listed in the start node's
    /// `out` or `in` links.
    starts: BTreeMap<u32, Vec<String>>,
}

impl NodeStatsTable {
    pub fn new(tree: &RawTree) -> Self {
        let filter_legacy = !tree.alternate_ascendancies.is_empty();
        let nodes = tree
            .nodes
            .iter()
            .filter(|(_, raw)| {
                !raw.stats.is_empty() && !(filter_legacy && is_legacy_alternate(raw))
            })
            .filter_map(|(key, _)| Some((key.parse().ok()?, OnceLock::new())))
            .collect();
        let mut starts: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        for raw in tree.nodes.values() {
            let class = raw.class_start_index.and_then(|i| tree.classes.get(i as usize));
            let Some(class) = class else { continue };
            for other in raw.out.iter().chain(&raw.in_nodes) {
                let Ok(id) = other.parse() else { continue };
                if tree.nodes.get(other).is_some_and(|n| node_kind(n) == NodeKind::Normal) {
                    starts.entry(id).or_default().push(class.name.clone());
                }
            }
        }
        Self { nodes, starts }
    }

    /// A node's stats; `None` for one without stat lines. `tree` is the tree the table was made
    /// from.
    pub fn get(&self, tree: &RawTree, id: u32) -> Option<&NodeStats> {
        let cell = self.nodes.get(&id)?;
        let raw = tree.nodes.get(&id.to_string())?;
        Some(cell.get_or_init(|| {
            let keystone = (node_kind(raw) == NodeKind::Keystone).then_some(raw.name.as_deref());
            let mut stats = process_stats(id, &raw.stats, keystone.map(Option::unwrap_or_default));
            for class in self.starts.get(&id).into_iter().flatten() {
                let name = format!("Condition:ConnectedTo{class}Start");
                let flag = Mod::new(name.as_str(), ModType::Flag, ModValue::Bool(true));
                stats.mods.push(flag.with_source(&format!("Tree:{id}")));
            }
            stats
        }))
    }
}

/// Mods for every mastery effect, by effect id (PoB's `tree.masteryEffects[id].modList`).
///
/// PoB processes the effect itself as a node whose id is the effect id, so these mods have the
/// source `Tree:<effect id>`. A selected mastery reparses the lines with its own node id; use
/// [`process_stats`] for that.
pub fn mastery_effect_stats(effects: &BTreeMap<u32, Vec<String>>) -> BTreeMap<u32, NodeStats> {
    effects.iter().map(|(&id, lines)| (id, process_stats(id, lines, None))).collect()
}

/// What a mastery's tooltip says under its name, with PoB's colour codes: what `effect` gives or,
/// without one, the effects to choose from (not those another mastery has).
pub fn mastery_tooltip(
    graph: &TreeGraph,
    spec: &PassiveSpec,
    id: u32,
    effect: Option<u32>,
) -> Vec<String> {
    let lines = |effect: &u32| graph.mastery_effects.get(effect).cloned().unwrap_or_default();
    if let Some(effect) = effect {
        let mut out = process_stats(id, &lines(&effect), None).tooltip_lines();
        if spec.alloc.contains(&id) {
            out.push("^xA0A080Tip: Right click to select a different effect".to_string());
        }
        return out;
    }
    let options = graph.nodes.get(&id).map_or(&[][..], |n| &n.mastery_options);
    if options.is_empty() {
        return Vec::new();
    }
    // PoB reads the lines of all effects as one passive's.
    let all: Vec<String> = options.iter().flat_map(lines).collect();
    let mut all = process_stats(id, &all, None).tooltip_lines().into_iter();
    let choices = spec.mastery_choices(graph, id);
    let mut out = vec!["^7Available Mastery node options are:".to_string(), String::new()];
    for (i, effect) in options.iter().enumerate() {
        let own: Vec<String> = all.by_ref().take(lines(effect).len()).collect();
        if choices.contains(effect) {
            out.extend(own);
            if i + 1 < options.len() {
                out.push(String::new());
            }
        }
    }
    out
}
