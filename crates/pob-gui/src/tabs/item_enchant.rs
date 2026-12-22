//! The "Change Enchantment..." and "Anoint..." popups of the shown item, laid out like Path of
//! Building's (PoB's). What they offer and what they do to the item is in `pob_items::enchant`.

use eframe::egui::{self, Rect, UiBuilder, vec2};
use pob_data::GameData;
use pob_items::db::SEARCH_MODES;
use pob_items::enchant::{Notable, anoint_notables, search_notables, skill_names};
use pob_items::{ItemData, ParsedItem};
use pob_skills::SkillSet;

use super::item_added::PopupResult;
use crate::ui::{style, widgets as w};

/// Opens a popup window with room for `size`, and gives `contents` the place to draw in.
pub(super) fn window(
    ctx: &egui::Context,
    title: &str,
    size: egui::Vec2,
    contents: impl FnOnce(&mut egui::Ui, Rect),
) {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            contents(ui, area);
        });
}

/// The enchantment popup while it's open.
pub struct EnchantPopup {
    slot: usize,
    /// Helmets only: the skills the build uses, and all of them.
    used_skills: Vec<String>,
    all_skills: Vec<String>,
    /// Whether "All skills" can be switched: the build uses a skill with an enchantment.
    can_choose: bool,
    show_all: bool,
    skill: usize,
    source: usize,
    row: usize,
}

impl EnchantPopup {
    pub fn new(
        item: &ParsedItem,
        data: &ItemData,
        slot: usize,
        game: &GameData,
        skills: &SkillSet,
    ) -> Self {
        let gems = skills.groups.iter().flat_map(|g| &g.gems).map(|g| g.gem_id.as_str());
        let used = skill_names(game, gems);
        let choices = item.enchantments(data);
        let skills = |all| -> Vec<String> {
            let names = choices.map(|c| c.skills(&used, all)).unwrap_or_default();
            names.into_iter().map(str::to_string).collect()
        };
        let can_choose = choices.is_some_and(|c| c.has_any(&used));
        Self {
            slot,
            used_skills: skills(false),
            all_skills: skills(true),
            can_choose,
            show_all: !can_choose,
            skill: 0,
            source: 0,
            row: 0,
        }
    }

    pub fn ui(&mut self, ctx: &egui::Context, item: &ParsedItem, data: &ItemData) -> PopupResult {
        let mut result = PopupResult::Open;
        let Some(choices) = item.enchantments(data) else { return PopupResult::Cancelled };
        window(ctx, "Enchant Item", vec2(605.0, 110.0), |ui, area| {
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
            };
            let label = |ui: &egui::Ui, x: f32, y: f32, text: &str| {
                w::label(ui, area.min + vec2(x, y + 1.0), text, style::TEXT_SIZE);
            };
            if !self.all_skills.is_empty() {
                label(ui, 6.0, 5.0, "^7Skill:");
                let skills = if self.show_all { &self.all_skills } else { &self.used_skills };
                let rect = at(100.0, 5.0, 180.0, 18.0);
                let picked = w::dropdown(ui, rect, "enchant_skill", skills, Some(self.skill), true);
                if let Some(n) = picked {
                    (self.skill, self.row) = (n, 0);
                }
                let rect = at(370.0, 5.0, 18.0, 18.0);
                let switched =
                    w::checkbox(ui, rect, "All skills:", &mut self.show_all, self.can_choose)
                        .on_hover_text("Show all skills, not just those used by this build.")
                        .clicked();
                if switched {
                    (self.skill, self.row) = (0, 0);
                }
            }
            let skills = if self.show_all { &self.all_skills } else { &self.used_skills };
            let sources = choices.sources(skills.get(self.skill).map(String::as_str));
            // Another skill can have fewer sources.
            self.source = self.source.min(sources.len().saturating_sub(1));
            label(ui, 6.0, 30.0, "^7Source:");
            let names: Vec<&str> = sources.iter().map(|(name, _)| *name).collect();
            let rect = at(100.0, 30.0, 180.0, 18.0);
            if let Some(n) =
                w::dropdown(ui, rect, "enchant_source", &names, Some(self.source), true)
            {
                (self.source, self.row) = (n, 0);
            }
            label(ui, 6.0, 55.0, "^7Enchantment:");
            let rows = sources.get(self.source).map_or(&[][..], |(_, rows)| rows);
            let rect = at(100.0, 55.0, 495.0, 18.0);
            if let Some(n) = w::dropdown(ui, rect, "enchantment", rows, Some(self.row), true) {
                self.row = n;
            }
            let mut done = |enchantment: Option<&str>| {
                let mut new = item.clone();
                new.enchant(data, self.slot, enchantment);
                result = PopupResult::Done(Box::new(new));
            };
            let row = rows.get(self.row);
            if w::button(ui, at(174.0, 85.0, 80.0, 20.0), "Enchant", row.is_some(), false).clicked()
            {
                done(row.map(String::as_str));
            }
            if w::button(ui, at(262.0, 85.0, 80.0, 20.0), "Remove", true, false).clicked() {
                done(None);
            }
            if w::button(ui, at(350.0, 85.0, 80.0, 20.0), "Cancel", true, false).clicked() {
                result = PopupResult::Cancelled;
            }
        });
        result
    }
}

/// The anoint popup while it's open: a list of notables to search.
pub struct AnointPopup {
    slot: usize,
    notables: Vec<Notable>,
    search: String,
    /// In [`SEARCH_MODES`].
    mode: usize,
    /// The notables that match; searched again only when the text or the mode changes.
    found: Vec<Notable>,
    selected: Option<String>,
}

impl AnointPopup {
    pub fn new(slot: usize, game: &GameData, tree_version: &str) -> Self {
        let notables = game.trees.get(tree_version).map(anoint_notables).unwrap_or_default();
        let found = notables.clone();
        Self { slot, notables, search: String::new(), mode: 0, found, selected: None }
    }

    pub fn ui(&mut self, ctx: &egui::Context, item: &ParsedItem, data: &ItemData) -> PopupResult {
        let mut result = PopupResult::Open;
        window(ctx, "Anoint Item", vec2(380.0, 420.0), |ui, area| {
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
            };
            let rect = at(10.0, 5.0, 258.0, 18.0);
            let typed =
                w::edit(ui, rect, "anoint_search", "Search", &mut self.search, "").changed();
            let rect = at(270.0, 5.0, 100.0, 18.0);
            let mode = w::dropdown(ui, rect, "anoint_mode", &SEARCH_MODES, Some(self.mode), true);
            if typed || mode.is_some() {
                self.mode = mode.unwrap_or(self.mode);
                let found = search_notables(&self.notables, &self.search, self.mode);
                self.found = found.into_iter().cloned().collect();
            }

            let list = at(10.0, 27.0, 360.0, 360.0);
            w::frame_box(ui, list, style::BORDER, egui::Color32::BLACK);
            let mut child = ui.new_child(UiBuilder::new().max_rect(list.shrink(3.0)));
            // `show_rows` works out what to draw from the row height, so rows must be exactly that high.
            child.spacing_mut().item_spacing.y = 0.0;
            if self.found.is_empty() {
                let text = "^7No notables found that match those filters.";
                w::label(&child, list.min + vec2(6.0, 4.0), text, style::TEXT_SIZE);
            }
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                &mut child,
                20.0,
                self.found.len(),
                |ui, rows| {
                    for notable in &self.found[rows] {
                        let chosen = self.selected.as_ref() == Some(&notable.name);
                        let text = format!("^xB8DAF1{}", notable.name);
                        let text = crate::text::job(&text, style::TEXT_SIZE);
                        let size = vec2(ui.available_width(), 20.0);
                        let row = ui
                            .allocate_ui_with_layout(
                                size,
                                egui::Layout::top_down_justified(egui::Align::LEFT),
                                |ui| ui.selectable_label(chosen, text),
                            )
                            .inner;
                        if row.clicked() {
                            self.selected = Some(notable.name.clone());
                        }
                        row.on_hover_ui_at_pointer(|ui| {
                            ui.set_max_width(440.0);
                            ui.label(crate::text::job(&format!("^7{}", notable.name), 16.0));
                            for line in &notable.lines {
                                let line = format!("^x8888FF{line}");
                                ui.label(crate::text::job(&line, style::TEXT_SIZE));
                            }
                        });
                    }
                },
            );

            let name = self.selected.as_deref();
            let text = item.anoint_label(data, self.slot, name);
            let font = egui::FontId::proportional(style::TEXT_SIZE);
            let width = w::text_width(ui, &text, font) + 14.0;
            let x = (380.0 - width - 90.0) / 2.0;
            if w::button(ui, at(x, 395.0, width, 20.0), &text, true, false).clicked() {
                let mut new = item.clone();
                new.anoint(data, self.slot, name);
                result = PopupResult::Done(Box::new(new));
            }
            let rect = at(x + width + 10.0, 395.0, 80.0, 20.0);
            if w::button(ui, rect, "Cancel", true, false).clicked() {
                result = PopupResult::Cancelled;
            }
        });
        result
    }
}
