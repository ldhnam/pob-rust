//! The app's side of a build's passive trees, skill sets, item sets and config sets.
//!
//! [`Build`] holds the active one of each kind; the build file (`pob_build::sets`) holds them all.
//! So a change is made in the file: the open build is written into it, the list changes, and when
//! another set is active then, that part of the build is read again.

use pob_build::model::LoadContext;
use pob_build::sets::{SetChange, SetKind};
use pob_items::Item;
use pob_tree::{NodeKind, Subgraph};

use super::*;
use crate::tabs::sets::{SetAction, SetManager, TreeInfo, tree_title};
use crate::tabs::tree_jewels::{SocketJewels, read_jewels};

/// A passive tree read from the build file.
pub(super) struct LoadedTree {
    /// Its version, or the open tree's if we don't have that one (`missing`).
    pub version: String,
    pub spec: PassiveSpec,
    /// The jewels in its sockets: their item ids, and what they do.
    pub jewels: BTreeMap<u32, u32>,
    pub socketed: SocketJewels,
    /// Says that its version isn't available.
    pub missing: Option<String>,
}

/// The cluster jewels that add passives to a tree: those in sockets it has allocated.
pub(super) fn ring_jewels(
    spec: &PassiveSpec,
    socketed: &SocketJewels,
) -> BTreeMap<u32, ClusterJewelData> {
    // A socket in a ring that isn't built yet is among the passives kept aside.
    let taken = |id: &u32| spec.alloc.contains(id) || spec.subgraph_nodes.contains(id);
    let jewels = socketed.iter().filter(|(socket, _)| taken(socket));
    let clusters = jewels.filter_map(|(socket, j)| Some((*socket, j.cluster.clone()?)));
    clusters.filter(|(_, cluster)| cluster.valid).collect()
}

/// A passive tree in the form that the build file code saves.
pub(super) fn tree_data(
    version: &str,
    spec: &PassiveSpec,
    jewels: &BTreeMap<u32, u32>,
    graph: Option<&TreeGraph>,
) -> TreeSpecData {
    TreeSpecData {
        tree_version: version.to_string(),
        class_id: spec.class_id,
        ascend_id: spec.ascend_id,
        secondary_ascend_id: spec.secondary_ascend_id,
        nodes: spec.alloc.iter().chain(&spec.subgraph_nodes).copied().collect(),
        old_cluster_numbers: false,
        mastery_effects: spec.mastery_effects.clone(),
        jewels: jewels.clone(),
        url: graph.map(|g| tree_link(spec, g)),
    }
}

pub(super) fn tree_link(spec: &PassiveSpec, graph: &TreeGraph) -> String {
    format!("https://www.pathofexile.com/passive-skill-tree/{}", spec.encode_url(graph))
}

impl App {
    /// Loads a passive tree the way PoB does.
    ///
    /// If its version isn't available, it keeps the open tree's version and drops unknown nodes.
    pub(super) fn read_tree(
        &self,
        ctx: &'static LoadContext<'static>,
        tree: TreeSpecData,
        items: &[Item],
    ) -> LoadedTree {
        let known = self.data.trees.contains_key(&tree.tree_version);
        let version =
            if known { tree.tree_version.clone() } else { self.build.tree_version.clone() };
        let missing = (!known).then(|| {
            format!(
                "This build uses tree version {}, which isn't available; showing tree {} instead.",
                tree.tree_version.replace('_', "."),
                version.replace('_', ".")
            )
        });
        let mut socketed = read_jewels(ctx, &version, &tree.jewels, items);
        // Load the saved node list the way PoB does (`ImportFromNodeList`): masteries need a
        // selected effect, and ids not in this tree are kept aside as cluster jewel nodes.
        let mut spec = match self.graphs.get(&version) {
            Some(graph) => PassiveSpec::from_node_list(
                graph,
                ClassChoice::Ids { class_id: tree.class_id, ascend_id: tree.ascend_id },
                tree.secondary_ascend_id,
                &tree.nodes,
                &tree.mastery_effects,
                socketed.iter().map(|(s, j)| (*s, j.radius.clone())).collect(),
            )
            .unwrap_or_default(),
            None => PassiveSpec::default(),
        };
        // Files of old PoB versions have other numbers for some sockets in cluster jewels' rings.
        let mut jewels = tree.jewels;
        if let (true, Some(graph), Some(raw)) =
            (tree.old_cluster_numbers, self.graphs.get(&version), self.data.trees.get(&version))
        {
            let clusters = socketed.iter();
            let clusters = clusters.filter_map(|(s, j)| Some((*s, j.cluster.clone()?))).collect();
            spec.convert_cluster_graphs(graph, raw, &ctx.clusters, &clusters, &mut jewels);
            socketed = read_jewels(ctx, &version, &jewels, items);
        }
        LoadedTree { version, spec, jewels, socketed, missing }
    }

    /// Makes a loaded tree the open build's.
    pub(super) fn show_tree(&mut self, tree: LoadedTree) {
        self.socket_jewels = tree.socketed;
        self.build.tree_version = tree.version;
        self.build.spec = tree.spec;
        self.build.items.jewels = tree.jewels;
        // Before the tree is drawn, so the cluster jewels' passives don't blink.
        self.update_clusters();
    }

    /// Changes the list of trees or sets, and shows the set that is active then.
    pub(super) fn change_sets(&mut self, kind: SetKind, change: &SetChange) {
        let data = self.build_data();
        self.file.to_xml(&data, &self.data);
        let other = self.file.change_sets(kind, change, &self.data);
        if kind == SetKind::Tree {
            self.history.trees_changed(change, self.file.sets(kind).len());
        }
        if !other {
            return;
        }
        let Ok(data) = self.file.read(&self.data) else { return };
        match kind {
            SetKind::Tree => {
                let ctx = self.load_ctx();
                let mut tree = self.read_tree(ctx, data.tree, &self.build.items.items);
                self.tree_view.tree_switched(tree.missing.take());
                self.show_tree(tree);
                self.history.other_tree = true;
            }
            SetKind::Skills => {
                self.build.skills = data.skills;
                let last = self.build.skills.groups.len().saturating_sub(1);
                self.build.main_socket_group = self.build.main_socket_group.min(last);
                self.skills_tab.set_switched();
            }
            SetKind::Items => self.build.items.set = data.item_set,
            SetKind::Config => {
                self.build.config = data.config;
                self.build.custom_mods = data.custom_mods;
            }
        }
    }

    /// Does what the user chose in a set's drop-down or window.
    pub(super) fn set_action(&mut self, kind: SetKind, action: SetAction, ctx: &egui::Context) {
        match action {
            SetAction::Manage => self.set_manager = Some(SetManager::new(kind)),
            SetAction::Change(change) => {
                self.change_sets(kind, &change);
                if let (SetChange::New { .. } | SetChange::Copy { .. }, Some(manager)) =
                    (&change, &mut self.set_manager)
                {
                    manager.select(self.file.sets(kind).len() - 1);
                }
            }
            SetAction::ExportTree => {
                let graph = tree_graph(&self.graphs, &self.clusters, &self.build.tree_version);
                if let Some(graph) = graph {
                    ctx.copy_text(tree_link(&self.build.spec, graph));
                    self.tree_view.set_message("Tree link copied to the clipboard".into());
                }
            }
        }
    }

    /// Draws the "Manage..." window while it's open.
    pub(super) fn set_window(&mut self, ctx: &egui::Context) {
        let Some(mut manager) = self.set_manager.take() else { return };
        let kind = manager.kind;
        let sets = self.file.sets(kind);
        if kind == SetKind::Tree {
            self.read_tree_infos();
        }
        let infos = self.tree_infos.as_ref().map_or(&[][..], |(_, infos)| infos);
        let newest = self.data.trees.keys().next_back().map_or("", String::as_str);
        let row = |(i, set): (usize, &pob_build::sets::SetInfo)| {
            let mut text = match kind {
                SetKind::Tree => tree_title(set, newest),
                _ => set.title.clone(),
            };
            if kind == SetKind::Tree
                && let Some(info) = infos.get(i)
            {
                text.push_str(&info.summary());
            }
            if set.active {
                text.push_str("  ^9(Current)");
            }
            format!("^7{text}")
        };
        let rows: Vec<String> = sets.iter().enumerate().map(row).collect();
        let tip = |i| if kind == SetKind::Items { self.item_set_tip(i) } else { String::new() };
        let (action, open) = manager.ui(ctx, &sets, &rows, tip);
        if open {
            self.set_manager = Some(manager);
        }
        if let Some(action) = action {
            self.set_action(kind, action, ctx);
        }
    }

    /// Draws a set's drop-down and "Manage..." button on its tab.
    pub(super) fn set_choice(&mut self, ui: &mut egui::Ui, kind: SetKind) {
        let (x, width, label) = match kind {
            SetKind::Skills => (76.0, 210.0, "Skill set:"),
            SetKind::Items => (96.0, 216.0, "Item set:"),
            _ => (76.0, 210.0, "Config set:"),
        };
        let pos = ui.max_rect().min + egui::vec2(x, 8.0);
        let sets = self.file.sets(kind).into_iter().map(|set| (set.title, set.active));
        let sets: Vec<(String, bool)> = sets.collect();
        let tip = |i| if kind == SetKind::Items { self.item_set_tip(i) } else { String::new() };
        let action = tabs::sets::set_choice(ui, pos, width, label, kind, &sets, tip);
        if let Some(action) = action {
            self.set_action(kind, action, &ui.ctx().clone());
        }
    }

    /// An item set's tooltip: its items by slot (PoB's `AddItemSetTooltip`).
    fn item_set_tip(&self, index: usize) -> String {
        let slots = self.file.item_set(index);
        let line = |slot: &&str| {
            let id = slots.get(*slot)?;
            let item = self.build.items.items.iter().find(|item| item.id == *id)?;
            Some(format!("^7{slot}: {}", self.items_tab.item_name(&item.text)?))
        };
        pob_items::SLOTS.iter().filter_map(line).collect::<Vec<_>>().join("\n")
    }

    /// Takes deleted items out of the sets and trees that aren't active. As PoB does, it also
    /// unallocates the sockets they were in.
    pub(super) fn forget_items(&mut self, deleted: &[u32]) {
        let ctx = self.load_ctx();
        for (index, sockets) in self.file.forget_items(deleted) {
            let Some(tree) = self.file.tree(index, &self.data) else { continue };
            let mut tree = self.read_tree(ctx, tree, &self.build.items.items);
            if tree.missing.is_some() {
                continue;
            }
            let Some((graph, _)) = self.with_rings(ctx, &mut tree) else { continue };
            for socket in sockets {
                tree.spec.dealloc_node(&graph, socket);
            }
            let data = tree_data(&tree.version, &tree.spec, &tree.jewels, Some(&graph));
            self.file.set_tree(index, &data);
        }
    }

    /// A loaded tree's graph with the passives of its cluster jewels, and their rings.
    pub(super) fn with_rings(
        &self,
        ctx: &'static LoadContext<'static>,
        tree: &mut LoadedTree,
    ) -> Option<(TreeGraph, Vec<Subgraph>)> {
        let (base, raw) = (self.graphs.get(&tree.version)?, self.data.trees.get(&tree.version)?);
        let jewels = ring_jewels(&tree.spec, &tree.socketed);
        Some(tree.spec.build_cluster_graphs(base, raw, &ctx.clusters, &jewels))
    }

    /// Reads what the tree lists show about every tree, once per calculated build.
    pub(super) fn read_tree_infos(&mut self) {
        let Some(xml) = self.calculated.as_ref().map(|calc| &calc.xml) else { return };
        if self.tree_infos.as_ref().is_some_and(|(made_for, _)| made_for == xml) {
            return;
        }
        let xml = xml.clone();
        let ctx = self.load_ctx();
        let active = self.file.active_set(SetKind::Tree);
        let gold = &ctx.game.tables["misc.json"]["goldRespecPrices"];
        let gold = gold[self.build.level.saturating_sub(1) as usize].as_f64().unwrap_or(0.0);
        let mut infos = Vec::new();
        for i in 0..self.file.sets(SetKind::Tree).len() {
            let Some(tree) = self.file.tree(i, &self.data) else { break };
            let version = tree.tree_version.replace('_', ".");
            let mut tree = self.read_tree(ctx, tree, &self.build.items.items);
            let mut info = TreeInfo { version, ..Default::default() };
            if let Some((graph, _)) = self.with_rings(ctx, &mut tree) {
                self.describe_tree(&tree, &graph, &mut info);
                if i != active {
                    info.refund = self.refund(&tree.spec);
                    let nodes = info.refund.0 + 5 * info.refund.1;
                    info.gold = (f64::from(nodes) * gold) as u64;
                }
            }
            infos.push(info);
        }
        self.tree_infos = Some((xml, infos));
    }

    fn describe_tree(&self, tree: &LoadedTree, graph: &TreeGraph, info: &mut TreeInfo) {
        let spec = &tree.spec;
        let class = self.data.trees.get(&tree.version);
        let class = class.and_then(|t| t.classes.get(spec.class_id as usize));
        let ascendancy = class.and_then(|class| {
            (spec.ascend_id as usize).checked_sub(1).and_then(|i| class.ascendancies.get(i))
        });
        info.class = class.map(|class| class.name.clone()).unwrap_or_default();
        info.ascendancy = ascendancy.map_or_else(|| "None".into(), |a| a.name.clone());
        info.used = spec.count_alloc(graph).0;
        let kind = |id: &u32| graph.nodes.get(id).map(|node| node.kind);
        info.sockets =
            spec.alloc.iter().filter(|id| kind(id) == Some(NodeKind::JewelSocket)).count();
    }

    /// The passives and ascendancy passives of the open tree that have to be unallocated for another
    /// one of the same class. Those that cluster jewels add don't count.
    fn refund(&self, other: &PassiveSpec) -> (u32, u32) {
        let spec = &self.build.spec;
        let version = &self.build.tree_version;
        let (Some(graph), Some(raw)) = (self.graphs.get(version), self.data.trees.get(version))
        else {
            return (0, 0);
        };
        if other.class_id != spec.class_id {
            return (0, 0);
        }
        let of_clusters = pob_tree::cluster_node_map(raw);
        let mut count = (0, 0);
        for node in spec.alloc.difference(&other.alloc).filter_map(|id| graph.nodes.get(id)) {
            let start = matches!(node.kind, NodeKind::ClassStart | NodeKind::AscendancyStart);
            let kept = matches!(node.kind, NodeKind::Keystone | NodeKind::JewelSocket);
            if start || (of_clusters.contains_key(&node.name) && !kept) {
                continue;
            }
            match node.ascendancy {
                Some(_) => count.1 += 1,
                None => count.0 += 1,
            }
        }
        count
    }

    /// PoB's keys on the Tree tab: up and down choose the tree before and after the open one, and
    /// Ctrl+M opens the list of trees.
    pub(super) fn tree_keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let busy = self.set_manager.is_some() || self.jewel_search.is_some();
        if busy || self.tree_view.trees_open || ctx.egui_wants_keyboard_input() {
            return;
        }
        let pressed = |keys, key| ctx.input_mut(|i| i.consume_key(keys, key));
        let (up, down) =
            (pressed(Modifiers::NONE, Key::ArrowUp), pressed(Modifiers::NONE, Key::ArrowDown));
        if pressed(Modifiers::COMMAND, Key::M) {
            self.set_manager = Some(SetManager::new(SetKind::Tree));
        }
        let active = self.file.active_set(SetKind::Tree);
        let next = match (up, down) {
            (true, false) => active.checked_sub(1),
            (false, true) => Some(active + 1),
            _ => None,
        };
        if let Some(next) = next {
            self.change_sets(SetKind::Tree, &SetChange::Select(next));
        }
    }

    /// Moves the tree to another version. With `keep_copy`, the tree as it was stays in the list
    /// and the converted copy comes after it.
    pub(super) fn convert(&mut self, version: &str, keep_copy: bool) {
        if keep_copy {
            let trees = self.file.sets(SetKind::Tree);
            let active = self.file.active_set(SetKind::Tree);
            let title = trees[active].title.clone();
            let mut change = |change| self.change_sets(SetKind::Tree, &change);
            change(SetChange::Copy { index: active, title });
            if self.file.sets(SetKind::Tree).len() == trees.len() {
                return; // The build has as many trees as a file may have.
            }
            let mut change = |change| self.change_sets(SetKind::Tree, &change);
            change(SetChange::Move { from: trees.len(), to: active + 1 });
            change(SetChange::Select(active + 1));
        }
        self.convert_tree(version);
    }
}
