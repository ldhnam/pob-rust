//! The application: top tabs, left sidebar, and the open build's state.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use pob_data::GameData;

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
}

/// The open build (grows as tabs gain features).
pub struct Build {
    /// Passive tree version, e.g. `3_30`.
    pub tree_version: String,
    /// Index into the tree's class list.
    pub class: usize,
    /// Index into the class's ascendancies (`None` = no ascendancy).
    pub ascendancy: Option<usize>,
    pub level: u32,
    pub notes: String,
}

impl Build {
    pub fn new(data: &GameData) -> Self {
        Self {
            tree_version: data.trees.keys().next_back().cloned().unwrap_or_default(),
            class: 0,
            ascendancy: None,
            level: 1,
            notes: String::new(),
        }
    }
}

pub struct App {
    pub data: Arc<GameData>,
    pub build: Build,
    tab: Tab,
    tree_view: tabs::tree::TreeView,
    started: Instant,
    startup: Option<Duration>,
    debug: DebugHooks,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, data: Arc<GameData>, started: Instant) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let build = Build::new(&data);
        let tree_view = tabs::tree::TreeView::new(&data, &build.tree_version);
        let tab =
            std::env::var("POB_GUI_TAB").ok().and_then(|t| Tab::from_name(&t)).unwrap_or(Tab::Tree);
        Self { data, build, tab, tree_view, started, startup: None, debug: DebugHooks::from_env() }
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
        let Some(tree) = self.data.trees.get(&self.build.tree_version) else { return };
        ui.heading("Character");
        egui::Grid::new("character").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Class");
            let class_name = tree.classes.get(self.build.class).map_or("?", |c| c.name.as_str());
            egui::ComboBox::from_id_salt("class").selected_text(class_name).show_ui(ui, |ui| {
                for (i, c) in tree.classes.iter().enumerate() {
                    if ui.selectable_value(&mut self.build.class, i, &c.name).changed() {
                        self.build.ascendancy = None;
                    }
                }
            });
            ui.end_row();

            ui.label("Ascendancy");
            let ascendancies = tree
                .classes
                .get(self.build.class)
                .map(|c| c.ascendancies.as_slice())
                .unwrap_or(&[]);
            let asc_name = self
                .build
                .ascendancy
                .and_then(|i| ascendancies.get(i))
                .map_or("None", |a| a.name.as_str());
            egui::ComboBox::from_id_salt("ascendancy").selected_text(asc_name).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.build.ascendancy, None, "None");
                for (i, a) in ascendancies.iter().enumerate() {
                    ui.selectable_value(&mut self.build.ascendancy, Some(i), &a.name);
                }
            });
            ui.end_row();

            ui.label("Level");
            ui.add(egui::DragValue::new(&mut self.build.level).range(1..=100));
            ui.end_row();

            ui.label("Tree");
            ui.label(self.build.tree_version.replace('_', "."));
            ui.end_row();
        });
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
        egui::Panel::top("tabs").show(ui, |ui| self.top_bar(ui));
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| match self.tab {
            Tab::Tree => {
                let asc_id = self
                    .data
                    .trees
                    .get(&self.build.tree_version)
                    .and_then(|t| t.classes.get(self.build.class))
                    .and_then(|c| self.build.ascendancy.and_then(|i| c.ascendancies.get(i)))
                    .map(|a| a.id.clone());
                let selection = tabs::tree::Selection { ascendancy_id: asc_id.as_deref() };
                self.tree_view.ui(ui, &selection)
            }
            Tab::Notes => tabs::padded(ui, |ui| tabs::notes::ui(ui, &mut self.build.notes)),
            other => tabs::padded(ui, |ui| tabs::placeholder(ui, other)),
        });
        self.debug.frame(ui.ctx());
    }
}
