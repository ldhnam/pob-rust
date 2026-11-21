//! The application: top tabs, left sidebar, and the open build's state.

use std::sync::Arc;
use std::time::{Duration, Instant};

use std::collections::BTreeMap;

use eframe::egui;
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
    started: Instant,
    startup: Option<Duration>,
    debug: DebugHooks,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, data: Arc<GameData>, started: Instant) -> Self {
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
        Self {
            data,
            graphs,
            build,
            tab,
            tree_view,
            skills_tab,
            items_tab,
            started,
            startup: None,
            debug: DebugHooks::from_env(),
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
        egui::Panel::top("tabs").show(ui, |ui| self.top_bar(ui));
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| match self.tab {
            Tab::Tree => {
                if let Some(graph) = self.graphs.get(&self.build.tree_version) {
                    self.tree_view.ui(ui, graph, &mut self.build.spec);
                }
            }
            Tab::Notes => tabs::padded(ui, |ui| tabs::notes::ui(ui, &mut self.build.notes)),
            Tab::Skills => self.skills_tab.ui(ui, &mut self.build.skills),
            Tab::Items => self.items_tab.ui(ui, &self.data, &mut self.build.items),
            other => tabs::padded(ui, |ui| tabs::placeholder(ui, other)),
        });
        self.debug.frame(ui.ctx());
    }
}
