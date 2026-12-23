//! The Compare tab, laid out like Path of Building's (PoB's): the open build next to another one.
//!
//! "Import..." loads builds to compare with; the rows below it choose one of them, its sets and its
//! main skill. Under that are six pages: the stats, the passive tree, the socket groups, the items,
//! the Calcs tab's numbers and the configuration.
//!
//! [`CompareTab`] holds the loaded builds and what the tab remembers. The app (`app/compared.rs`)
//! calculates both builds on another thread and leaves the result in [`CompareTab::result`]; the
//! pages (`compare_tab/pages.rs`) draw it. `ui` returns an [`Action`] for what needs the whole app.

mod pages;
mod report;

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Rect, pos2, vec2};
use pob_build::model::{ConfigValue, LoadContext};
use pob_build::sets::{SetChange, SetKind};
use pob_build::{BuildData, BuildFile};
use pob_calc::build_compare::Comparison;
use pob_calc::config_view::ConfigEntry;
use pob_data::GameData;

use super::item_enchant::window;
use super::skills::main_skill_choice;
use super::tree::{OpenTree, OtherTree, Passives, Place, TreeAction, TreeView};
use crate::compare::Comparisons;
use crate::ui::{style, widgets as w};

/// The height of the controls above the pages.
const CONTROLS: f32 = 126.0;
/// The Tree page's rows of controls above and below the tree.
const TREE_HEADER: f32 = 74.0;
const TREE_FOOTER: f32 = 30.0;
/// PoB's colours for the names of the open build and of the other one.
const OPEN: &str = "^x33FF77";
const OTHER: &str = "^xFF9922";
/// PoB's 18 px text in our font (see `style::TEXT_SIZE`).
const NAME_SIZE: f32 = 14.5;

/// What the user asked for this frame; the app performs it.
pub enum Action {
    /// Load a build to compare with from a code, a link or a file's path.
    Import { text: String, name: String },
    /// Import the open build's character again.
    Reimport,
    /// Choose another of the open build's trees or sets.
    Select(SetKind, usize),
    /// Add the other build's tree to the open build's, and show it with `and_use`.
    CopyTree { and_use: bool },
    /// Add an item to the open build, and put it in `slot` if there is one.
    CopyItem { text: String, slot: Option<String> },
    /// Search for an item like this one on the trade site; it is in `slot`.
    BuyItem { text: String, slot: String },
    /// Show a jewel socket's slot on the Items tab.
    OpenSocket(u32),
}

/// A build to compare with.
pub struct ComparedBuild {
    /// The name shown for it.
    pub label: String,
    pub file: BuildFile,
    /// Its active sets, and what is edited here.
    pub data: BuildData,
}

/// What calculating both builds gives.
#[derive(Default)]
pub struct Outcome {
    pub comparison: Comparison,
    /// The grey values of empty number boxes on the Config page, for both builds.
    pub placeholders: [BTreeMap<String, ConfigValue>; 2],
    /// What tattoos and timeless jewels made of the other build's passives.
    pub passives: Passives,
    /// Why there is no comparison.
    pub failed: Option<String>,
}

/// The open build, as the tab shows and changes it.
pub struct OpenBuild<'a> {
    pub name: &'a str,
    pub data: &'a GameData,
    pub config: &'a mut BTreeMap<String, ConfigValue>,
    pub entries: &'a [ConfigEntry],
    /// The titles of its trees, item sets and config sets, and which one is active.
    pub trees: Vec<(String, bool)>,
    pub item_sets: Vec<(String, bool)>,
    pub config_sets: Vec<(String, bool)>,
    pub tree: Option<(&'a mut TreeView, OpenTree<'a>)>,
    /// The character "Re-import Current" would import.
    pub character: Option<String>,
    /// How its import goes.
    pub import_status: String,
    pub compare: &'a mut Comparisons,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Summary,
    Tree,
    Skills,
    Items,
    Calcs,
    Config,
}

const PAGES: [(Page, &str); 6] = [
    (Page::Summary, "Summary"),
    (Page::Tree, "Tree"),
    (Page::Skills, "Skills"),
    (Page::Items, "Items"),
    (Page::Calcs, "Calcs"),
    (Page::Config, "Config"),
];

/// The "Import Comparison Build" popup while it's open.
#[derive(Default)]
struct ImportPopup {
    text: String,
    name: String,
    /// The text box has the keyboard already.
    focused: bool,
}

/// The tab's state between frames.
#[derive(Default)]
pub struct CompareTab {
    builds: Vec<ComparedBuild>,
    /// The place in `builds` of the one that is shown.
    active: usize,
    page: Page,
    popup: Option<ImportPopup>,
    /// How the last import went: (text, is it an error). The popup shows it.
    pub message: Option<(String, bool)>,
    pub result: Option<Outcome>,
    /// The other build's tree, and the build file it was read from.
    pub tree: Option<(String, OtherTree)>,
    /// Where the other tree's own view is, and what is searched there.
    place: Place,
    search: String,
    side_by_side: bool,
    /// "Re-import Current" was used, so its status is shown.
    reimported: bool,
    /// The Items page shows whole items.
    expanded: bool,
    /// The Calcs page also shows what is the same.
    show_same: bool,
    config_search: String,
    show_all_options: bool,
    /// The report below the stats.
    report: report::PowerReport,
}

/// PoB's short form of a build's name: what comes after the first " - ".
pub fn short_name(name: &str) -> &str {
    name.split_once(" - ").map_or(name, |(_, rest)| rest)
}

impl CompareTab {
    /// Adds a build to compare with and shows it.
    pub fn add(&mut self, label: String, file: BuildFile, mut data: BuildData) {
        // The open tab is in the file too, but changes nothing here.
        data.view_mode = "TREE".into();
        self.builds.push(ComparedBuild { label, file, data });
        self.active = self.builds.len() - 1;
        self.popup = None;
        self.message = None;
        self.place = None;
    }

    /// Works on the power report while its page is open. `files` are the compared builds.
    pub fn refresh_report(
        &mut self,
        ctx: &'static LoadContext<'static>,
        files: &(String, String),
        egui_ctx: &egui::Context,
    ) {
        if self.page == Page::Summary {
            self.report.refresh(ctx, files, egui_ctx);
        }
    }

    /// The power report below the stats.
    pub fn report(&mut self) -> &mut report::PowerReport {
        &mut self.report
    }

    /// The build that is compared with, if one is loaded.
    pub fn build(&mut self) -> Option<&mut ComparedBuild> {
        self.builds.get_mut(self.active)
    }

    /// Draws the tab; returns what the app has to do, if anything.
    pub fn ui(&mut self, ui: &mut egui::Ui, mut open: OpenBuild<'_>) -> Option<Action> {
        let area = ui.max_rect();
        let page = Rect::from_min_max(area.min + vec2(0.0, CONTROLS), area.max);
        // The page first: the tree would otherwise be drawn over the controls.
        let mut action = None;
        if self.builds.is_empty() {
            let text = |y: f32, text: &str, size: f32| {
                let x = page.center().x - w::coded_text_width(ui, text, size) / 2.0;
                w::label(ui, pos2(x, page.top() + y), text, size);
            };
            text(40.0, "^7No comparison build loaded.", 16.0);
            let how =
                format!("^7Click {OPEN}Import...^7 above to import a build to compare against.");
            text(70.0, &how, style::TEXT_SIZE);
        } else if self.page == Page::Tree {
            action = self.tree_page(ui, page, &mut open);
        } else if let Some(failed) = self.result.as_ref().and_then(|r| r.failed.clone()) {
            w::wrapped(
                ui,
                page.min + vec2(10.0, 10.0),
                page.width() - 20.0,
                &failed,
                style::NEGATIVE,
            );
        } else if self.result.is_none() {
            w::label(ui, page.min + vec2(10.0, 10.0), "^8Calculating...", style::TEXT_SIZE);
        } else {
            action = self.page(ui, page, &mut open);
        }
        let asked = self.controls(ui, area, &open);
        let imported = self.import_popup(ui.ctx());
        imported.or(asked).or(action)
    }

    fn page(&mut self, ui: &mut egui::Ui, area: Rect, open: &mut OpenBuild<'_>) -> Option<Action> {
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("compared").max_rect(area));
        child.set_clip_rect(area.intersect(ui.clip_rect()));
        let ui = &mut child;
        match self.page {
            Page::Summary => self.summary(ui, open),
            Page::Skills => self.skills(ui, open.name),
            Page::Calcs => self.calcs(ui, open.name),
            Page::Items => return self.items(ui, open),
            Page::Config => return self.config(ui, open),
            Page::Tree => {}
        }
        None
    }

    /// The rows above the pages.
    fn controls(&mut self, ui: &mut egui::Ui, area: Rect, open: &OpenBuild<'_>) -> Option<Action> {
        let mut action = None;
        let at = |x: f32, y: f32, width: f32| {
            Rect::from_min_size(area.min + vec2(x, y), vec2(width, 20.0))
        };
        let text = |ui: &egui::Ui, x: f32, y: f32, text: &str| {
            w::label(ui, area.min + vec2(x, y + 2.0), text, style::TEXT_SIZE);
            x + w::coded_text_width(ui, text, style::TEXT_SIZE) + 4.0
        };
        let loaded = !self.builds.is_empty();

        let mut x = text(ui, 8.0, 6.0, "^7Compare with:");
        let labels: Vec<&str> = self.builds.iter().map(|b| b.label.as_str()).collect();
        let chosen = Some(self.active);
        let picked = w::dropdown(ui, at(x, 6.0, 250.0), "cmp_build", &labels, chosen, loaded);
        x += 254.0;
        if w::button(ui, at(x, 6.0, 80.0), "Import...", true, false).clicked() {
            self.popup = Some(ImportPopup::default());
            self.message = None;
        }
        x += 84.0;
        let known = open.character.is_some();
        let button = w::button(ui, at(x, 6.0, 140.0), "Re-import Current", known, false);
        if button.clicked() {
            self.reimported = true;
            action = Some(Action::Reimport);
        }
        match &open.character {
            Some(name) => button.on_hover_text(format!(
                "Re-import character from the game server:\n{name}\nRefreshes passive tree, jewels, items, and skills."
            )),
            None => button.on_disabled_hover_text(
                "No character selected.\nGo to Import/Export Build tab and select a character first.",
            ),
        };
        x += 144.0;
        if w::button(ui, at(x, 6.0, 70.0), "Remove", loaded, false).clicked() {
            self.builds.remove(self.active);
            self.active = self.active.min(self.builds.len().saturating_sub(1));
            self.place = None;
        }
        if self.reimported {
            w::label(ui, area.min + vec2(x + 80.0, 8.0), &open.import_status, style::TEXT_SIZE);
        }
        if let Some(i) = picked {
            self.active = i;
            self.place = None;
        }

        // The other build's sets and main skill.
        if let Some(build) = self.builds.get_mut(self.active) {
            let rows = [
                (SetKind::Tree, "Tree set:"),
                (SetKind::Skills, "Skill set:"),
                (SetKind::Items, "Item set:"),
                (SetKind::Config, "Config set:"),
            ];
            let mut x = 8.0;
            for (kind, label) in rows {
                x = text(ui, x, 38.0, &format!("^7{label}"));
                build.set_choice(ui, at(x, 38.0, 150.0), "cmp_top", kind, open.data);
                x += 158.0;
            }
            let x = text(ui, 8.0, 64.0, "^7Skill:");
            let mut main = build.data.main_socket_group.saturating_sub(1);
            let rects = [at(x, 64.0, 200.0), at(x + 204.0, 64.0, 225.0)];
            main_skill_choice(ui, "cmp_main", rects, open.data, &mut build.data.skills, &mut main);
            build.data.main_socket_group = main + 1;
            for y in [32.0, 88.0, 122.0] {
                let line =
                    Rect::from_min_size(area.min + vec2(4.0, y), vec2(area.width() - 8.0, 2.0));
                ui.painter().rect_filled(line, 0.0, style::grey(0.25));
            }
        }
        for (i, (page, label)) in PAGES.into_iter().enumerate() {
            let rect = at(4.0 + i as f32 * 76.0, 96.0, 72.0);
            if w::button(ui, rect, label, true, self.page == page).clicked() {
                self.page = page;
            }
        }
        action
    }

    /// The popup that takes a build to compare with.
    fn import_popup(&mut self, ctx: &egui::Context) -> Option<Action> {
        let popup = self.popup.as_mut()?;
        let (mut import, mut cancel) = (false, false);
        window(ctx, "Import Comparison Build", vec2(450.0, 140.0), |ui, area| {
            let at = |x: f32, y: f32, width: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, 20.0))
            };
            // Read before the text boxes, which take the keys.
            let (enter, escape) =
                ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
            cancel |= escape;
            let label = "^7Paste a build code or URL to import as comparison:";
            w::label(ui, area.min, label, style::TEXT_SIZE);
            let hint = "build code, pobb.in / poe.ninja link, or the path of a build file";
            let input = w::edit(ui, at(0.0, 22.0, 450.0), "cmp_code", "", &mut popup.text, hint);
            if !std::mem::replace(&mut popup.focused, true) {
                input.request_focus();
            }
            let name = &mut popup.name;
            w::edit(ui, at(0.0, 50.0, 450.0), "cmp_name", "Name (optional)", name, "");
            if let Some((message, is_error)) = &self.message {
                let colour = if *is_error { style::NEGATIVE } else { Color32::WHITE };
                w::wrapped(ui, area.min + vec2(0.0, 76.0), 450.0, message, colour);
            }
            let some = !popup.text.trim().is_empty();
            import = w::button(ui, at(141.0, 118.0, 80.0), "Import", some, false).clicked()
                || (enter && some);
            cancel |= w::button(ui, at(229.0, 118.0, 80.0), "Cancel", true, false).clicked();
        });
        if import {
            let (text, name) = (popup.text.trim().to_string(), popup.name.trim().to_string());
            return Some(Action::Import { text, name });
        }
        if cancel {
            self.popup = None;
        }
        None
    }

    /// The Tree page: the open build's tree with the differences in colour, or both trees next to
    /// each other. Clicks change the open build's tree, as on the Tree tab.
    fn tree_page(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        open: &mut OpenBuild<'_>,
    ) -> Option<Action> {
        let mut action = None;
        let trees = Rect::from_min_max(
            area.min + vec2(0.0, TREE_HEADER),
            pos2(area.right(), area.bottom() - TREE_FOOTER),
        );
        let middle = area.center().x.floor();
        let left = Rect::from_min_max(trees.min, pos2(middle - 2.0, trees.bottom()));
        let right = Rect::from_min_max(pos2(middle + 2.0, trees.top()), trees.max);
        let other = self.tree.as_ref().map(|(_, tree)| tree);
        if let Some((view, tree)) = open.tree.take() {
            let (rect, shown) = if self.side_by_side { (left, None) } else { (trees, other) };
            if let Some(TreeAction::OpenSocket(node)) =
                view.compared(ui, rect, tree, open.compare, shown)
            {
                action = Some(Action::OpenSocket(node));
            }
            if let Some(other) = other.filter(|_| self.side_by_side) {
                view.other_area(ui, right, other, &mut self.place, &self.search);
                let line = Rect::from_min_max(pos2(left.right(), trees.top()), right.left_bottom());
                ui.painter().rect_filled(line, 0.0, style::grey(0.5));
            }
            // The rows above and below, over what the tree draws there.
            let header = Rect::from_min_max(area.min, pos2(area.right(), trees.top()));
            let footer = Rect::from_min_max(pos2(area.left(), trees.bottom()), area.max);
            for (bar, line) in [(header, header.bottom() - 2.0), (footer, footer.top())] {
                ui.painter().rect_filled(bar, 0.0, style::grey(0.05));
                let line = Rect::from_min_size(pos2(bar.left(), line), vec2(bar.width(), 2.0));
                ui.painter().rect_filled(line, 0.0, style::RULE);
            }
            let search = |from: f32, to: f32| {
                let top = footer.top() + 6.0;
                Rect::from_min_max(pos2(from + 4.0, top), pos2(to - 4.0, top + 20.0))
            };
            if self.side_by_side {
                view.search_box(ui, search(left.left(), left.right()));
                let rect = search(right.left(), right.right());
                w::edit(ui, rect, "cmp_tree_search", "Search", &mut self.search, "");
            } else {
                view.search_box(ui, search(area.left(), area.right()));
            }
        }
        let row = |x: f32, y: f32, width: f32| {
            Rect::from_min_size(pos2(x, area.top() + y), vec2(width, 20.0))
        };
        let build = self.builds.get_mut(self.active)?;
        let names = [(area.left(), OPEN, open.name), (middle, OTHER, build.label.as_str())];
        for (x, colour, name) in names {
            w::label(ui, pos2(x + 4.0, area.top() + 3.0), &format!("{colour}{name}"), NAME_SIZE);
        }
        let list = row(area.left() + 4.0, 24.0, 200.0);
        if let Some(i) = choice(ui, list, "cmp_open_tree", &open.trees) {
            action = Some(Action::Select(SetKind::Tree, i));
        }
        build.set_choice(ui, row(middle + 4.0, 24.0, 200.0), "cmp_tree", SetKind::Tree, open.data);
        let copy = row(middle + 212.0, 24.0, 90.0);
        if w::button(ui, copy, "Copy tree", true, false)
            .on_hover_text("Adds this tree to your build's trees, without its jewels.")
            .clicked()
        {
            action = Some(Action::CopyTree { and_use: false });
        }
        let copy = row(middle + 306.0, 24.0, 100.0);
        if w::button(ui, copy, "Copy and use", true, false)
            .on_hover_text("Adds this tree to your build's trees, without its jewels, and uses it.")
            .clicked()
        {
            action = Some(Action::CopyTree { and_use: true });
        }
        let mut overlay = !self.side_by_side;
        w::checkbox(ui, row(area.left() + 155.0, 48.0, 20.0), "Overlay comparison", &mut overlay, true)
            .on_hover_text(
                "Green: only in the other build. Red: only in yours. Blue: another mastery effect or jewel.",
            );
        self.side_by_side = !overlay;
        action
    }
}

impl ComparedBuild {
    /// A drop-down with this build's trees or sets of a kind, that switches to another one.
    fn set_choice(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        salt: &str,
        kind: SetKind,
        data: &GameData,
    ) {
        let sets: Vec<(String, bool)> =
            self.file.sets(kind).into_iter().map(|set| (set.title, set.active)).collect();
        let Some(i) = choice(ui, rect, &format!("{salt}_{kind:?}"), &sets) else { return };
        self.file.to_xml(&self.data, data);
        if self.file.change_sets(kind, &SetChange::Select(i), data)
            && let Ok(read) = self.file.read(data)
        {
            self.data = BuildData { view_mode: self.data.view_mode.clone(), ..read };
        }
    }
}

/// A drop-down with trees or sets. Returns another one that was picked.
fn choice(ui: &mut egui::Ui, rect: Rect, id: &str, sets: &[(String, bool)]) -> Option<usize> {
    let titles: Vec<&str> = sets.iter().map(|(title, _)| title.as_str()).collect();
    let active = sets.iter().position(|(_, active)| *active);
    w::dropdown(ui, rect, id, &titles, active, sets.len() > 1).filter(|i| Some(*i) != active)
}

#[cfg(test)]
mod tests {
    use super::short_name;

    #[test]
    fn a_long_name_is_cut() {
        assert_eq!(short_name("League - Ranger - bow"), "Ranger - bow");
        assert_eq!(short_name("Ranger"), "Ranger");
    }
}
