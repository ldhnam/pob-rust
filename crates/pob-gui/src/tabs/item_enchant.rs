//! The "Change Enchantment..." and "Anoint..." popups of the shown item, laid out like Path of
//! Building's (PoB's). What they offer and what they do to the item is in `pob_items::enchant`.

use eframe::egui::{self, Rect, UiBuilder, vec2};
use pob_data::GameData;
use pob_items::choice::Choice;
use pob_items::db::SEARCH_MODES;
use pob_items::enchant::{Notable, anoint_notables, search_notables, skill_names};
use pob_items::{ItemData, ParsedItem};
use pob_skills::SkillSet;

use super::item_added::PopupResult;
use super::item_choices::ChoiceInput;
use super::item_sorting::ChoiceSorting;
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
    /// The chosen enchantment; `None` is the first one listed.
    row: Option<usize>,
    sorting: ChoiceSorting,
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
            row: None,
            sorting: ChoiceSorting::default(),
        }
    }

    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        item: &ParsedItem,
        data: &ItemData,
        input: &mut ChoiceInput<'_>,
    ) -> PopupResult {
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
                    (self.skill, self.row) = (n, None);
                }
                let rect = at(370.0, 5.0, 18.0, 18.0);
                let switched =
                    w::checkbox(ui, rect, "All skills:", &mut self.show_all, self.can_choose)
                        .on_hover_text("Show all skills, not just those used by this build.")
                        .clicked();
                if switched {
                    (self.skill, self.row) = (0, None);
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
                (self.source, self.row) = (n, None);
            }
            label(ui, 290.0, 30.0, "^7Sort by:");
            if self.sorting.ui(ui, at(355.0, 30.0, 240.0, 18.0), "enchant_sort") {
                self.row = None;
            }
            label(ui, 6.0, 55.0, "^7Enchantment:");
            let rows = sources.get(self.source).map_or(&[][..], |(_, rows)| rows);
            let slot = self.slot;
            let choice = |text: &String| Choice::Enchant(slot, text.clone());
            let order =
                self.sorting.order(ui.ctx(), input, item, rows.iter().map(choice).collect());
            let row = self.row.or(order.first().copied()).filter(|r| *r < rows.len());
            let rect = at(100.0, 55.0, 495.0, 18.0);
            let text = row.map_or("", |r| rows[r].as_str());
            let picked = w::dropdown_with(ui, rect, "enchantment", text, true, |ui| {
                let mut picked = None;
                for i in order {
                    let response = ui.selectable_label(Some(i) == row, &rows[i]);
                    if response.clicked() {
                        picked = Some(i);
                    }
                    input.item_tip(&response, item, || choice(&rows[i]));
                }
                picked
            });
            self.row = picked.flatten().or(self.row);
            let mut done = |enchantment: Option<&str>| {
                let mut new = item.clone();
                new.enchant(data, self.slot, enchantment);
                result = PopupResult::Done(Box::new(new));
            };
            let row = row.map(|r| &rows[r]);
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
    /// Whether each notable matches; searched again only when the text or the mode changes.
    matches: Vec<bool>,
    sorting: ChoiceSorting,
    selected: Option<String>,
}

impl AnointPopup {
    pub fn new(slot: usize, game: &GameData, tree_version: &str) -> Self {
        let notables = game.trees.get(tree_version).map(anoint_notables).unwrap_or_default();
        Self {
            slot,
            matches: vec![true; notables.len()],
            notables,
            search: String::new(),
            mode: 0,
            sorting: ChoiceSorting::default(),
            selected: None,
        }
    }

    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        item: &ParsedItem,
        data: &ItemData,
        input: &mut ChoiceInput<'_>,
    ) -> PopupResult {
        let mut result = PopupResult::Open;
        window(ctx, "Anoint Item", vec2(380.0, 442.0), |ui, area| {
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
            };
            w::label(ui, area.min + vec2(10.0, 4.0), "^7Sort by:", style::TEXT_SIZE);
            self.sorting.ui(ui, at(75.0, 3.0, 295.0, 18.0), "anoint_sort");
            let rect = at(10.0, 25.0, 258.0, 18.0);
            let typed =
                w::edit(ui, rect, "anoint_search", "Search", &mut self.search, "").changed();
            let rect = at(270.0, 25.0, 100.0, 18.0);
            let mode = w::dropdown(ui, rect, "anoint_mode", &SEARCH_MODES, Some(self.mode), true);
            if typed || mode.is_some() {
                self.mode = mode.unwrap_or(self.mode);
                let found = search_notables(&self.notables, &self.search, self.mode);
                self.matches.fill(false);
                found.into_iter().for_each(|i| self.matches[i] = true);
            }

            let slot = self.slot;
            let choice = |n: &Notable| Choice::Anoint(slot, Some(n.name.clone()));
            let choices = self.notables.iter().map(choice).collect();
            let mut found = self.sorting.order(ui.ctx(), input, item, choices);
            found.retain(|i| self.matches[*i]);

            let list = at(10.0, 47.0, 360.0, 360.0);
            w::frame_box(ui, list, style::BORDER, egui::Color32::BLACK);
            let mut child = ui.new_child(UiBuilder::new().max_rect(list.shrink(3.0)));
            // `show_rows` works out what to draw from the row height, so rows must be exactly that high.
            child.spacing_mut().item_spacing.y = 0.0;
            if found.is_empty() {
                let text = "^7No notables found that match those filters.";
                w::label(&child, list.min + vec2(6.0, 4.0), text, style::TEXT_SIZE);
            }
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                &mut child,
                20.0,
                found.len(),
                |ui, rows| {
                    for place in found[rows].iter().copied() {
                        let notable = &self.notables[place];
                        let chosen = self.selected.as_ref() == Some(&notable.name);
                        // Sorted by a stat, the best are the reddest.
                        let colour = self.sorting.share(place).map_or_else(
                            || "^xB8DAF1".to_string(),
                            |s| format!("^x{:02X}8080", 0x80 + (s * 127.0) as u8),
                        );
                        let text = format!("{colour}{}", notable.name);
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
                        input.tip(&row, item, || {
                            let lines = notable.lines.iter().map(|l| format!("^x8888FF{l}"));
                            let name = format!("^7{}", notable.name);
                            let text = std::iter::once(name).chain(lines).chain([String::new()]);
                            (text.collect(), Some(choice(notable)))
                        });
                    }
                },
            );

            let name = self.selected.as_deref();
            let text = item.anoint_label(data, self.slot, name);
            let font = egui::FontId::proportional(style::TEXT_SIZE);
            let width = w::text_width(ui, &text, font) + 14.0;
            let x = (380.0 - width - 90.0) / 2.0;
            let save = w::button(ui, at(x, 415.0, width, 20.0), &text, true, false);
            input.tip(&save, item, || {
                (Vec::new(), Some(Choice::Anoint(slot, name.map(str::to_string))))
            });
            if save.clicked() {
                let mut new = item.clone();
                new.anoint(data, self.slot, name);
                result = PopupResult::Done(Box::new(new));
            }
            let rect = at(x + width + 10.0, 415.0, 80.0, 20.0);
            if w::button(ui, rect, "Cancel", true, false).clicked() {
                result = PopupResult::Cancelled;
            }
        });
        result
    }
}
