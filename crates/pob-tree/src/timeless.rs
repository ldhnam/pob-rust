//! Timeless jewels: the passives they conquer.
//!
//! A port of the conquering part of Path of Building's `PassiveSpec:BuildAllDependsAndPaths`,
//! with `NodeAdditionOrReplacementFromString` and `ReplaceNode`. [`conquer`] takes a tree's
//! timeless jewels and gives every passive they change, with its new name, stat lines and mods.
//!
//! The six older jewels conquer the passives in their radius:
//! - **Keystones** become the conqueror's keystone.
//! - **Notables** are looked up by seed: replaced by another notable, or given an extra stat.
//! - **Small passives** depend on the jewel: Glorious Vanity looks them up too, Elegant Hubris
//!   empties them, and the others add a fixed stat.
//!
//! The abyss jewels list the passives they change by socket and seed; Zorath's changes the
//! allocated path from its socket to the class start, and one passive per ascendancy.

use std::collections::BTreeMap;

use pob_data::timeless::{
    ABYSS_FIRST, AbyssComponent, ELEGANT_HUBRIS, GLORIOUS_VANITY, LegionPassive, LegionStat,
    TimelessData, TimelessTables, ZORATH,
};
use pob_modparser::lua_rt::fmt_num;
use pob_mods::{ConqueredBy, ConquerorId, Mod, ModValue};
use pob_types::ModType;

use crate::NodeKind;
use crate::spec::{PassiveSpec, TreeGraph};
use crate::stats::{NodeStats, process_stats, process_stats_named};

/// A socketed timeless jewel.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelessJewel {
    pub socket: u32,
    /// The jewel's radius number, if it has one.
    pub radius: Option<usize>,
    /// Its conqueror and seed.
    pub by: ConqueredBy,
}

/// What a passive says and does: a tree node's, a tattoo's, or a conquered one's.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NodeState {
    pub name: String,
    pub stats: NodeStats,
    /// It is a tattoo.
    pub is_tattoo: bool,
    /// The tattoo's type, which some mods count.
    pub override_type: Option<String>,
    /// Its pictures, when it has replaced the tree's passive.
    pub look: Option<PassiveLook>,
    /// An abyss jewel changed it, which gives it another frame.
    pub abyss: bool,
}

/// The pictures of a passive that stands in for one of the tree's, and the notes under its stats.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PassiveLook {
    pub icon: String,
    /// The picture behind a tattoo.
    pub effect: Option<String>,
    pub reminder_text: Vec<String>,
}

/// PoB's `timelessJewelTypeByConqueror`: the jewel type of a conqueror's kind.
pub fn jewel_type(kind: &str) -> Option<u8> {
    Some(match kind {
        "vaal" => 1,
        "karui" => 2,
        "maraketh" => 3,
        "templar" => 4,
        "eternal" => 5,
        "kalguur" => 6,
        "abyss_murderous" => 7,
        "abyss_searching" => 8,
        "abyss_hypnotic" => 9,
        "abyss_ghastly" => 10,
        "abyss_special" => 11,
        _ => return None,
    })
}

/// Who conquers a passive, and for the abyss jewels what they do to it.
struct Conquest<'j> {
    by: &'j ConqueredBy,
    abyss: Vec<AbyssComponent>,
}

/// Every passive the jewels conquer, by node id. `base` gives a passive as it is without them
/// (tattoos applied). Jewels in unallocated sockets do nothing.
///
/// The result lists conquered passives whose stats stay the same too: jewel functions such as
/// "transformed to apply to Fire Damage" skip every conquered passive.
pub fn conquer(
    data: &TimelessData,
    tables: &TimelessTables,
    graph: &TreeGraph,
    spec: &PassiveSpec,
    jewels: &[TimelessJewel],
    base: &dyn Fn(u32) -> NodeState,
) -> BTreeMap<u32, NodeState> {
    let mut conquests: BTreeMap<u32, Conquest<'_>> = BTreeMap::new();
    let active = || jewels.iter().filter(|j| spec.alloc.contains(&j.socket));
    for jewel in active() {
        let Some(ty) = jewel_type(&jewel.by.conqueror.kind).filter(|t| *t >= ABYSS_FIRST) else {
            continue;
        };
        // Sockets on cluster jewels aren't in the tables (they aren't in the tree's radius
        // sets either).
        if !graph.radius.sockets.contains_key(&jewel.socket) {
            continue;
        }
        let path = (ty == ZORATH)
            .then(|| spec.shortest_path_to_class_start(graph, jewel.socket))
            .flatten();
        let seed = f64::from(jewel.by.id);
        for (id, abyss) in tables.read_abyss(data, ty, seed, jewel.socket, path.as_ref()) {
            conquests.insert(id, Conquest { by: &jewel.by, abyss });
        }
    }
    for jewel in active() {
        if jewel_type(&jewel.by.conqueror.kind).is_some_and(|t| t >= ABYSS_FIRST) {
            continue;
        }
        let nodes = jewel.radius.and_then(|r| graph.radius.socket(jewel.socket, r));
        for &id in nodes.into_iter().flatten() {
            let Some(node) = graph.nodes.get(&id) else { continue };
            if !matches!(node.kind, NodeKind::ClassStart | NodeKind::JewelSocket)
                && node.ascendancy.is_none()
            {
                conquests.insert(id, Conquest { by: &jewel.by, abyss: Vec::new() });
            }
        }
    }
    let mut out = BTreeMap::new();
    for (id, conquest) in conquests {
        let Some(kind) = graph.nodes.get(&id).map(|n| n.kind) else { continue };
        if matches!(kind, NodeKind::JewelSocket | NodeKind::Mastery) {
            continue;
        }
        let mut state = base(id);
        Conquering { data, tables, id, state: &mut state }.apply(kind, &conquest);
        reconnect(graph, id, kind, &mut state);
        state.abyss = jewel_type(&conquest.by.conqueror.kind).is_some_and(|t| t >= ABYSS_FIRST);
        out.insert(id, state);
    }
    out
}

/// PoB's `ReconnectNodeToClassStart`: a small passive next to a class start keeps the condition
/// that says so. (PoB names the class start in the source here, the passive elsewhere.)
fn reconnect(graph: &TreeGraph, id: u32, kind: NodeKind, state: &mut NodeState) {
    if kind != NodeKind::Normal {
        return;
    }
    for link in graph.nodes.get(&id).into_iter().flat_map(|n| &n.linked) {
        for (class, _) in graph.class_starts.iter().enumerate().filter(|(_, s)| *s == link) {
            let Some(name) = graph.class_names.get(class) else { continue };
            state.stats.mods.push(
                Mod::new(
                    format!("Condition:ConnectedTo{name}Start").as_str(),
                    ModType::Flag,
                    ModValue::Bool(true),
                )
                .with_source(&format!("Tree:{link}")),
            );
        }
    }
}

/// One passive while it is being conquered.
struct Conquering<'a> {
    data: &'a TimelessData,
    tables: &'a TimelessTables,
    id: u32,
    state: &'a mut NodeState,
}

impl Conquering<'_> {
    fn apply(&mut self, kind: NodeKind, conquest: &Conquest<'_>) {
        let by = conquest.by;
        let conqueror = by.conqueror.kind.as_str();
        let ty = jewel_type(conqueror).unwrap_or(ELEGANT_HUBRIS);
        if ty >= ABYSS_FIRST {
            for part in &conquest.abyss {
                self.abyss_part(part);
            }
            return;
        }
        // The tables' entry, for seeds a jewel can have.
        let entry = |c: &Self| {
            let seed = f64::from(by.id);
            let place = if ty == ELEGANT_HUBRIS { seed / 20.0 } else { seed };
            match c.data.seeds.get(&ty) {
                Some((min, max)) if place >= f64::from(*min) && place <= f64::from(*max) => {
                    c.tables.read(c.data, ty, seed, c.id)
                }
                _ => Vec::new(),
            }
        };
        match kind {
            NodeKind::Notable if ty == GLORIOUS_VANITY => {
                let entry = entry(self);
                match entry.len() {
                    2 | 3 => self.replace_rolled(&entry, false),
                    n @ (6 | 8) => self.might_or_legacy(&entry[..n / 2], &entry[n / 2..]),
                    _ => {}
                }
            }
            NodeKind::Notable => {
                for id in entry(self) {
                    let data = self.data;
                    if id as usize >= data.additions.len() {
                        if let Some(node) = data.node(id) {
                            self.replace(node);
                        }
                    } else if let Some(addition) = data.additions.get(id as usize) {
                        for line in &addition.sd {
                            self.add_line(&format!(" \n{line}"), false);
                        }
                    }
                }
            }
            NodeKind::Keystone => {
                let id = match &by.conqueror.id {
                    ConquerorId::Number(n) => n.to_string(),
                    ConquerorId::Str(s) => s.clone(),
                };
                self.replace_by_id(&format!("{conqueror}_keystone_{id}"));
            }
            NodeKind::Normal => {
                let attribute =
                    matches!(self.state.name.as_str(), "Dexterity" | "Intelligence" | "Strength")
                        || self.state.is_tattoo;
                let add = |small: u32, other: u32| if attribute { small } else { other };
                match conqueror {
                    "vaal" => {
                        let entry = entry(self);
                        if !entry.is_empty() {
                            self.replace_rolled(&entry, true);
                        }
                    }
                    "karui" => self.add_line(&format!(" \n+{} to Strength", add(2, 4)), false),
                    "maraketh" => self.add_line(&format!(" \n+{} to Dexterity", add(2, 4)), false),
                    "kalguur" => {
                        self.add_line(&format!(" \n{}% increased Ward", add(1, 2)), false);
                    }
                    "templar" if attribute => self.replace_by_id("templar_devotion_node"),
                    "templar" => self.add_line(" \n+5 to Devotion", false),
                    "eternal" => self.replace_by_id("eternal_small_blank"),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// PoB's `ReplaceNode` with one of the jewels' passives. Its mods name that passive as
    /// their source.
    fn replace(&mut self, node: &LegionPassive) {
        let name = node.name.clone().unwrap_or_default();
        let keystone = (node.kind.as_deref() == Some("Keystone")).then_some(name.as_str());
        let stats = process_stats_named(&node.id, &node.sd, keystone);
        let icon = node.icon.clone().unwrap_or_default();
        let look = Some(PassiveLook { icon, ..PassiveLook::default() });
        *self.state = NodeState { name, stats, look, ..NodeState::default() };
    }

    fn replace_by_id(&mut self, id: &str) {
        let data = self.data;
        if let Some(node) = data.nodes.iter().find(|n| n.id == id) {
            self.replace(node);
        }
    }

    /// PoB's `NodeAdditionOrReplacementFromString`: parses a line (or several, joined with
    /// newlines) and puts its mods before the passive's, or in place of them.
    fn add_line(&mut self, line: &str, replace: bool) {
        let mut added = process_stats(self.id, &[line.to_string()], None);
        let stats = &mut self.state.stats;
        if replace {
            stats.lines = added.lines;
            stats.supported = added.supported;
            stats.mods = added.mods;
        } else {
            stats.lines.extend(added.lines);
            stats.supported.extend(added.supported);
            added.mods.append(&mut stats.mods);
            stats.mods = added.mods;
        }
    }

    /// Glorious Vanity's usual result: another passive, with the seed's rolls in its lines.
    /// A small passive has one roll, and each of its lines replaces the one before (none has
    /// more than one line).
    fn replace_rolled(&mut self, entry: &[u32], small: bool) {
        let data = self.data;
        let Some(node) = data.node(entry[0]) else { return };
        self.replace(node);
        for (i, line) in self.state.stats.lines.clone().iter().enumerate() {
            let Some((key, stat)) =
                node.sorted_stats.get(i).and_then(|k| node.stats.get_key_value(k))
            else {
                continue;
            };
            let roll = entry.get(if small { 1 } else { stat.index }).map(|v| f64::from(*v));
            self.add_line(&roll_line(line, key, stat, roll), small || i == 0);
        }
    }

    /// Might or Legacy of the Vaal: a notable made of three or four small stats. Those picked
    /// twice add up.
    fn might_or_legacy(&mut self, ids: &[u32], rolls: &[u32]) {
        // PoB tells the two apart by whether most stats are offensive (the first ones).
        let might = ids.iter().filter(|id| **id <= 21).count() * 2 >= ids.len();
        let data = self.data;
        let name = if might { "Might of the Vaal" } else { "Legacy of the Vaal" };
        if let Some(node) = data.nodes.iter().find(|n| n.name.as_deref() == Some(name)) {
            self.replace(node);
        }
        let mut sums: BTreeMap<u32, u32> = BTreeMap::new();
        for (id, roll) in ids.iter().zip(rolls) {
            *sums.entry(*id).or_default() += roll;
        }
        for (id, roll) in sums {
            let Some(addition) = data.additions.get(id as usize) else { continue };
            for line in &addition.sd {
                let mut line = line.clone();
                for (key, stat) in &addition.stats {
                    line = roll_line(&line, key, stat, Some(f64::from(roll)));
                }
                self.add_line(&line, false);
            }
        }
    }

    /// One part of what an abyss jewel does: another passive in place of this one, or stats
    /// added to it.
    fn abyss_part(&mut self, part: &AbyssComponent) {
        let data = self.data;
        let (node, replaces) = match part.kind {
            1 => (data.node(part.id), true),
            2 => (data.additions.get(part.id as usize), false),
            _ => (None, false),
        };
        let Some(node) = node else { return };
        let lines = if replaces {
            self.replace(node);
            self.state.stats.lines.clone()
        } else {
            node.sd.clone()
        };
        // Every stat is tried on every line. PoB goes through them in no fixed order, which
        // matters when two have the same range (see docs/upstream-quirks.md, Q74); this goes in
        // the game's order.
        let mut stats: Vec<(&String, &LegionStat)> = node.stats.iter().collect();
        stats.sort_by_key(|(_, s)| s.index);
        for (i, line) in lines.iter().enumerate() {
            let mut line = line.clone();
            for (key, stat) in &stats {
                let roll = stat.index.checked_sub(1).and_then(|i| part.rolls.get(i)).copied();
                line = roll_line(&line, key, stat, roll);
            }
            if replaces {
                self.add_line(&line, i == 0);
            } else {
                self.add_line(&format!(" \n{line}"), false);
            }
        }
    }
}

/// PoB's `replaceHelperFunc`: puts a roll in a stat line, in place of its range (`(7-12)`), or
/// of the fixed number for stats without one.
pub fn roll_line(line: &str, key: &str, stat: &LegionStat, roll: Option<f64>) -> String {
    let Some(mut value) = roll else { return line.to_string() };
    if stat.fmt.as_deref() == Some("g") {
        if key.contains("per_minute") {
            value = (value / 60.0 * 10.0 + 0.5).floor() / 10.0;
        } else if key.contains("permyriad") {
            value /= 100.0;
        } else if key.contains("_ms") {
            value /= 1000.0;
        }
    }
    let (min, max) = (fmt_num(stat.min), fmt_num(stat.max));
    // PoB uses the numbers as Lua patterns; `gsub` replaces every match.
    let pattern = if stat.min != stat.max {
        format!("%({min}%-{max}%)")
    } else if stat.min != value {
        min
    } else {
        return line.to_string();
    };
    pob_lua_pattern::str::gsub(line, &pattern, &fmt_num(value))
        .map_or_else(|_| line.to_string(), |(text, _)| text)
}
