//! The Tree tab: the passive skill tree, drawn with the same sprite art as Path of Building
//! (PoB) and following the drawing code of PoB's tree view.
//!
//! The *passive tree* is a big graph of *nodes* (small passives, notables, keystones, masteries,
//! jewel sockets) that a character spends points on; *allocating* a node means taking it.
//! [`TreeView`] keeps the view state (pan, zoom, search, popups) and its `ui` method handles
//! input and draws everything: group backgrounds, connector lines, nodes and the hovered node's
//! tooltip, plus the control bar at the bottom. The images come from `tree_art`.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use pob_build::sets::{SetChange, SetInfo};
use pob_calc::compare::BuildChange;
use pob_data::GameData;
use pob_data::raw::RawTree;
use std::collections::HashSet;

use pob_tree::{
    ConnectorShape, JewelRadius, NodeKind, PassiveSpec, Paths, Subgraph, TreeGraph, TreeLayout,
    TreeNode,
};

use super::items::item_tooltip;
use super::sets::{SetAction, TreeInfo, tree_title};
use super::tree_art::{Sprite, TreeArt};
use super::tree_jewels::{
    SocketJewel, SocketJewels, draw_jewel, draw_ring, draw_sizes, outer_frame, radius_tint,
};
use super::tree_mastery::{self, MasteryResult};
use pob_tree::timeless::NodeState as Passive;

use crate::compare::{CompareRequest, Comparisons};

/// The passives that tattoos and timeless jewels changed, by node id
/// (`pob_calc::tree::changed_passives`).
pub type Passives = BTreeMap<u32, Passive>;

/// PoB draws a sprite `w` pixels wide across `2 * 1.33 * w` tree units; we match it.
const ART_SCALE: f32 = 1.33;

/// Something the Tree tab asks the app to do.
pub enum TreeAction {
    /// Convert the tree to another version (confirmed in the "Convert to Version" popup), and
    /// whether to keep the old tree as well.
    ConvertVersion { version: String, keep_copy: bool },
    /// Choose another of the build's trees, or open their list.
    Trees(SetAction),
    /// Show a jewel socket's slot on the Items tab (a right click on the socket).
    OpenSocket(u32),
    /// Open the timeless jewel search.
    FindTimelessJewel,
}

/// The build's trees, and what the list shows about them once it is open.
pub type Trees<'a> = (&'a [SetInfo], &'a [TreeInfo]);

/// The Tree tab's state between frames.
pub struct TreeView {
    /// Node positions and drawing data for each tree version.
    layouts: BTreeMap<String, TreeLayout>,
    /// The layout with the rings of the build's cluster jewels, and its tree version; `None` without
    /// any.
    cluster_layout: Option<(String, TreeLayout)>,
    /// Sprite art per tree version, loaded the first time that version is shown.
    art: BTreeMap<String, TreeArt>,
    /// The pictures for jewels in sockets, the same for every version.
    pictures: TreeArt,
    /// The pictures of the passives timeless jewels change, loaded for the first build with some.
    legion_art: Option<TreeArt>,
    passives: Passives,
    /// The jewel radius sizes of each tree version.
    radii: BTreeMap<String, &'static [JewelRadius]>,
    /// The tree version currently shown.
    version: String,
    /// Pan and zoom: screen = (tree - center) * zoom + rect.center.
    zoom: f32,
    center: Vec2,
    /// False until the whole tree has been fitted into the view once.
    fitted: bool,
    /// Search box text; matching nodes get a yellow ring.
    search: String,
    /// A note drawn over the tree: (text, is it an error).
    message: Option<(String, bool)>,
    /// Whether the drop-down with the build's trees is open, or the pointer is on it.
    pub trees_open: bool,
    /// Tree version picked in the Version drop-down, waiting for the convert popup.
    convert_to: Option<String>,
    /// The mastery whose effect is being chosen in the popup.
    mastery_popup: Option<u32>,
    /// Whether a window of the app is open over the tree: the tree then ignores the pointer.
    pub covered: bool,
    /// "Show Node Power" check box: the heat map.
    pub node_power: bool,
    /// The heat map's stat (index into `pob_calc::power::power_stats()`) and depth limit choice
    /// (index into `DEPTHS`).
    pub heat_stat: usize,
    pub heat_depth: usize,
    /// The depth limit typed in the box next to the "Custom" choice.
    custom_depth: u32,
    /// The power report under the controls ("Show Power Report").
    report: PowerReportView,
    /// A node the report asked to centre the tree on (PoB's `jumpToNode`).
    focus: Option<u32>,
    /// Paths for the last seen allocation (recomputed when the spec changes).
    paths_cache: Option<(PassiveSpec, Paths)>,
    /// Whether tooltips show stat differences (Ctrl+D switches it, as in PoB).
    show_differences: bool,
}

/// The power report's state (PoB's `PowerReportListControl`).
#[derive(Default)]
struct PowerReportView {
    shown: bool,
    /// The filter: 0 unallocated nodes, 1 the same with cluster jewel notables, 2 allocated.
    filter: usize,
    /// "Show Masteries:" unticked.
    hide_masteries: bool,
    /// The column the rows are sorted by; `None` keeps the report's order (most power first).
    sort: Option<usize>,
    /// The clicked row, by node and name (a mastery has a row per effect).
    selected: Option<(u32, String)>,
}

/// The power report's filter choices (PoB's `filterSelect`).
const REPORT_FILTERS: [&str; 3] =
    ["Show Unallocated", "Show Unallocated & Clusters", "Show Allocated"];

/// The power report's width and height (PoB's 700 × 170 list), and the drawer's height under
/// the controls: the list with the filter row above it.
const REPORT_SIZE: Vec2 = vec2(700.0, 170.0);
const REPORT_DRAWER_H: f32 = 194.0;

/// The depth limits to choose from for node power; the last one shows a box to type one.
const DEPTHS: [&str; 5] = ["All", "5", "10", "15", "Custom"];

/// What the heat map shows: the stat (index into `pob_calc::power::power_stats()`) and how many
/// points away a passive may be (`None`: any).
pub type HeatChoice = (usize, Option<u32>);

/// Node power for the heat map and the power report, worked out by the app
/// (`pob_calc::power`).
pub struct HeatMap {
    pub powers: BTreeMap<u32, pob_calc::power::NodePower>,
    pub max: pob_calc::power::PowerMax,
    /// A single stat was chosen (else offence and defence).
    pub single_stat: bool,
    /// The power report's rows (`None` for offence and defence, which it doesn't support).
    pub report: Option<Vec<pob_calc::power::ReportEntry>>,
    /// The stat and depth choice it was made with (`TreeView::heat_choice`).
    pub choice: HeatChoice,
}

impl HeatMap {
    /// PoB's heat map colour for an unallocated node (its "RED/BLUE" theme): red by a single
    /// stat, or red for offence and blue for defence, both mixed in as green when high.
    fn colour(&self, id: u32) -> Option<Color32> {
        let p = self.powers.get(&id)?;
        // `(value / max × 1.5) ^ 0.5`, clamped like a draw colour; 0 when there's no max.
        let scale = |v: Option<f64>, max: f64| {
            let v = v.unwrap_or(0.0).max(0.0);
            if max > 0.0 { (v / max * 1.5).sqrt().min(1.0) } else { 0.0 }
        };
        let byte = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        if self.single_stat {
            let c = scale(p.single_stat, self.max.single_stat);
            Some(Color32::from_rgb(byte(c), 0, 0))
        } else {
            let dps = scale(p.offence, self.max.offence);
            let def = scale(p.defence, self.max.defence);
            let mix = ((dps - 0.5).max(0.0) + (def - 0.5).max(0.0)) / 2.0;
            Some(Color32::from_rgb(byte(dps), byte(mix), byte(def)))
        }
    }
}

/// Allocation state of a node, for picking art.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeState {
    Unallocated,
    /// On the hover path preview.
    Path,
    Allocated,
}

impl TreeView {
    /// Builds every version's layout and starts loading the art for `version`.
    pub fn new(data: &GameData, version: &str) -> Self {
        let layouts =
            data.trees.iter().map(|(v, t)| (v.clone(), TreeLayout::from_raw(t))).collect();
        let mut art = BTreeMap::new();
        art.insert(version.to_string(), TreeArt::load(version));
        let mut view = Self {
            layouts,
            cluster_layout: None,
            art,
            pictures: TreeArt::load_jewels(),
            legion_art: None,
            passives: Passives::new(),
            radii: data.trees.iter().map(|(v, t)| (v.clone(), pob_tree::radii_of(t))).collect(),
            version: version.to_string(),
            zoom: 0.05,
            center: Vec2::ZERO,
            fitted: false,
            search: String::new(),
            message: None,
            trees_open: false,
            convert_to: None,
            mastery_popup: None,
            covered: false,
            node_power: false,
            heat_stat: 0,
            heat_depth: 0,
            custom_depth: 10,
            report: PowerReportView::default(),
            focus: None,
            paths_cache: None,
            show_differences: true,
        };
        // Debug hook (see debug.rs): start with the heat map on, for a stat's label.
        if let Ok(label) = std::env::var("POB_GUI_NODE_POWER") {
            view.node_power = true;
            let stats = pob_calc::power::power_stats();
            view.heat_stat = stats.iter().position(|s| s.label == label).unwrap_or(0);
            // Debug hook (see debug.rs): with the heat map, a typed depth limit.
            let limit = std::env::var("POB_GUI_NODE_POWER_DEPTH").ok();
            if let Some(limit) = limit.and_then(|v| v.parse().ok()) {
                view.heat_depth = DEPTHS.len() - 1;
                view.custom_depth = limit;
            }
            // Debug hook (see debug.rs): with the heat map, also open the power report.
            view.report.shown = std::env::var_os("POB_GUI_POWER_REPORT").is_some();
        }
        view.debug_view();
        view
    }

    /// Debug hook (see debug.rs): start centred on a tree position.
    fn debug_view(&mut self) {
        let Ok(spec) = std::env::var("POB_GUI_TREE_VIEW") else { return };
        let v: Vec<f32> = spec.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let [x, y, zoom] = v[..] {
            self.center = vec2(x, y);
            self.zoom = zoom;
            self.fitted = true;
        }
    }

    /// Adds the passives of the build's cluster jewels and Putrid Seed to the tree of `version`.
    pub fn set_clusters(&mut self, version: &str, tree: &RawTree, rings: &[Subgraph]) {
        let layout = self.layout_with(version, tree, rings);
        self.cluster_layout = layout.map(|layout| (version.to_string(), layout));
        if rings.iter().any(|r| r.grown) {
            self.load_legion_art();
        }
        self.paths_cache = None;
    }

    /// Sets the passives that tattoos and timeless jewels changed, and starts loading the pictures
    /// for the jewels' when the first one comes up.
    pub fn set_passives(&mut self, passives: Passives) {
        if passives.values().any(|p| !p.is_tattoo) {
            self.load_legion_art();
        }
        self.passives = passives;
    }

    /// Starts loading the pictures that timeless jewels and Putrid Seeds need, the first time.
    fn load_legion_art(&mut self) {
        self.legion_art.get_or_insert_with(|| TreeArt::load(pob_data::raw::LEGION_ART));
    }

    /// Shows a note over the tree.
    pub fn set_message(&mut self, msg: String) {
        self.message = Some((msg, false));
    }

    /// Takes the note away, when what it told about was undone.
    /// Another of the build's trees is shown; `message` is a warning about it.
    pub fn tree_switched(&mut self, message: Option<String>) {
        self.message = message.map(|text| (text, true));
        self.mastery_popup = None;
        self.convert_to = None;
    }

    pub fn clear_message(&mut self) {
        self.message = None;
    }

    /// Re-centres and refits the tree on the next frame (used when another build is loaded).
    pub fn reset_view(&mut self) {
        self.fitted = false;
        self.paths_cache = None;
        self.debug_view();
    }

    /// Paths for `spec`, recomputed only when the allocation changed.
    ///
    /// *Paths* hold, for each unallocated node, the shortest route from the allocated nodes
    /// and its length in points. This takes the cache field instead of `&mut self`, so the
    /// returned reference borrows only that field and the rest of `self` stays usable. The
    /// lifetime `'c` says the result lives as long as that borrow of `cache`.
    fn paths<'c>(
        cache: &'c mut Option<(PassiveSpec, Paths)>,
        graph: &TreeGraph,
        spec: &PassiveSpec,
    ) -> &'c Paths {
        if cache.as_ref().is_none_or(|(s, _)| s != spec) {
            *cache = Some((spec.clone(), spec.paths(graph)));
        }
        &cache.as_ref().expect("just set").1
    }

    /// Draws the control bar under the tree, laid out like PoB's.
    ///
    /// It uses one line when everything fits; otherwise the search and node power controls
    /// wrap onto more lines. The power report, when shown, opens a drawer under the controls
    /// (drawn by [`Self::power_report`]). Returns the bar's height and any action for the app.
    #[allow(clippy::too_many_arguments)]
    fn bottom_bar(
        &mut self,
        ui: &mut egui::Ui,
        full: Rect,
        versions: &[String],
        trees: Trees<'_>,
        graph: &TreeGraph,
        spec: &mut PassiveSpec,
        compare: &mut Comparisons,
    ) -> (f32, Option<TreeAction>) {
        use crate::ui::{style, widgets as w};
        let mut action = None;
        let font = egui::FontId::proportional(style::TEXT_SIZE);
        let version_label_w = w::text_width(ui, "Version:", font.clone());
        // Widths of the first line's and second line's controls, to decide how to wrap.
        let first = 190.0 + 8.0 + 20.0 + 74.0 + 145.0 + 8.0 + version_label_w + 8.0 + 100.0 + 8.0;
        // With the heat map on, PoB counts the stat choice and the report button too.
        let heat_controls = if self.node_power { 180.0 + 8.0 + 150.0 + 8.0 } else { 0.0 };
        let custom = self.heat_depth == DEPTHS.len() - 1;
        // PoB widens the depth list for "Custom" and puts the box after it.
        let (depth_w, custom_w) = if custom { (78.0, 48.0) } else { (55.0, 0.0) };
        let second =
            300.0 + 8.0 + 150.0 + 8.0 + 20.0 + 130.0 + depth_w + custom_w + 8.0 + heat_controls;
        let width = full.width();
        let (one_line, search_line_fits) = (width >= first + second + 10.0, width >= second + 10.0);
        let lines = match (one_line, search_line_fits) {
            (true, _) => 0.0,
            (false, true) => 24.0,
            (false, false) => 48.0,
        };
        let drawer = if self.report.shown { REPORT_DRAWER_H } else { 0.0 };
        let bar_h = 30.0 + lines + drawer;
        let p = ui.painter();
        p.rect_filled(
            Rect::from_min_max(pos2(full.left(), full.bottom() - bar_h), full.max),
            0.0,
            style::grey(0.05),
        );
        p.rect_filled(
            Rect::from_min_max(
                pos2(full.left(), full.bottom() - bar_h - 4.0),
                pos2(full.right(), full.bottom() - bar_h),
            ),
            0.0,
            style::RULE,
        );
        let y1 = full.bottom() - 24.0 - lines - drawer;
        let at = |x: f32, y: f32, width: f32| {
            Rect::from_min_size(pos2(full.left() + 4.0 + x, y), vec2(width, 20.0))
        };

        // Line 1: spec list, compare, reset, version.
        if let Some(chosen) = self.tree_choice(ui, at(0.0, y1, 190.0), versions, trees, compare) {
            action = Some(TreeAction::Trees(chosen));
        }
        // A throwaway value: the check box is disabled, so this just draws it unticked.
        let mut compare = false;
        w::checkbox(ui, at(264.0, y1, 20.0), "Compare:", &mut compare, false)
            .on_disabled_hover_text("Comparing with another tree on screen isn't available yet.");
        let reset_rect = at(292.0, y1, 145.0);
        if w::button(ui, reset_rect, "Reset Tree/Tattoos", true, false).clicked() {
            spec.reset_nodes(graph);
            self.message = Some(("Passive tree reset".into(), false));
        }
        let vx = reset_rect.right() + 8.0;
        w::label(ui, pos2(vx, y1 + 3.0), "^7Version:", style::TEXT_SIZE);
        let labels: Vec<String> = versions.iter().map(|v| v.replace('_', ".")).collect();
        let current = versions.iter().position(|v| *v == self.version);
        let version_rect =
            Rect::from_min_size(pos2(vx + version_label_w + 8.0, y1), vec2(100.0, 20.0));
        if let Some(i) = w::dropdown(ui, version_rect, "tree_version", &labels, current, true)
            && versions[i] != self.version
        {
            self.convert_to = Some(versions[i].clone());
        }

        // Search, Find Timeless Jewel, Show Node Power.
        let search_rect = if one_line {
            Rect::from_min_size(pos2(version_rect.right() + 8.0, y1), vec2(300.0, 20.0))
        } else {
            at(0.0, y1 + 24.0, 300.0)
        };
        self.search_box(ui, search_rect);
        let jewel_rect = Rect::from_min_size(
            pos2(search_rect.right() + 8.0, search_rect.top()),
            vec2(150.0, 20.0),
        );
        if w::button(ui, jewel_rect, "Find Timeless Jewel", true, false)
            .on_hover_text(
                "Finds the seeds that turn the passives near a socket into the ones you want.",
            )
            .clicked()
        {
            action = Some(TreeAction::FindTimelessJewel);
        }
        let heat_rect = if search_line_fits || one_line {
            Rect::from_min_size(
                pos2(jewel_rect.right() + 130.0, search_rect.top()),
                vec2(20.0, 20.0),
            )
        } else {
            Rect::from_min_size(
                pos2(search_rect.left() + 124.0, search_rect.top() + 24.0),
                vec2(20.0, 20.0),
            )
        };
        w::checkbox(ui, heat_rect, "Show Node Power:", &mut self.node_power, true)
            .on_hover_text("Colours each passive by what it would add to the build (P).");
        // Turning the heat map off closes the report too, as in PoB.
        self.report.shown &= self.node_power;
        let depth = Rect::from_min_size(
            pos2(heat_rect.right() + 8.0, heat_rect.top()),
            vec2(depth_w, 20.0),
        );
        if let Some(i) = w::dropdown(
            ui,
            depth,
            "node_power_depth",
            &DEPTHS,
            Some(self.heat_depth),
            self.node_power,
        ) {
            // "Custom" starts from the limit chosen before.
            if i == DEPTHS.len() - 1
                && let Some(limit) = self.heat_choice().1
            {
                self.custom_depth = limit;
            }
            self.heat_depth = i;
        }
        if custom {
            let rect = Rect::from_min_size(
                pos2(depth.right() + 8.0, depth.top()),
                vec2(custom_w - 8.0, 20.0),
            );
            w::edit_number(ui, rect, "node_power_custom", "", &mut self.custom_depth, 3, 1..=999)
                .on_hover_text("How many points away a passive may be (lower is faster).");
        }
        // PoB's stat choice for the heat map (`treeHeatMapStatSelect`).
        let stat_rect = Rect::from_min_size(
            pos2(depth.right() + custom_w + 8.0, heat_rect.top()),
            vec2(180.0, 20.0),
        );
        let labels: Vec<&str> = pob_calc::power::power_stats().iter().map(|s| s.label).collect();
        if let Some(i) = w::dropdown(
            ui,
            stat_rect,
            "node_power_stat",
            &labels,
            Some(self.heat_stat),
            self.node_power,
        ) {
            self.heat_stat = i;
        }
        // PoB's "Show Power Report" button, shown with the heat map.
        if self.node_power {
            let report_rect = Rect::from_min_size(
                pos2(stat_rect.right() + 8.0, stat_rect.top()),
                vec2(150.0, 20.0),
            );
            let text = if self.report.shown { "Hide Power Report" } else { "Show Power Report" };
            if w::button(ui, report_rect, text, true, false).clicked() {
                self.report.shown = !self.report.shown;
            }
        }

        self.convert_popup(ui, &mut action);
        (bar_h + 4.0, action)
    }

    /// Draws the drop-down with the build's trees and PoB's tooltip about each.
    fn tree_choice(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        versions: &[String],
        (trees, infos): Trees<'_>,
        compare: &mut Comparisons,
    ) -> Option<SetAction> {
        use crate::ui::widgets as w;
        let newest = versions.last().map(String::as_str).unwrap_or_default();
        let mut titles: Vec<String> = trees.iter().map(|tree| tree_title(tree, newest)).collect();
        titles.push("^7Manage trees... (ctrl-m)".into());
        let active = trees.iter().position(|tree| tree.active);
        let picked = w::dropdown_tips(ui, rect, "tree_spec", &titles, active, true, |i, row| {
            let Some(info) = infos.get(i).filter(|_| row.hovered()) else { return };
            let [mut text, after] = info.tooltip();
            let mut lines = Vec::new();
            if Some(i) != active {
                lines = compare.get(CompareRequest::Change(BuildChange::Tree(i)));
            }
            lines.push(after);
            for line in lines {
                text.push('\n');
                text.push_str(&line);
            }
            crate::compare::tooltip(row, &text, compare, None);
        });
        self.trees_open = w::dropdown_is_open(ui, "tree_spec") || ui.rect_contains_pointer(rect);
        match picked? {
            i if i == trees.len() => Some(SetAction::Manage),
            i if Some(i) == active => None,
            i => Some(SetAction::Change(SetChange::Select(i))),
        }
    }

    /// The stat and depth limit chosen for the heat map.
    pub fn heat_choice(&self) -> HeatChoice {
        let limit = match DEPTHS[self.heat_depth] {
            "All" => None,
            "Custom" => Some(self.custom_depth),
            n => n.parse().ok(),
        };
        (self.heat_stat, limit)
    }

    /// Draws the power report in the drawer under the controls, when it's shown: PoB's
    /// `PowerReportListControl`, a list of the passives by what they add to (or, allocated,
    /// what removing them takes from) the heat map's stat, with its filter and mastery choice
    /// above it. Returns the node of a clicked row, for the tree to centre on.
    fn power_report(
        &mut self,
        ui: &mut egui::Ui,
        full: Rect,
        heat: Option<&HeatMap>,
    ) -> Option<u32> {
        use crate::ui::{style, widgets as w};
        use pob_calc::power::ReportEntry;
        if !self.report.shown {
            return None;
        }
        let list = Rect::from_min_size(pos2(full.left() + 4.0, full.bottom() - 172.0), REPORT_SIZE);
        let stat = pob_calc::power::power_stats().get(self.heat_stat);
        let stat_label = stat.map_or("", |s| s.label);
        // The report for the current stat and depth, once worked out.
        let ready = heat.filter(|h| h.choice == self.heat_choice());
        let label = match (stat, ready) {
            (Some(s), _) if s.stat.is_none() => format!(
                "^7\"{}\" not supported.  Select a specific stat from the dropdown.",
                s.label
            ),
            (_, Some(h)) if h.report.is_some() => "^7Click to focus node on tree".into(),
            _ => "^7Building Power Report...".into(),
        };
        w::label(ui, pos2(list.left(), list.top() - 18.0), &label, style::TEXT_SIZE);

        // The filter and "Show Masteries:"; a change sorts by power again, as in PoB.
        let filter_rect =
            Rect::from_min_size(pos2(list.right() - 200.0, list.top() - 22.0), vec2(200.0, 20.0));
        if let Some(i) = w::dropdown(
            ui,
            filter_rect,
            "power_report_filter",
            &REPORT_FILTERS,
            Some(self.report.filter),
            true,
        ) {
            self.report.filter = i;
            self.report.sort = Some(2);
        }
        let mastery_rect = Rect::from_min_size(
            pos2(filter_rect.left() - 120.0 - 18.0, filter_rect.top() + 1.0),
            vec2(18.0, 18.0),
        );
        let mut masteries = !self.report.hide_masteries;
        if w::checkbox(ui, mastery_rect, "Show Masteries:", &mut masteries, true).clicked() {
            self.report.hide_masteries = !masteries;
            self.report.sort = Some(2);
        }

        // PoB's `ReList`: rows with power, unallocated or allocated as chosen; cluster jewel
        // notables only with "Show Unallocated & Clusters".
        let allocated = self.report.filter == 2;
        let clusters = self.report.filter == 1;
        let mut rows: Vec<&ReportEntry> = ready
            .and_then(|h| h.report.as_deref())
            .unwrap_or_default()
            .iter()
            .filter(|r| if allocated { r.allocated } else { !r.allocated && r.power > 0.0 })
            .filter(|r| clusters || !r.cluster)
            .filter(|r| !(self.report.hide_masteries && r.kind == "Mastery"))
            .collect();
        // PoB's `ReSort`: by power, most first (least first for allocated nodes, whose power is
        // what removing them loses). `sort_by` is stable; PoB's sort isn't, so equal rows can
        // come in another order there.
        let by_power = |a: f64, b: f64| if allocated { a.total_cmp(&b) } else { b.total_cmp(&a) };
        // By points, "Anoint" (1000) and "Cluster" rows last.
        let points = |r: &ReportEntry| if r.cluster { 1000 } else { r.points };
        match self.report.sort {
            Some(0) => rows.sort_by(|a, b| a.kind.cmp(b.kind).then(by_power(a.power, b.power))),
            Some(2) => rows.sort_by(|a, b| by_power(a.power, b.power)),
            Some(3) => {
                rows.sort_by(|a, b| points(a).cmp(&points(b)).then(by_power(a.power, b.power)));
            }
            Some(4) => rows.sort_by(|a, b| {
                if a.path_power == b.path_power {
                    points(a).cmp(&points(b))
                } else {
                    by_power(a.path_power, b.path_power)
                }
            }),
            _ => {}
        }

        let width = REPORT_SIZE.x;
        let column =
            |label, share: f32, sortable| w::Column { label, width: width * share, sortable };
        let columns = [
            column("Type", 0.15, true),
            column("Node Name", 0.45, false),
            column(stat_label, 0.16, true),
            column("Points", 0.05, true),
            column("Per Point", 0.16, true),
        ];
        let selected = self
            .report
            .selected
            .as_ref()
            .and_then(|(id, name)| rows.iter().position(|r| r.id == *id && r.name == *name));
        let res = w::column_list(
            ui,
            list,
            "power_report",
            &columns,
            rows.len(),
            16.0,
            selected,
            |i, c| {
                let r = rows[i];
                match c {
                    0 => r.kind.to_string(),
                    1 => r.name.clone(),
                    2 => r.power_str.clone(),
                    // PoB shows "Anoint" for a node that can't be reached.
                    3 if r.cluster => "Cluster".to_string(),
                    3 if r.points == 1000 => "Anoint".to_string(),
                    3 => r.points.to_string(),
                    _ => r.path_power_str.clone(),
                }
            },
        );
        if let Some(c) = res.sort {
            self.report.sort = Some(c);
        }
        let clicked = res.list.clicked.map(|i| rows[i]);
        if let Some(r) = clicked {
            self.report.selected = Some((r.id, r.name.clone()));
        }
        // PoB's tooltip: the node's stat lines.
        if let Some(r) = res.list.hovered.map(|i| rows[i])
            && !r.lines.is_empty()
        {
            let text = r.lines.join("\n");
            res.list.response.on_hover_ui_at_pointer(|ui| {
                ui.label(crate::text::job(&text, 14.0));
            });
        }
        clicked.map(|r| r.id)
    }

    /// Draws PoB's "Convert to Version" popup while it's open.
    ///
    /// A confirmed conversion is written into `action`.
    fn convert_popup(&mut self, ui: &mut egui::Ui, action: &mut Option<TreeAction>) {
        use crate::ui::widgets as w;
        let ctx = ui.ctx().clone();
        // Clone so the window closure can set `self.convert_to` while we use `version`.
        if let Some(version) = self.convert_to.clone() {
            let display = version.replace('_', ".");
            egui::Window::new(format!("Convert to Version {display}"))
                .collapsible(false)
                .resizable(false)
                .fixed_size(vec2(550.0, 110.0))
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(&ctx, |ui| {
                    ui.label(
                        "Warning: some or all of the passives may be de-allocated due to changes in the tree.\n\nConvert will replace your current tree.\nCopy + Convert will backup your current tree.",
                    );
                    let (row, _) = ui.allocate_exact_size(vec2(550.0, 32.0), egui::Sense::hover());
                    let b = |dx: f32, width: f32| {
                        Rect::from_min_size(pos2(row.center().x + dx - width / 2.0, row.top() + 10.0), vec2(width, 20.0))
                    };
                    if w::button(ui, b(-125.0, 100.0), "Convert", true, false).clicked() {
                        let version = version.clone();
                        *action = Some(TreeAction::ConvertVersion { version, keep_copy: false });
                        self.convert_to = None;
                    }
                    if w::button(ui, b(0.0, 125.0), "Copy + Convert", true, false).clicked() {
                        let version = version.clone();
                        *action = Some(TreeAction::ConvertVersion { version, keep_copy: true });
                        self.convert_to = None;
                    }
                    if w::button(ui, b(125.0, 100.0), "Cancel", true, false).clicked() {
                        self.convert_to = None;
                    }
                });
        }
    }

    /// Draws the tab: handles pan, zoom, hover and clicks, then paints the tree.
    ///
    /// `version` is the build's tree version and `versions` lists all available ones; `trees` are
    /// the build's trees. Clicks
    /// change `spec` directly; a version change is returned as a [`TreeAction`].
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        version: &str,
        versions: &[String],
        trees: Trees<'_>,
        graph: &TreeGraph,
        spec: &mut PassiveSpec,
        jewels: &SocketJewels,
        heat: Option<&HeatMap>,
        compare: &mut Comparisons,
    ) -> Option<TreeAction> {
        if crate::compare::toggle_pressed(ui) {
            self.show_differences = !self.show_differences;
        }
        // PoB's shortcut for the heat map, unless a text box is taking the letters.
        if !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.modifiers.is_none() && i.key_pressed(egui::Key::P))
        {
            self.node_power = !self.node_power;
        }
        self.show_version(version);
        let full = ui.max_rect();
        let (bar_h, mut action) = self.bottom_bar(ui, full, versions, trees, graph, spec, compare);
        if let Some(id) = self.power_report(ui, full, heat) {
            self.focus = Some(id);
        }
        let rect = Rect::from_min_max(full.min, pos2(full.right(), full.bottom() - bar_h));
        let opened = self.tree_area(ui, rect, graph, spec, jewels, heat, compare, None);
        if opened.is_some() {
            action = opened;
        }
        action
    }

    /// The box that searches this tree.
    pub fn search_box(&mut self, ui: &mut egui::Ui, rect: Rect) {
        crate::ui::widgets::edit(ui, rect, "tree_search", "Search", &mut self.search, "")
            .on_hover_text("Searches node names and stats.");
    }

    /// Draws the open build's tree with the differences to another build's in colour, for the
    /// Compare tab. It can be edited there too, as in PoB.
    pub fn compared(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        tree: OpenTree<'_>,
        compare: &mut Comparisons,
        other: Option<&OtherTree>,
    ) -> Option<TreeAction> {
        self.show_version(tree.version);
        self.covered = false;
        if let Some(other) = other {
            self.load_other(other);
        }
        let OpenTree { graph, spec, jewels, .. } = tree;
        self.tree_area(ui, rect, graph, spec, jewels, None, compare, other)
    }

    /// The tree itself, in `rect`: pans, zooms, clicks and tooltips. With `other`, it also shows how
    /// that tree differs.
    #[allow(clippy::too_many_arguments)]
    fn tree_area(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        graph: &TreeGraph,
        spec: &mut PassiveSpec,
        jewels: &SocketJewels,
        heat: Option<&HeatMap>,
        compare: &mut Comparisons,
        other: Option<&OtherTree>,
    ) -> Option<TreeAction> {
        let mut action = None;
        self.poll_art(ui.ctx());
        let Some(layout) = layout_of(&self.layouts, &self.cluster_layout, &self.version) else {
            ui.label(format!("No tree data for version {}", self.version));
            return action;
        };

        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        if !self.fitted {
            (self.center, self.zoom) = whole_tree(layout, rect);
            self.fitted = true;
        }
        // A power report row was clicked: centre on its node, zoomed in like PoB's `Focus`
        // (zoom level 12 of its view, which fits a square 1.1 times the tree's smaller side).
        if let Some(n) = self.focus.take().and_then(|id| layout.node(id)) {
            self.center = vec2(n.x as f32, n.y as f32);
            self.zoom = pob_zoom(layout, rect, 1.2f32.powi(12)).clamp(0.02, 1.5);
            self.fitted = true;
        }
        pan_and_zoom(ui, &response, rect, &mut self.center, &mut self.zoom);

        let hovered = response.hover_pos().and_then(|p| {
            let t = to_tree(p, rect, self.center, self.zoom);
            node_at(layout, t.x as f64, t.y as f64)
        });
        // Debug hook (see debug.rs): pretend a node is hovered.
        let hovered = std::env::var("POB_GUI_HOVER_NODE")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .and_then(|id| layout.index.get(&id).copied())
            .or(hovered);
        // A passive that only the other build's tree has.
        let other_layout = other.and_then(|other| other.layout(&self.layouts));
        let under_pointer = other.zip(other_layout).and_then(|(other, theirs)| {
            let t = to_tree(response.hover_pos()?, rect, self.center, self.zoom);
            let n = &theirs.nodes[node_at(theirs, t.x as f64, t.y as f64)?];
            let missing = !layout.index.contains_key(&n.id) && hovered.is_none();
            (missing && other.has(n.id)).then_some(n)
        });
        // The mastery popup takes the pointer until it closes, as in PoB; its mastery stays
        // marked with the path to it.
        let choosing = self.mastery_popup.is_some() || self.covered;
        let hovered = match self.mastery_popup {
            Some(id) => layout.index.get(&id).copied(),
            None => hovered.filter(|_| !self.covered),
        };
        let hovered_id = hovered.map(|i| layout.nodes[i].id);

        // Click: allocate the node (and the path to it), or deallocate an allocated node. A
        // mastery needs an effect first.
        if response.clicked() && !choosing {
            if let Some(id) = hovered_id {
                if spec.alloc.contains(&id) {
                    spec.dealloc_node(graph, id);
                } else if graph.nodes.get(&id).is_some_and(|n| !n.mastery_options.is_empty()) {
                    let reachable = Self::paths(&mut self.paths_cache, graph, spec);
                    if reachable.path.contains_key(&id)
                        && tree_mastery::has_choices(graph, spec, id)
                    {
                        self.mastery_popup = Some(id);
                    }
                } else {
                    spec.alloc_node(graph, id);
                }
            }
        }
        // PoB's way to choose the jewel, or another effect: a right click on an allocated socket or
        // mastery.
        if response.secondary_clicked()
            && !choosing
            && let Some(n) = hovered.map(|i| &layout.nodes[i])
            && spec.alloc.contains(&n.id)
        {
            match n.kind {
                NodeKind::JewelSocket => action = Some(TreeAction::OpenSocket(n.id)),
                NodeKind::Mastery if tree_mastery::has_choices(graph, spec, n.id) => {
                    self.mastery_popup = Some(n.id);
                }
                _ => {}
            }
        }
        if let Some(id) = self.mastery_popup {
            let shown = self.show_differences;
            match tree_mastery::popup(ui.ctx(), graph, spec, id, compare, shown) {
                MasteryResult::Open => {}
                MasteryResult::Cancelled => self.mastery_popup = None,
                MasteryResult::Chosen(effect) => {
                    spec.choose_mastery(graph, id, effect);
                    self.mastery_popup = None;
                }
            }
        }
        let paths = Self::paths(&mut self.paths_cache, graph, spec);
        // The hovered node's path, drawn highlighted as a preview of what a click would take.
        let preview: HashSet<u32> = hovered_id
            .filter(|id| !spec.alloc.contains(id))
            .and_then(|id| paths.path.get(&id))
            .map(|p| p.iter().copied().collect())
            .unwrap_or_default();
        let painter = ui.painter_at(rect);
        let view = View { rect, center: self.center, zoom: self.zoom };
        let art = self.art.get(&self.version).filter(|a| a.ready());
        let query = self.search.trim().to_lowercase();
        let matches = |n: &TreeNode| {
            if query.is_empty() {
                return false;
            }
            let found = |text: &String| text.to_lowercase().contains(&query);
            match self.passives.get(&n.id) {
                Some(p) => found(&p.name) || p.stats.lines.iter().any(found),
                // A mastery is found by its effect or, without one, by those it offers.
                None if n.kind == NodeKind::Mastery => {
                    let chosen = spec.mastery_effects.get(&n.id);
                    let options = graph.nodes.get(&n.id).map_or(&[][..], |n| &n.mastery_options);
                    let effects = chosen.map_or(options, std::slice::from_ref);
                    let mut stats = effects.iter().filter_map(|e| graph.mastery_effects.get(e));
                    found(&n.name) || stats.any(|lines| lines.iter().any(found))
                }
                None => found(&n.name) || n.stats.iter().any(found),
            }
        };
        let scene = Scene {
            layout,
            art,
            pictures: &self.pictures,
            legion_art: self.legion_art.as_ref(),
            passives: &self.passives,
            graph,
            spec,
            jewels,
            radii: self.radii.get(&self.version).copied().unwrap_or_default(),
            preview: &preview,
            hovered: hovered.map(|i| &layout.nodes[i]),
            heat: heat.filter(|_| self.node_power),
            other,
        };
        scene.draw(&painter, &view, &matches);
        if let Some(layout) = other_layout {
            scene.draw_missing(&painter, &view, layout);
        }
        let mut note_y = rect.top() + 10.0;
        if !query.is_empty() {
            let count = layout.nodes.iter().filter(|n| n.in_spec && matches(n)).count();
            painter.text(
                pos2(rect.left() + 10.0, note_y),
                egui::Align2::LEFT_TOP,
                format!("{count} nodes match \"{}\"", self.search.trim()),
                egui::FontId::proportional(13.0),
                Color32::from_gray(210),
            );
            note_y += 20.0;
        }
        if let Some((msg, is_error)) = &self.message {
            let color =
                if *is_error { crate::ui::style::NEGATIVE } else { Color32::from_gray(210) };
            painter.text(
                pos2(rect.left() + 10.0, note_y),
                egui::Align2::LEFT_TOP,
                msg,
                egui::FontId::proportional(13.0),
                color,
            );
        }
        if art.is_none() {
            painter.text(
                rect.left_bottom() + vec2(10.0, -10.0),
                egui::Align2::LEFT_BOTTOM,
                "Loading tree art...",
                egui::FontId::proportional(13.0),
                Color32::from_gray(160),
            );
        }

        // PoB hides tooltips while Ctrl is held, a socket's also with Shift.
        let hidden = |n: &TreeNode| {
            let held = ui.input(|i| i.modifiers);
            held.ctrl || (held.shift && n.kind == NodeKind::JewelSocket)
        };
        if let Some(n) = hovered.map(|i| &layout.nodes[i]).filter(|n| !hidden(n) && !choosing) {
            let mut text = match self.passives.get(&n.id) {
                None if n.kind == NodeKind::Mastery => {
                    let effect = spec.mastery_effects.get(&n.id).copied();
                    let lines = pob_tree::stats::mastery_tooltip(graph, spec, n.id, effect);
                    format!("^xFFD27F{}\n{}", n.name, lines.join("\n"))
                }
                passive => tooltip(n, passive),
            };
            if let Some(line) = other.and_then(|other| other.note(n, spec, jewels)) {
                text.push_str(&format!("\n\n{line}"));
            }
            if n.kind == NodeKind::JewelSocket {
                let distance = spec.distance_to_class_start(graph, n.id);
                let jewel = jewels.get(&n.id).filter(|_| spec.alloc.contains(&n.id));
                let note = other.and_then(|other| other.note(n, spec, jewels));
                if let Some(jewel) = jewel {
                    let request = CompareRequest::Item {
                        id: Some(jewel.item.id),
                        text: jewel.item.text.clone(),
                        slot: Some(format!("Jewel {}", n.id)),
                    };
                    let mut diff = compare.notables(&jewel.item.text);
                    diff.extend(compare.lines(request, self.show_differences));
                    show_beside(ui.ctx(), &view, n, None, |ui| {
                        item_tooltip(ui, &jewel.item.text, jewel.header.as_ref(), &diff);
                        ui.separator();
                        if let Some(note) = &note {
                            ui.label(crate::text::job(note, 13.0));
                        }
                        ui.label(crate::text::job(&socket_notes(distance), 13.0));
                    });
                    return action;
                }
                for line in compare.get(CompareRequest::Socket(n.id)) {
                    text.push('\n');
                    text.push_str(&line);
                }
                if spec.alloc.contains(&n.id) {
                    text.push('\n');
                    text.push_str(&socket_notes(distance));
                }
            }
            // PoB compares nothing for start nodes and allocated jewel sockets.
            let allocated = spec.alloc.contains(&n.id);
            if !matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart)
                && !(allocated && n.kind == NodeKind::JewelSocket)
            {
                text.push('\n');
                for line in compare.lines(CompareRequest::Node(n.id), self.show_differences) {
                    text.push('\n');
                    text.push_str(&line);
                }
            }
            if allocated {
                if !matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart) {
                    text.push_str("\n\n^8Click to deallocate");
                }
            } else if let Some(d) = paths.dist.get(&n.id) {
                let click =
                    if n.kind == NodeKind::Mastery { "choose an effect" } else { "allocate" };
                text.push_str(&format!(
                    "\n\n^8Click to {click} ({d} point{})",
                    if *d == 1 { "" } else { "s" }
                ));
            } else {
                text.push_str("\n\n^8Can't be reached from your tree");
            }
            show_node_tooltip(ui.ctx(), &view, n, &text);
        } else if let Some((other, n)) = other.zip(under_pointer) {
            show_node_tooltip(ui.ctx(), &view, n, &tooltip(n, other.passives.get(&n.id)));
        }
        action
    }

    /// Draws another build's tree by itself. It can be moved and searched, not edited.
    pub fn other_area(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        other: &OtherTree,
        place: &mut Place,
        search: &str,
    ) {
        self.load_other(other);
        self.poll_art(ui.ctx());
        let Some(layout) = other.layout(&self.layouts) else { return };
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let (mut center, mut zoom) = place.unwrap_or_else(|| whole_tree(layout, rect));
        pan_and_zoom(ui, &response, rect, &mut center, &mut zoom);
        *place = Some((center, zoom));
        let hovered = response.hover_pos().and_then(|p| {
            let t = to_tree(p, rect, center, zoom);
            node_at(layout, t.x as f64, t.y as f64)
        });
        let hovered = hovered.map(|i| &layout.nodes[i]);
        let query = search.trim().to_lowercase();
        let found = |text: &String| text.to_lowercase().contains(&query);
        let matches = |n: &TreeNode| {
            !query.is_empty()
                && match other.passives.get(&n.id) {
                    Some(p) => found(&p.name) || p.stats.lines.iter().any(found),
                    None => found(&n.name) || n.stats.iter().any(found),
                }
        };
        let view = View { rect, center, zoom };
        let scene = Scene {
            layout,
            art: self.art.get(&other.version).filter(|a| a.ready()),
            pictures: &self.pictures,
            legion_art: self.legion_art.as_ref(),
            passives: &other.passives,
            graph: &other.graph,
            spec: &other.spec,
            jewels: &other.jewels,
            radii: self.radii.get(&other.version).copied().unwrap_or_default(),
            preview: &HashSet::new(),
            hovered,
            heat: None,
            other: None,
        };
        scene.draw(&ui.painter_at(rect), &view, &matches);
        if let Some(n) = hovered.filter(|_| !ui.input(|i| i.modifiers.ctrl)) {
            let mut text = tooltip(n, other.passives.get(&n.id));
            if let Some(line) = other.own_note(n) {
                text.push_str(&format!("\n\n{line}"));
            }
            show_node_tooltip(ui.ctx(), &view, n, &text);
        }
    }

    /// Starts loading the pictures another build's tree needs.
    fn load_other(&mut self, other: &OtherTree) {
        let version = &other.version;
        self.art.entry(version.clone()).or_insert_with(|| TreeArt::load(version));
        if other.passives.values().any(|p| !p.is_tattoo) {
            self.load_legion_art();
        }
    }

    /// The layout of a tree with the passives of its cluster jewels; `None` when it has none.
    pub fn layout_with(
        &self,
        version: &str,
        tree: &RawTree,
        rings: &[Subgraph],
    ) -> Option<TreeLayout> {
        let layout = self.layouts.get(version).filter(|_| !rings.is_empty())?;
        Some(layout.with_subgraphs(tree, rings))
    }

    /// Switches to a tree version: loads its art on first use and refits the view.
    fn show_version(&mut self, version: &str) {
        if self.version != version {
            self.version = version.to_string();
            self.art.entry(version.to_string()).or_insert_with(|| TreeArt::load(version));
            self.fitted = false;
            self.paths_cache = None;
            self.mastery_popup = None;
        }
    }

    /// Takes in pictures that finished loading, and keeps redrawing until all have.
    fn poll_art(&mut self, ctx: &egui::Context) {
        let mut loading = self.pictures.poll(ctx);
        if let Some(art) = &mut self.legion_art {
            loading |= art.poll(ctx);
        }
        for art in self.art.values_mut() {
            loading |= art.poll(ctx);
        }
        if loading {
            ctx.request_repaint();
        }
    }
}

/// The open build's tree, as the Compare tab hands it to [`TreeView::compared`].
pub struct OpenTree<'a> {
    pub version: &'a str,
    pub graph: &'a TreeGraph,
    pub spec: &'a mut PassiveSpec,
    pub jewels: &'a SocketJewels,
}

/// Where a view of a tree is: its centre and zoom. `None` before it was drawn.
pub type Place = Option<(Vec2, f32)>;

/// The tree of a build that the open one is compared with.
pub struct OtherTree {
    pub version: String,
    pub spec: PassiveSpec,
    pub jewels: SocketJewels,
    pub graph: TreeGraph,
    /// The layout with the rings of its cluster jewels, if it has some.
    pub rings: Option<TreeLayout>,
    /// What tattoos and timeless jewels made of its passives, once it is calculated.
    pub passives: Passives,
}

/// PoB's colours for passives that only the other build has, that only the open one has, and that
/// both have with another mastery effect or jewel.
const ADDED: Color32 = Color32::from_rgb(0, 255, 0);
const REMOVED: Color32 = Color32::from_rgb(255, 0, 0);
const CHANGED: Color32 = Color32::from_rgb(0, 0, 255);

impl TreeView {
    /// What the tooltip of a passive of another build says.
    pub fn other_tooltip(&self, other: &OtherTree, id: u32) -> Option<String> {
        let node = other.layout(&self.layouts)?.nodes.iter().find(|n| n.id == id)?;
        Some(tooltip(node, other.passives.get(&id)))
    }
}

impl OtherTree {
    fn layout<'t>(&'t self, layouts: &'t BTreeMap<String, TreeLayout>) -> Option<&'t TreeLayout> {
        self.rings.as_ref().or_else(|| layouts.get(&self.version))
    }

    fn has(&self, id: u32) -> bool {
        self.spec.alloc.contains(&id)
    }

    /// Whether the other build has another mastery effect, runegraft or jewel at a passive that both
    /// have.
    fn changed(
        &self,
        id: u32,
        kind: NodeKind,
        spec: &PassiveSpec,
        passives: &Passives,
        jewels: &SocketJewels,
    ) -> bool {
        match kind {
            NodeKind::Mastery => {
                let name = |passives: &Passives| passives.get(&id).map(|p| p.name.clone());
                spec.mastery_effects.get(&id) != self.spec.mastery_effects.get(&id)
                    || name(passives) != name(&self.passives)
            }
            NodeKind::JewelSocket => {
                let text = |jewels: &SocketJewels| jewels.get(&id).map(|j| j.item.text.clone());
                text(jewels) != text(&self.jewels)
            }
            _ => false,
        }
    }

    /// The jewel or mastery effect at a passive of this tree, for a tooltip.
    fn own_note(&self, n: &TreeNode) -> Option<String> {
        if !self.has(n.id) {
            return None;
        }
        if n.kind == NodeKind::Mastery {
            let effect = self.spec.mastery_effects.get(&n.id)?;
            let lines = self.graph.mastery_effects.get(effect)?;
            return Some(format!("^x8888FF{}", lines.join("\n^x8888FF")));
        }
        let header = self.jewels.get(&n.id)?.header.as_ref()?;
        Some(super::items::coded_name(header))
    }

    /// What the other build has at a mastery or socket, when that isn't the same.
    fn note(&self, n: &TreeNode, spec: &PassiveSpec, jewels: &SocketJewels) -> Option<String> {
        let own = self.own_note(n)?;
        let same = match n.kind {
            NodeKind::Mastery => {
                spec.mastery_effects.get(&n.id) == self.spec.mastery_effects.get(&n.id)
            }
            _ => jewels.get(&n.id).is_some_and(|j| j.item.text == self.jewels[&n.id].item.text),
        };
        (!same).then(|| format!("^xFF9922In the other build:\n{own}"))
    }
}

/// The centre and zoom that show the whole tree in `rect`.
fn whole_tree(layout: &TreeLayout, rect: Rect) -> (Vec2, f32) {
    let (x0, y0, x1, y1) = layout.bounds;
    let center = vec2(((x0 + x1) / 2.0) as f32, ((y0 + y1) / 2.0) as f32);
    let zoom = (rect.width() / (x1 - x0) as f32).min(rect.height() / (y1 - y0) as f32) * 0.95;
    (center, zoom)
}

/// Drag pans the view; the scroll wheel zooms around the pointer, keeping the tree point under it
/// fixed.
fn pan_and_zoom(
    ui: &egui::Ui,
    response: &egui::Response,
    rect: Rect,
    center: &mut Vec2,
    zoom: &mut f32,
) {
    if response.dragged() {
        *center -= response.drag_delta() / *zoom;
    }
    let Some(pointer) = response.hover_pos() else { return };
    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
    if scroll != 0.0 {
        let before = to_tree(pointer, rect, *center, *zoom);
        *zoom = (*zoom * (1.0 + scroll * 0.002)).clamp(0.02, 1.5);
        *center += before - to_tree(pointer, rect, *center, *zoom);
    }
}

/// The open build's tree for the Items tab: its sockets have slots there, and a small view shows
/// where on the tree a socket is.
pub struct SocketInput<'a> {
    pub view: &'a mut TreeView,
    pub version: &'a str,
    pub graph: &'a TreeGraph,
    pub spec: &'a mut PassiveSpec,
    pub jewels: &'a SocketJewels,
}

impl SocketInput<'_> {
    /// Draws the tree around a socket in a small box above everything else (PoB's
    /// `ItemSlotHelper.DrawViewer`).
    pub fn draw(&mut self, ctx: &egui::Context, rect: Rect, socket: u32) {
        self.view.show_version(self.version);
        self.view.poll_art(ctx);
        let view = &*self.view;
        let layout = layout_of(&view.layouts, &view.cluster_layout, self.version);
        let Some(layout) = layout else { return };
        let Some(node) = layout.node(socket).filter(|n| n.in_spec) else { return };
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("socket_viewer"));
        let painter = ctx.layer_painter(layer);
        painter.rect_filled(rect.expand(1.0), 0.0, Color32::WHITE);
        let painter = painter.with_clip_rect(rect);
        let view = View {
            rect,
            center: vec2(node.x as f32, node.y as f32),
            zoom: pob_zoom(layout, rect, 17.0),
        };
        let scene = Scene {
            layout,
            art: self.view.art.get(self.version).filter(|a| a.ready()),
            pictures: &self.view.pictures,
            legion_art: self.view.legion_art.as_ref(),
            passives: &self.view.passives,
            graph: self.graph,
            spec: self.spec,
            jewels: self.jewels,
            radii: self.view.radii.get(self.version).copied().unwrap_or_default(),
            preview: &HashSet::new(),
            hovered: None,
            heat: None,
            other: None,
        };
        scene.draw(&painter, &view, &|_| false);
        // The cross on the socket.
        let faint = Color32::from_white_alpha(51);
        let centre = rect.center();
        painter.rect_filled(Rect::from_center_size(centre, vec2(2.0, rect.height())), 0.0, faint);
        painter.rect_filled(Rect::from_center_size(centre, vec2(rect.width(), 2.0)), 0.0, faint);
    }
}

/// The layout of a tree version: with the cluster jewels' rings when the build has some there.
fn layout_of<'t>(
    layouts: &'t BTreeMap<String, TreeLayout>,
    clusters: &'t Option<(String, TreeLayout)>,
    version: &str,
) -> Option<&'t TreeLayout> {
    let with_rings = clusters.as_ref().filter(|(v, _)| v == version);
    with_rings.map(|(_, layout)| layout).or_else(|| layouts.get(version))
}

/// Our zoom for one of PoB's (`viewer.zoom`, 1.2 per step of the wheel): PoB fits a square 1.1 times the tree's
/// smaller side in the view at 1.
fn pob_zoom(layout: &TreeLayout, rect: Rect, zoom: f32) -> f32 {
    let (x0, y0, x1, y1) = layout.bounds;
    let size = ((x1 - x0).min(y1 - y0) * 1.1) as f32;
    rect.width().min(rect.height()) / size * zoom
}

/// What's drawn of a build's tree, on the Tree tab or in the Items tab's small view.
struct Scene<'a> {
    layout: &'a TreeLayout,
    /// `None` until the main sheets are loaded: nodes are then drawn as plain dots.
    art: Option<&'a TreeArt>,
    pictures: &'a TreeArt,
    /// The pictures of the passives timeless jewels change, once a build has some.
    legion_art: Option<&'a TreeArt>,
    /// The passives that tattoos and timeless jewels changed.
    passives: &'a Passives,
    graph: &'a TreeGraph,
    spec: &'a PassiveSpec,
    jewels: &'a SocketJewels,
    radii: &'static [JewelRadius],
    /// The path a click would allocate.
    preview: &'a HashSet<u32>,
    hovered: Option<&'a TreeNode>,
    heat: Option<&'a HeatMap>,
    /// The tree to compare this one with.
    other: Option<&'a OtherTree>,
}

impl Scene<'_> {
    fn state(&self, id: u32) -> NodeState {
        if self.spec.alloc.contains(&id) {
            NodeState::Allocated
        } else if self.preview.contains(&id) {
            NodeState::Path
        } else {
            NodeState::Unallocated
        }
    }

    /// The colour of a passive that differs from the other build's. A passive that isn't on the
    /// other tree at all (a cluster jewel's) has none (see docs/upstream-quirks.md, Q107).
    fn difference(&self, n: &TreeNode) -> Option<Color32> {
        let other = self.other?;
        match (self.spec.alloc.contains(&n.id), other.has(n.id)) {
            (false, true) => Some(ADDED),
            (true, false) if other.graph.nodes.contains_key(&n.id) => Some(REMOVED),
            (true, true) => other
                .changed(n.id, n.kind, self.spec, self.passives, self.jewels)
                .then_some(CHANGED),
            _ => None,
        }
    }

    /// How a connection is drawn: its colour, and whether it's wide. Gold between allocated
    /// passives, dim when either end is unallocated, blue on the hover preview path; green between
    /// two passives an abyss jewel changed, and PoB's colours for what a Putrid Seed grows. Next to
    /// another build's tree, green for what only that one has and red for what it lacks.
    fn connection(&self, a: &TreeNode, b: &TreeNode) -> (Color32, bool) {
        let ends = (self.state(a.id), self.state(b.id));
        let own = ends == (NodeState::Allocated, NodeState::Allocated);
        if let Some(other) = self.other {
            let theirs = other.has(a.id) && other.has(b.id);
            let known = |n: &TreeNode| other.graph.nodes.contains_key(&n.id);
            if theirs && !own {
                return (ADDED, true);
            }
            if own && !theirs && known(a) && known(b) {
                return (REMOVED, true);
            }
        }
        let abyss = |id: u32| self.passives.get(&id).is_some_and(|p| p.abyss);
        let (bright, dim) = if abyss(a.id) && abyss(b.id) {
            (Color32::from_rgb(0x84, 0xb8, 0x20), Color32::from_rgb(0x38, 0x42, 0x1c))
        } else if a.is_grown || b.is_grown {
            (Color32::from_rgb(0xd8, 0xa0, 0x20), Color32::from_rgb(0x58, 0x50, 0x18))
        } else {
            (Color32::from_rgb(0xd8, 0xb8, 0x6a), Color32::from_rgb(0x5c, 0x50, 0x3c))
        };
        match ends {
            _ if own => (bright, true),
            (NodeState::Unallocated, _) | (_, NodeState::Unallocated) => (dim, false),
            _ => (Color32::from_rgb(0x80, 0xc0, 0xff), true),
        }
    }

    /// Draws the passives that only the other build's tree has, such as those of its cluster jewels,
    /// with their connections.
    fn draw_missing(&self, painter: &egui::Painter, view: &View, layout: &TreeLayout) {
        let Some(other) = self.other else { return };
        let missing = |n: &TreeNode| !self.layout.index.contains_key(&n.id);
        draw_connectors(painter, view, layout, &|a, b| {
            let new = missing(a) || missing(b);
            (new && other.has(a.id) && other.has(b.id)).then_some((ADDED, true))
        });
        for n in layout.nodes.iter().filter(|n| n.in_spec && missing(n) && other.has(n.id)) {
            if matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart) {
                continue;
            }
            let look = NodeLook {
                state: NodeState::Allocated,
                passive: other.passives.get(&n.id),
                legion_art: self.legion_art,
                tint: Some(ADDED),
                frame_tint: ADDED,
                jewel: other.jewels.get(&n.id),
                hovered: false,
            };
            draw_node(painter, view, n, self.art, look);
            if let Some(jewel) = look.jewel {
                draw_jewel(painter, view, self.pictures, n, jewel, look.frame_tint);
            }
        }
    }

    /// Paints back to front: group backgrounds, connectors, nodes with a yellow circle around
    /// those that `matches` picks, then the jewels' rings.
    fn draw(&self, painter: &egui::Painter, view: &View, matches: &dyn Fn(&TreeNode) -> bool) {
        let Scene { layout, graph, .. } = *self;
        painter.rect_filled(view.rect, 0.0, Color32::from_rgb(0x0b, 0x0a, 0x09));
        let ascendancy = self.spec.ascendancy_id(graph).map(String::as_str);
        draw_groups(painter, view, layout, self.art, ascendancy);
        // The pictures behind tattoos go under everything but the group backgrounds.
        for (id, passive) in self.passives {
            let effect = passive.look.as_ref().and_then(|l| l.effect.as_ref());
            let sprite = effect.and_then(|name| self.art?.sprite("tattooActiveEffect", name));
            let node = layout.node(*id).filter(|n| n.kind != NodeKind::Mastery);
            if let (Some(s), Some(n)) = (sprite, node) {
                view.draw_sprite(painter, s, n.x, n.y, Color32::WHITE);
            }
        }
        // So does the one behind an allocated mastery; a runegraft brings its own.
        for id in &self.spec.alloc {
            let Some(n) = layout.node(*id).filter(|n| n.kind == NodeKind::Mastery) else {
                continue;
            };
            let own = self.passives.get(id).and_then(|p| p.look.as_ref()?.effect.as_ref());
            let find = |name: &String| self.art?.sprite("masteryActiveEffect", name);
            let sprite =
                own.and_then(find).or_else(|| n.active_effect_image.as_ref().and_then(find));
            if let Some(s) = sprite {
                view.draw_sprite(painter, s, n.x, n.y, Color32::WHITE);
            }
        }
        draw_connectors(painter, view, layout, &|a, b| Some(self.connection(a, b)));
        // With the pointer on a socket, the other passives take the colour of the radius they're in.
        let socket = self.hovered.filter(|n| n.kind == NodeKind::JewelSocket);
        for n in &layout.nodes {
            let p = view.to_screen(n.x, n.y);
            let r = hit_radius(n.kind) * view.zoom;
            // Hidden nodes (proxies, cluster jewel sub-sockets) aren't drawn, as in PoB.
            if !n.in_spec || !view.visible(p, r) {
                continue;
            }
            let difference = self.difference(n);
            // What only the other build has looks allocated too, in green.
            let added = difference == Some(ADDED);
            let state = if added { NodeState::Allocated } else { self.state(n.id) };
            let start = matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart);
            // With the heat map, unallocated nodes (but starts) take their power's colour.
            let heat = self.heat.filter(|_| state != NodeState::Allocated && !start);
            let frame_tint = socket
                .filter(|s| s.id != n.id && !start)
                .and_then(|s| radius_tint(graph, self.radii, s.id, self.jewels.get(&s.id), n.id));
            let look = NodeLook {
                state,
                passive: self.passives.get(&n.id),
                legion_art: self.legion_art,
                tint: difference.or_else(|| heat.and_then(|h| h.colour(n.id))),
                frame_tint: difference.or(frame_tint).unwrap_or(Color32::WHITE),
                jewel: match self.other.filter(|_| added) {
                    Some(other) => other.jewels.get(&n.id),
                    None => self.jewels.get(&n.id).filter(|_| state == NodeState::Allocated),
                },
                hovered: self.hovered.is_some_and(|h| h.id == n.id),
            };
            draw_node(painter, view, n, self.art, look);
            if let Some(jewel) = look.jewel {
                draw_jewel(painter, view, self.pictures, n, jewel, look.frame_tint);
            }
            if matches(n) {
                let yellow = Color32::from_rgb(0xff, 0xd8, 0x40);
                painter.circle_stroke(p, r + 4.0, Stroke::new(3.0, yellow));
            }
            if self.hovered.is_some_and(|h| h.id == n.id) {
                painter.circle_stroke(p, r + 2.0, Stroke::new(2.0, Color32::WHITE));
            }
        }
        if let Some(s) = socket {
            let jewel = self.jewels.get(&s.id);
            draw_sizes(painter, view, self.pictures, self.radii, s, jewel);
        }
        for (id, jewel) in self.jewels {
            if self.spec.alloc.contains(id)
                && let Some(n) = layout.node(*id)
            {
                draw_ring(painter, view, self.pictures, layout, graph, n, jewel);
            }
        }
    }
}

/// How a node is drawn: its allocation, the colours of its icon (the heat map's) and of its frame,
/// and the jewel in it if it's an allocated socket.
#[derive(Clone, Copy)]
struct NodeLook<'a> {
    state: NodeState,
    /// What the passive has become, if a tattoo or a timeless jewel changed it.
    passive: Option<&'a Passive>,
    legion_art: Option<&'a TreeArt>,
    tint: Option<Color32>,
    frame_tint: Color32,
    jewel: Option<&'a SocketJewel>,
    hovered: bool,
}

/// A snapshot of the pan and zoom for one frame, used to convert tree positions to screen.
pub struct View {
    pub rect: Rect,
    center: Vec2,
    pub zoom: f32,
}

impl View {
    pub fn to_screen(&self, x: f64, y: f64) -> Pos2 {
        self.rect.center() + (vec2(x as f32, y as f32) - self.center) * self.zoom
    }

    /// Whether a circle at `p` might show on screen; used to skip drawing what's off-screen.
    fn visible(&self, p: Pos2, radius: f32) -> bool {
        self.rect.expand(radius).contains(p)
    }

    /// Draws a sprite centred on a tree position, sized as PoB sizes it (see `ART_SCALE`).
    pub fn draw_sprite(&self, painter: &egui::Painter, s: Sprite, x: f64, y: f64, tint: Color32) {
        let half = vec2(s.width, s.height) * ART_SCALE * self.zoom;
        let c = self.to_screen(x, y);
        if self.visible(c, half.max_elem()) {
            painter.image(s.texture, Rect::from_center_size(c, half * 2.0), s.uv, tint);
        }
    }

    /// Draws a PoB "half image" (used for the largest group background).
    ///
    /// The sprite is the top half; the bottom half is the same image flipped vertically, done
    /// by swapping the top and bottom texture coordinates.
    fn draw_half_sprite(&self, painter: &egui::Painter, s: Sprite, x: f64, y: f64) {
        let half = vec2(s.width, s.height) * ART_SCALE * self.zoom;
        let c = self.to_screen(x, y);
        if !self.visible(c, half.x.max(half.y * 2.0)) {
            return;
        }
        let top =
            Rect::from_min_size(c - vec2(half.x, half.y * 2.0), vec2(half.x * 2.0, half.y * 2.0));
        let bottom = Rect::from_min_size(c - vec2(half.x, 0.0), vec2(half.x * 2.0, half.y * 2.0));
        painter.image(s.texture, top, s.uv, Color32::WHITE);
        let flipped =
            Rect::from_min_max(pos2(s.uv.min.x, s.uv.max.y), pos2(s.uv.max.x, s.uv.min.y));
        painter.image(s.texture, bottom, flipped, Color32::WHITE);
    }
}

/// The end of an allocated socket's tooltip: the distance PoB shows, and what a click does.
fn socket_notes(distance: u32) -> String {
    let mut text = String::new();
    if distance > 0 {
        text.push_str(&format!("\n^7Distance to start: {distance}\n"));
    }
    text.push_str("\n^x80A080Tip: Right click this socket to go to the items page and choose the jewel for this socket.");
    text.push_str("\n^x80A080Tip: Hold Shift or Ctrl to hide this tooltip.");
    text
}

/// Draws a node tooltip of plain lines with PoB colour codes.
fn show_node_tooltip(ctx: &egui::Context, view: &View, n: &TreeNode, text: &str) {
    let job = crate::text::job(text, 14.0);
    let galley = ctx.fonts_mut(|f| f.layout_job(job.clone()));
    let size = galley.size().min(vec2(420.0, f32::INFINITY)) + vec2(20.0, 16.0);
    show_beside(ctx, view, n, Some(size), |ui| {
        ui.set_max_width(420.0);
        ui.label(job);
    });
}

/// Draws a tooltip right away, beside a node and kept inside the tree view.
///
/// PoB draws the hovered node's tooltip every frame: no delay, and it stays up while the mouse
/// moves. egui's built-in tooltips wait for the pointer to rest, so we draw our own in a
/// floating `Area`. Without a `size`, the one it had in the last frame is used.
fn show_beside(
    ctx: &egui::Context,
    view: &View,
    n: &TreeNode,
    size: Option<Vec2>,
    contents: impl FnOnce(&mut egui::Ui),
) {
    // Its own id per node, so that another node's size isn't taken for this one's.
    let id = egui::Id::unique(("tree_node_tooltip", n.id));
    let size = size.or_else(|| ctx.memory(|m| m.area_rect(id)).map(|r| r.size()));
    let size = size.unwrap_or(vec2(440.0, 300.0));
    let node = view.to_screen(n.x, n.y);
    let r = hit_radius(n.kind) * view.zoom + 8.0;
    // To the right of the node; flip to the left if it would leave the view; keep inside
    // vertically.
    let mut pos = pos2(node.x + r, node.y - size.y / 2.0);
    if pos.x + size.x > view.rect.right() {
        pos.x = node.x - r - size.x;
    }
    pos.x = pos.x.max(view.rect.left());
    pos.y = pos.y.clamp(view.rect.top(), (view.rect.bottom() - size.y).max(view.rect.top()));
    egui::Area::new(id).order(egui::Order::Tooltip).fixed_pos(pos).interactable(false).show(
        ctx,
        |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, contents);
        },
    );
}

/// Converts a screen position to a tree position (the inverse of `View::to_screen`).
fn to_tree(screen: Pos2, rect: Rect, center: Vec2, zoom: f32) -> Vec2 {
    (screen - rect.center()) / zoom + center
}

/// Draws group backgrounds and ascendancy emblems, as PoB does.
///
/// A *group* is a cluster of nodes on circles (*orbits*) around one centre. The background
/// size depends on the largest orbit used. The chosen ascendancy's emblem is drawn bright,
/// the others faded.
fn draw_groups(
    painter: &egui::Painter,
    view: &View,
    layout: &TreeLayout,
    art: Option<&TreeArt>,
    selected_ascendancy: Option<&str>,
) {
    let Some(art) = art else { return };
    for g in layout.groups.values() {
        if g.is_proxy {
            continue;
        }
        if let Some(asc) = &g.ascendancy {
            if g.is_ascendancy_start {
                if let Some(s) = art.sprite_any("ascendancy", &format!("Classes{asc}")) {
                    let selected = selected_ascendancy == Some(asc.as_str());
                    let tint =
                        if selected { Color32::WHITE } else { Color32::from_white_alpha(128) };
                    view.draw_sprite(painter, s, g.x, g.y, tint);
                }
            }
            continue;
        }
        // Cluster jewels have pictures of their own.
        let pictures = if g.is_cluster {
            ["GroupBackgroundSmallAlt", "GroupBackgroundMediumAlt", "GroupBackgroundLargeHalfAlt"]
        } else {
            ["PSGroupBackground1", "PSGroupBackground2", "PSGroupBackground3"]
        };
        let Some(size) = [3, 2, 1].into_iter().find(|orbit| g.orbits.contains(orbit)) else {
            continue;
        };
        let Some(s) = art.sprite("groupBackground", pictures[size as usize - 1]) else { continue };
        if size == 3 {
            view.draw_half_sprite(painter, s, g.x, g.y);
        } else {
            view.draw_sprite(painter, s, g.x, g.y, Color32::WHITE);
        }
    }
}

/// The colour of a connection between two nodes and whether it's wide; `None` leaves it out.
type ConnectionLook<'a> = dyn Fn(&TreeNode, &TreeNode) -> Option<(Color32, bool)> + 'a;

/// Draws the connections between nodes: straight lines, or arcs along an orbit, as in PoB.
///
/// `look` gives a connection's colour and whether it's wide, or `None` to leave it out. It is a
/// trait object (`&dyn Fn`), so any closure that takes two nodes can be passed in.
fn draw_connectors(
    painter: &egui::Painter,
    view: &View,
    layout: &TreeLayout,
    look: &ConnectionLook,
) {
    let width = (14.0 * view.zoom).max(1.0);
    for &(a, b) in &layout.edges {
        let (na, nb) = (&layout.nodes[a], &layout.nodes[b]);
        let Some((colour, wide)) = look(na, nb) else { continue };
        let stroke = Stroke::new(if wide { width * 1.3 } else { width }, colour);
        let (pa, pb) = (view.to_screen(na.x, na.y), view.to_screen(nb.x, nb.y));
        match layout.connector(a, b) {
            ConnectorShape::Line => {
                if view.visible(pa, 50.0) || view.visible(pb, 50.0) {
                    painter.line_segment([pa, pb], stroke);
                }
            }
            ConnectorShape::Arc { cx, cy, radius, start, sweep } => {
                let centre = view.to_screen(cx, cy);
                let r = radius as f32 * view.zoom;
                if !view.visible(centre, r + 50.0) {
                    continue;
                }
                // Approximate the arc with line segments, more for bigger arcs on screen.
                let steps = ((sweep as f32 * r / 6.0).ceil() as usize).clamp(2, 64);
                let points: Vec<Pos2> = (0..=steps)
                    .map(|i| {
                        let ang = (start + sweep * i as f64 / steps as f64) as f32;
                        centre + vec2(ang.sin(), -ang.cos()) * r
                    })
                    .collect();
                painter.add(egui::Shape::line(points, stroke));
            }
        }
    }
}

/// Draws a node: its icon, then its frame on top, both picked by node kind and state.
///
/// Without art yet, draws a coloured dot instead.
fn draw_node(
    painter: &egui::Painter,
    view: &View,
    n: &TreeNode,
    art: Option<&TreeArt>,
    look: NodeLook<'_>,
) {
    let state = look.state;
    let Some(art) = art else {
        let p = view.to_screen(n.x, n.y);
        let color =
            if state == NodeState::Allocated { Color32::WHITE } else { fallback_color(n.kind) };
        painter.circle_filled(p, (hit_radius(n.kind) * 0.5 * view.zoom).max(1.5), color);
        return;
    };
    // A tattoo or a timeless jewel may have put another passive here, with its own picture.
    let own_look = look.passive.and_then(|p| p.look.as_ref());
    let icon = own_look.map(|l| l.icon.as_str()).or(n.icon.as_deref()).unwrap_or_default();
    // The jewels' pictures are in sheets of their own.
    let picture = |category: &str| {
        let legion = look.legion_art.filter(|_| own_look.is_some());
        legion.and_then(|a| a.sprite(category, icon)).or_else(|| art.sprite(category, icon))
    };
    let asc = n.ascendancy.is_some();
    // Bloodline nodes use the frames from their bloodline's own sheet, as in PoB.
    let asc_cat = n
        .ascendancy
        .as_deref()
        .and_then(bloodline_sprite_type)
        .filter(|c| art.has_category(c))
        .unwrap_or("ascendancy");
    let active = state == NodeState::Allocated;
    // Picks a frame name by state (allocated / on the path / unallocated), as in PoB. The
    // names are string literals, hence `&'static str`.
    let pick = |alloc: &'static str, path: &'static str, unalloc: &'static str| match state {
        NodeState::Allocated => alloc,
        NodeState::Path => path,
        NodeState::Unallocated => unalloc,
    };
    let (base, frame): (Option<Sprite>, Option<Sprite>) = match n.kind {
        NodeKind::Normal => (
            picture(if active { "normalActive" } else { "normalInactive" }),
            if asc {
                art.sprite(
                    asc_cat,
                    pick(
                        "AscendancyFrameSmallAllocated",
                        "AscendancyFrameSmallCanAllocate",
                        "AscendancyFrameSmallNormal",
                    ),
                )
            } else {
                art.sprite(
                    "frame",
                    pick("PSSkillFrameActive", "PSSkillFrameHighlighted", "PSSkillFrame"),
                )
            },
        ),
        NodeKind::Notable => (
            picture(if active { "notableActive" } else { "notableInactive" }),
            if asc {
                art.sprite(
                    asc_cat,
                    pick(
                        "AscendancyFrameLargeAllocated",
                        "AscendancyFrameLargeCanAllocate",
                        "AscendancyFrameLargeNormal",
                    ),
                )
            } else if n.is_blighted {
                art.sprite(
                    "frame",
                    pick(
                        "BlightedNotableFrameAllocated",
                        "BlightedNotableFrameCanAllocate",
                        "BlightedNotableFrameUnallocated",
                    ),
                )
            } else {
                art.sprite(
                    "frame",
                    pick(
                        "NotableFrameAllocated",
                        "NotableFrameCanAllocate",
                        "NotableFrameUnallocated",
                    ),
                )
            },
        ),
        NodeKind::Keystone => (
            picture(if active { "keystoneActive" } else { "keystoneInactive" }),
            art.sprite(
                "frame",
                pick(
                    "KeystoneFrameAllocated",
                    "KeystoneFrameCanAllocate",
                    "KeystoneFrameUnallocated",
                ),
            ),
        ),
        NodeKind::Mastery => match &n.inactive_icon {
            Some(inactive) => {
                let (category, icon) = if active {
                    ("masteryActiveSelected", n.active_icon.as_ref().unwrap_or(inactive))
                } else if look.hovered {
                    ("masteryConnected", inactive)
                } else {
                    ("masteryInactive", inactive)
                };
                let own = own_look.and_then(|l| art.sprite(category, &l.icon));
                (own.or_else(|| art.sprite(category, icon)), None)
            }
            // The picture in the middle of a cluster jewel's ring; it can't be allocated.
            None => (art.sprite("mastery", icon), None),
        },
        // The frame is a socket's base picture, so the radius colours don't change it.
        NodeKind::JewelSocket => (
            art.sprite(
                "frame",
                if outer_frame(n, look.jewel) {
                    pick(
                        "JewelSocketAltActive",
                        "JewelSocketAltCanAllocate",
                        "JewelSocketAltNormal",
                    )
                } else {
                    pick("JewelFrameAllocated", "JewelFrameCanAllocate", "JewelFrameUnallocated")
                },
            ),
            None,
        ),
        NodeKind::ClassStart => (art.sprite("startNode", "PSStartNodeBackgroundInactive"), None),
        NodeKind::AscendancyStart => (None, art.sprite(asc_cat, "AscendancyMiddle")),
    };
    // The abyss jewels have their own frames for notables and keystones.
    let abyss = look.passive.is_some_and(|p| p.abyss);
    let abyss_frame = match n.kind {
        NodeKind::Notable | NodeKind::Keystone if abyss && asc => Some(pick(
            "AbyssAscendancyFrameAllocated",
            "AbyssAscendancyFrameCanAllocate",
            "AbyssAscendancyFrameUnallocated",
        )),
        NodeKind::Notable if abyss => Some(pick(
            "AbyssNotableFrameAllocated",
            "AbyssNotableFrameCanAllocate",
            "AbyssNotableFrameUnallocated",
        )),
        NodeKind::Keystone if abyss => Some(pick(
            "AbyssKeystoneFrameAllocated",
            "AbyssKeystoneFrameCanAllocate",
            "AbyssKeystoneFrameUnallocated",
        )),
        _ => None,
    };
    // So do the notables a Putrid Seed grows.
    let grown_frame = (n.is_grown && n.kind == NodeKind::Notable).then(|| {
        pick(
            "BlightNotableFrameAllocated",
            "BlightNotableFrameCanAllocate",
            "BlightNotableFrameUnallocated",
        )
    });
    let abyss_frame = abyss_frame.or(grown_frame);
    let frame = abyss_frame.and_then(|name| look.legion_art?.sprite("frame", name)).or(frame);
    // PoB sets the heat map colour as the draw colour of the node's base art.
    let tint = look.tint.unwrap_or(Color32::WHITE);
    if let Some(s) = base {
        view.draw_sprite(painter, s, n.x, n.y, tint);
    }
    if let Some(s) = frame {
        view.draw_sprite(painter, s, n.x, n.y, look.frame_tint);
    }
    if base.is_none() && frame.is_none() {
        let p = view.to_screen(n.x, n.y);
        painter.circle_filled(
            p,
            (hit_radius(n.kind) * 0.5 * view.zoom).max(1.5),
            fallback_color(n.kind),
        );
    }
    // These kinds have no "allocated" art, so a gold ring marks them as allocated.
    if active && matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart) {
        let p = view.to_screen(n.x, n.y);
        painter.circle_stroke(
            p,
            hit_radius(n.kind) * 0.6 * view.zoom,
            Stroke::new(2.0, Color32::from_rgb(0xd8, 0xb8, 0x6a)),
        );
    }
}

/// Hover radius in tree units: the node frame's art width times 1.33, as PoB computes it.
fn hit_radius(kind: NodeKind) -> f32 {
    let art_width = match kind {
        NodeKind::Normal | NodeKind::AscendancyStart => 40.0,
        NodeKind::Notable | NodeKind::JewelSocket => 58.0,
        NodeKind::Keystone => 84.0,
        NodeKind::Mastery => 65.0,
        NodeKind::ClassStart => 84.0,
    };
    art_width * ART_SCALE
}

/// Dot colour per node kind, used while the art is still loading.
fn fallback_color(kind: NodeKind) -> Color32 {
    match kind {
        NodeKind::Normal => Color32::from_rgb(0x9a, 0x8f, 0x7a),
        NodeKind::Notable => Color32::from_rgb(0xd4, 0xb0, 0x5a),
        NodeKind::Keystone => Color32::from_rgb(0xe8, 0x6a, 0x3a),
        NodeKind::Mastery => Color32::from_rgb(0x5a, 0x8f, 0x6a),
        NodeKind::JewelSocket => Color32::from_rgb(0x5a, 0x9f, 0xd8),
        NodeKind::ClassStart => Color32::from_rgb(0x60, 0x60, 0x60),
        NodeKind::AscendancyStart => Color32::from_rgb(0xb0, 0x7a, 0xd8),
    }
}

/// Index of the node under a tree position, or `None`.
///
/// Like PoB, a node is hit when the distance is within its hover radius; if several are, the
/// closest wins.
fn node_at(layout: &TreeLayout, x: f64, y: f64) -> Option<usize> {
    layout
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.in_spec)
        // A mastery without effects, as in a cluster jewel's ring, is only a picture.
        .filter(|(_, n)| n.kind != NodeKind::Mastery || n.inactive_icon.is_some())
        .map(|(i, n)| (i, (n.x - x).powi(2) + (n.y - y).powi(2), hit_radius(n.kind) as f64))
        .filter(|(_, d2, r)| *d2 <= r * r)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _, _)| i)
}

/// Tooltip text with PoB colour codes; `passive` is what the node has become, if it changed.
fn tooltip(node: &TreeNode, passive: Option<&Passive>) -> String {
    let name = passive.map_or(&node.name, |p| &p.name);
    let mut s = format!("^xFFD27F{name}");
    // For the tree's own passives the lines are parsed here, which takes no time for a few.
    let stats = match passive {
        Some(p) => p.stats.tooltip_lines(),
        None => pob_tree::stats::process_stats(node.id, &node.stats, None).tooltip_lines(),
    };
    let look = passive.and_then(|p| p.look.as_ref());
    let reminder = look.map_or(&node.reminder_text, |l| &l.reminder_text);
    for line in stats {
        s.push_str(&format!("\n{line}"));
    }
    for line in reminder {
        s.push_str(&format!("\n^xA0A080{line}"));
    }
    // PoB keeps the tree's flavour text on a keystone that was replaced
    // (see docs/upstream-quirks.md, Q85).
    for line in &node.flavour_text {
        s.push_str(&format!("\n^xAF6025{line}"));
    }
    s
}

/// The sprite sheet for bloodlines whose nodes use frames from their own sheet.
///
/// The list matches PoB's `bloodlineSpriteTypes`. Other ascendancies return `None`.
fn bloodline_sprite_type(ascendancy: &str) -> Option<&'static str> {
    Some(match ascendancy {
        "Trialmaster" => "trialmasterBloodline",
        "Oshabi" => "oshabiBloodline",
        "Olroth" => "olrothBloodline",
        "Lycia" => "lyciaBloodline",
        "KingInTheMists" => "kingInTheMistsBloodline",
        "Farrul" => "farrulBloodline",
        "Delirious" => "deliriousBloodline",
        "Catarina" => "catarinaBloodline",
        "Breachlord" => "breachlordBloodline",
        "Aul" => "aulBloodline",
        "Azmeri" => "azmeriBloodline",
        _ => return None,
    })
}
