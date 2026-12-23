//! The app's side of the Compare tab: it loads the builds to compare with, calculates both builds,
//! and copies things into the open build.

use pob_calc::build_compare::{Side, compare as compare_builds, prepare};
use pob_calc::calc_sections::calc_sections;
use pob_calc::config_view::config_entries;
use pob_calc::{CalcMode, calculate, calculate_mode};

use super::*;
use crate::tabs::compare_tab::{Action, OpenBuild, Outcome, short_name};
use crate::tabs::tree::{OpenTree, OtherTree};
use pob_build::model::{LoadContext, load_build};
use pob_build::sets::SetChange;

/// The files of the open build and of the other one that a comparison is made from.
pub(super) type Files = (String, String);

/// A comparison being worked out on another thread, for its files (native only).
#[cfg(not(target_arch = "wasm32"))]
pub(super) type Job = (Files, std::sync::mpsc::Receiver<Outcome>);

/// Calculates both builds and compares them. A failure gives an outcome that says why.
fn work_out(ctx: &'static LoadContext<'static>, (open, other): &Files) -> Outcome {
    let failed = |reason: String| Outcome { failed: Some(reason), ..Default::default() };
    // As in `App::recalculate`: a bug in the engine shouldn't take the whole app down.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let open = load_build(open, ctx).map_err(|e| e.to_string())?;
        let mut other = load_build(other, ctx).map_err(|e| e.to_string())?;
        prepare(&mut other);
        let [open_main, other_main] = [&open, &other].map(|build| calculate(build, ctx));
        let [open_calcs, other_calcs] =
            [&open, &other].map(|build| calculate_mode(build, ctx, CalcMode::Calcs));
        let tables = &ctx.game.tables;
        let comparison = compare_builds(
            &Side { build: &open, main: &open_main, calcs: &open_calcs },
            &Side { build: &other, main: &other_main, calcs: &other_calcs },
            ctx,
            &calc_sections(tables),
            &config_entries(tables),
        );
        Ok::<_, String>(Outcome {
            comparison,
            placeholders: [&open_main, &other_main].map(|env| env.config_placeholder.clone()),
            passives: pob_calc::tree::changed_passives(&other, ctx),
            failed: None,
        })
    }));
    match result {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(e)) => failed(format!("The builds couldn't be compared: {e}")),
        Err(_) => failed("The comparison failed (a bug in pob-rust).".into()),
    }
}

impl App {
    /// Draws the Compare tab and does what the user asks for there.
    pub(super) fn compare_tab(&mut self, ui: &mut egui::Ui) {
        self.refresh_comparison(ui.ctx());
        let ctx = self.load_ctx();
        if let Some(files) = &self.compared {
            self.compare_tab.refresh_report(ctx, files, ui.ctx());
        }
        let titles = |kind| {
            let sets = self.file.sets(kind).into_iter();
            sets.map(|set| (set.title, set.active)).collect::<Vec<_>>()
        };
        let (trees, item_sets, config_sets) =
            (titles(SetKind::Tree), titles(SetKind::Items), titles(SetKind::Config));
        // Before the first calculation there is nothing to compare with.
        let mut none = compare::Comparisons::default();
        let compare = self.calculated.as_mut().map_or(&mut none, |c| &mut c.comparisons);
        compare.start_frame();
        let graph = tree_graph(&self.graphs, &self.clusters, &self.build.tree_version);
        let tree = graph.map(|graph| {
            let tree = OpenTree {
                version: &self.build.tree_version,
                graph,
                spec: &mut self.build.spec,
                jewels: &self.socket_jewels,
            };
            (&mut self.tree_view, tree)
        });
        #[cfg(not(target_arch = "wasm32"))]
        let (character, import_status) = {
            let account = &self.import_export.account;
            (account.chosen(), account.status().to_string())
        };
        #[cfg(target_arch = "wasm32")]
        let (character, import_status) = (None, String::new());
        let open = OpenBuild {
            name: short_name(&self.build_name),
            data: &self.data,
            config: &mut self.build.config,
            entries: &self.config_entries,
            trees,
            item_sets,
            config_sets,
            tree,
            character,
            import_status,
            compare,
        };
        let action = self.compare_tab.ui(ui, open);
        self.comparison(&ui.ctx().clone());
        match action {
            Some(Action::Import { text, name }) => self.import_comparison(&text, name),
            Some(Action::Reimport) => {
                #[cfg(not(target_arch = "wasm32"))]
                self.import_export.account.reimport();
            }
            Some(Action::Select(kind, i)) => self.change_sets(kind, &SetChange::Select(i)),
            Some(Action::CopyTree { and_use }) => self.copy_tree(and_use),
            Some(Action::CopyItem { text, slot }) => self.copy_item(&text, slot.as_deref()),
            Some(Action::BuyItem { text, slot }) => {
                self.buy_similar.open(&text, Some(&slot), ctx);
            }
            Some(Action::OpenSocket(node)) => {
                self.items_tab.open_socket(node);
                self.tab = Tab::Items;
            }
            None => {}
        }
        self.buy_similar.ui(ui.ctx());
    }

    /// Starts a new comparison when one of the builds changed, and takes a finished one. The last
    /// one stays on screen until then.
    fn refresh_comparison(&mut self, egui_ctx: &egui::Context) {
        let ctx = self.load_ctx();
        let Some(other) = self.compare_tab.build() else {
            self.compare_tab.result = None;
            self.compare_tab.tree = None;
            self.compared = None;
            return;
        };
        let xml = other.file.to_xml(&other.data, &self.data);
        let known = self.compare_tab.tree.as_ref().is_some_and(|(from, _)| *from == xml);
        if !known && let Some(other) = self.compare_tab.build() {
            let (tree, items) = (other.data.tree.clone(), other.data.items.clone());
            let tree = self.other_tree(ctx, tree, &items);
            self.compare_tab.tree = tree.map(|tree| (xml.clone(), tree));
        }
        let Some(open) = self.calculated.as_ref().map(|c| &c.xml) else { return };
        let current = |files: &Files| files.0 == *open && files.1 == xml;
        if self.compared.as_ref().is_some_and(current) {
            return;
        }
        let files = (open.clone(), xml);
        #[cfg(target_arch = "wasm32")]
        {
            let outcome = work_out(ctx, &files);
            self.compared_as(files, outcome);
            egui_ctx.request_repaint();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some((files, rx)) = self.compare_builds_job.take() {
                match rx.try_recv() {
                    Ok(outcome) => self.compared_as(files, outcome),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        self.compare_builds_job = Some((files, rx));
                    }
                    // The thread always answers; without one, the next frame starts another.
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
                }
            } else {
                let (tx, rx) = std::sync::mpsc::channel();
                let wanted = files.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(work_out(ctx, &wanted));
                });
                self.compare_builds_job = Some((files, rx));
            }
            egui_ctx.request_repaint_after(Duration::from_millis(30));
        }
    }

    fn compared_as(&mut self, files: Files, outcome: Outcome) {
        if let Some((_, tree)) = &mut self.compare_tab.tree {
            tree.passives.clone_from(&outcome.passives);
        }
        self.compared = Some(files);
        self.compare_tab.result = Some(outcome);
    }

    /// The other build's tree with the passives of its cluster jewels.
    fn other_tree(
        &self,
        ctx: &'static LoadContext<'static>,
        tree: TreeSpecData,
        items: &[pob_items::Item],
    ) -> Option<OtherTree> {
        let mut tree = self.read_tree(ctx, tree, items);
        let (graph, rings) = self.with_rings(ctx, &mut tree)?;
        let raw = self.data.trees.get(&tree.version)?;
        // Until the comparison is there, the passives are those of the last one.
        let passives = self.compare_tab.result.as_ref().map(|r| r.passives.clone());
        Some(OtherTree {
            rings: self.tree_view.layout_with(&tree.version, raw, &rings),
            version: tree.version,
            spec: tree.spec,
            jewels: tree.socketed,
            graph,
            passives: passives.unwrap_or_default(),
        })
    }

    /// Loads a build to compare with: from a build file's path, a link (which is downloaded first)
    /// or a code. `name` can be empty.
    pub(super) fn import_comparison(&mut self, text: &str, name: String) {
        #[cfg(not(target_arch = "wasm32"))]
        if text.to_lowercase().ends_with(".xml") {
            let read = std::fs::read_to_string(text).map_err(|e| e.to_string());
            let file = std::path::Path::new(text).file_stem();
            let file = file.map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let label = if name.is_empty() { file } else { name };
            let loaded =
                read.and_then(|xml| BuildFile::parse(&xml, &self.data).map_err(|e| e.to_string()));
            return self.add_comparison(loaded, label);
        }
        self.compared_name = name;
        if self.is_code(text, Target::Compare) {
            self.import_comparison_code(text, "Imported build");
        }
    }

    /// Adds a build to compare with from its code. `default` is its name if the user gave none.
    pub(super) fn import_comparison_code(&mut self, code: &str, default: &str) {
        let name = std::mem::take(&mut self.compared_name);
        let label = if name.is_empty() { default.to_string() } else { name };
        self.add_comparison(
            BuildFile::from_code(code, &self.data).map_err(|e| e.to_string()),
            label,
        );
    }

    fn add_comparison(&mut self, loaded: Result<(BuildFile, BuildData), String>, label: String) {
        match loaded {
            Ok((file, data)) => {
                self.compare_tab.add(label, file, data);
                self.import_export.message = None;
                // Like PoB: "Import as comparison" on the Import/Export tab leads here.
                if self.tab == Tab::ImportExport {
                    self.tab = Tab::Compare;
                }
            }
            Err(e) => self.tell(Target::Compare, e, true),
        }
    }

    /// Adds the other build's tree to the open build's, and shows it if `and_use`.
    pub(super) fn copy_tree(&mut self, and_use: bool) {
        let data = self.build_data();
        self.file.to_xml(&data, &self.data);
        let Some(other) = self.compare_tab.build() else { return };
        let trees = other.file.sets(SetKind::Tree);
        let title = trees.iter().find(|tree| tree.active).map_or("Default", |t| &t.title);
        let title = format!("{title} (Compared)");
        let Some(place) = self.file.add_tree_of(&other.file, &title) else { return };
        let added = SetChange::New { title };
        self.history.trees_changed(&added, self.file.sets(SetKind::Tree).len());
        if and_use {
            self.change_sets(SetKind::Tree, &SetChange::Select(place));
        }
    }

    /// Adds an item of the other build to the open build, and puts it in a slot if there is one.
    pub(super) fn copy_item(&mut self, text: &str, slot: Option<&str>) {
        let ctx = self.load_ctx();
        let items = &mut self.build.items;
        let id = items.add(tabs::items::normalised(text, Some(&ctx.items)));
        let Some(slot) = slot else { return };
        match slot.strip_prefix("Jewel ").and_then(|node| node.parse().ok()) {
            Some(node) => items.jewels.insert(node, id),
            None => items.set.slots.insert(slot.to_string(), id),
        };
    }
}
