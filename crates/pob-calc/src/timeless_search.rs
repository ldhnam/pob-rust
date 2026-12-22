//! "Find Timeless Jewel": a port of the search in Path of Building's (PoB's)
//! `TreeTab:FindTimelessJewel` and `TimelessJewelListControl`.
//!
//! The user lists wanted passives with weights. For every seed of a jewel type, [`search`] adds
//! up the weights of what the jewel would make of the passives near a socket, and lists the seeds
//! that score, best first. [`wanted_passives`] gives the passives to choose from, [`sockets`] the
//! sockets, and [`fallback_weights`] weighs every passive by a stat of the build.
//!
//! PoB reads the tables seed by seed; this reads each passive's seeds in one go, which is quicker.

use std::collections::{BTreeSet, HashMap};

use pob_build::model::{Build, LoadContext};
use pob_data::timeless::{
    ABYSS_FIRST, AbyssComponent, ELEGANT_HUBRIS, GLORIOUS_VANITY, LegionPassive, TimelessData,
    ZORATH,
};
use pob_modparser::lua_rt::fmt_num;
use pob_mods::Mod;
use pob_tree::{NodeKind, TreeLayout};

use crate::env::CalcOverride;
use crate::item_sort::{Progress, for_each_calculator};
use crate::output::MiscCalculator;
use crate::power::{Outputs, PowerStat, stat_value};
use crate::sidebar::colors;
use crate::tools::round_dec;

/// Militant Faith's jewel type number.
pub const MILITANT_FAITH: u8 = 4;

/// A jewel type, as the search names it.
pub struct JewelKind {
    pub label: &'static str,
    /// How the ids of its passives start.
    prefix: &'static str,
    /// Its conquerors; the first six types can also be searched for "Any".
    pub conquerors: &'static [&'static str],
}

const fn kind(
    label: &'static str,
    prefix: &'static str,
    conquerors: &'static [&'static str],
) -> JewelKind {
    JewelKind { label, prefix, conquerors }
}

/// The jewel types; type 1 is the first.
pub const JEWELS: [JewelKind; 11] = [
    kind(
        "Glorious Vanity",
        "vaal",
        &[
            "Any",
            "Doryani (Corrupted Soul)",
            "Xibaqua (Divine Flesh)",
            "Mazcotl (Immortal Ambition)",
        ],
    ),
    kind(
        "Lethal Pride",
        "karui",
        &["Any", "Kaom (Strength of Blood)", "Rakiata (Tempered by War)", "Akoya (Chainbreaker)"],
    ),
    kind(
        "Brutal Restraint",
        "maraketh",
        &["Any", "Asenath (Dance with Death)", "Nasima (Second Sight)", "Balbala (The Traitor)"],
    ),
    kind(
        "Militant Faith",
        "templar",
        &[
            "Any",
            "Avarius (Power of Purpose)",
            "Dominus (Inner Conviction)",
            "Maxarius (Transcendence)",
        ],
    ),
    kind(
        "Elegant Hubris",
        "eternal",
        &[
            "Any",
            "Cadiro (Supreme Decadence)",
            "Victario (Supreme Grandstanding)",
            "Caspiro (Supreme Ostentation)",
        ],
    ),
    kind(
        "Heroic Tragedy",
        "kalguur",
        &[
            "Any",
            "Vorana (Black Scythe Training)",
            "Uhtred (Celestial Mathematics)",
            "Medved (The Unbreaking Circle)",
        ],
    ),
    kind("Festering Vengeance", "abyss_murderous", &["Tecrod (Overwhelming Hate)"]),
    kind("Extinguishing Grasp", "abyss_searching", &["Ulaman (Weighted Exchange)"]),
    kind("Baleful Dominion", "abyss_hypnotic", &["Kurgal (Reconstructed Essence)"]),
    kind("Destructive Aspiration", "abyss_ghastly", &["Amanamu (The Loyal Few)"]),
    kind("Reclaimed Malevolence", "abyss_special", &["Zorath"]),
];

/// The jewel type with a number from 1; an unknown one gives the first.
pub fn jewel(ty: u8) -> &'static JewelKind {
    JEWELS.get(usize::from(ty).wrapping_sub(1)).unwrap_or(&JEWELS[0])
}

/// Militant Faith's two extra stats, by PoB's number for them, in the order of its lists.
pub const DEVOTION: [(u8, &str); 17] = [
    (1, "Any"),
    (2, "Totem Damage"),
    (3, "Brand Damage"),
    (4, "Channelling Damage"),
    (5, "Area Damage"),
    (6, "Elemental Damage"),
    (7, "Elemental Resistances"),
    (8, "Effect of non-Damaging Ailments"),
    (9, "Elemental Ailment Duration"),
    (10, "Duration of Curses"),
    (11, "Minion Attack and Cast Speed"),
    (12, "Minions Accuracy Rating"),
    (13, "Mana Regen"),
    (14, "Mana Cost (legacy)"),
    (17, "Mana Cost Efficiency"),
    (15, "Non-Curse Aura Effect"),
    (16, "Defences from Shield"),
];

/// Passives left out of the list (PoB's `ignoredMods`).
const IGNORED: [&str; 9] = [
    "Might of the Vaal",
    "Legacy of the Vaal",
    "Strength",
    "Add Strength",
    "Dex",
    "Add Dexterity",
    "Devotion",
    "Price of Glory",
    "Ward",
];

/// The attribute a jewel type's "Total ..." entry adds up, and the passives counting for it.
fn total(ty: u8) -> Option<(&'static str, &'static [&'static str])> {
    Some(match ty {
        2 => (
            "Strength",
            &["karui_notable_add_strength", "karui_attribute_strength", "karui_small_strength"],
        ),
        3 => (
            "Dexterity",
            &["maraketh_notable_add_dexterity", "maraketh_attribute_dex", "maraketh_small_dex"],
        ),
        MILITANT_FAITH => (
            "Devotion",
            &["templar_notable_devotion", "templar_devotion_node", "templar_small_devotion"],
        ),
        _ => return None,
    })
}

/// A passive to search for.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub id: String,
    pub label: String,
    pub lines: Vec<String>,
}

fn is_ascendancy(id: &str) -> bool {
    id.starts_with("abyss_special_ascendancy_notable_")
}

/// The passives a jewel type can give (PoB's `buildMods`), without its "..." row.
pub fn wanted_passives(data: &TimelessData, ty: u8) -> Vec<Wanted> {
    let prefix = format!("{}_", jewel(ty).prefix);
    let name = |p: &LegionPassive| p.name.clone().unwrap_or_default();
    let of_type = |p: &&LegionPassive| {
        p.id.starts_with(&prefix)
            && !is_ascendancy(&p.id)
            && !IGNORED.contains(&name(p).as_str())
            && p.kind.as_deref() != Some("Keystone")
    };
    let (mut list, mut small) = (Vec::new(), Vec::new());
    for p in data.nodes.iter().filter(of_type) {
        let mut row = Wanted { id: p.id.clone(), label: name(p), lines: p.sd.clone() };
        if p.kind.as_deref() == Some("Notable") {
            let stats: Vec<&str> = p.sd.iter().take(2).map(String::as_str).collect();
            row.label = format!("{}{}{}", row.label, " ".repeat(48), stats.join(" "));
            list.push(row);
        } else {
            small.push(row);
        }
    }
    if ty != GLORIOUS_VANITY {
        list.extend(data.additions.iter().filter(of_type).map(|p| Wanted {
            id: p.id.clone(),
            label: name(p),
            lines: p.sd.clone(),
        }));
    }
    list.sort_by(|a, b| a.label.cmp(&b.label));
    small.sort_by(|a, b| a.label.cmp(&b.label));
    if let Some((attribute, _)) = total(ty) {
        let line = format!("This is a hybrid node containing all additions to {attribute}");
        list.insert(
            0,
            Wanted {
                id: format!("total_{}", attribute.to_lowercase()),
                label: format!("Total {attribute}"),
                lines: vec![line],
            },
        );
    }
    list.extend(small);
    list
}

/// What Reclaimed Malevolence can put in an ascendancy (PoB's "Required ascendancy outcome").
pub fn ascendancy_outcomes(data: &TimelessData) -> Vec<Wanted> {
    let found = data.nodes.iter().filter(|p| is_ascendancy(&p.id));
    let mut list: Vec<Wanted> = found
        .map(|p| Wanted {
            id: p.id.clone(),
            label: p.name.clone().unwrap_or_default(),
            lines: p.sd.clone(),
        })
        .collect();
    list.sort_by(|a, b| a.label.cmp(&b.label));
    list
}

/// What a passive's two weights stand for (PoB's `getLegionStatLabels`): how many stats it has,
/// and their labels.
pub fn weight_labels(data: &TimelessData, ty: u8, id: &str) -> (usize, String, String) {
    let none = || "None".to_string();
    let all = || data.nodes.iter().chain(&data.additions);
    let Some(p) = all().find(|p| p.id == id) else { return (0, none(), none()) };
    let count = if ty >= ABYSS_FIRST { p.sorted_stats.len() } else { p.sd.len() };
    let first = p.sd.first().cloned().unwrap_or_else(none);
    if count > p.sd.len() {
        return (count, format!("Minimum value: {first}"), format!("Maximum value: {first}"));
    }
    let label = if count == 1 { p.sd.join(" + ") } else { first };
    (count, label, p.sd.get(1).cloned().unwrap_or_else(none))
}

/// A jewel socket to search.
#[derive(Debug, Clone, PartialEq)]
pub struct Socket {
    pub id: u32,
    /// The nearest keystone, or the class at the start of the tree.
    pub keystone: String,
    /// `# ` first when it's allocated.
    pub label: String,
}

/// The tree's jewel sockets, by label.
pub fn sockets(build: &Build, ctx: &LoadContext<'_>) -> Vec<Socket> {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let Some(spec) = spec else { return Vec::new() };
    let Some(tree) = ctx.tree(&spec.tree_version) else { return Vec::new() };
    let graph = &tree.graph;
    let layout = TreeLayout::from_raw(&tree.raw);
    let at = |id: u32| layout.node(id).map(|n| (n.x, n.y));
    let near = |id: u32| {
        let (x, y) = at(id)?;
        let nodes = graph.radius.socket(id, 3)?.iter();
        let keystones = nodes.filter_map(|n| {
            let node = graph.nodes.get(n).filter(|n| n.kind == NodeKind::Keystone)?;
            let (kx, ky) = at(*n)?;
            Some(((kx - x).hypot(ky - y), &node.name))
        });
        keystones.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, name)| name.clone())
    };
    let mut out: Vec<Socket> = graph
        .nodes
        .values()
        .filter(|n| n.kind == NodeKind::JewelSocket && n.name != "Charm Socket")
        .map(|n| {
            let keystone = match n.id {
                26725 => "Marauder".into(),
                54127 => "Duelist".into(),
                7960 => "Templar/Witch".into(),
                id => near(id).unwrap_or_else(|| "Unknown".into()),
            };
            let mark = if spec.spec.alloc.contains(&n.id) { "# " } else { "" };
            Socket { id: n.id, label: format!("{mark}{keystone}: {}", n.id), keystone }
        })
        .collect();
    out.sort_by(|a, b| a.label.cmp(&b.label));
    out
}

/// What to search for: the popup's controls.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// The jewel type, 1 to 11.
    pub jewel: u8,
    /// The socket, or `None` for all of them.
    pub socket: Option<u32>,
    /// Only count passives that are allocated, or at most `distance` points away.
    pub filter: bool,
    pub distance: u32,
    /// The wanted passives, one per line: `id, weight, second weight, minimum`.
    pub list: String,
    /// More of them, for passives `list` doesn't have.
    pub fallback: String,
    /// The least total a result may have.
    pub minimum: Option<f64>,
    /// Allocated notables the jewel must not replace, by name, out of [`protectable`].
    pub protected: BTreeSet<String>,
}

/// A wanted passive as it was searched for.
#[derive(Debug, Clone, PartialEq)]
pub struct Desired {
    /// The passive's id; `totalStat` for a "Total ..." entry.
    pub id: String,
    pub name: String,
    pub weight: f64,
    pub weight2: f64,
}

/// What a seed gives of one wanted passive.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Its place in [`Results::desired`].
    pub desired: usize,
    pub weight: f64,
    /// The passives of the tree that become it.
    pub nodes: Vec<u32>,
}

/// A seed that scored.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub seed: u32,
    /// The socket's place in [`Results::sockets`].
    pub socket: usize,
    pub total: f64,
    pub found: Vec<Found>,
}

/// A search's results, best first.
#[derive(Debug, Clone, Default)]
pub struct Results {
    pub jewel: u8,
    /// Whether all sockets were searched, so rows name theirs.
    pub all_sockets: bool,
    pub sockets: Vec<Socket>,
    pub desired: Vec<Desired>,
    pub hits: Vec<Hit>,
}

const TOTAL: &str = "totalStat";

/// The wanted passives of a search, and the least weight some must reach.
struct Goals {
    desired: Vec<Desired>,
    minimums: Vec<(usize, f64)>,
}

fn rows(text: &str) -> Vec<Vec<&str>> {
    let split = |c: char| c == ',' || c.is_ascii_whitespace() || c == '\x0b';
    text.split(['\r', '\n'])
        .map(|line| line.split(split).filter(|part| !part.is_empty()).collect())
        .filter(|row: &Vec<&str>| !row.is_empty())
        .collect()
}

fn goals(data: &TimelessData, s: &Settings, protects: bool, protectable: usize) -> Goals {
    let ty = s.jewel;
    let list = rows(&s.list);
    let mut all = list.clone();
    all.extend(rows(&s.fallback).into_iter().filter(|r| !list.iter().any(|l| l[0] == r[0])));
    let few = all.len() < protectable;
    let mut out = Goals { desired: Vec::new(), minimums: Vec::new() };
    for row in all.iter().filter(|r| r.len() > 1) {
        let is_total =
            total(ty).is_some_and(|(a, _)| row[0] == format!("total_{}", a.to_lowercase()));
        let node = || data.nodes.iter().find(|p| p.id == row[0]).map(|p| (p, false));
        let addition = || data.additions.iter().find(|p| p.id == row[0]).map(|p| (p, true));
        let (id, name, single) = if is_total {
            (TOTAL, total(ty).map_or("", |t| t.0).to_string(), false)
        } else if let Some((p, added)) = node().or_else(addition) {
            // The first jewels' passives have one weight, Glorious Vanity's own passives two.
            let single = ty < ABYSS_FIRST && (added || ty != GLORIOUS_VANITY);
            (row[0], p.sd.join(" + "), single)
        } else {
            continue;
        };
        let required = row.contains(&"required");
        let number = |i: usize| match row.get(i) {
            Some(&"required") => Some(0.0),
            Some(text) => pob_modparser::tonumber(text),
            None => None,
        };
        let plain = |i: usize| row.get(i).and_then(|t| pob_modparser::tonumber(t));
        let weight =
            if single { plain(1).or(plain(2)).unwrap_or(1.0) } else { number(1).unwrap_or(0.001) };
        let weight2 = number(2).unwrap_or(0.001);
        // PoB stops with an error when a weight is "required" and the minimum is a number (see
        // docs/upstream-quirks.md, Q89).
        let minimum = number(3).unwrap_or(0.0).max(if required { 0.001 } else { 0.0 });
        let new = Desired { id: id.to_string(), name, weight, weight2 };
        let at = match out.desired.iter().position(|d| d.id == new.id) {
            Some(i) => {
                out.desired[i] = new;
                i
            }
            None => {
                out.desired.push(new);
                out.desired.len() - 1
            }
        };
        if minimum > 0.0 {
            out.minimums.push((at, minimum));
        }
        // PoB asks for one of each wanted passive then, if there is room for them.
        if protects && few {
            out.minimums.push((at, 1.0));
        }
    }
    out
}

/// The tree around the search: which passives count.
struct Tree<'a> {
    spec: &'a pob_build::model::Spec,
    graph: &'a pob_tree::TreeGraph,
    starts: BTreeSet<u32>,
    granted: &'a BTreeSet<u32>,
    /// Distances from the allocated passives, made when the filter needs them.
    distances: HashMap<u32, u32>,
}

impl Tree<'_> {
    fn allocated(&self, id: u32) -> bool {
        self.granted.contains(&id) || self.spec.spec.alloc.contains(&id)
    }

    /// Whether the filter lets a passive count.
    fn passes(&self, s: &Settings, id: u32) -> bool {
        !s.filter
            || self.allocated(id)
            || (s.distance > 0 && self.distances.get(&id).copied().unwrap_or(1000) <= s.distance)
    }

    /// Whether a jewel can change what a passive gives.
    fn scores(&self, id: u32) -> bool {
        !self.starts.contains(&id)
            && self.graph.nodes.get(&id).is_some_and(|n| {
                !matches!(n.kind, NodeKind::JewelSocket | NodeKind::Keystone | NodeKind::ClassStart)
            })
    }

    fn name(&self, id: u32) -> &str {
        self.graph.nodes.get(&id).map_or("", |n| &n.name)
    }

    fn ascendancy(&self) -> &str {
        let names = self.graph.class_ascendancy_names.get(usize::from(self.spec.spec.class_id));
        let at = usize::from(self.spec.spec.ascend_id).checked_sub(1);
        names.zip(at).and_then(|(n, i)| n.get(i)).map_or("None", String::as_str)
    }
}

/// The allocated notables that can be protected from the jewel, by name (PoB's
/// `setAllocatedNodes`): those near the socket, or the ascendancy's for Reclaimed Malevolence.
/// `granted` are the passives items grant.
pub fn protectable(
    build: &Build,
    ctx: &LoadContext<'_>,
    granted: &BTreeSet<u32>,
    ty: u8,
    socket: Option<u32>,
) -> Vec<String> {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let (Some(spec), Some(socket)) = (spec, socket) else { return Vec::new() };
    let Some(data) = ctx.tree(&spec.tree_version) else { return Vec::new() };
    let graph = &data.graph;
    let tree = Tree { spec, graph, starts: BTreeSet::new(), granted, distances: HashMap::new() };
    let notable = |id: &&u32| graph.nodes.get(id).is_some_and(|n| n.kind == NodeKind::Notable);
    let mut names: Vec<String> = if ty == ZORATH {
        let own = |id: &&u32| {
            graph.nodes.get(id).is_some_and(|n| n.ascendancy.as_deref() == Some(tree.ascendancy()))
        };
        let nodes = spec.spec.alloc.iter().filter(notable).filter(own);
        nodes.map(|id| tree.name(*id).to_string()).collect()
    } else {
        let near = graph.radius.socket(socket, 3).into_iter().flatten();
        let nodes = near.filter(notable).filter(|id| tree.allocated(**id));
        nodes.map(|id| tree.name(*id).to_string()).collect()
    };
    names.sort();
    names
}

/// The passives items grant (PoB's `mainEnv.grantedPassives`), which count as allocated.
pub fn granted_passives(build: &Build, ctx: &LoadContext<'_>) -> BTreeSet<u32> {
    MiscCalculator::new(build, ctx).base.granted_passives.clone()
}

/// One seed while it's being scored.
#[derive(Clone, Default)]
struct Score {
    total: f64,
    found: Vec<Found>,
    /// It replaces a protected passive.
    dead: bool,
}

impl Score {
    fn add(&mut self, desired: usize, weight: f64, node: u32) {
        self.total += weight;
        match self.found.iter_mut().find(|f| f.desired == desired) {
            Some(f) => {
                f.weight += weight;
                f.nodes.push(node);
            }
            None => self.found.push(Found { desired, weight, nodes: vec![node] }),
        }
    }
}

/// Runs the search. `None` when the socket can't be searched: Reclaimed Malevolence needs a
/// path of allocated passives from its socket to the class start.
pub fn search(
    build: &Build,
    ctx: &LoadContext<'_>,
    granted: &BTreeSet<u32>,
    s: &Settings,
) -> Option<Results> {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1))?;
    let data = ctx.tree(&spec.tree_version)?;
    let graph = &data.graph;
    let distances =
        if s.filter && s.distance > 0 { spec.spec.paths(graph).dist } else { HashMap::new() };
    let starts = graph.class_starts.iter().copied().collect();
    let tree = Tree { spec, graph, starts, granted, distances };
    let all = sockets(build, ctx);
    let legion = &ctx.game.timeless;
    let protects = s.jewel == MILITANT_FAITH && !s.protected.is_empty();
    let offered = protectable(build, ctx, granted, s.jewel, s.socket);
    let checked = offered.iter().filter(|n| s.protected.contains(*n)).count();
    let mut goals = goals(legion, s, protects && checked < offered.len(), offered.len());
    let mut out = Results {
        jewel: s.jewel,
        all_sockets: s.socket.is_none(),
        sockets: all.into_iter().filter(|x| s.socket.is_none_or(|id| id == x.id)).collect(),
        ..Results::default()
    };
    // Counted only for a "Total ..." entry the user asked for.
    let wants_total = goals.desired.iter().any(|d| d.id == TOTAL);
    let has_protected = |socket: u32| {
        let near = graph.radius.socket(socket, 3).into_iter().flatten();
        near.filter(|id| tree.scores(**id) && tree.passes(s, **id))
            .any(|id| s.protected.contains(tree.name(*id)))
    };
    if protects && !wants_total && out.sockets.iter().any(|x| has_protected(x.id)) {
        // A small weight: the wanted passives decide the order.
        let name = "Devotion".to_string();
        goals.desired.push(Desired { id: TOTAL.into(), name, weight: 0.1, weight2: 0.0 });
    }
    let mut searched = false;
    for i in 0..out.sockets.len() {
        let Some(scores) = score_socket(ctx, &tree, s, &goals, out.sockets[i].id, wants_total)
        else {
            continue;
        };
        searched = true;
        let good = scores.into_iter().filter(|(_, score)| {
            !score.dead
                && score.total > 0.0
                && s.minimum.is_none_or(|m| score.total >= m)
                && goals.minimums.iter().all(|(at, least)| {
                    let found = score.found.iter().find(|f| f.desired == *at);
                    found.map_or(0.0, |f| f.weight) >= *least
                })
        });
        out.hits.extend(good.map(|(seed, mut score)| {
            score.found.sort_by_key(|f| f.desired);
            Hit { seed, socket: i, total: score.total, found: score.found }
        }));
    }
    if !searched && s.socket.is_some() {
        return None;
    }
    out.desired = goals.desired;
    // The sockets are in order of their labels, PoB's second criterion. PoB leaves the rest in no
    // fixed order; this sorts it by seed.
    out.hits.sort_by(|a, b| {
        b.total.total_cmp(&a.total).then(a.socket.cmp(&b.socket)).then(a.seed.cmp(&b.seed))
    });
    Some(out)
}

/// Every seed's score for one socket (PoB's `searchSingleSocket`).
fn score_socket(
    ctx: &LoadContext<'_>,
    tree: &Tree<'_>,
    s: &Settings,
    goals: &Goals,
    socket: u32,
    wants_total: bool,
) -> Option<Vec<(u32, Score)>> {
    let (data, tables) = (&ctx.game.timeless, &ctx.game.timeless_tables);
    let ty = s.jewel;
    let near = tree.graph.radius.socket(socket, 3)?;
    let total_at = goals.desired.iter().position(|d| d.id == TOTAL);
    let counted = total(ty).map_or(&[][..], |t| t.1);
    // What each passive of the tables counts for, by global id.
    let wanted: Vec<Option<usize>> = data
        .additions
        .iter()
        .chain(&data.nodes)
        .map(|p| match total_at {
            Some(at) if counted.contains(&p.id.as_str()) => Some(at),
            _ => goals.desired.iter().position(|d| d.id == p.id),
        })
        .collect();
    let additions = data.additions.len();
    let wants = |id: u32| wanted.get(id as usize).copied().flatten();
    let passive = |id: u32| match (id as usize).checked_sub(additions) {
        Some(i) => data.nodes.get(i),
        None => data.additions.get(id as usize),
    };
    let &(min, max) = data.seeds.get(&ty)?;
    let step = if ty == ELEGANT_HUBRIS { 20 } else { 1 };
    let mut seeds: Vec<(u32, Score)> =
        (min..=max).map(|seed| (seed * step, Score::default())).collect();

    if ty >= ABYSS_FIRST {
        let path = if ty == ZORATH {
            Some(tree.spec.spec.shortest_path_to_class_start(tree.graph, socket)?)
        } else {
            None
        };
        let zorath = path.as_ref().map(|p| (p, tree.ascendancy()));
        tables.read_abyss_all(data, ty, socket, zorath, |seed, nodes| {
            let Some((_, score)) = seeds.get_mut((seed / step - min) as usize) else { return };
            for (&id, parts) in nodes.iter().filter(|(id, _)| tree.scores(**id)) {
                let own = tree.graph.nodes.get(&id).is_some_and(|n| n.ascendancy.is_some());
                if own && s.protected.contains(tree.name(id)) {
                    score.dead = true;
                    return;
                }
                if path.is_none() && !tree.passes(s, id) {
                    continue;
                }
                for part in parts {
                    let Some(at) = wants(part.id) else { continue };
                    let Some(p) = passive(part.id) else { continue };
                    let d = &goals.desired[at];
                    let mut weight = d.weight * roll(part, p, 1).unwrap_or(1.0);
                    if p.stats.values().any(|st| st.index == 2) {
                        weight += d.weight2 * roll(part, p, 2).unwrap_or(1.0);
                    }
                    score.add(at, weight, id);
                }
            }
        });
        return Some(seeds);
    }

    // Small passives only count for a "Total ..." entry: how many attributes and others.
    let (mut attributes, mut others) = (0.0, 0.0);
    for &id in near.iter().filter(|id| tree.scores(**id) && tree.passes(s, **id)) {
        let notable = tree.graph.nodes.get(&id).is_some_and(|n| n.kind == NodeKind::Notable);
        if !notable && ty != GLORIOUS_VANITY {
            if wants_total {
                let attribute = ["Strength", "Intelligence", "Dexterity"].contains(&tree.name(id));
                *(if attribute { &mut attributes } else { &mut others }) += 1.0;
            }
            continue;
        }
        let protected = ty == MILITANT_FAITH && s.protected.contains(tree.name(id));
        tables.read_all(data, ty, id, |seed, entry| {
            let (Some((_, score)), Some(&first)) =
                (seeds.get_mut((seed / step - min) as usize), entry.first())
            else {
                return;
            };
            if protected && first as usize >= additions {
                score.dead = true;
                return;
            }
            if ty != GLORIOUS_VANITY {
                if let Some(at) = wants(first) {
                    score.add(at, goals.desired[at].weight, id);
                }
                return;
            }
            if entry.len() < 4 {
                // One passive in place of another, with one or two rolls.
                let (Some(at), Some(p)) = (wants(first), passive(first)) else { return };
                let d = &goals.desired[at];
                let value = |stat: usize| {
                    let index = p.stats.get(p.sorted_stats.get(stat)?)?.index;
                    Some(f64::from(entry.get(index).copied().unwrap_or(0)))
                };
                let weight =
                    d.weight * value(0).unwrap_or(0.0) + value(1).map_or(0.0, |v| d.weight2 * v);
                score.add(at, weight, id);
                return;
            }
            let (ids, rolls) = entry.split_at(entry.len() / 2);
            for (added, roll) in ids.iter().zip(rolls) {
                if let Some(at) = wants(*added).filter(|_| (*added as usize) < additions) {
                    score.add(at, goals.desired[at].weight * f64::from(*roll), id);
                }
            }
        });
    }
    if let Some(at) = total_at {
        // What each kind of passive gets: a small one, an attribute, and a notable (times more
        // than the 1 it has counted for so far).
        let (small, attribute, more) =
            if ty == MILITANT_FAITH { (5.0, 10.0, 4.0) } else { (4.0, 2.0, 19.0) };
        let fixed = goals.desired[at].weight * (small * others + attribute * attributes);
        for (_, score) in &mut seeds {
            let i = score.found.iter().position(|f| f.desired == at).unwrap_or_else(|| {
                score.found.push(Found { desired: at, weight: 0.0, nodes: Vec::new() });
                score.found.len() - 1
            });
            let added = fixed + score.found[i].weight * more;
            score.found[i].weight += added;
            score.total += added;
        }
    }
    Some(seeds)
}

/// PoB's `getAbyssJewelComponentRoll`: the roll of a passive's first or second stat.
fn roll(part: &AbyssComponent, p: &LegionPassive, index: usize) -> Option<f64> {
    let stat = p.stats.values().find(|s| s.index == index)?;
    let roll = *part.rolls.get(index - 1)?;
    // A "reduced" stat is stored as a negative number.
    Some(if roll < 0.0 && stat.min >= 0.0 { -roll } else { roll })
}

/// PoB's `formatSearchValue`: a weight with two decimals, with spaces for the digits it lacks.
fn format_weight(value: f64) -> String {
    let mut text = format!(" {value:06.2}");
    for (pattern, with) in [
        (" 0", "   "),
        (" 0", "   "),
        (".0 ", "    "),
        (".0 ", "    "),
        ("  %.", "0."),
        ("%.([0-9])0", ".%1  "),
    ] {
        if let Ok((t, _)) = pob_lua_pattern::str::gsub(&text, pattern, with) {
            text = t;
        }
    }
    text
}

impl Results {
    /// A result's row in the list: its seed, then the weight of each wanted passive.
    pub fn label(&self, hit: &Hit) -> String {
        let indent = match (self.jewel, hit.seed) {
            (1 | 3 | 7.., 0..1000) | (4, 0..10_000) => "  ",
            (1 | 3 | 4 | 7.., _) => "",
            (_, 0..10_000) => "    ",
            (_, 0..100_000) => "  ",
            _ => "",
        };
        let socket = match self.sockets.get(hit.socket) {
            Some(s) if self.all_sockets => format!("{} | ", s.label),
            _ => String::new(),
        };
        let mut out = format!("{indent}{socket}{}:", hit.seed);
        for i in 0..self.desired.len().min(8) {
            match hit.found.iter().find(|f| f.desired == i) {
                Some(_) if i == 7 => out.push_str(" ..."),
                Some(f) => out.push_str(&format_weight(f.weight)),
                None if i == 7 => {}
                None => out.push_str("     0     "),
            }
        }
        out
    }

    /// The lines of a result's tooltip, before the item's stat differences. `allocate` is
    /// whether adding the jewel also puts it in its socket.
    pub fn tooltip(
        &self,
        build: &Build,
        ctx: &LoadContext<'_>,
        hit: &Hit,
        allocate: bool,
    ) -> Vec<String> {
        let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
        let tree = spec.and_then(|s| ctx.tree(&s.tree_version));
        let mut out = vec!["^7Double click to add this jewel to your build.".to_string()];
        if let Some(socket) = self.sockets.get(hit.socket).filter(|_| allocate) {
            out.push(if spec.is_some_and(|s| s.spec.alloc.contains(&socket.id)) {
                format!("^7It will be socketed into {}.", socket.label)
            } else {
                format!(
                    "{}That jewel socket is not allocated, so the jewel will only be added to \
                     your items.",
                    colors::WARNING
                )
            });
        }
        if !hit.found.is_empty() {
            out.push("^7Node List:".into());
        }
        for f in &hit.found {
            let name = |id: &u32| tree.as_ref()?.graph.nodes.get(id).map(|n| n.name.clone());
            let names: Vec<String> = f.nodes.iter().filter_map(name).collect();
            let names =
                if names.is_empty() { "None".into() } else { names.join("\n                ") };
            let wanted = self.desired.get(f.desired).map_or("", |d| &d.name);
            out.push(format!("^7        {wanted}:\n^8                {names}"));
        }
        out.push(format!("^7Combined Node Weight: {}", fmt_num(hit.total)));
        out
    }

    /// The jewel of a result, as item text (PoB's `GetJewelItem`). `conqueror` counts from 1 in
    /// [`JewelKind::conquerors`], `devotion` are Militant Faith's extra stats as places in
    /// [`DEVOTION`].
    ///
    /// For "Any" extra stats PoB takes random ones; this takes them from the seed, so a result
    /// always gives the same jewel.
    pub fn item_text(&self, hit: &Hit, conqueror: usize, devotion: [usize; 2]) -> String {
        let kind = jewel(self.jewel);
        let seed = hit.seed;
        let place = self
            .sockets
            .get(hit.socket)
            .map_or("Unknown", |s| if self.all_sockets { &s.label } else { &s.keystone });
        let title = format!("{} [{seed}; {}; {place}]\n", kind.label, fmt_num(hit.total));
        if self.jewel >= ABYSS_FIRST {
            let (base, line) = match self.jewel {
                7 => ("Murderous", format!("Subjugating {seed} souls in the thrall of Tecrod")),
                8 => ("Searching", format!("Subjugating {seed} souls in the thrall of Ulaman")),
                9 => ("Hypnotic", format!("Subjugating {seed} souls in the thrall of Kurgal")),
                10 => ("Ghastly", format!("Subjugating {seed} souls in the thrall of Amanamu")),
                _ => {
                    ("Assembled", format!("Binding {seed} souls to phylacteries to sustain Zorath"))
                }
            };
            return format!(
                "{title}{base} Eye Jewel\nLeague: Allflame\nLimited to: 1 Historic\n\
                 Implicits: 0\n{line}\nPassives affected are Conquered by the Abyssal\nHistoric\n"
            );
        }
        let (before, after, by) = match self.jewel {
            1 => ("Bathed in the blood of", "sacrificed in the name of", "Vaal"),
            2 => ("Commanded leadership over", "warriors under", "Karui"),
            3 => ("Denoted service of", "dekhara in the akhara of", "Maraketh"),
            4 => ("Carved to glorify", "new faithful converted by High Templar", "Templars"),
            5 => ("Commissioned", "coins to commemorate", "Eternal Empire"),
            _ => ("Remembrancing", "songworthy deeds by the line of", "Kalguur"),
        };
        let faith = self.jewel == MILITANT_FAITH;
        let conquerors = &kind.conquerors[1..];
        let mut out = title;
        out.push_str("Timeless Jewel\nLeague: Legion\nLimited to: 1 Historic\n");
        if faith {
            out.push_str("Has Alt Variant: true\nHas Alt Variant Two: true\n");
        }
        for c in conquerors {
            out.push_str(&format!("Variant: {c}\n"));
        }
        if faith {
            let mut stats = DEVOTION;
            stats.sort_by_key(|(id, _)| *id);
            for (_, name) in &stats[1..] {
                out.push_str(&format!("Variant: {name}\n"));
            }
        }
        // PoB has an empty line here when a conqueror is chosen, or after its text for "Any".
        let variant = conqueror.saturating_sub(1).max(1);
        let end = if conqueror > 1 { "\n\n" } else { "\n" };
        out.push_str(&format!("Selected Variant: {variant}{end}"));
        if faith {
            let chosen = |i: usize, any: u32| match DEVOTION.get(devotion[i].wrapping_sub(1)) {
                Some((id, _)) if *id != 1 => u32::from(*id),
                _ => 2 + any % 16,
            };
            let (mut a, b) = (chosen(0, seed), chosen(1, seed / 16));
            if a == b {
                a = a % 16 + 2;
            }
            out.push_str(&format!("Selected Alt Variant: {}\n", a + 2));
            out.push_str(&format!("Selected Alt Variant Two: {}\n", b + 2));
        }
        out.push_str("Radius: Large\nImplicits: 0\n");
        for (i, c) in conquerors.iter().enumerate() {
            let name = c.split(" (").next().unwrap_or(c);
            out.push_str(&format!("{{variant:{}}}{before} {seed} {after} {name}\n", i + 1));
        }
        if faith {
            for (i, line) in DEVOTION_LINES.iter().enumerate() {
                out.push_str(&format!("{{variant:{}}}{line} per 10 Devotion\n", i + 4));
            }
        }
        out.push_str(&format!("Passives in radius are Conquered by the {by}\nHistoric\n"));
        out
    }
}

/// Militant Faith's extra stats, from number 2 on.
const DEVOTION_LINES: [&str; 16] = [
    "4% increased Totem Damage",
    "4% increased Brand Damage",
    "Channelling Skills deal 4% increased Damage",
    "4% increased Area Damage",
    "4% increased Elemental Damage",
    "+2% to all Elemental Resistances",
    "3% increased Effect of non-Damaging Ailments on Enemies",
    "4% reduced Elemental Ailment Duration on you",
    "4% reduced Duration of Curses on you",
    "1% increased Minion Attack and Cast Speed",
    "Minions have +60 to Accuracy Rating",
    "Regenerate 0.6 Mana per Second",
    "1% reduced Mana Cost of Skills",
    "1% increased effect of Non-Curse Auras",
    "3% increased Defences from Equipped Shield",
    "3% increased Mana Cost Efficiency",
];

/// One calculation for the fallback weights: a passive's mods, and what to divide the gain by.
struct Weighing {
    mods: Vec<Mod>,
    divisor: f64,
}

/// What to calculate for a passive (PoB's `setupFallbackWeights`): one entry, or one per stat.
fn weighings(data: &TimelessData, ty: u8, id: &str) -> Vec<Weighing> {
    let counted: &[&str] = match total(ty) {
        Some((_, ids)) if id.starts_with("total_") => ids,
        _ => &[],
    };
    let is = |p: &&LegionPassive| p.id == id || counted.contains(&p.id.as_str());
    let node = data.nodes.iter().find(is);
    let Some(p) = node.or_else(|| data.additions.iter().find(is)) else { return Vec::new() };
    let parse = |line: &str| {
        let parsed =
            pob_modparser::parse_mod_ordered(line, &mut pob_modparser::ParseStats::default());
        parsed.ok().and_then(|p| p.mods).unwrap_or_default()
    };
    let whole = || pob_tree::stats::process_stats_named(&p.id, &p.sd, None).mods;
    let rolls = ty == GLORIOUS_VANITY || ty >= ABYSS_FIRST;
    if rolls && p.sorted_stats.len() > 1 {
        return p.stat_lines.iter().map(|l| Weighing { mods: parse(l), divisor: 100.0 }).collect();
    }
    let original = p.sd.first().cloned().unwrap_or_default();
    let mut line = original.clone();
    if rolls {
        for (key, stat) in &p.stats {
            line = pob_tree::timeless::roll_line(&line, key, stat, Some(100.0));
        }
    }
    let mods = if node.is_some() && (!rolls || (line == original && p.sd.len() > 1)) {
        whole()
    } else {
        parse(&line)
    };
    let first = mods.first().and_then(|m| m.value.as_number());
    let divisor = match first {
        Some(value) if !rolls && !counted.is_empty() => value,
        _ if line != original => 100.0,
        _ => 1.0,
    };
    vec![Weighing { mods, divisor }]
}

/// The list of fallback weights: what each passive of a jewel type gives of `stat`, in
/// hundredths of what the build has, per point of the passive's roll.
pub fn fallback_weights(
    build: &Build,
    ctx: &LoadContext<'_>,
    ty: u8,
    stat: &PowerStat,
    progress: &Progress,
) -> String {
    let data = &ctx.game.timeless;
    let passives = wanted_passives(data, ty);
    let all: Vec<(usize, usize, Weighing)> = passives
        .iter()
        .enumerate()
        .flat_map(|(i, p)| {
            // Only the first two stats have a weight.
            let stats = weighings(data, ty, &p.id).into_iter().take(2).enumerate();
            stats.map(move |(n, w)| (i, n, w))
        })
        .collect();
    let gains = for_each_calculator(
        build,
        ctx,
        &all,
        progress,
        |calc| stat_value(&Outputs::of(&calc.base), stat),
        |calc, &base, (_, _, w)| {
            if base == 0.0 {
                return Some(0.0);
            }
            let ov = CalcOverride { extra_passive: w.mods.clone(), ..CalcOverride::default() };
            let with = stat_value(&Outputs::of(&calc.calc(ov, true)), stat);
            Some((with - base) / base.abs() / w.divisor)
        },
    );
    let mut weights = vec![[0.0; 2]; passives.len()];
    for ((i, n, _), gain) in all.iter().zip(gains) {
        weights[*i][*n] = gain.unwrap_or(0.0);
    }
    let rows = passives.iter().zip(weights).filter(|(_, w)| w[0] != 0.0 || w[1] != 0.0);
    let text = |w: f64| fmt_num(round_dec(w * 100.0, 3));
    let lines = rows.map(|(p, w)| format!("{}, {}, {}, 0", p.id, text(w[0]), text(w[1])));
    lines.collect::<Vec<_>>().join("\n")
}

/// The weights and minimum a passive has in a list, as written there, or `None` when the list
/// doesn't have it.
pub fn listed_weights(list: &str, id: &str) -> Option<[String; 3]> {
    let row = rows(list).into_iter().find(|r| r[0] == id)?;
    Some([1, 2, 3].map(|i| row.get(i).unwrap_or(&"0").to_string()))
}

/// A list with a passive's weights and minimum changed.
pub fn with_weights(list: &str, id: &str, weights: &[String; 3]) -> String {
    let line = |row: Vec<&str>| {
        if row[0] == id { format!("{id}, {}", weights.join(", ")) } else { row.join(", ") }
    };
    rows(list).into_iter().map(line).collect::<Vec<_>>().join("\n")
}

/// A list where `outcome` is the only thing wanted of the ascendancy (PoB's "Required ascendancy
/// outcome"); `None` for any.
pub fn with_outcome(list: &str, outcome: Option<&str>) -> String {
    let kept = rows(list).into_iter().filter(|r| !is_ascendancy(r[0])).map(|r| r.join(", "));
    let wanted = outcome.map(|id| format!("{id}, 1, 0, 1"));
    kept.chain(wanted).collect::<Vec<_>>().join("\n")
}

/// The ascendancy outcome a list asks for.
pub fn listed_outcome(list: &str) -> Option<String> {
    rows(list).into_iter().rev().find(|r| is_ascendancy(r[0])).map(|r| r[0].to_string())
}
