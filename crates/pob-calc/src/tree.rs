//! The passive tree in the calculation: a port of PoB's `calcs.buildModListForNode` and
//! `calcs.buildModListForNodeList` (`CalcSetup.lua`), the tree part of `calcs.initEnv`, and
//! `modLib.mergeKeystones` (`ModTools.lua`).
//!
//! Each allocated node gives its mods: a keystone gives a `Keystone` list mod (its mods are
//! merged later, in `perform`), a mastery its selected effect's, a tattooed node the tattoo's,
//! and a cluster jewel node its own. Radius jewels change the nodes in their radius in two
//! passes, look at unallocated nodes there too, and can add mods once every node is done.
//!
//! Nodes can also grant skills and let kills explode; the skill setup ([`crate::skills`]) turns
//! those into socket groups.
//!
//! Timeless jewels change passives before any of that: a conquered node stands in for the tree's
//! (see `pob_tree::timeless`), and other jewels that change nodes leave it alone.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use pob_build::model::{Build, ClusterGraph, Conquered, Keystones, LoadContext, Spec, TreeData};
use pob_modparser::lua_rt::LV;
use pob_modparser::{JewelFunc, JewelNode};
use pob_mods::{ListValue, Mod, ModList, ModQuery, ModStorage, ModValue};
use pob_tree::NodeKind;
use pob_tree::spec::TreeGraph;
use pob_tree::stats::{NodeStats, process_stats, process_stats_named};
use pob_tree::timeless::{NodeState, PassiveLook, TimelessJewel, jewel_type};
use pob_types::ModType;
use serde_json::Value;

use crate::tools::names;

/// What the tree adds to a calculation.
#[derive(Debug, Clone, Default)]
pub struct TreeMods {
    /// The allocated nodes' mods.
    pub mods: Vec<Mod>,
    /// Allocated notables, keystones and masteries, and masteries per mastery type.
    pub notables: u32,
    pub keystones: u32,
    pub masteries: u32,
    pub mastery_types: BTreeMap<String, u32>,
    /// Allocated tattooed nodes per tattoo type (`overrideType`).
    pub tattoo_types: BTreeMap<String, u32>,
    /// The skills the nodes grant (PoB's `env.grantedSkillsNodes`). PoB walks the nodes in hash
    /// order; this walks them by id.
    pub granted_skills: Vec<crate::skills::GrantedSkill>,
    /// Nodes whose kills can explode (part of PoB's `env.explodeSources`).
    pub explode_nodes: Vec<u32>,
}

/// The function a radius jewel runs.
#[derive(Debug, Clone)]
pub enum RadiusFunc {
    /// PoB's default for a jewel with a radius but no functions; it only tallies the
    /// attributes in its radius for the tooltip, so it changes no mods.
    Default,
    /// A `JewelFunc` mod of the jewel.
    Jewel(pob_mods::JewelFuncRef),
    /// An `ExtraJewelFunc` from passives ("jewels cause ... in their radius").
    Extra(pob_mods::ExtraJewelFuncRef),
}

/// A radius jewel as setup lists it (PoB's `env.radiusJewelList` entry).
#[derive(Debug, Clone)]
pub struct RadiusJewel {
    /// The socket holding the jewel.
    pub socket: u32,
    /// The nodes in its radius.
    pub nodes: BTreeSet<u32>,
    /// `Other`, `Self`, `SelfUnalloc` or `Threshold`.
    pub kind: String,
    pub func: RadiusFunc,
}

/// A radius jewel ready to run: its function and its data table (PoB's `rad.data`).
struct Running<'r> {
    rad: &'r RadiusJewel,
    func: Option<JewelFunc>,
    data: LV,
}

/// A build's passive tree as the calculation sees it: the tree data and allocation, the graph
/// with the cluster jewel nodes, and the tattoos.
pub struct TreeView<'t> {
    pub tree: &'t TreeData,
    pub spec: &'t Spec,
    /// The tree with the cluster jewels' nodes added, if there are any.
    clusters: Option<Arc<ClusterGraph>>,
    /// Tattooed nodes (PoB's `hashOverrides`): the tattoo's name and mods replace the node's.
    tattoos: BTreeMap<u32, NodeState>,
    /// The nodes timeless jewels conquered, tattooed ones included.
    conquered: Arc<Conquered>,
    /// The allocated nodes: the spec's, with the calculation's override applied (PoB's
    /// `override.addNodes` and `removeNodes`).
    alloc: BTreeSet<u32>,
    /// The override's nodes added (not already allocated) and removed (allocated).
    added: BTreeSet<u32>,
    removed: BTreeSet<u32>,
    /// The override's mastery effects for added mastery nodes.
    mastery_override: BTreeMap<u32, u32>,
    /// The override's passive that isn't on the tree.
    extra_passive: Vec<Mod>,
}

impl<'t> TreeView<'t> {
    /// Builds the view: the cluster jewel subgraphs (like PoB's `BuildClusterJewelGraphs`) and
    /// the tattoos' mods.
    pub fn new(
        build: &Build,
        ctx: &LoadContext<'_>,
        spec: &'t Spec,
        tree: &'t TreeData,
        calc_override: &crate::env::CalcOverride,
    ) -> Self {
        let clusters = cluster_graph(build, ctx, spec, tree);
        let graph = clusters.as_ref().map_or(&tree.graph, |c| &c.graph);
        let tattoo_data = ctx.game.tables.get("tattoo_passives.json");
        let tattoos: BTreeMap<u32, NodeState> = spec
            .overrides
            .iter()
            .filter_map(|(node, name)| {
                let t = tattoo_data?.get(name)?;
                let id = t.get("id").and_then(Value::as_str).unwrap_or(name);
                let lines: Vec<String> = t
                    .get("sd")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l.as_str().map(str::to_string))
                    .collect();
                let keystone = t.get("ks").and_then(Value::as_bool) == Some(true);
                let dn = t.get("dn").and_then(Value::as_str);
                let stats = process_stats_named(id, &lines, if keystone { dn } else { None });
                let text = |key: &str| t.get(key).and_then(Value::as_str).map(str::to_string);
                let reminder = t.get("reminderText").and_then(Value::as_array);
                let reminder = reminder.into_iter().flatten().filter_map(Value::as_str);
                let look = PassiveLook {
                    icon: text("icon").unwrap_or_default(),
                    effect: text("activeEffectImage"),
                    reminder_text: reminder.map(str::to_string).collect(),
                };
                let state = NodeState {
                    name: dn.unwrap_or(name).to_string(),
                    stats,
                    is_tattoo: true,
                    override_type: text("overrideType"),
                    look: Some(look),
                    abyss: false,
                };
                Some((*node, state))
            })
            .collect();
        let jewels = match &calc_override.spec {
            Some(changed) => changed.timeless.clone(),
            None => timeless_jewels(spec, |_, id| build.items.items.get(&id)),
        };
        let conquered = conquered(&jewels, ctx, spec, tree, graph, &tattoos);
        let base = &spec.spec.alloc;
        let added: BTreeSet<u32> =
            calc_override.add_nodes.iter().filter(|id| !base.contains(id)).copied().collect();
        let removed: BTreeSet<u32> =
            calc_override.remove_nodes.iter().filter(|id| base.contains(id)).copied().collect();
        let alloc = base.iter().filter(|id| !removed.contains(id)).chain(&added).copied().collect();
        let mastery_override = calc_override.mastery_effects.clone();
        TreeView {
            tree,
            spec,
            clusters,
            tattoos,
            conquered,
            alloc,
            added,
            removed,
            mastery_override,
            extra_passive: calc_override.extra_passive.clone(),
        }
    }

    /// The tree's graph, with the cluster jewels' nodes.
    pub fn graph(&self) -> &TreeGraph {
        self.clusters.as_ref().map_or(&self.tree.graph, |c| &c.graph)
    }

    /// The stats a node has without tattoos and timeless jewels.
    fn plain_stats(&self, id: u32) -> Option<&NodeStats> {
        let added = self.clusters.as_ref().and_then(|c| c.stats.get(&id));
        added.or_else(|| self.tree.node_stats(id))
    }

    /// Whether a node is allocated.
    pub fn allocated(&self, id: u32) -> bool {
        self.alloc.contains(&id)
    }

    /// A node's type: a graph node's, or a cluster jewel template node's (a tree node without
    /// a group, which PoB's misc calculator can add, as the power report does with its
    /// `clusterNodeMap`).
    pub fn kind(&self, id: u32) -> Option<NodeKind> {
        if let Some(node) = self.graph().nodes.get(&id) {
            return Some(node.kind);
        }
        let raw = self.tree.raw.nodes.get(&id.to_string())?;
        raw.group.is_none().then(|| pob_tree::layout::node_kind(raw))
    }

    /// PoB's `node.modKey`: the node's mods written out, which tells nodes with the same mods
    /// apart from others; `None` (PoB's `""`) for a node without mods. PoB makes a keystone's
    /// from its stat lines, so a keystone whose lines give no mods (Pitfighter) has none.
    pub fn mod_key(&self, id: u32) -> Option<String> {
        let (mods, kind, tattooed) = self.base_mods(id)?;
        if let Some(c) = self.conquered.get(&id) {
            // A conquered keystone's key is its lines' too.
            if kind == "Keystone" && c.stats.mods.is_empty() {
                return None;
            }
        } else if kind == "Keystone" && !tattooed {
            let stats = self.plain_stats(id);
            if stats.is_none_or(|s| s.mods.is_empty()) {
                return None;
            }
        }
        (!mods.is_empty()).then(|| mods_key(&mods))
    }

    /// A node's stat lines (PoB's `node.sd`): a tattoo's, a cluster jewel node's, or the
    /// tree's; for a mastery, its selected effect's (none when no effect is selected).
    pub fn node_lines(&self, id: u32) -> Vec<String> {
        let Some(kind) = self.kind(id) else { return Vec::new() };
        if let Some(c) = self.conquered.get(&id) {
            return c.stats.lines.clone();
        }
        if let Some(t) = self.tattoos.get(&id) {
            return t.stats.lines.clone();
        }
        if kind == NodeKind::Mastery {
            return self
                .spec
                .spec
                .mastery_effects
                .get(&id)
                .and_then(|effect| self.graph().mastery_effects.get(effect))
                .cloned()
                .unwrap_or_default();
        }
        let stats = self.plain_stats(id);
        stats.map(|s| s.lines.clone()).unwrap_or_default()
    }

    /// A node's name (PoB's `node.dn`): a tattoo's, or what a timeless jewel calls it.
    pub fn node_name(&self, id: u32) -> Option<&str> {
        let changed = self.conquered.get(&id).or_else(|| self.tattoos.get(&id));
        let name = changed.map(|state| &state.name);
        name.or_else(|| self.graph().nodes.get(&id).map(|n| &n.name)).map(String::as_str)
    }

    /// A node's own mods (PoB's `node.modList`, or `keystoneMod` for a keystone), its type as
    /// PoB names it, and whether it is tattooed.
    fn base_mods(&self, id: u32) -> Option<(Vec<Mod>, &'static str, bool)> {
        let node_kind = self.kind(id)?;
        let kind = kind_name(node_kind);
        // So does a timeless jewel, tattooed node or not.
        if let Some(c) = self.conquered.get(&id) {
            let mods = if node_kind == NodeKind::Keystone {
                c.stats.keystone.clone().into_iter().collect()
            } else {
                c.stats.mods.clone()
            };
            return Some((mods, kind, c.is_tattoo));
        }
        // A tattoo replaces the node's mods (and keystone mod) but keeps its type.
        if let Some(t) = self.tattoos.get(&id) {
            let mods = if node_kind == NodeKind::Keystone {
                t.stats.keystone.clone().into_iter().collect()
            } else {
                t.stats.mods.clone()
            };
            return Some((mods, kind, true));
        }
        let stats = self.plain_stats(id);
        let mods = match node_kind {
            NodeKind::Keystone => stats.and_then(|s| s.keystone.clone()).into_iter().collect(),
            // A mastery takes its selected effect's lines, parsed as the node itself.
            NodeKind::Mastery => self
                .mastery_override
                .get(&id)
                .or_else(|| self.spec.spec.mastery_effects.get(&id))
                .and_then(|effect| self.graph().mastery_effects.get(effect))
                .map(|lines| process_stats(id, lines, None).mods)
                .unwrap_or_default(),
            _ => stats.map(|s| s.mods.clone()).unwrap_or_default(),
        };
        Some((mods, kind, false))
    }
}

/// The passives that aren't the tree's own any more, by node id: those with a tattoo, and those a
/// timeless jewel changed. The Tree tab shows them.
pub fn changed_passives(build: &Build, ctx: &LoadContext<'_>) -> BTreeMap<u32, NodeState> {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let Some(spec) = spec else { return BTreeMap::new() };
    let Some(tree) = ctx.tree(&spec.tree_version) else { return BTreeMap::new() };
    if spec.overrides.is_empty()
        && timeless_jewels(spec, |_, id| build.items.items.get(&id)).is_empty()
    {
        return BTreeMap::new();
    }
    let view = TreeView::new(build, ctx, spec, &tree, &crate::env::CalcOverride::default());
    let mut out = view.tattoos;
    out.extend(view.conquered.iter().map(|(id, state)| (*id, state.clone())));
    out
}

/// The tree with the nodes of the build's cluster jewels, if they add any.
fn cluster_graph(
    build: &Build,
    ctx: &LoadContext<'_>,
    spec: &Spec,
    tree: &TreeData,
) -> Option<Arc<ClusterGraph>> {
    let clusters: BTreeMap<u32, pob_tree::ClusterJewelData> = spec
        .jewels
        .iter()
        // A jewel in a socket that isn't allocated adds nothing.
        .filter(|(socket, _)| spec.spec.alloc.contains(socket))
        .filter_map(|(socket, id)| {
            let item = build.items.items.get(id)?;
            Some((*socket, pob_build::model::cluster_jewel_data(item)?))
        })
        .collect();
    tree.cluster_graph(&ctx.clusters, &clusters)
}

/// The timeless jewels in the spec's allocated sockets; `item` gives the item in a socket,
/// from the socket and the item id saved for it.
///
/// PoB counts jewels over the limit ("Limited to: 1 Historic") too until the tree next changes
/// after a calculation; a loaded build's numbers have them all (see docs/upstream-quirks.md,
/// Q75).
fn timeless_jewels<'i>(
    spec: &Spec,
    item: impl Fn(u32, u32) -> Option<&'i pob_items::ParsedItem>,
) -> Vec<TimelessJewel> {
    spec.jewels
        .iter()
        .filter(|(socket, _)| spec.spec.alloc.contains(socket))
        .filter_map(|(&socket, &id)| pob_build::model::timeless_jewel(socket, item(socket, id)?))
        .collect()
}

/// The build's tree with another jewel in a socket, for comparing jewels that change the tree:
/// timeless jewels, and those that let passives be allocated without a connection (PoB's
/// `buildSpecForJewelComparison`).
#[derive(Debug, Clone)]
pub struct JewelSpec {
    pub(crate) spec: Spec,
    /// The timeless jewels that conquer passives.
    timeless: Vec<TimelessJewel>,
}

impl JewelSpec {
    /// Puts `item` in the socket (or empties it), then deallocates what isn't connected any
    /// more. PoB rebuilds the tree here after a calculation, so the jewels that one left out
    /// for their limit (`over_limit`, by item id) conquer nothing.
    pub(crate) fn new(
        build: &Build,
        ctx: &LoadContext<'_>,
        spec: &Spec,
        tree: &TreeData,
        (socket, item): (u32, Option<&pob_items::ParsedItem>),
        over_limit: &BTreeSet<u32>,
    ) -> JewelSpec {
        let clusters = cluster_graph(build, ctx, spec, tree);
        let graph = clusters.as_ref().map_or(&tree.graph, |c| &c.graph);
        let mut spec = spec.clone();
        match item {
            Some(item) => {
                spec.spec.jewels.insert(socket, pob_build::model::radius_jewel(item));
                // A new item has no id; `timeless_jewels` only needs the socket to be there.
                spec.jewels.entry(socket).or_default();
            }
            None => {
                spec.spec.jewels.remove(&socket);
            }
        }
        spec.spec.refresh(graph);
        let timeless = timeless_jewels(&spec, |s, id| {
            let item = if s == socket { item } else { build.items.items.get(&id) };
            item.filter(|i| i.id.is_none_or(|id| !over_limit.contains(&id)))
        });
        JewelSpec { spec, timeless }
    }
}

/// The nodes the timeless jewels conquer.
fn conquered(
    jewels: &[TimelessJewel],
    ctx: &LoadContext<'_>,
    spec: &Spec,
    tree: &TreeData,
    graph: &TreeGraph,
    tattoos: &BTreeMap<u32, NodeState>,
) -> Arc<Conquered> {
    if jewels.is_empty() {
        return Arc::default();
    }
    let (data, tables) = (&ctx.game.timeless, &ctx.game.timeless_tables);
    // What the result depends on: the jewels, whether their tables are here (they can still be
    // downloading), the tattoos, and for Zorath's jewel the path to the class start.
    let inputs: Vec<_> = jewels
        .iter()
        .map(|j| {
            let ty = jewel_type(&j.by.conqueror.kind).unwrap_or_default();
            let path = (ty == pob_data::timeless::ZORATH)
                .then(|| spec.spec.shortest_path_to_class_start(graph, j.socket));
            (j, tables.has(data, ty), path)
        })
        .collect();
    let key = format!("{inputs:?} {:?}", spec.overrides);
    tree.conquered(key, || {
        let base = |id: u32| match tattoos.get(&id) {
            Some(t) => t.clone(),
            None => NodeState {
                name: graph.nodes.get(&id).map(|n| n.name.clone()).unwrap_or_default(),
                stats: tree.node_stats(id).cloned().unwrap_or_default(),
                ..NodeState::default()
            },
        };
        pob_tree::timeless::conquer(data, tables, graph, &spec.spec, jewels, &base)
    })
}

/// Mods written out without their source (PoB's `modLib.formatMod` joined): equal for nodes
/// with the same mods.
pub(crate) fn mods_key(mods: &[Mod]) -> String {
    mods.iter()
        .map(|m| {
            format!(
                "[{:?}|{:?}|{:?}|{:?}|{:?}|{:?}]",
                m.value, m.name, m.ty, m.flags, m.keyword_flags, m.tags
            )
        })
        .collect()
}

/// PoB's name for a node type (`node.type`).
pub(crate) fn kind_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Normal => "Normal",
        NodeKind::Notable => "Notable",
        NodeKind::Keystone => "Keystone",
        NodeKind::Mastery => "Mastery",
        NodeKind::JewelSocket => "Socket",
        NodeKind::ClassStart => "ClassStart",
        NodeKind::AscendancyStart => "AscendClassStart",
    }
}

/// The tree's keystones by name (PoB's `tree.keystoneMap`: each name as written and in lower
/// case) with their mods, then the timeless jewels' keystones (`legion_keystones.json`) under
/// their names as written, where the tree has no keystone of that name.
pub fn keystone_map(tree: &TreeData, legion: Option<&Value>) -> Arc<Keystones> {
    tree.keystones(|| make_keystone_map(tree, legion))
}

fn make_keystone_map(tree: &TreeData, legion: Option<&Value>) -> Keystones {
    let mut map = BTreeMap::new();
    // By number, as a later keystone replaces one of the same name.
    let keystones = tree
        .raw
        .nodes
        .iter()
        .filter(|(_, raw)| pob_tree::layout::node_kind(raw) == NodeKind::Keystone);
    let by_id: BTreeMap<u32, _> =
        keystones.filter_map(|(key, raw)| Some((key.parse().ok()?, raw))).collect();
    for (id, raw) in by_id {
        let Some(stats) = tree.node_stats(id).filter(|s| s.keystone.is_some()) else { continue };
        let Some(name) = raw.name.clone() else { continue };
        map.insert(name.to_lowercase(), stats.mods.clone());
        map.insert(name, stats.mods.clone());
    }
    for (name, mods) in legion_keystones(legion) {
        map.entry(name.clone()).or_insert_with(|| mods.clone());
    }
    map
}

/// The timeless jewels' keystones with their mods (PoB's `ProcessStats` on each legion node),
/// parsed once per process: the table is the same for every calculation.
fn legion_keystones(table: Option<&Value>) -> &'static BTreeMap<String, Vec<Mod>> {
    // `OnceLock` runs the closure the first time and keeps the result for every later call.
    static LEGION: std::sync::OnceLock<BTreeMap<String, Vec<Mod>>> = std::sync::OnceLock::new();
    LEGION.get_or_init(|| {
        let Some(nodes) = table.and_then(Value::as_object) else { return BTreeMap::new() };
        nodes
            .iter()
            .filter_map(|(name, node)| {
                let id = node.get("id")?.as_str()?;
                let lines: Vec<String> = node
                    .get("sd")?
                    .as_array()?
                    .iter()
                    .filter_map(|l| l.as_str().map(str::to_string))
                    .collect();
                Some((name.clone(), process_stats_named(id, &lines, Some(name)).mods))
            })
            .collect()
    })
}

/// Whether a flag is set in a node's own mod list (PoB's `modList:Flag(nil, name)`).
fn list_flag(list: &ModList, name: &str) -> bool {
    ModQuery::new(list).flag(None, &names(&[name]))
}

/// Runs a radius jewel's function on a node (or, with `node` `None`, finishes the jewel).
fn run(r: &Running<'_>, node: Option<&JewelNode<'_>>, out: &mut Vec<Mod>) {
    if let Some(func) = &r.func {
        // A failing function would stop PoB's calculation; here its changes are dropped.
        let _ = func.run(node, out, &r.data);
    }
}

/// PoB's `calcs.buildModListForNode`.
fn node_mod_list(
    view: &TreeView<'_>,
    id: u32,
    allocated: bool,
    radius: &[Running<'_>],
) -> Vec<Mod> {
    let Some((base, kind, is_tattoo)) = view.base_mods(id) else { return Vec::new() };
    // Most nodes: no jewel near them changes anything, and none of their mods is special.
    let near = kind != "Mastery" && radius.iter().any(|r| r.rad.nodes.contains(&id));
    let special = |m: &Mod| {
        let name = m.name.as_str();
        name.starts_with("PassiveSkill") || name == "AllocatedPassiveSkillHasNoEffect"
    };
    if !near && !base.iter().any(special) {
        return base;
    }
    let conquered = view.conquered.contains_key(&id);
    let node = JewelNode { id, node_type: kind, mods: &base, is_tattoo, conquered };
    with_effects(&node, allocated, radius)
}

/// A node's mods with what radius jewels and its own mods do to them.
fn with_effects(node: &JewelNode<'_>, allocated: bool, radius: &[Running<'_>]) -> Vec<Mod> {
    let (id, kind, base) = (node.id, node.node_type, node.mods);
    let mut list = base.to_vec();
    // First pass: jewels that change the nodes in their radius ("Other").
    for r in radius {
        if r.rad.kind == "Other" && r.rad.nodes.contains(&id) && kind != "Mastery" {
            run(r, Some(node), &mut list);
        }
    }
    let mut ml = ModList::new();
    ml.add_list(list);
    let has = |list: &ModList, name: &str| list.mods.iter().any(|m| m.name.as_str() == name);
    if (has(&ml, "PassiveSkillHasNoEffect") && list_flag(&ml, "PassiveSkillHasNoEffect"))
        || (allocated
            && has(&ml, "AllocatedPassiveSkillHasNoEffect")
            && list_flag(&ml, "AllocatedPassiveSkillHasNoEffect"))
    {
        ml.mods.clear();
    }
    if has(&ml, "PassiveSkillEffect") {
        let q = ModQuery::new(&ml);
        let name = names(&["PassiveSkillEffect"]);
        let scale = (1.0 + q.sum(ModType::Inc, None, &name) / 100.0) * q.more(None, &name);
        if scale != 1.0 {
            let mut scaled = ModList::new();
            for m in ml.mods.clone() {
                scaled.scale_add_mod(m, scale, false);
            }
            ml = scaled;
        }
    }
    // Second pass: threshold jewels, and jewels for allocated ("Self") or unallocated
    // ("SelfUnalloc") nodes.
    let mut list = ml.mods;
    for r in radius {
        let kind_matches = match r.rad.kind.as_str() {
            "Threshold" => true,
            "Self" => allocated,
            "SelfUnalloc" => !allocated,
            _ => false,
        };
        if kind_matches && r.rad.nodes.contains(&id) && kind != "Mastery" {
            run(r, Some(node), &mut list);
        }
    }
    let mut ml = ModList::new();
    ml.add_list(list);
    // A node whose effect is replaced (e.g. by a timeless jewel) takes its `NodeModifier` mods.
    if has(&ml, "PassiveSkillHasOtherEffect") && list_flag(&ml, "PassiveSkillHasOtherEffect") {
        let replaced: Vec<Mod> = ModQuery::new(&ml)
            .list(None, &names(&["NodeModifier"]))
            .into_iter()
            .filter_map(|v| match v {
                ModValue::List(l) => match *l {
                    ListValue::Mod(payload) => Some(*payload.inner),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        if !replaced.is_empty() {
            ml = ModList::new();
            ml.add_list(replaced);
        }
    }
    // Skills (`ExtraSkill`) and explosions (`CanExplode`) are read from the result by
    // `tree_mods`.
    ml.mods
}

/// The skills a node grants (PoB's `node.grantedSkills`) and whether its kills can explode,
/// from its final mod list.
fn node_grants(id: u32, mods: &[Mod], out: &mut TreeMods) {
    for m in mods {
        match (m.name.as_str(), &m.value) {
            ("ExtraSkill", ModValue::List(l)) => {
                if let ListValue::Skill(s) = l.as_ref()
                    && let Some(skill_id) = &s.skill_id
                {
                    out.granted_skills.push(crate::skills::GrantedSkill {
                        skill_id: skill_id.clone(),
                        level: s.level.unwrap_or(1),
                        no_supports: s.no_supports,
                        triggered: s.triggered,
                        trigger_chance: s.trigger_chance,
                        source: format!("Tree:{id}"),
                        slot: None,
                        from_item: false,
                        item_requirement: s.item_requirement.clone(),
                    });
                }
            }
            // Once per node.
            ("CanExplode", ModValue::Bool(true)) if out.explode_nodes.last() != Some(&id) => {
                out.explode_nodes.push(id);
            }
            _ => {}
        }
    }
}

/// The radius jewels with their functions made and their data tables empty.
fn running(radius: &[RadiusJewel]) -> Vec<Running<'_>> {
    radius
        .iter()
        .map(|rad| {
            let func = match &rad.func {
                RadiusFunc::Default => None,
                RadiusFunc::Jewel(r) => pob_modparser::jewel_func(r).ok(),
                RadiusFunc::Extra(r) => pob_modparser::extra_jewel_func(r).ok(),
            };
            Running { rad, func, data: JewelFunc::new_data(&format!("Tree:{}", rad.socket)) }
        })
        .collect()
}

/// The strength, dexterity and intelligence of the passives in a socket's Medium radius, allocated
/// or not, which threshold jewels count. `None` when it isn't a socket with a radius.
///
/// Like PoB's `node.finalModList`, passives in the calculation have the radius jewels' changes, the
/// others only their own mods.
pub(crate) fn attributes_near(
    view: &TreeView<'_>,
    (radius, extra): &(Vec<RadiusJewel>, BTreeSet<u32>),
    granted: &BTreeSet<u32>,
    socket: u32,
) -> Option<[f64; 3]> {
    let near = view.graph().radius.sockets.get(&socket)?.get(1)?;
    let running = running(radius);
    let mut totals = [0.0; 3];
    for &id in near {
        let allocated = view.allocated(id) || granted.contains(&id);
        let mods = if allocated || extra.contains(&id) {
            node_mod_list(view, id, allocated, &running)
        } else {
            view.base_mods(id).map(|(mods, _, _)| mods).unwrap_or_default()
        };
        let mut list = ModList::new();
        list.add_list(mods);
        let query = ModQuery::new(&list);
        for (total, name) in totals.iter_mut().zip(["Str", "Dex", "Int"]) {
            *total += query.sum(ModType::Base, None, &names(&[name]));
        }
    }
    Some(totals)
}

/// The tree part of PoB's `calcs.initEnv` (`calcs.buildModListForNodeList`): the allocated
/// nodes' mods with the radius jewels' effects, and the counts.
///
/// PoB walks the nodes with `pairs` (in no fixed order); this walks them by id.
pub fn tree_mods(
    view: &TreeView<'_>,
    radius: &[RadiusJewel],
    extra_nodes: &BTreeSet<u32>,
    granted: &BTreeSet<u32>,
) -> TreeMods {
    let counts = view.spec.spec.counts(view.graph());
    let mut out = TreeMods {
        notables: counts.notables,
        keystones: counts.keystones,
        masteries: counts.masteries,
        mastery_types: counts.mastery_types,
        ..TreeMods::default()
    };
    // PoB adjusts the spec's counts for the override's nodes (a mastery counts without
    // checking its effect).
    for (ids, step) in [(&view.added, 1i32), (&view.removed, -1)] {
        for id in ids {
            let Some(kind) = view.kind(*id) else { continue };
            let bump = |n: &mut u32| *n = n.saturating_add_signed(step);
            match kind {
                NodeKind::Mastery => {
                    let name = view.graph().nodes.get(id).map(|n| n.name.clone());
                    bump(&mut out.masteries);
                    bump(out.mastery_types.entry(name.unwrap_or_default()).or_default());
                }
                NodeKind::Notable => bump(&mut out.notables),
                NodeKind::Keystone => bump(&mut out.keystones),
                _ => {}
            }
        }
    }
    // Giving an allocated mastery another effect adds it once more, so PoB counts it twice
    // (see docs/upstream-quirks.md, Q86).
    for id in
        view.mastery_override.keys().filter(|id| view.allocated(**id) && !view.added.contains(id))
    {
        let name = view.graph().nodes.get(id).map(|n| n.name.clone());
        out.masteries += 1;
        *out.mastery_types.entry(name.unwrap_or_default()).or_default() += 1;
    }
    for (node, tattoo) in &view.tattoos {
        // A conquered tattoo is only a tattoo as long as the jewel adds to it.
        let kept = view.conquered.get(node).is_none_or(|c| c.is_tattoo);
        if let (true, Some(t)) = (view.allocated(*node) && kept, &tattoo.override_type) {
            *out.tattoo_types.entry(t.clone()).or_default() += 1;
        }
    }
    let running = running(radius);
    // Nodes granted by items count as allocated too.
    let granted_only = granted.iter().filter(|id| !view.allocated(**id));
    for id in view.alloc.iter().chain(granted_only) {
        let mods = node_mod_list(view, *id, true, &running);
        node_grants(*id, &mods, &mut out);
        out.mods.extend(mods);
    }
    if !view.extra_passive.is_empty() {
        // Not a node of the tree, so no jewel has it in its radius.
        let id = u32::MAX;
        let mods = &view.extra_passive;
        let node = JewelNode { id, node_type: "", mods, is_tattoo: false, conquered: false };
        let mods = with_effects(&node, true, &running);
        node_grants(id, &mods, &mut out);
        out.mods.extend(mods);
    }
    // Unallocated nodes near conversion and threshold jewels: only the jewels see them.
    for id in extra_nodes {
        let _ = node_mod_list(view, *id, false, &running);
    }
    // Finish each jewel; it may add mods now that it has seen every node.
    for r in &running {
        let mut added = Vec::new();
        run(r, None, &mut added);
        out.mods.extend(added);
    }
    out
}

/// The allocated nodes' plain mods, before any radius jewel (PoB's first
/// `buildModListForNodeList`, made before the items list the radius jewels).
pub fn plain_tree_mods(view: &TreeView<'_>) -> TreeMods {
    tree_mods(view, &[], &BTreeSet::new(), &BTreeSet::new())
}

/// A notable by its lowercase name ([`pob_tree::notable_by_name`]).
pub fn notable_by_name(tree: &TreeData, name: &str) -> Option<u32> {
    pob_tree::notable_by_name(&tree.raw, name)
}

/// An ascendancy node by its lowercase name (PoB's `tree.ascendancyMap`): ascendancy notables,
/// and the Ascendant's and Bloodline choice nodes that copy other classes' notables.
pub fn ascendancy_by_name(tree: &TreeData, name: &str) -> Option<u32> {
    let filter_legacy = !tree.raw.alternate_ascendancies.is_empty();
    tree.raw.nodes.iter().find_map(|(key, raw)| {
        if filter_legacy && pob_tree::layout::is_legacy_alternate(raw) {
            return None;
        }
        let asc = raw.ascendancy_name.as_deref()?;
        let dn = raw.name.as_deref()?;
        if dn.to_lowercase() != name {
            return None;
        }
        let choice = raw.is_multiple_choice_option == Some(true);
        let listed = match pob_tree::layout::node_kind(raw) {
            NodeKind::Notable => true,
            NodeKind::Normal => {
                let ascendant = asc == "Ascendant"
                    && !choice
                    && !["Dexterity", "Intelligence", "Strength", "Passive"]
                        .iter()
                        .any(|w| dn.contains(w));
                (ascendant || choice) && asc != "Reliquarian" && asc != "Luminary"
            }
            _ => false,
        };
        listed.then(|| key.parse().ok()).flatten()
    })
}

/// PoB's `env.initialNodeModDB`: the allocated nodes' mods with their keystones merged. Setup
/// checks some tree mods on it before the items (the third ring slot, item disablers).
pub fn initial_node_mods(tree: &TreeMods, keystones: &BTreeMap<String, Vec<Mod>>) -> ModList {
    let mut db = pob_mods::ModDb::new();
    db.add_list(tree.mods.iter().cloned());
    let mut added = BTreeSet::new();
    merge_keystones(&mut db, keystones, &mut added);
    let mut list = ModList::new();
    list.add_list(tree.mods.iter().cloned());
    // The keystones' mods, after the nodes' (as PoB appends them).
    let keystone_mods: Vec<Mod> =
        added.iter().filter_map(|k| keystones.get(k)).flatten().cloned().collect();
    list.add_list(keystone_mods);
    list
}

/// PoB's `modLib.mergeKeystones`: adds the mods of every keystone named by a `Keystone` list
/// mod, once each. A keystone from something other than the tree (an item, say) gets that
/// thing's source.
pub fn merge_keystones(
    db: &mut pob_mods::ModDb,
    keystones: &BTreeMap<String, Vec<Mod>>,
    added: &mut BTreeSet<String>,
) {
    let rows: Vec<(String, pob_mods::ModSource)> = ModQuery::new(&*db)
        .tabulate(Some(ModType::List), None, &names(&["Keystone"]))
        .into_iter()
        .filter_map(|row| match row.value {
            ModValue::List(l) => match *l {
                ListValue::Str(name) => Some((name, row.m.source.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    for (name, source) in rows {
        if added.contains(&name) {
            continue;
        }
        let Some(mods) = keystones.get(&name) else { continue };
        added.insert(name);
        let source_text = source.to_string();
        let from_elsewhere =
            source != pob_mods::ModSource::Unset && !source_text.to_lowercase().contains("tree");
        for m in mods {
            let mut m = m.clone();
            if from_elsewhere {
                m.set_source(source.clone());
            }
            db.add_mod(m);
        }
    }
}
