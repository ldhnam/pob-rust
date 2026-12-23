//! The application window: top bar, left sidebar, tab area, and the open build's state.
//!
//! [`App`] owns everything: the game data, the open [`Build`], and one state struct per tab.
//! egui is an *immediate-mode* GUI: there are no long-lived widget objects. Every frame, eframe
//! calls `App::ui`, which redraws the whole window from the current state, and each widget call
//! returns what the user did to it this frame (clicked, changed, ...). So "handling an event"
//! is just an `if` right after drawing the widget.
//!
//! The layout copies Path of Building (PoB): a top bar, a 312 px sidebar on the left with the
//! tab buttons and main skill, and the selected tab's contents in the rest of the window.

use std::sync::Arc;
use web_time::{Duration, Instant};

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Rect};
use pob_build::party::PartyTab;
use pob_build::sets::SetKind;
use pob_build::{BuildData, BuildFile, TreeSpecData};
use pob_data::GameData;
use pob_skills::SkillSet;
use pob_tree::{ClassChoice, ClusterJewelData, PassiveSpec, TreeGraph};

use crate::debug::DebugHooks;
use crate::undo::{Cause, Histories, TreeState};
use crate::{compare, tabs};

mod compared;
mod sets;

/// The main tabs, in PoB's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Tree,
    Skills,
    Items,
    Calcs,
    Config,
    ImportExport,
    Notes,
    Party,
    Compare,
}

impl Tab {
    /// Every tab, for looking one up by name.
    pub const ALL: [Tab; 9] = [
        Tab::Tree,
        Tab::Skills,
        Tab::Items,
        Tab::Calcs,
        Tab::Config,
        Tab::ImportExport,
        Tab::Notes,
        Tab::Party,
        Tab::Compare,
    ];

    /// The tab's display name. `&'static str` means the string lives for the whole program
    /// (it's a literal baked into the binary).
    pub fn label(self) -> &'static str {
        match self {
            Tab::Tree => "Tree",
            Tab::Skills => "Skills",
            Tab::Items => "Items",
            Tab::Calcs => "Calcs",
            Tab::Config => "Configuration",
            Tab::ImportExport => "Import/Export",
            Tab::Notes => "Notes",
            Tab::Party => "Party",
            Tab::Compare => "Compare",
        }
    }

    /// Finds a tab by its label, ignoring case (used by the `POB_GUI_TAB` debug hook).
    fn from_name(name: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|t| t.label().eq_ignore_ascii_case(name))
    }

    /// The name PoB saves in a build file's `viewMode` attribute for this tab.
    fn view_mode(self) -> &'static str {
        match self {
            Tab::Tree => "TREE",
            Tab::Skills => "SKILLS",
            Tab::Items => "ITEMS",
            Tab::Calcs => "CALCS",
            Tab::Config => "CONFIG",
            Tab::ImportExport => "IMPORT",
            Tab::Notes => "NOTES",
            Tab::Party => "PARTY",
            Tab::Compare => "COMPARE",
        }
    }

    /// The tab for a saved `viewMode`; an unknown one opens the tree.
    fn from_view_mode(mode: &str) -> Tab {
        Tab::ALL.into_iter().find(|t| t.view_mode().eq_ignore_ascii_case(mode)).unwrap_or(Tab::Tree)
    }
}

/// The open build: what the user is editing (grows as tabs gain features).
pub struct Build {
    /// Passive tree version, e.g. `3_30`.
    pub tree_version: String,
    /// Class, ascendancy and allocated nodes.
    pub spec: PassiveSpec,
    pub level: u32,
    pub notes: String,
    pub skills: SkillSet,
    /// Index of the main socket group. PoB's `mainSocketGroup` counts from 1; we count from 0.
    pub main_socket_group: usize,
    pub items: tabs::items::BuildItems,
    /// The Configuration tab's inputs (the active config set's).
    pub config: BTreeMap<String, pob_build::model::ConfigValue>,
    /// The Configuration tab's groups of custom modifiers; there is always one.
    pub custom_mods: Vec<pob_build::model::CustomModBlock>,
    /// The timeless jewel search's settings, once there are some.
    pub timeless: Option<pob_build::model::TimelessData>,
    /// The Party tab: what the party's other members give to this build.
    pub party: PartyTab,
    /// "Export Support": the saved build holds what it gives to its party.
    pub export_party: bool,
}

impl Build {
    /// An empty build on the newest tree version (the last key of the sorted map).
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
            config: BTreeMap::new(),
            custom_mods: vec![pob_build::model::CustomModBlock::first("")],
            timeless: None,
            party: PartyTab::default(),
            export_party: false,
        }
    }
}

/// Passive points available at a level: one per level after 1, plus 22 from quests, as PoB
/// counts them.
///
/// It's only a guide until bandits and other point sources are modelled.
fn available_points(level: u32) -> u32 {
    level.saturating_sub(1) + 22
}

/// Drops the passives that don't connect to the class's start any more, as PoB does when another
/// class or ascendancy is chosen. Returns a message if there were some.
///
/// PoB asks first, and offers to connect the tree; here Ctrl+Z brings them back.
fn drop_unconnected(spec: &mut PassiveSpec, graph: &TreeGraph) -> Option<String> {
    let before = spec.alloc.len();
    spec.refresh(graph);
    let dropped = before.saturating_sub(spec.alloc.len());
    (dropped > 0).then(|| {
        format!(
            "{dropped} passives don't connect to the new start and were removed (Ctrl+Z undoes)"
        )
    })
}

/// The whole application state. eframe keeps one `App` alive and calls `ui` on it every frame.
pub struct App {
    pub data: Arc<GameData>,
    /// Each tree version's node graph, built once at startup, keyed like `data.trees`.
    pub graphs: BTreeMap<String, TreeGraph>,
    pub build: Build,
    tab: Tab,
    tree_view: tabs::tree::TreeView,
    skills_tab: tabs::skills::SkillsTab,
    items_tab: tabs::items::ItemsTab,
    import_export: tabs::import_export::ImportExportTab,
    party_tab: tabs::party::PartyUi,
    compare_tab: tabs::compare_tab::CompareTab,
    /// The two build files the Compare tab's result was made from.
    compared: Option<compared::Files>,
    /// The Compare tab's next result, on another thread.
    #[cfg(not(target_arch = "wasm32"))]
    compare_builds_job: Option<compared::Job>,
    /// The name the user gave the build that is being imported to compare with, or nothing.
    compared_name: String,
    /// The "Buy Similar" window of the Compare and Items tabs.
    buy_similar: tabs::buy_similar::BuySimilar,
    /// The build's XML document (keeps everything we don't edit).
    file: BuildFile,
    /// A build link being downloaded on a background thread.
    #[cfg(not(target_arch = "wasm32"))]
    download: Option<Download>,
    /// Timeless jewel tables on their way.
    timeless: crate::timeless::TableDownloads,
    /// The timeless jewel search's window while it's open.
    jewel_search: Option<tabs::tree_timeless::JewelSearch>,
    /// The window with the build's trees or sets while it's open.
    set_manager: Option<tabs::sets::SetManager>,
    /// What the tree lists show about each tree, and the build it was read for.
    tree_infos: Option<(String, Vec<tabs::sets::TreeInfo>)>,
    /// The name shown in the top bar: the file name, or "Unnamed build".
    build_name: String,
    /// Where Save writes (the opened or last saved file).
    save_path: Option<String>,
    /// Level box text, and PoB's Auto/Manual level mode (Auto sets the level from points).
    level_text: String,
    level_auto: bool,
    /// Whether the pending import makes a new build (PoB's "Import to a new build").
    import_new: bool,
    config_tab: tabs::config::ConfigTab,
    calcs_tab: tabs::calcs::CalcsTab,
    /// PoB's Calcs tab sections, read once from the game data.
    calc_sections: Vec<pob_calc::calc_sections::CalcSection>,
    /// PoB's config options, read once from the game data.
    config_entries: Vec<pob_calc::config_view::ConfigEntry>,
    /// When the program started, and the time it took to draw the first frame.
    started: Instant,
    startup: Option<Duration>,
    debug: DebugHooks,
    /// The game data prepared for loading builds into the calculation engine (made on the
    /// first calculation).
    load_ctx: Option<&'static pob_build::model::LoadContext<'static>>,
    /// The jewels in the tree's sockets, read from their items (see [`App::update_jewels`]).
    socket_jewels: tabs::tree_jewels::SocketJewels,
    /// The sockets and items `socket_jewels` was read from, to notice a change.
    socket_items: Vec<(u32, Option<pob_items::Item>)>,
    /// The tree with the passives of the build's cluster jewels (see [`App::update_clusters`]).
    clusters: Option<Clusters>,
    /// The open build's calculated sidebar, and the build file it was calculated from.
    calculated: Option<Calculated>,
    /// How far the stat box is scrolled, in pixels.
    stat_scroll: f32,
    /// What each tab can undo and redo.
    history: Histories,
}

/// Where a pasted or downloaded build goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// It becomes the open build.
    Build,
    /// The Party tab takes what it gives to its party.
    Party,
    /// The Compare tab shows it next to the open build.
    Compare,
}

/// A build link's download. The thread sends its result through the channel; `poll_download` checks
/// it each frame.
#[cfg(not(target_arch = "wasm32"))]
struct Download {
    /// The site's name.
    site: &'static str,
    result: std::sync::mpsc::Receiver<Result<String, String>>,
    target: Target,
}

/// The tree's graph with the rings of passives that cluster jewels add.
struct Clusters {
    /// The tree version and the jewels (by their allocated socket) it was made for.
    version: String,
    jewels: BTreeMap<u32, ClusterJewelData>,
    graph: TreeGraph,
}

/// The graph of a tree version: with the cluster jewels' passives if the build has some.
///
/// It takes the two fields of [`App`] it needs, so that the build can be changed next to it.
fn tree_graph<'g>(
    graphs: &'g BTreeMap<String, TreeGraph>,
    clusters: &'g Option<Clusters>,
    version: &str,
) -> Option<&'g TreeGraph> {
    let with_rings = clusters.as_ref().filter(|c| c.version == version && !c.jewels.is_empty());
    with_rings.map(|c| &c.graph).or_else(|| graphs.get(version))
}

/// A calculation of the open build.
struct Calculated {
    /// The build file it was made from: when the build's file text changes, it is redone.
    xml: String,
    sidebar: pob_calc::sidebar::Sidebar,
    /// Per config entry, whether the build makes the option relevant.
    relevant: Vec<bool>,
    /// The values number boxes show in grey when empty (PoB's config placeholders, some set
    /// by the calculation, such as the enemy's level).
    placeholders: BTreeMap<String, pob_build::model::ConfigValue>,
    /// The character's strength, dexterity and intelligence.
    attributes: [f64; 3],
    /// The passive points from something else than levels and quests.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    extra_points: u32,
    /// The Calcs tab's texts, from its own calculation (made when the tab is first shown).
    calcs: Option<Vec<pob_calc::calc_sections::SectionView>>,
    /// The tree's heat map, for the stat and depth choice it was made with (made when the
    /// heat map is first shown with that choice).
    power: Option<(tabs::tree::HeatChoice, tabs::tree::HeatMap)>,
    /// A heat map being worked out on another thread, for its choice (native only).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    power_job: Option<(tabs::tree::HeatChoice, std::sync::mpsc::Receiver<PowerResult>)>,
    /// The Skills tab's gem sort for the open gem picker, for the request it answers.
    gem_sort: Option<tabs::skills::GemSortResult>,
    /// A gem sort being worked out on another thread, for its request (native only).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    gem_sort_job: Option<(tabs::skills::GemSortRequest, std::sync::mpsc::Receiver<GemSortOutcome>)>,
    /// The stat differences for tooltips.
    comparisons: compare::Comparisons,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    compare_job: Option<CompareJob>,
}

/// A stat comparison being worked out on another thread, for its request (native only).
type CompareJob = (compare::CompareRequest, std::sync::mpsc::Receiver<Vec<String>>);

/// A gem sort, or `None` when the calculation failed.
type GemSortOutcome = Option<pob_calc::gem_sort::GemSort>;

/// Node power for the heat map and the power report, or `None` when the calculation failed.
type PowerResult = Option<pob_calc::power::PowerResult>;

impl App {
    /// Sets up the theme and builds the initial state, then applies startup options.
    ///
    /// `open_path` is a build file from the command line. `CreationContext<'_>` borrows
    /// eframe's setup data; `'_` lets the compiler pick the lifetime, since we only use it here.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        data: Arc<GameData>,
        started: Instant,
        open_path: Option<String>,
    ) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        crate::ui::style::install(&cc.egui_ctx);
        let graphs: BTreeMap<String, TreeGraph> =
            data.trees.iter().map(|(v, t)| (v.clone(), TreeGraph::from_raw(t))).collect();
        let mut build = Build::new(&data, &graphs);
        // Debug hook (see debug.rs): start with an imported tree link.
        if let (Ok(url), Some(graph)) =
            (std::env::var("POB_GUI_TREE_URL"), graphs.get(&build.tree_version))
        {
            match PassiveSpec::decode_url(graph, &url) {
                Ok(mut spec) => {
                    spec.refresh(graph);
                    build.spec = spec;
                }
                Err(e) => eprintln!("POB_GUI_TREE_URL: {e}"),
            }
        }
        let tree_view = tabs::tree::TreeView::new(&data, &build.tree_version);
        let skills_tab = tabs::skills::SkillsTab::new(&data);
        let items_tab = tabs::items::ItemsTab::new(&data);
        let tab =
            std::env::var("POB_GUI_TAB").ok().and_then(|t| Tab::from_name(&t)).unwrap_or(Tab::Tree);
        let config_entries = pob_calc::config_view::config_entries(&data.tables);
        let calc_sections = pob_calc::calc_sections::calc_sections(&data.tables);
        let mut app = Self {
            data,
            graphs,
            build,
            tab,
            tree_view,
            skills_tab,
            items_tab,
            import_export: Default::default(),
            party_tab: Default::default(),
            compare_tab: Default::default(),
            compared: None,
            #[cfg(not(target_arch = "wasm32"))]
            compare_builds_job: None,
            compared_name: String::new(),
            buy_similar: Default::default(),
            file: BuildFile::new_empty(),
            #[cfg(not(target_arch = "wasm32"))]
            download: None,
            timeless: Default::default(),
            jewel_search: None,
            set_manager: None,
            tree_infos: None,
            build_name: "Unnamed build".into(),
            save_path: None,
            level_text: String::new(),
            level_auto: false,
            import_new: true,
            config_tab: Default::default(),
            config_entries,
            calcs_tab: Default::default(),
            calc_sections,
            started,
            startup: None,
            debug: DebugHooks::from_env(),
            load_ctx: None,
            socket_jewels: Default::default(),
            socket_items: Vec::new(),
            clusters: None,
            calculated: None,
            stat_scroll: 0.0,
            history: Histories { opened: true, ..Default::default() },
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
        // Debug hook (see debug.rs): a build to compare with.
        if let Ok(text) = std::env::var("POB_GUI_COMPARE") {
            app.import_comparison(&text, String::new());
        }
        if let Ok(stat) = std::env::var("POB_GUI_COMPARE_POWER") {
            app.compare_tab.report().choose(&stat);
        }
        // Debug hook (see debug.rs): set config inputs, as if typed on the Configuration tab.
        if let Ok(pairs) = std::env::var("POB_GUI_CONFIG") {
            use pob_build::model::ConfigValue;
            for pair in pairs.split(',') {
                let Some((name, value)) = pair.split_once('=') else { continue };
                let value = match value {
                    "true" => ConfigValue::Bool(true),
                    "false" => ConfigValue::Bool(false),
                    v => v
                        .parse()
                        .map_or_else(|_| ConfigValue::String(v.into()), ConfigValue::Number),
                };
                app.build.config.insert(name.trim().to_string(), value);
            }
        }
        // Debug hook: POB_GUI_TAB wins over the tab an opened or imported build picks.
        if let Some(tab) = std::env::var("POB_GUI_TAB").ok().and_then(|t| Tab::from_name(&t)) {
            app.tab = tab;
        }
        app
    }

    /// Replaces the open build with a loaded one.
    fn load_build(&mut self, file: BuildFile, data: BuildData) {
        self.jewel_search = None;
        self.set_manager = None;
        let ctx = self.load_ctx();
        let tree = self.read_tree(ctx, data.tree, &data.items);
        if let Some(missing) = tree.missing {
            self.import_export.message = Some((missing, true));
        }
        self.socket_jewels = tree.socketed;
        self.build = Build {
            tree_version: tree.version,
            spec: tree.spec,
            level: data.level,
            notes: data.notes,
            skills: data.skills,
            main_socket_group: data.main_socket_group.saturating_sub(1),
            items: tabs::items::BuildItems {
                items: data.items,
                set: data.item_set,
                jewels: tree.jewels,
            },
            config: data.config,
            custom_mods: data.custom_mods,
            timeless: data.timeless,
            party: data.party,
            export_party: data.export_party,
        };
        self.party_tab.effects_off = false;
        self.party_tab.message = None;
        self.file = file;
        self.update_clusters();
        // A new build starts with a fresh, centred tree view, as in PoB.
        self.tree_view.reset_view();
    }

    /// The game data as loading and calculating builds needs it, made on the first call.
    ///
    /// `LoadContext` borrows the game data for as long as it lives. The app keeps both, so the
    /// context gets a reference that lives for the whole program: `Box::leak` turns a heap copy of
    /// the `Arc` (a cheap handle) into a `&'static` that is never freed. The context is leaked the
    /// same way (made once), so a worker thread can borrow it too.
    fn load_ctx(&mut self) -> &'static pob_build::model::LoadContext<'static> {
        self.load_ctx.get_or_insert_with(|| {
            let game: &'static Arc<GameData> = Box::leak(Box::new(Arc::clone(&self.data)));
            Box::leak(Box::new(pob_build::model::LoadContext::new(game)))
        })
    }

    /// Reads the jewels in the tree's sockets again when one was changed, and drops passives that
    /// only a jewel taken out held (Intuitive Leap and the like).
    fn update_jewels(&mut self) {
        let tabs::items::BuildItems { items, jewels, .. } = &self.build.items;
        // The sockets with their items; `None` for an item that is gone.
        let wanted = || jewels.iter().map(|(node, id)| (*node, items.iter().find(|i| i.id == *id)));
        if wanted().eq(self.socket_items.iter().map(|(node, item)| (*node, item.as_ref()))) {
            return;
        }
        self.socket_items = wanted().map(|(node, item)| (node, item.cloned())).collect();
        let ctx = self.load_ctx();
        let (version, items) = (&self.build.tree_version, &self.build.items);
        self.socket_jewels =
            tabs::tree_jewels::read_jewels(ctx, version, &items.jewels, &items.items);
        let spec = &mut self.build.spec;
        spec.jewels = self.socket_jewels.iter().map(|(s, j)| (*s, j.radius.clone())).collect();
        if let Some(graph) = tree_graph(&self.graphs, &self.clusters, &self.build.tree_version) {
            spec.refresh(graph);
        }
    }

    /// Builds the passives that cluster jewels and Putrid Seeds in allocated sockets add again when
    /// they changed: a jewel was put in, taken out or edited, or its socket was allocated or unallocated. Passives
    /// of a jewel that is still there stay allocated (PoB's `BuildClusterJewelGraphs`).
    fn update_clusters(&mut self) {
        let spec = &self.build.spec;
        let jewels = sets::ring_jewels(spec, &self.socket_jewels);
        let version = &self.build.tree_version;
        let current = match &self.clusters {
            Some(c) => c.version == *version && jewels == c.jewels,
            None => jewels.is_empty(),
        };
        // Passives kept aside come from a build that was just loaded, or a converted tree.
        if current && spec.subgraph_nodes.is_empty() {
            return;
        }
        let version = version.clone();
        let ctx = self.load_ctx();
        let (Some(base), Some(tree)) = (self.graphs.get(&version), self.data.trees.get(&version))
        else {
            return;
        };
        let (graph, rings) =
            self.build.spec.build_cluster_graphs(base, tree, &ctx.clusters, &jewels);
        self.tree_view.set_clusters(&version, tree, &rings);
        self.clusters = Some(Clusters { version, jewels, graph });
    }

    /// Collects the open build into the form the build file code saves.
    ///
    /// The file counts `main_socket_group` from 1, so it's converted here.
    fn build_data(&self) -> BuildData {
        let tree = self.data.trees.get(&self.build.tree_version);
        let class = tree.and_then(|t| t.classes.get(self.build.spec.class_id as usize));
        let ascend = class.and_then(|c| {
            (self.build.spec.ascend_id as usize).checked_sub(1).and_then(|i| c.ascendancies.get(i))
        });
        let graph = tree_graph(&self.graphs, &self.clusters, &self.build.tree_version);
        BuildData {
            level: self.build.level,
            class_name: class.map_or_else(|| "Scion".into(), |c| c.name.clone()),
            ascend_class_name: ascend.map_or_else(|| "None".into(), |a| a.name.clone()),
            main_socket_group: self.build.main_socket_group + 1,
            view_mode: self.tab.view_mode().to_string(),
            tree: sets::tree_data(
                &self.build.tree_version,
                &self.build.spec,
                &self.build.items.jewels,
                graph,
            ),
            skills: self.build.skills.clone(),
            items: self.build.items.items.clone(),
            item_set: self.build.items.set.clone(),
            notes: self.build.notes.clone(),
            config: self.build.config.clone(),
            custom_mods: self.build.custom_mods.clone(),
            timeless: self.build.timeless.clone(),
            party: self.build.party.clone(),
            export_party: self.build.export_party,
        }
    }

    /// The build file to calculate: without what changes no number.
    fn calculated_xml(&mut self) -> String {
        let mut data = self.build_data();
        // The open tab is saved in the file but doesn't change any number.
        data.view_mode = "TREE".into();
        // Nor do the timeless jewel search's settings.
        data.timeless = None;
        if self.party_tab.effects_off {
            data.party = PartyTab::default();
        }
        self.file.to_xml(&data, &self.data)
    }

    /// The build file as Save and "Generate" write it. With "Export Support" it holds what the build
    /// gives to its party, which takes a calculation.
    fn saved_xml(&mut self) -> String {
        let mut texts = None;
        if self.build.export_party {
            let xml = self.calculated_xml();
            let ctx = self.load_ctx();
            // As in `recalculate`: a bug in the engine shouldn't keep the user from saving.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let build = pob_build::model::load_build(&xml, ctx).ok()?;
                Some(pob_calc::party_export::exported_buffs(&build, ctx))
            }));
            texts = result.ok().flatten();
        }
        let data = self.build_data();
        self.file.to_xml(&data, &self.data);
        // Into a copy: the open build would count as changed and be calculated again.
        let mut file = self.file.clone();
        file.set_exported_buffs(texts.as_ref());
        file.xml()
    }

    /// Calculates the build again if it changed since the last calculation.
    ///
    /// The build is written as a build file and loaded by the calculation engine, the same way
    /// a saved build would be, so the numbers are those of the file Save would write.
    fn recalculate(&mut self) {
        let xml = self.calculated_xml();
        if self.calculated.as_ref().is_some_and(|c| c.xml == xml) {
            return;
        }
        let started = Instant::now();
        let ctx = self.load_ctx();
        let graph = tree_graph(&self.graphs, &self.clusters, &self.build.tree_version);
        let (used, ascendancy) = graph.map_or((0, 0), |g| self.build.spec.count_alloc(g));
        // A bug in the engine shouldn't take the whole app down: `catch_unwind` turns a panic
        // into an error (`AssertUnwindSafe` says nothing half-changed is used afterwards).
        let entries = &self.config_entries;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            use pob_calc::config_view::{is_relevant, usage};
            let build = pob_build::model::load_build(&xml, ctx).map_err(|e| e.to_string())?;
            let env = pob_calc::calculate(&build, ctx);
            let number_format = pob_calc::sidebar::NumberFormat::default();
            let mut sidebar = pob_calc::sidebar::sidebar(&env, &ctx.game.tables, &number_format);
            let extra = env.player.out("ExtraPoints");
            for line in pob_calc::sidebar::point_warnings(used, ascendancy, 0, extra) {
                if !sidebar.warnings.contains(&line) {
                    sidebar.warnings.push(line);
                }
            }
            let used = usage(&env);
            let relevant =
                entries.iter().map(|e| is_relevant(e, &env, &used, &env.config_input)).collect();
            let attributes = ["Str", "Dex", "Int"].map(|a| env.player.out(a));
            let passives = pob_calc::tree::changed_passives(&build, ctx);
            let sidebar = (sidebar, passives, extra as u32);
            Ok::<_, String>((sidebar, relevant, env.config_placeholder.clone(), attributes))
        }));
        let failed = |message: String| pob_calc::sidebar::Sidebar {
            lines: Vec::new(),
            warnings: vec![message],
        };
        let nothing = |message: String| {
            ((failed(message), BTreeMap::new(), 0), Vec::new(), BTreeMap::new(), [0.0; 3])
        };
        let ((sidebar, passives, extra_points), relevant, placeholders, attributes) = match result {
            Ok(Ok(done)) => done,
            Ok(Err(e)) => nothing(format!("The build couldn't be calculated: {e}")),
            Err(_) => nothing("The calculation failed (a bug in pob-rust).".into()),
        };
        if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
            println!("calculated in {} ms", started.elapsed().as_millis());
        }
        self.tree_view.set_passives(passives);
        self.calculated = Some(Calculated {
            xml,
            sidebar,
            relevant,
            placeholders,
            attributes,
            extra_points,
            calcs: None,
            power: None,
            power_job: None,
            gem_sort: None,
            gem_sort_job: None,
            comparisons: Default::default(),
            compare_job: None,
        });
    }

    /// Works out the next stat comparison the open tab's tooltips ask for: on another thread
    /// on native targets (the tooltip shows it once it's done), right away in the browser.
    fn comparison(&mut self, egui_ctx: &egui::Context) {
        let (Some(calc), Some(ctx)) = (&mut self.calculated, self.load_ctx) else { return };
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(request) = calc.comparisons.next().cloned() {
                let lines = compare::work_out(ctx, &calc.xml, &request);
                calc.comparisons.add(request, lines);
                egui_ctx.request_repaint();
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // One comparison at a time; each result is kept, even if the pointer moved on.
            if let Some((request, rx)) = calc.compare_job.take() {
                match rx.try_recv() {
                    Ok(lines) => calc.comparisons.add(request, lines),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        calc.compare_job = Some((request, rx));
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        calc.comparisons.add(request, Vec::new());
                    }
                }
                egui_ctx.request_repaint_after(std::time::Duration::from_millis(30));
                return;
            }
            let Some(request) = calc.comparisons.next().cloned() else { return };
            let (tx, rx) = std::sync::mpsc::channel();
            let (xml, req) = (calc.xml.clone(), request.clone());
            std::thread::spawn(move || {
                let _ = tx.send(compare::work_out(ctx, &xml, &req));
            });
            calc.compare_job = Some((request, rx));
            egui_ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }

    /// Works out the gem sort the Skills tab asks for (its open gem picker's slot), if it
    /// isn't worked out yet for the current calculation: on another thread on native targets
    /// (the picker sorts by name until it's done), right away in the browser.
    fn gem_sort(&mut self, egui_ctx: &egui::Context) {
        let Some(request) = self.skills_tab.sort_request() else { return };
        let (Some(calc), Some(ctx)) = (&mut self.calculated, self.load_ctx) else { return };
        if calc.gem_sort.as_ref().is_some_and(|s| s.request == request) {
            return;
        }
        let gems = self.skills_tab.gem_ids();
        let req = request.clone();
        let work = move |xml: &str| -> GemSortOutcome {
            let started = Instant::now();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let build = pob_build::model::load_build(xml, ctx).ok()?;
                let input = pob_calc::gem_sort::GemSortInput {
                    group: req.group,
                    index: req.index,
                    dps_field: req.field,
                    default_level: req.default_level,
                    default_quality: f64::from(req.default_quality),
                };
                Some(pob_calc::gem_sort::gem_sort(&build, ctx, &input, &gems))
            }));
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("gem sort in {} ms", started.elapsed().as_millis());
            }
            result.ok().flatten()
        };
        // A failed sort is kept as an empty one, so it isn't tried again every frame.
        let done = |calc: &mut Calculated, request, sort: GemSortOutcome| {
            let sort = sort.unwrap_or_default();
            calc.gem_sort = Some(tabs::skills::GemSortResult { request, sort });
        };
        #[cfg(target_arch = "wasm32")]
        {
            let _ = egui_ctx;
            let sort = work(&calc.xml);
            done(calc, request, sort);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // A job for this request: take its result when ready, else draw again soon.
            if let Some((r, rx)) = &calc.gem_sort_job
                && *r == request
            {
                match rx.try_recv() {
                    Ok(sort) => {
                        calc.gem_sort_job = None;
                        done(calc, request, sort);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        egui_ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        calc.gem_sort_job = None;
                        done(calc, request, None);
                    }
                }
                return;
            }
            // A new job (an older one's result is dropped when it ends).
            let (tx, rx) = std::sync::mpsc::channel();
            let xml = calc.xml.clone();
            std::thread::spawn(move || {
                let _ = tx.send(work(&xml));
            });
            calc.gem_sort_job = Some((request, rx));
            egui_ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Makes the tree's heat map for the current calculation and the tree tab's stat and depth
    /// choice, if it isn't made yet: each node's power (`pob_calc::power`) and the power
    /// report. On native targets it is worked out on another thread, and the map shows once
    /// it's done; in the browser, which has no threads, right away.
    fn heat_map(&mut self, egui_ctx: &egui::Context) {
        if !self.tree_view.node_power {
            return;
        }
        let (Some(calc), Some(ctx)) = (&mut self.calculated, self.load_ctx) else { return };
        let key = self.tree_view.heat_choice();
        if calc.power.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let st = pob_calc::power::power_stats().get(key.0).filter(|s| s.stat.is_some());
        let depth = key.1.map(f64::from);
        let work = move |xml: &str| -> PowerResult {
            let started = Instant::now();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let build = pob_build::model::load_build(xml, ctx).ok()?;
                let nf = pob_calc::sidebar::NumberFormat::default();
                Some(pob_calc::power::node_power_with_report(&build, ctx, st, depth, &nf))
            }));
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("node power in {} ms", started.elapsed().as_millis());
            }
            result.ok().flatten()
        };
        let done = |calc: &mut Calculated, result: PowerResult| {
            let pob_calc::power::PowerResult { powers, max, report } = result.unwrap_or_default();
            let heat =
                tabs::tree::HeatMap { powers, max, single_stat: st.is_some(), report, choice: key };
            calc.power = Some((key, heat));
        };
        #[cfg(target_arch = "wasm32")]
        {
            let _ = egui_ctx;
            let result = work(&calc.xml);
            done(calc, result);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // A job for this choice: take its result when ready, else draw again soon.
            if let Some((k, rx)) = &calc.power_job
                && *k == key
            {
                match rx.try_recv() {
                    Ok(result) => {
                        calc.power_job = None;
                        done(calc, result);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        egui_ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        calc.power_job = None;
                        done(calc, None);
                    }
                }
                return;
            }
            // A new job (an older one's result is dropped when it ends).
            let (tx, rx) = std::sync::mpsc::channel();
            let xml = calc.xml.clone();
            std::thread::spawn(move || {
                let _ = tx.send(work(&xml));
            });
            calc.power_job = Some((key, rx));
            egui_ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Makes the Calcs tab's texts for the current calculation if they aren't made yet: the
    /// build calculated again the way PoB's Calcs tab does (`CALCS` mode).
    fn calcs_view(&mut self) {
        let (Some(calc), Some(ctx)) = (&mut self.calculated, &self.load_ctx) else { return };
        if calc.calcs.is_some() {
            return;
        }
        let sections = &self.calc_sections;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let build = pob_build::model::load_build(&calc.xml, ctx).ok()?;
            let env = pob_calc::calculate_mode(&build, ctx, pob_calc::CalcMode::Calcs);
            Some(pob_calc::calc_sections::view(sections, &env))
        }));
        // Nothing to show if it failed; the sidebar already reports a broken build.
        calc.calcs = Some(result.ok().flatten().unwrap_or_default());
    }

    /// Draws the stat box and the warnings count below it, like PoB's sidebar.
    ///
    /// `rect` is the space from the box's top to the bottom of the window.
    fn stat_box(&mut self, ui: &mut egui::Ui, rect: Rect) {
        use crate::ui::{style, widgets as w};
        let Some(calc) = &self.calculated else { return };
        let mut warnings = calc.sidebar.warnings.clone();
        warnings.extend(self.timeless.warnings(&self.data));
        let warn_h = if warnings.is_empty() { 0.0 } else { 18.0 };
        let bx = Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.max.y - 4.0 - warn_h));
        w::frame_box(ui, bx, Color32::from_gray(168), Color32::from_gray(13));
        // PoB's columns: labels end at x 170, values start at 174, notes are centred on 140.
        let inner =
            Rect::from_min_max(bx.min + egui::vec2(2.0, 2.0), bx.max - egui::vec2(2.0, 2.0));
        let content: f32 = calc.sidebar.lines.iter().map(|l| l.height as f32).sum();
        let resp = ui.interact(bx, ui.scope_id().with("stat_box"), egui::Sense::hover());
        if resp.hovered() {
            self.stat_scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.stat_scroll = self.stat_scroll.clamp(0.0, (content - inner.height()).max(0.0));
        let mut y = inner.top() - self.stat_scroll;
        for line in &calc.sidebar.lines {
            let h = line.height as f32;
            // PoB's text is as tall as the row; our font looks the same at 13/16 of that.
            let size = h * style::TEXT_SIZE / 16.0;
            let mid = y + h / 2.0;
            if let Some(label) = &line.label {
                let room = if line.centred { inner.width() } else { 168.0 };
                let size = w::fitting_size(ui, label, size, room);
                let x = if line.centred {
                    inner.left() + 140.0 - w::coded_text_width(ui, label, size) / 2.0
                } else {
                    inner.left() + 170.0 - w::coded_text_width(ui, label, size)
                };
                w::coded_text(ui, egui::pos2(x, mid), label, size, inner);
            }
            if let Some(value) = &line.value {
                w::coded_text(ui, egui::pos2(inner.left() + 174.0, mid), value, size, inner);
            }
            y += h;
        }
        if !warnings.is_empty() {
            // PoB writes "<n> Warnings" in red in its fixed-width font.
            let text = format!("{} Warnings", warnings.len());
            let pos = egui::pos2(bx.left(), bx.bottom() + 2.0);
            let font = egui::FontId::monospace(style::TEXT_SIZE);
            let width = w::text_width(ui, &text, font.clone()) + 8.0;
            ui.painter().text(pos, egui::Align2::LEFT_TOP, &text, font, style::NEGATIVE);
            let area = Rect::from_min_size(pos, egui::vec2(width, 18.0));
            ui.interact(area, ui.scope_id().with("warnings"), egui::Sense::hover()).on_hover_ui(
                |ui| {
                    for line in &warnings {
                        ui.label(line);
                    }
                },
            );
        }
    }

    /// Remembers the build's file: Save writes there and the name shows in the top bar.
    fn set_file_path(&mut self, path: &str) {
        self.save_path = Some(path.to_string());
        self.build_name = std::path::Path::new(path)
            .file_stem()
            .map_or_else(|| path.to_string(), |s| s.to_string_lossy().into_owned());
    }

    /// Opens a build file and reports the result on the Import/Export tab.
    fn open_file(&mut self, path: &str) {
        let result = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|xml| BuildFile::parse(&xml, &self.data).map_err(|e| e.to_string()));
        match result {
            Ok((file, data)) => {
                self.import_export.message = Some((format!("Opened {path}"), false));
                // Like PoB: an opened build returns to the tab it was saved on.
                let tab = Tab::from_view_mode(&data.view_mode);
                self.load_build(file, data);
                self.history.opened = true;
                self.tab = tab;
                self.set_file_path(path);
            }
            Err(e) => {
                self.import_export.message = Some((format!("Couldn't open {path}: {e}"), true))
            }
        }
    }

    /// Carries out a button press from the Import/Export tab.
    ///
    /// The tab only returns an `Action`; the work happens here because it needs the whole app.
    fn handle_import_export(&mut self, action: tabs::import_export::Action, ctx: &egui::Context) {
        use tabs::import_export::Action;
        match action {
            Action::OpenFile(path) => self.open_file(&path),
            Action::SaveFile(path) => {
                let xml = self.saved_xml();
                self.import_export.message = Some(match std::fs::write(&path, xml) {
                    Ok(()) => {
                        self.set_file_path(&path);
                        (format!("Saved {path}"), false)
                    }
                    Err(e) => (format!("Couldn't save {path}: {e}"), true),
                });
            }
            Action::ImportCode(text, tabs::import_export::ImportMode::Compare) => {
                self.compared_name = "Imported comparison".into();
                if self.is_code(&text, Target::Compare) {
                    self.import_comparison_code(&text, "");
                }
            }
            Action::ImportCode(text, mode) => {
                self.import_new = mode == tabs::import_export::ImportMode::NewBuild;
                self.import_text(&text)
            }
            Action::GenerateCode => {
                self.import_export.generated = pob_build::code::encode(&self.saved_xml());
            }
            Action::CopyCode => {
                if self.import_export.generated.is_empty() {
                    self.import_export.generated = pob_build::code::encode(&self.saved_xml());
                }
                ctx.copy_text(self.import_export.generated.clone());
                self.import_export.message =
                    Some(("Build code copied to the clipboard".into(), false));
            }
        }
    }

    /// Imports pasted text: a build site link (downloaded in the background) or a build code.
    fn import_text(&mut self, text: &str) {
        if self.is_code(text, Target::Build) {
            self.import_code(text, "Build imported");
        }
    }

    /// Shows a message where the user asked for the import.
    fn tell(&mut self, target: Target, message: String, is_error: bool) {
        let place = match target {
            Target::Party => &mut self.party_tab.message,
            Target::Compare if self.tab == Tab::Compare => &mut self.compare_tab.message,
            _ => &mut self.import_export.message,
        };
        *place = Some((message, is_error));
    }

    /// Whether pasted text is a build code. A link's download starts here (its build then goes to
    /// `target`); for one that can't be imported it says why.
    fn is_code(&mut self, text: &str, target: Target) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(link) = pob_import::parse_link(text) {
            let (tx, rx) = std::sync::mpsc::channel();
            let site = link.site.label();
            // `move` gives the thread ownership of `link` and the sending end `tx`.
            std::thread::spawn(move || {
                let _ = tx.send(pob_import::download_code(&link).map_err(|e| e.to_string()));
            });
            self.download = Some(Download { site, result: rx, target });
            self.tell(target, format!("Downloading the build from {site}..."), false);
            return false;
        }
        // A link we can't import (e.g. a poe.ninja character page): explain instead of failing
        // to decode it as a build code.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(hint) = pob_import::unsupported_link_hint(text) {
            self.tell(target, hint, true);
            return false;
        }
        #[cfg(target_arch = "wasm32")]
        if text.contains("pobb.in/") || text.contains("poe.ninja/") {
            self.tell(
                target,
                "Importing from links isn't available in the browser version yet. Open the link, copy the build code, and paste it here.".into(),
                true,
            );
            return false;
        }
        true
    }

    /// Takes what a party member's build gives to its party, as the Party tab's "Import" does.
    fn import_party(&mut self, code: &str) {
        let imported = pob_build::code::decode(code).and_then(|xml| self.build.party.import(&xml));
        // PoB says nothing when there is nothing to import.
        let nothing = "This code has nothing for its party. It must be made with \"Export Support\" ticked on the Import/Export tab.";
        let (message, is_error) = match imported {
            Ok(true) => ("Party member imported".to_string(), false),
            Ok(false) => (nothing.to_string(), true),
            Err(e) => (e.to_string(), true),
        };
        self.party_tab.effects_off = false;
        self.tell(Target::Party, message, is_error);
    }

    /// Decodes a build code and loads it; `success` is the message shown when it works.
    fn import_code(&mut self, code: &str, success: &str) {
        match BuildFile::from_code(code, &self.data) {
            Ok((file, data)) => {
                self.import_export.message = Some((success.to_string(), false));
                self.load_build(file, data);
                self.history.opened = true;
                self.import_export.generated.clear();
                // "Import to a new build" starts an unsaved build; "to this build" keeps its file.
                if self.import_new {
                    self.build_name = "Unnamed build".into();
                    self.save_path = None;
                }
                // Like PoB: after an import, show the tree.
                self.tab = Tab::Tree;
            }
            Err(e) => self.import_export.message = Some((e.to_string(), true)),
        }
    }

    /// Puts a character from pathofexile.com into the open build.
    ///
    /// The engine does it (`pob_build::character`), on the build as Save would write it.
    #[cfg(not(target_arch = "wasm32"))]
    fn import_character(&mut self, imported: tabs::account_import::Imported) {
        use tabs::account_import::Part;
        let tabs::account_import::Imported { mut json, part, name } = imported;
        let data = self.build_data();
        let xml = self.file.to_xml(&data, &self.data);
        let ctx = self.load_ctx();
        let extra_points = self.calculated.as_ref().map_or(0, |c| c.extra_points);
        let result = pob_build::model::load_build(&xml, ctx).and_then(|mut build| {
            match part {
                Part::Tree(options) => {
                    build.keep_quest_choices(&mut json["passives"]);
                    let options =
                        pob_build::character::TreeImportOptions { extra_points, ..options };
                    build.import_passive_tree(&json, options, ctx)?;
                }
                Part::Items(options) => build.import_items_and_skills(&json, options, ctx)?,
            }
            BuildFile::parse(&pob_build::save::to_pob_xml(&build, ctx), &self.data)
        });
        let done = match result {
            Ok((file, data)) => {
                self.load_build(file, data);
                self.import_export.generated.clear();
                if self.save_path.is_none() {
                    self.build_name = name;
                }
                Ok(match part {
                    Part::Tree(_) => "Passive tree and jewels successfully imported.",
                    Part::Items(_) => "Items and skills successfully imported.",
                })
            }
            Err(e) => Err(format!("The character couldn't be imported: {e}")),
        };
        self.import_export.account.done(done);
    }

    /// Finishes a background link download, if one completed.
    ///
    /// While it's still running, this asks egui to redraw in 100 ms so we check again even if
    /// the user doesn't move the mouse.
    #[cfg(not(target_arch = "wasm32"))]
    fn poll_download(&mut self, ctx: &egui::Context) {
        let Some(Download { site, result, target }) = &self.download else { return };
        // Copies, so that the borrow of `self.download` ends and it can be cleared below.
        let (site, target) = (*site, *target);
        match result.try_recv() {
            Ok(result) => {
                self.download = None;
                match result {
                    Ok(code) => match target {
                        Target::Party => self.import_party(&code),
                        Target::Compare => {
                            self.import_comparison_code(&code, &format!("Imported from {site}"));
                        }
                        Target::Build => {
                            self.import_code(&code, &format!("Build imported from {site}"));
                        }
                    },
                    Err(e) => self.tell(target, format!("Couldn't import from {site}: {e}"), true),
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100))
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.download = None;
                self.tell(target, "The download stopped unexpectedly".into(), true);
            }
        }
    }

    /// Saves to the build's file, or asks for a path on the Import/Export tab.
    fn save(&mut self, ctx: &egui::Context) {
        // Clone the path so we don't hold a borrow of `self` while calling a `&mut self` method.
        match self.save_path.clone() {
            Some(path) => {
                self.handle_import_export(tabs::import_export::Action::SaveFile(path), ctx)
            }
            None => self.save_as(),
        }
    }

    /// Sends the user to the Import/Export tab to type a file path (there's no file dialog yet).
    fn save_as(&mut self) {
        self.tab = Tab::ImportExport;
        self.import_export.message =
            Some(("Enter a file path and press Save to save the build.".into(), false));
    }

    /// Draws the top bar: Save buttons, build name, points, level and class drop-downs.
    ///
    /// Returns the y where the sidebar's controls start. On narrow windows PoB moves the build
    /// name below the bar, which pushes the sidebar down, and we do the same.
    fn top_bar(&mut self, ui: &mut egui::Ui, screen: Rect) -> f32 {
        use crate::ui::widgets as w;
        let o = screen.min;
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + egui::vec2(x, y), egui::vec2(width, height))
        };
        // A cloned `Context` (a cheap shared handle) so we can pass it on while `ui` is borrowed.
        let ctx = ui.ctx().clone();

        // Left side.
        w::button(ui, at(4.0, 4.0, 60.0, 20.0), "<< Back", false, false)
            .on_disabled_hover_text("The build list isn't available yet.");
        if w::button(ui, at(72.0, 4.0, 50.0, 20.0), "Save", true, false).clicked() {
            self.save(&ctx);
        }
        if w::button(ui, at(130.0, 4.0, 70.0, 20.0), "Save As", true, false).clicked() {
            self.save_as();
        }

        // Right side, anchored at the centre line. Positions are measured leftwards and
        // rightwards from it, as in PoB.
        let anchor = screen.width() / 2.0 + 6.0;
        let narrow = anchor < 800.0;
        let (tree, graph) = (
            self.data.trees.get(&self.build.tree_version),
            tree_graph(&self.graphs, &self.clusters, &self.build.tree_version),
        );
        let (used, asc_used) = graph.map_or((0, 0), |g| self.build.spec.count_alloc(g));
        let used_max = available_points(self.build.level);
        let asc_max = tree.map_or(8, |t| t.points.ascendancy_points);
        // Points box: "used / max" for passives and for ascendancy, red when over the limit.
        let mono = egui::FontId::monospace(crate::ui::style::TEXT_SIZE);
        let points_text = format!("{used:3} / {used_max:3}   {asc_used} / {asc_max}");
        let pd_width = w::text_width(ui, &points_text, mono.clone()) + 8.0;
        let pd_x = anchor - (23.0 + pd_width + 50.0 + 106.0);
        let pd = at(pd_x, 4.0, pd_width + 2.0, 20.0);
        w::frame_box(ui, pd, Color32::WHITE, Color32::BLACK);
        let ok = |over: bool| if over { crate::ui::style::NEGATIVE } else { Color32::WHITE };
        let mut job = egui::text::LayoutJob::default();
        let fmt = |c| egui::TextFormat::simple(mono.clone(), c);
        job.append(&format!("{used:3} / {used_max:3}   "), 0.0, fmt(ok(used > used_max)));
        job.append(&format!("{asc_used} / {asc_max}"), 0.0, fmt(ok(asc_used > asc_max)));
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(pd.left() + 4.0, pd.center().y - galley.size().y / 2.0),
            galley,
            Color32::WHITE,
        );
        // The lowest level that has enough points for what's allocated.
        let required = (used + 1).saturating_sub(22).clamp(1, 100);
        ui.interact(pd, ui.scope_id().with("points"), egui::Sense::hover()).on_hover_text(format!(
            "Required Level: {required}\nPassive points: {used} used of {used_max}\nAscendancy points: {asc_used} used of {asc_max}"
        ));
        let auto_x = pd.left() + pd_width + 7.0;
        let auto_label = if self.level_auto { "Auto" } else { "Manual" };
        if w::button(ui, at(auto_x, 4.0, 50.0, 20.0), auto_label, true, false)
            .on_hover_text("Auto: set the character level from the passive points used.")
            .clicked()
        {
            self.level_auto = !self.level_auto;
        }
        if self.level_auto {
            self.build.level = required;
        }
        let level_rect = at(auto_x + 55.0, 4.0, 106.0, 20.0);
        let resp = w::edit(ui, level_rect, "level", "Level", &mut self.level_text, "");
        if resp.changed() {
            self.level_text.retain(|c| c.is_ascii_digit());
            self.level_text.truncate(3);
            if let Ok(level) = self.level_text.parse::<u32>() {
                self.build.level = level.clamp(1, 100);
                self.level_auto = false;
            }
        }
        // While the user isn't typing, keep the box in sync with the real level.
        if !resp.has_focus() {
            self.level_text = self.build.level.to_string();
        }

        // Class, ascendancy, bloodline and loadout drop-downs. Each `if let ... && ...` runs
        // only when a drop-down returned a new choice that differs from the current one.
        let mut x = level_rect.right() + 10.0;
        if let (Some(tree), Some(graph)) = (tree, graph) {
            let spec = &mut self.build.spec;
            let old = (spec.class_id, spec.ascend_id, spec.secondary_ascend_id);
            let classes: Vec<&str> = tree.classes.iter().map(|c| c.name.as_str()).collect();
            if let Some(i) = w::dropdown(
                ui,
                at(x, 4.0, 85.0, 20.0),
                "class",
                &classes,
                Some(spec.class_id as usize),
                true,
            ) && i != spec.class_id as usize
            {
                spec.select_class(graph, i as u8);
            }
            x += 85.0 + 4.0;
            let ascendancies = tree
                .classes
                .get(spec.class_id as usize)
                .map(|c| c.ascendancies.as_slice())
                .unwrap_or(&[]);
            let names: Vec<&str> = std::iter::once("None")
                .chain(ascendancies.iter().map(|a| a.name.as_str()))
                .collect();
            if let Some(i) = w::dropdown(
                ui,
                at(x, 4.0, 120.0, 20.0),
                "ascend",
                &names,
                Some(spec.ascend_id as usize),
                true,
            ) && i != spec.ascend_id as usize
            {
                spec.select_ascend(graph, i as u8);
            }
            x += 120.0 + 4.0;
            // The bloodlines with their numbers, by name; the old ones are hidden, as in PoB.
            let mut bloodlines: Vec<(u8, &str)> = (1..)
                .zip(&tree.alternate_ascendancies)
                .filter(|(_, a)| !pob_tree::layout::is_legacy_ascendancy(&a.id))
                .map(|(i, a)| (i, a.name.as_str()))
                .collect();
            bloodlines.sort_by_key(|(_, name)| *name);
            bloodlines.insert(0, (0, "None"));
            let names: Vec<&str> = bloodlines.iter().map(|(_, name)| *name).collect();
            let selected = bloodlines.iter().position(|(id, _)| *id == spec.secondary_ascend_id);
            if let Some(i) = w::dropdown(
                ui,
                at(x, 4.0, 160.0, 20.0),
                "secondary_ascend",
                &names,
                selected,
                bloodlines.len() > 1,
            ) && Some(i) != selected
            {
                spec.select_secondary_ascend(graph, bloodlines[i].0);
            }
            if old != (spec.class_id, spec.ascend_id, spec.secondary_ascend_id)
                && let Some(message) = drop_unconnected(spec, graph)
            {
                self.tree_view.set_message(message);
            }
            x += 160.0 + 4.0;
        }
        w::dropdown(ui, at(x, 4.0, 190.0, 20.0), "loadouts", &["No Loadouts"], Some(0), false);

        // Build name: in the top bar, or below it on narrow windows, like PoB.
        let font = egui::FontId::proportional(crate::ui::style::TEXT_SIZE);
        let label = "Current build:  ";
        let label_w = w::text_width(ui, label, font.clone());
        let name_w = w::text_width(ui, &self.build_name, font.clone());
        let limit = if narrow { 203.0 } else { (pd.left() - 208.0 - label_w - 16.0).max(40.0) };
        let str_w = name_w.min(limit);
        let (bx, by) = if narrow { (4.0, 36.0) } else { (208.0, 4.0) };
        let name_box = at(bx + label_w - 3.0, by, str_w + 6.0, 20.0);
        w::frame_box(ui, name_box, crate::ui::style::BORDER, Color32::BLACK);
        let text_clip =
            Rect::from_min_max(o + egui::vec2(bx, by), name_box.max - egui::vec2(2.0, 0.0));
        ui.painter().with_clip_rect(text_clip).text(
            o + egui::vec2(bx, by + 10.0),
            egui::Align2::LEFT_CENTER,
            format!("{label}{}", self.build_name),
            font,
            Color32::WHITE,
        );
        let hover = match &self.save_path {
            Some(path) => Some(path.clone()),
            None if name_w > limit => Some(self.build_name.clone()),
            None => None,
        };
        if let Some(text) = hover {
            ui.interact(name_box, ui.scope_id().with("build_name"), egui::Sense::hover())
                .on_hover_text(text);
        }
        if narrow { 60.0 } else { 36.0 }
    }

    /// Draws the sidebar: tab buttons, main skill drop-downs and the stats box.
    ///
    /// `top` is the y returned by `top_bar`.
    fn sidebar(&mut self, ui: &mut egui::Ui, screen: Rect, top: f32) {
        use crate::ui::widgets as w;
        let o = screen.min + egui::vec2(4.0, top);
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + egui::vec2(x, y), egui::vec2(width, height))
        };
        let modes: [(Tab, &str, Rect); 9] = [
            (Tab::ImportExport, "Import/Export Build", at(0.0, 0.0, 134.0, 20.0)),
            (Tab::Notes, "Notes", at(138.0, 0.0, 58.0, 20.0)),
            (Tab::Config, "Configuration", at(200.0, 0.0, 100.0, 20.0)),
            (Tab::Tree, "Tree", at(0.0, 26.0, 72.0, 20.0)),
            (Tab::Skills, "Skills", at(76.0, 26.0, 72.0, 20.0)),
            (Tab::Items, "Items", at(152.0, 26.0, 72.0, 20.0)),
            (Tab::Calcs, "Calcs", at(228.0, 26.0, 72.0, 20.0)),
            (Tab::Party, "Party", at(0.0, 52.0, 72.0, 20.0)),
            (Tab::Compare, "Compare", at(76.0, 52.0, 72.0, 20.0)),
        ];
        for (tab, label, rect) in modes {
            if w::button(ui, rect, label, true, self.tab == tab).clicked() {
                self.tab = tab;
            }
        }

        w::label(ui, o + egui::vec2(0.0, 80.0), "^7Main Skill:", crate::ui::style::TEXT_SIZE);
        tabs::skills::main_skill_choice(
            ui,
            "main",
            [at(0.0, 98.0, 300.0, 18.0), at(0.0, 118.0, 300.0, 18.0)],
            &self.data,
            &mut self.build.skills,
            &mut self.build.main_socket_group,
        );

        // The stat box, down to the bottom of the window.
        let top = at(0.0, 142.0, 300.0, 0.0);
        self.stat_box(ui, Rect::from_min_max(top.min, egui::pos2(top.max.x, screen.max.y)));
    }
}

/// eframe calls `ui` every frame (on input, or when a repaint was requested).
impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.debug.input(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        use crate::ui::style;
        if self.startup.is_none() {
            let t = self.started.elapsed();
            self.startup = Some(t);
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("startup: {} ms to first frame", t.as_millis());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.poll_download(ui.ctx());
            if let Some(imported) = self.import_export.account.poll(ui.ctx()) {
                self.import_character(imported);
            }
        }

        let ctx = ui.ctx().clone();
        self.set_window(&ctx);
        self.undo_keys(&ctx);
        if self.tab == Tab::Tree {
            self.tree_keys(&ctx);
        }

        // Layout copied from PoB: tab contents right of a 312 px sidebar and below a 32 px top
        // bar (28 px plus a 4 px line). The tab is drawn first and clipped to its area; the
        // bars are drawn after, on top of it.
        let screen = ui.max_rect();
        let side = style::SIDE_BAR_WIDTH;
        let bar = style::TOP_BAR_HEIGHT + style::RULE_WIDTH;
        let content = Rect::from_min_max(screen.min + egui::vec2(side, bar), screen.max);
        ui.painter().rect_filled(screen, 0.0, style::MAIN);
        let mut content_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(content)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        content_ui.set_clip_rect(content);
        self.tab_contents(&mut content_ui);

        let p = ui.painter();
        p.rect_filled(
            Rect::from_min_size(screen.min, egui::vec2(screen.width(), style::TOP_BAR_HEIGHT)),
            0.0,
            style::TOP_BAR,
        );
        p.rect_filled(
            Rect::from_min_size(
                screen.min + egui::vec2(0.0, style::TOP_BAR_HEIGHT),
                egui::vec2(screen.width(), style::RULE_WIDTH),
            ),
            0.0,
            style::RULE,
        );
        p.rect_filled(
            Rect::from_min_size(
                screen.min + egui::vec2(screen.width() / 2.0 - 2.0, 0.0),
                egui::vec2(style::RULE_WIDTH, style::TOP_BAR_HEIGHT),
            ),
            0.0,
            style::RULE,
        );
        p.rect_filled(
            Rect::from_min_max(
                screen.min + egui::vec2(0.0, bar),
                egui::pos2(screen.min.x + side - style::RULE_WIDTH, screen.max.y),
            ),
            0.0,
            style::SIDE_BAR,
        );
        p.rect_filled(
            Rect::from_min_max(
                screen.min + egui::vec2(side - style::RULE_WIDTH, bar),
                egui::pos2(screen.min.x + side, screen.max.y),
            ),
            0.0,
            style::RULE,
        );
        let top = self.top_bar(ui, screen);
        self.update_jewels();
        self.update_clusters();
        self.recalculate();
        self.note_changes(ui.ctx());
        if self.timeless.poll(&self.data, ui.ctx()) {
            self.calculated = None;
            self.compared = None;
            self.recalculate();
        }
        self.sidebar(ui, screen, top);
        self.debug.frame(ui.ctx());
    }
}

impl App {
    /// Undoes or redoes the open tab's last change on PoB's shortcuts, Ctrl+Z and Ctrl+Y (and on
    /// Ctrl+Shift+Z). A text box that is being typed in has its own undo.
    fn undo_keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        if ctx.egui_wants_keyboard_input() || self.set_manager.is_some() {
            return;
        }
        // Checked first, as Ctrl+Z alone would match with Shift held too.
        let again = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        let (undo, redo) = ctx.input_mut(|i| {
            let mut pressed = |keys| i.consume_shortcut(&keys);
            let redo = pressed(again) || pressed(KeyboardShortcut::new(Modifiers::COMMAND, Key::Y));
            (pressed(KeyboardShortcut::new(Modifiers::COMMAND, Key::Z)), redo)
        });
        if undo || redo {
            self.undo(redo);
        }
    }

    /// Puts what the open tab edits back to the step before, or with `redo` to the one after.
    fn undo(&mut self, redo: bool) {
        // Which tree is open: each has a history of its own.
        let tree = self.file.active_set(SetKind::Tree);
        let build = &mut self.build;
        let history = &mut self.history;
        match self.tab {
            Tab::Tree => {
                let Some(h) = history.trees.get_mut(tree).map(|tree| &mut tree.steps) else {
                    return;
                };
                let Some((state, section)) = (if redo { h.redo() } else { h.undo() }) else {
                    return;
                };
                let state = state.clone();
                self.file.restore_active_tree(section);
                self.tree_view.clear_message();
                self.restore_tree(state);
            }
            Tab::Skills => {
                let h = &mut history.skills;
                let Some(((skills, _), (main, section))) = (if redo { h.redo() } else { h.undo() })
                else {
                    return;
                };
                build.skills = skills.clone();
                build.main_socket_group = *main;
                self.file.restore_section("Skills", section);
                self.skills_tab.groups_restored(build.skills.groups.len());
            }
            Tab::Items => {
                let h = &mut history.items;
                let Some(((items, _), (of_tree, section))) =
                    (if redo { h.redo() } else { h.undo() })
                else {
                    return;
                };
                let mut items = items.clone();
                // The jewels of another tree stay there; the open tree keeps its own.
                if history.trees.get(tree).is_none_or(|tree| tree.id != *of_tree) {
                    items.jewels = std::mem::take(&mut build.items.jewels);
                    items.jewels.retain(|_, id| items.items.iter().any(|item| item.id == *id));
                }
                build.items = items;
                self.file.restore_section("Items", section);
                self.items_tab.items_restored();
            }
            Tab::Config => {
                let h = &mut history.config;
                let Some((((config, custom_mods), _), section)) =
                    (if redo { h.redo() } else { h.undo() })
                else {
                    return;
                };
                build.config = config.clone();
                build.custom_mods = custom_mods.clone();
                self.file.restore_section("Config", section);
            }
            Tab::Calcs | Tab::ImportExport | Tab::Notes | Tab::Party | Tab::Compare => return,
        }
        self.history.restored = Some(self.tab);
    }

    /// Puts the passive tree back, with the jewels that are in it now, the way a build file is
    /// loaded.
    fn restore_tree(&mut self, state: TreeState) {
        let ctx = self.load_ctx();
        let tree = TreeSpecData {
            tree_version: state.version,
            class_id: state.class_id,
            ascend_id: state.ascend_id,
            secondary_ascend_id: state.secondary_ascend_id,
            nodes: state.nodes.into_iter().collect(),
            mastery_effects: state.mastery_effects,
            jewels: self.build.items.jewels.clone(),
            ..Default::default()
        };
        let tree = self.read_tree(ctx, tree, &self.build.items.items);
        self.show_tree(tree);
    }

    /// Adds what the user changed to the histories. Call it after [`App::recalculate`], which
    /// writes the build into its file.
    ///
    /// While a mouse button is down or a text box is typed in, it waits, so that dragging a slider
    /// or typing a number makes one step.
    fn note_changes(&mut self, ctx: &egui::Context) {
        let busy = ctx.egui_wants_keyboard_input() || ctx.input(|i| i.pointer.any_down());
        let opened = std::mem::take(&mut self.history.opened);
        let restored = self.history.restored.take();
        let other_tree = std::mem::take(&mut self.history.other_tree);
        if busy && !opened && !other_tree && restored.is_none() {
            return;
        }
        let cause = |tab| match restored {
            _ if opened => Cause::Opened,
            Some(restored) if restored == tab => Cause::Restored,
            // Choosing a tree is no step. The jewels in it take the place of the other tree's.
            _ if other_tree && matches!(tab, Tab::Tree | Tab::Items) => Cause::Restored,
            _ => Cause::Change,
        };
        let (build, file, history) = (&self.build, &self.file, &mut self.history);
        history.match_trees(file.sets(SetKind::Tree).len(), opened);
        let Some(of_tree) = history.trees.get_mut(file.active_set(SetKind::Tree)) else { return };
        let spec = &build.spec;
        let tree = TreeState {
            version: build.tree_version.clone(),
            class_id: spec.class_id,
            ascend_id: spec.ascend_id,
            secondary_ascend_id: spec.secondary_ascend_id,
            nodes: spec.alloc.iter().chain(&spec.subgraph_nodes).copied().collect(),
            mastery_effects: spec.mastery_effects.clone(),
        };
        of_tree.steps.note(&tree, || file.active_tree(), cause(Tab::Tree));
        let tree = of_tree.id;
        let main = build.main_socket_group;
        let skills = (build.skills.clone(), file.sets(SetKind::Skills));
        history.skills.note(&skills, || (main, file.section("Skills")), cause(Tab::Skills));
        let items = (build.items.clone(), file.sets(SetKind::Items));
        history.items.note(&items, || (tree, file.section("Items")), cause(Tab::Items));
        let config = (build.config.clone(), build.custom_mods.clone());
        let config = (config, file.sets(SetKind::Config));
        history.config.note(&config, || file.section("Config"), cause(Tab::Config));
    }

    /// Does what the user chose in the timeless jewel search, and keeps its settings.
    fn jewel_searched(&mut self, result: Option<tabs::tree_timeless::SearchResult>) {
        use tabs::tree_timeless::SearchResult;
        let (Some(search), Some(result)) = (&self.jewel_search, result) else { return };
        self.build.timeless = Some(search.saved());
        match result {
            SearchResult::Open => {}
            SearchResult::Closed => self.jewel_search = None,
            SearchResult::Add { text, socket } => {
                let ctx = self.load_ctx();
                let id = self.build.items.add(tabs::items::normalised(&text, Some(&ctx.items)));
                if let Some(socket) = socket {
                    self.build.items.jewels.insert(socket, id);
                }
            }
        }
    }

    /// Moves the tree to another version, dropping nodes that don't exist there.
    ///
    /// PoB converts trees the same way.
    fn convert_tree(&mut self, version: &str) {
        let Some(graph) = self.graphs.get(version) else { return };
        let old = self.graphs.get(&self.build.tree_version);
        let spec = &mut self.build.spec;
        // The cluster jewels' passives are built again on the new tree.
        let of_tree = |id: &u32| old.is_none_or(|old| old.nodes.contains_key(id));
        let (tree, rings) = spec.alloc.iter().copied().partition(of_tree);
        spec.alloc = tree;
        spec.subgraph_nodes.extend(rings);
        let before = spec.alloc.len();
        spec.alloc.retain(|id| graph.nodes.contains_key(id));
        let removed = before - spec.alloc.len();
        self.build.tree_version = version.to_string();
        let mut msg = format!("Converted the tree to version {}", version.replace('_', "."));
        if removed > 0 {
            msg.push_str(&format!("; {removed} passives no longer exist and were removed"));
        }
        self.tree_view.set_message(msg);
    }

    /// Draws the selected tab's contents.
    ///
    /// Each arm passes separate fields (`&self.data`, `&mut self.build.skills`, ...) rather
    /// than `self`, so one tab can borrow its own state mutably next to the shared data.
    fn tab_contents(&mut self, ui: &mut egui::Ui) {
        match self.tab {
            Tab::Tree => {
                self.heat_map(&ui.ctx().clone());
                if self.tree_view.trees_open {
                    self.read_tree_infos();
                }
                let trees = self.file.sets(SetKind::Tree);
                let infos = self.tree_infos.as_ref().map_or(&[][..], |(_, infos)| infos);
                let Some(graph) =
                    tree_graph(&self.graphs, &self.clusters, &self.build.tree_version)
                else {
                    return;
                };
                let versions: Vec<String> = self.data.trees.keys().cloned().collect();
                // Before the first calculation there is nothing to compare with.
                let mut none = compare::Comparisons::default();
                let (heat, compare) = match &mut self.calculated {
                    Some(c) => (c.power.as_ref().map(|(_, h)| h), &mut c.comparisons),
                    None => (None, &mut none),
                };
                compare.start_frame();
                self.tree_view.covered = self.jewel_search.is_some() || self.set_manager.is_some();
                let action = self.tree_view.ui(
                    ui,
                    &self.build.tree_version,
                    &versions,
                    (&trees, infos),
                    graph,
                    &mut self.build.spec,
                    &self.socket_jewels,
                    heat,
                    compare,
                );
                let xml = self.calculated.as_ref().map(|c| c.xml.as_str());
                if let (Some(search), Some(xml)) = (&mut self.jewel_search, xml) {
                    search.refresh(xml);
                }
                let compare = match &mut self.calculated {
                    Some(c) => &mut c.comparisons,
                    None => &mut none,
                };
                let found = self.jewel_search.as_mut().map(|search| search.ui(ui.ctx(), compare));
                self.comparison(&ui.ctx().clone());
                self.jewel_searched(found);
                match action {
                    Some(tabs::tree::TreeAction::ConvertVersion { version, keep_copy }) => {
                        self.convert(&version, keep_copy)
                    }
                    Some(tabs::tree::TreeAction::Trees(action)) => {
                        self.set_action(SetKind::Tree, action, &ui.ctx().clone());
                    }
                    Some(tabs::tree::TreeAction::OpenSocket(node)) => {
                        self.items_tab.open_socket(node);
                        self.tab = Tab::Items;
                    }
                    Some(tabs::tree::TreeAction::FindTimelessJewel) => {
                        let ctx = self.load_ctx();
                        let xml = self.calculated.as_ref().map(|c| c.xml.as_str());
                        let saved = self.build.timeless.clone().unwrap_or_default();
                        self.jewel_search = xml.and_then(|xml| {
                            tabs::tree_timeless::JewelSearch::open(ctx, xml, &saved)
                        });
                    }
                    None => {}
                }
            }
            Tab::Notes => tabs::notes::ui(ui, &mut self.build.notes),
            Tab::Skills => {
                self.gem_sort(&ui.ctx().clone());
                let mut none = compare::Comparisons::default();
                let (sort, compare) = match &mut self.calculated {
                    Some(c) => (c.gem_sort.as_ref(), &mut c.comparisons),
                    None => (None, &mut none),
                };
                compare.start_frame();
                self.skills_tab.ui(
                    ui,
                    &self.data,
                    &mut self.build.skills,
                    &mut self.build.main_socket_group,
                    self.build.level,
                    sort,
                    compare,
                );
                self.comparison(&ui.ctx().clone());
                self.set_choice(ui, SetKind::Skills);
            }
            Tab::Items => {
                // Before the first calculation there is nothing to compare with.
                let mut none = compare::Comparisons::default();
                let [str, dex, int] = self.calculated.as_ref().map_or([0.0; 3], |c| c.attributes);
                let level = f64::from(self.build.level);
                let character = pob_items::db::DbCharacter { level, str, dex, int };
                let (xml, compare) = match &mut self.calculated {
                    Some(c) => (Some(c.xml.as_str()), &mut c.comparisons),
                    None => (None, &mut none),
                };
                compare.start_frame();
                let (skills, tree_version) = (&self.build.skills, self.build.tree_version.as_str());
                let browser = self.load_ctx.map(|ctx| tabs::items::BrowserInput {
                    ctx,
                    character,
                    xml,
                    skills,
                    tree_version,
                });
                let graph = tree_graph(&self.graphs, &self.clusters, &self.build.tree_version);
                let sockets = graph.map(|graph| tabs::tree::SocketInput {
                    view: &mut self.tree_view,
                    version: tree_version,
                    graph,
                    spec: &mut self.build.spec,
                    jewels: &self.socket_jewels,
                });
                let newest = self.data.trees.keys().next_back().map_or("", String::as_str);
                let trees = self.file.sets(SetKind::Tree);
                let title = |t: &pob_build::sets::SetInfo| tabs::sets::tree_title(t, newest);
                let others = tabs::items::OtherSets {
                    trees: trees.iter().map(|tree| (title(tree), tree.active)).collect(),
                    used: self.file.used_elsewhere(),
                };
                let before: Vec<u32> = self.build.items.items.iter().map(|item| item.id).collect();
                let items = &mut self.build.items;
                let action =
                    self.items_tab.ui(ui, &self.data, browser, items, sockets, &others, compare);
                let gone = |id: &u32| !self.build.items.items.iter().any(|item| item.id == *id);
                let deleted: Vec<u32> = before.into_iter().filter(gone).collect();
                if !deleted.is_empty() {
                    self.forget_items(&deleted);
                }
                self.comparison(&ui.ctx().clone());
                self.set_choice(ui, SetKind::Items);
                if let Some(action) = action {
                    self.set_action(SetKind::Tree, action, &ui.ctx().clone());
                }
                if let Some((text, slot)) = self.items_tab.buy.take() {
                    let ctx = self.load_ctx();
                    self.buy_similar.open(&text, slot.as_deref(), ctx);
                }
                self.buy_similar.ui(ui.ctx());
            }
            Tab::ImportExport => {
                // The class's start is always allocated; it isn't a passive the user chose.
                let has_passives =
                    tree_graph(&self.graphs, &self.clusters, &self.build.tree_version)
                        .is_some_and(|g| self.build.spec.count_alloc(g) != (0, 0));
                let export = &mut self.build.export_party;
                let action = self.import_export.ui(ui, has_passives, export);
                if let Some(a) = action {
                    self.handle_import_export(a, ui.ctx());
                }
            }
            Tab::Party => {
                use tabs::party::Action;
                let skills = &self.load_ctx().skills;
                match self.party_tab.ui(ui, &mut self.build.party, skills) {
                    Some(Action::Import(text)) => {
                        if self.is_code(&text, Target::Party) {
                            self.import_party(&text);
                        }
                    }
                    Some(Action::Rebuild) => self.calculated = None,
                    None => {}
                }
            }
            Tab::Compare => self.compare_tab(ui),
            Tab::Config => {
                // Before a calculation (or after a failed one) nothing counts as relevant.
                let mut none = compare::Comparisons::default();
                let (relevant, placeholders, compare) = match &mut self.calculated {
                    Some(c) => (
                        Some(c.relevant.as_slice())
                            .filter(|r| r.len() == self.config_entries.len()),
                        Some(&c.placeholders),
                        &mut c.comparisons,
                    ),
                    None => (None, None, &mut none),
                };
                compare.start_frame();
                self.config_tab.ui(
                    ui,
                    &self.config_entries,
                    relevant,
                    placeholders,
                    &mut self.build.config,
                    &mut self.build.custom_mods,
                    compare,
                );
                self.comparison(&ui.ctx().clone());
                self.set_choice(ui, SetKind::Config);
            }
            Tab::Calcs => {
                self.calcs_view();
                let view = self.calculated.as_ref().and_then(|c| c.calcs.as_deref());
                self.calcs_tab.ui(ui, &self.calc_sections, view);
            }
        }
    }
}

#[cfg(test)]
mod tests;
