//! The application: top tabs, left sidebar, and the open build's state.

use std::sync::Arc;
use web_time::{Duration, Instant};

use std::collections::BTreeMap;

use eframe::egui;
use pob_build::{BuildData, BuildFile, TreeSpecData};
use pob_data::GameData;
use pob_skills::SkillSet;
use pob_tree::{PassiveSpec, TreeGraph};

use crate::debug::DebugHooks;
use crate::tabs;

/// Top-level tabs, in upstream's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Tree,
    Skills,
    Items,
    Calcs,
    Config,
    ImportExport,
    Notes,
}

impl Tab {
    pub const ALL: [Tab; 7] = [
        Tab::Tree,
        Tab::Skills,
        Tab::Items,
        Tab::Calcs,
        Tab::Config,
        Tab::ImportExport,
        Tab::Notes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Tree => "Tree",
            Tab::Skills => "Skills",
            Tab::Items => "Items",
            Tab::Calcs => "Calcs",
            Tab::Config => "Configuration",
            Tab::ImportExport => "Import/Export",
            Tab::Notes => "Notes",
        }
    }

    fn from_name(name: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|t| t.label().eq_ignore_ascii_case(name))
    }

    /// Upstream's `viewMode` name for this tab.
    fn view_mode(self) -> &'static str {
        match self {
            Tab::Tree => "TREE",
            Tab::Skills => "SKILLS",
            Tab::Items => "ITEMS",
            Tab::Calcs => "CALCS",
            Tab::Config => "CONFIG",
            Tab::ImportExport => "IMPORT",
            Tab::Notes => "NOTES",
        }
    }

    /// The tab for an upstream `viewMode`; modes we don't have yet (party, compare) open the tree.
    fn from_view_mode(mode: &str) -> Tab {
        Tab::ALL.into_iter().find(|t| t.view_mode().eq_ignore_ascii_case(mode)).unwrap_or(Tab::Tree)
    }
}

/// The open build (grows as tabs gain features).
pub struct Build {
    /// Passive tree version, e.g. `3_30`.
    pub tree_version: String,
    /// Class, ascendancy and allocated nodes.
    pub spec: PassiveSpec,
    pub level: u32,
    pub notes: String,
    pub skills: SkillSet,
    /// Index of the main socket group (upstream `mainSocketGroup`, 0-based here).
    pub main_socket_group: usize,
    pub items: tabs::items::BuildItems,
}

impl Build {
    pub fn new(data: &GameData, graphs: &BTreeMap<String, TreeGraph>) -> Self {
        let tree_version = data.trees.keys().next_back().cloned().unwrap_or_default();
        let spec = graphs.get(&tree_version).map(|g| PassiveSpec::new(g, 0)).unwrap_or_default();
        Self {
            tree_version,
            spec,
            level: 1,
            notes: String::new(),
            skills: SkillSet { id: 1, ..Default::default() },
            main_socket_group: 0,
            items: Default::default(),
        }
    }
}

/// Passive points available at a level (upstream: level - 1, plus 22 from quests at level 1+;
/// shown as a guide until bandits and other sources are modelled).
fn available_points(level: u32) -> u32 {
    level.saturating_sub(1) + 22
}

pub struct App {
    pub data: Arc<GameData>,
    pub graphs: BTreeMap<String, TreeGraph>,
    pub build: Build,
    tab: Tab,
    tree_view: tabs::tree::TreeView,
    skills_tab: tabs::skills::SkillsTab,
    items_tab: tabs::items::ItemsTab,
    import_export: tabs::import_export::ImportExportTab,
    /// The build's XML document (keeps everything we don't edit).
    file: BuildFile,
    /// A build link being downloaded in the background: (site label, result channel).
    #[cfg(not(target_arch = "wasm32"))]
    download: Option<(&'static str, std::sync::mpsc::Receiver<Result<String, String>>)>,
    started: Instant,
    startup: Option<Duration>,
    debug: DebugHooks,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        data: Arc<GameData>,
        started: Instant,
        open_path: Option<String>,
    ) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let graphs: BTreeMap<String, TreeGraph> =
            data.trees.iter().map(|(v, t)| (v.clone(), TreeGraph::from_raw(t))).collect();
        let mut build = Build::new(&data, &graphs);
        // Debug hook (see debug.rs): start with an imported tree link.
        if let (Ok(url), Some(graph)) =
            (std::env::var("POB_GUI_TREE_URL"), graphs.get(&build.tree_version))
        {
            match PassiveSpec::decode_url(graph, &url) {
                Ok(spec) => build.spec = spec,
                Err(e) => eprintln!("POB_GUI_TREE_URL: {e}"),
            }
        }
        let tree_view = tabs::tree::TreeView::new(&data, &build.tree_version);
        let skills_tab = tabs::skills::SkillsTab::new(&data);
        let items_tab = tabs::items::ItemsTab::new(&data);
        let tab =
            std::env::var("POB_GUI_TAB").ok().and_then(|t| Tab::from_name(&t)).unwrap_or(Tab::Tree);
        let mut app = Self {
            data,
            graphs,
            build,
            tab,
            tree_view,
            skills_tab,
            items_tab,
            import_export: Default::default(),
            file: BuildFile::new_empty(),
            #[cfg(not(target_arch = "wasm32"))]
            download: None,
            started,
            startup: None,
            debug: DebugHooks::from_env(),
        };
        if let Some(path) = open_path {
            app.import_export.set_path(&path);
            app.open_file(&path);
        }
        // Debug hook (see debug.rs): import a code or link at startup.
        if let Ok(text) = std::env::var("POB_GUI_IMPORT") {
            app.import_export.set_code(&text);
            app.import_text(&text);
        }
        app
    }

    /// Replaces the open build with a loaded one.
    fn load_build(&mut self, file: BuildFile, data: BuildData) {
        let version = if self.data.trees.contains_key(&data.tree.tree_version) {
            data.tree.tree_version.clone()
        } else {
            self.import_export.message = Some((
                format!(
                    "This build uses tree version {}, which isn't available; showing tree {} instead.",
                    data.tree.tree_version.replace('_', "."),
                    self.build.tree_version.replace('_', ".")
                ),
                true,
            ));
            self.build.tree_version.clone()
        };
        let mut spec = PassiveSpec {
            class_id: data.tree.class_id,
            ascend_id: data.tree.ascend_id,
            secondary_ascend_id: data.tree.secondary_ascend_id,
            alloc: data.tree.nodes.iter().copied().collect(),
            mastery_effects: data.tree.mastery_effects.clone(),
        };
        if let Some(graph) = self.graphs.get(&version) {
            spec.alloc.retain(|id| graph.nodes.contains_key(id));
        }
        self.build = Build {
            tree_version: version,
            spec,
            level: data.level,
            notes: data.notes,
            skills: data.skills,
            main_socket_group: data.main_socket_group.saturating_sub(1),
            items: tabs::items::BuildItems { items: data.items, set: data.item_set },
        };
        self.file = file;
        // A new build starts with a fresh, centred tree view (upstream loads it per build).
        self.tree_view.reset_view();
    }

    /// The open build as file data.
    fn build_data(&self) -> BuildData {
        let tree = self.data.trees.get(&self.build.tree_version);
        let class = tree.and_then(|t| t.classes.get(self.build.spec.class_id as usize));
        let ascend = class.and_then(|c| {
            (self.build.spec.ascend_id as usize).checked_sub(1).and_then(|i| c.ascendancies.get(i))
        });
        let url = self.graphs.get(&self.build.tree_version).map(|g| {
            format!(
                "https://www.pathofexile.com/passive-skill-tree/{}",
                self.build.spec.encode_url(g)
            )
        });
        BuildData {
            level: self.build.level,
            class_name: class.map_or_else(|| "Scion".into(), |c| c.name.clone()),
            ascend_class_name: ascend.map_or_else(|| "None".into(), |a| a.name.clone()),
            main_socket_group: self.build.main_socket_group + 1,
            view_mode: self.tab.view_mode().to_string(),
            tree: TreeSpecData {
                tree_version: self.build.tree_version.clone(),
                class_id: self.build.spec.class_id,
                ascend_id: self.build.spec.ascend_id,
                secondary_ascend_id: self.build.spec.secondary_ascend_id,
                nodes: self.build.spec.alloc.iter().copied().collect(),
                mastery_effects: self.build.spec.mastery_effects.clone(),
                url,
            },
            skills: self.build.skills.clone(),
            items: self.build.items.items.clone(),
            item_set: self.build.items.set.clone(),
            notes: self.build.notes.clone(),
        }
    }

    fn open_file(&mut self, path: &str) {
        let result = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|xml| BuildFile::parse(&xml, &self.data).map_err(|e| e.to_string()));
        match result {
            Ok((file, data)) => {
                self.import_export.message = Some((format!("Opened {path}"), false));
                // Like upstream: an opened build returns to the tab it was saved on.
                let tab = Tab::from_view_mode(&data.view_mode);
                self.load_build(file, data);
                self.tab = tab;
            }
            Err(e) => {
                self.import_export.message = Some((format!("Couldn't open {path}: {e}"), true))
            }
        }
    }

    fn handle_import_export(&mut self, action: tabs::import_export::Action, ctx: &egui::Context) {
        use tabs::import_export::Action;
        match action {
            Action::OpenFile(path) => self.open_file(&path),
            Action::SaveFile(path) => {
                let data = self.build_data();
                let xml = self.file.to_xml(&data, &self.data);
                self.import_export.message = Some(match std::fs::write(&path, xml) {
                    Ok(()) => (format!("Saved {path}"), false),
                    Err(e) => (format!("Couldn't save {path}: {e}"), true),
                });
            }
            Action::ImportCode(text) => self.import_text(&text),
            Action::CopyCode => {
                let data = self.build_data();
                ctx.copy_text(self.file.to_code(&data, &self.data));
                self.import_export.message =
                    Some(("Build code copied to the clipboard".into(), false));
            }
        }
    }

    /// Imports pasted text: a build site link (downloaded in the background) or a build code.
    fn import_text(&mut self, text: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(link) = pob_import::parse_link(text) {
            let (tx, rx) = std::sync::mpsc::channel();
            let site = link.site.label();
            std::thread::spawn(move || {
                let _ = tx.send(pob_import::download_code(&link).map_err(|e| e.to_string()));
            });
            self.download = Some((site, rx));
            self.import_export.message =
                Some((format!("Downloading the build from {site}..."), false));
            return;
        }
        // A link we can't import (e.g. a poe.ninja character page): explain instead of failing
        // to decode it as a build code.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(hint) = pob_import::unsupported_link_hint(text) {
            self.import_export.message = Some((hint, true));
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if text.contains("pobb.in/") || text.contains("poe.ninja/") {
            self.import_export.message = Some((
                "Importing from links isn't available in the browser version yet. Open the link, copy the build code, and paste it here.".into(),
                true,
            ));
            return;
        }
        self.import_code(text, "Build imported");
    }

    fn import_code(&mut self, code: &str, success: &str) {
        match BuildFile::from_code(code, &self.data) {
            Ok((file, data)) => {
                self.import_export.message = Some((success.to_string(), false));
                self.load_build(file, data);
                // Like upstream (ImportTab.lua): after an import, show the tree.
                self.tab = Tab::Tree;
            }
            Err(e) => self.import_export.message = Some((e.to_string(), true)),
        }
    }

    /// Finishes a background link download, if one completed.
    #[cfg(not(target_arch = "wasm32"))]
    fn poll_download(&mut self, ctx: &egui::Context) {
        let Some((site, rx)) = &self.download else { return };
        match rx.try_recv() {
            Ok(result) => {
                let site = *site;
                self.download = None;
                match result {
                    Ok(code) => self.import_code(&code, &format!("Build imported from {site}")),
                    Err(e) => {
                        self.import_export.message =
                            Some((format!("Couldn't import from {site}: {e}"), true))
                    }
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100))
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.download = None;
                self.import_export.message =
                    Some(("The download stopped unexpectedly".into(), true));
            }
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for tab in Tab::ALL {
                ui.selectable_value(&mut self.tab, tab, tab.label());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(t) = self.startup {
                    ui.weak(format!(
                        "data {} · started in {} ms",
                        self.data.manifest.upstream.tag,
                        t.as_millis()
                    ));
                }
            });
        });
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let (Some(tree), Some(graph)) = (
            self.data.trees.get(&self.build.tree_version),
            self.graphs.get(&self.build.tree_version),
        ) else {
            return;
        };
        let spec = &mut self.build.spec;
        ui.heading("Character");
        egui::Grid::new("character").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Class");
            let mut class = spec.class_id as usize;
            let class_name = tree.classes.get(class).map_or("?", |c| c.name.as_str());
            egui::ComboBox::from_id_salt("class").selected_text(class_name).show_ui(ui, |ui| {
                for (i, c) in tree.classes.iter().enumerate() {
                    ui.selectable_value(&mut class, i, &c.name);
                }
            });
            if class != spec.class_id as usize {
                spec.select_class(graph, class as u8);
            }
            ui.end_row();

            ui.label("Ascendancy");
            let ascendancies =
                tree.classes.get(class).map(|c| c.ascendancies.as_slice()).unwrap_or(&[]);
            let mut ascend = spec.ascend_id as usize;
            let asc_name = ascend
                .checked_sub(1)
                .and_then(|i| ascendancies.get(i))
                .map_or("None", |a| a.name.as_str());
            egui::ComboBox::from_id_salt("ascendancy").selected_text(asc_name).show_ui(ui, |ui| {
                ui.selectable_value(&mut ascend, 0, "None");
                for (i, a) in ascendancies.iter().enumerate() {
                    ui.selectable_value(&mut ascend, i + 1, &a.name);
                }
            });
            if ascend != spec.ascend_id as usize {
                spec.select_ascend(graph, ascend as u8);
            }
            ui.end_row();

            ui.label("Level");
            ui.add(egui::DragValue::new(&mut self.build.level).range(1..=100));
            ui.end_row();

            let (used, asc_used) = spec.count_alloc(graph);
            let available = available_points(self.build.level);
            ui.label("Points");
            let text = format!("{used} / {available}");
            if used > available {
                ui.colored_label(egui::Color32::from_rgb(0xff, 0x70, 0x60), text);
            } else {
                ui.label(text);
            }
            ui.end_row();

            ui.label("Ascendancy points");
            ui.label(format!("{asc_used} / {}", tree.points.ascendancy_points));
            ui.end_row();

            ui.label("Tree");
            ui.label(self.build.tree_version.replace('_', "."));
            ui.end_row();
        });
        if ui.button("Reset tree").clicked() {
            spec.reset_nodes(graph);
        }
        ui.separator();
        ui.heading("Main skill");
        let options = tabs::skills::main_skill_options(&self.data, &self.build.skills);
        if options.is_empty() {
            ui.weak("Add a socket group with an active gem on the Skills tab.");
        } else {
            let current = options
                .iter()
                .find(|(i, _)| *i == self.build.main_socket_group)
                .map_or_else(|| options[0].1.clone(), |(_, n)| n.clone());
            egui::ComboBox::from_id_salt("main_skill").selected_text(current).width(220.0).show_ui(
                ui,
                |ui| {
                    for (i, name) in &options {
                        ui.selectable_value(&mut self.build.main_socket_group, *i, name);
                    }
                },
            );
        }
        ui.separator();
        ui.heading("Stats");
        ui.weak(
            "Stats need the calculation engine (milestone M6). Until then this panel stays empty.",
        );
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.startup.is_none() {
            let t = self.started.elapsed();
            self.startup = Some(t);
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("startup: {} ms to first frame", t.as_millis());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_download(ui.ctx());
        egui::Panel::top("tabs").show(ui, |ui| self.top_bar(ui));
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| match self.tab {
            Tab::Tree => {
                if let Some(graph) = self.graphs.get(&self.build.tree_version) {
                    self.tree_view.ui(ui, &self.build.tree_version, graph, &mut self.build.spec);
                }
            }
            Tab::Notes => tabs::padded(ui, |ui| tabs::notes::ui(ui, &mut self.build.notes)),
            Tab::Skills => self.skills_tab.ui(ui, &mut self.build.skills),
            Tab::Items => self.items_tab.ui(ui, &self.data, &mut self.build.items),
            Tab::ImportExport => {
                let action = tabs::padded(ui, |ui| self.import_export.ui(ui));
                if let Some(a) = action {
                    self.handle_import_export(a, ui.ctx());
                }
            }
            other => tabs::padded(ui, |ui| tabs::placeholder(ui, other)),
        });
        self.debug.frame(ui.ctx());
    }
}
