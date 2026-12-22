//! The "Add modifier..." popup of the shown item, laid out like Path of Building's (PoB's).
//!
//! It lists the mods of a source (crafting bench, essences, ...) or takes a typed-in one. Which
//! mods there are is worked out once, when the popup opens (`pob_items::added`).

use eframe::egui::{self, Rect, vec2};
use pob_items::added::AddedSource;
use pob_items::choice::Choice;
use pob_items::{ItemData, ParsedItem};

use super::item_choices::{ChoiceInput, mod_lines};
use super::item_sorting::ChoiceSorting;
use crate::ui::{style, widgets as w};

/// The popup while it's open.
pub struct AddModPopup {
    sources: Vec<AddedSource>,
    /// The chosen source; one past the last is "Custom".
    source: usize,
    /// The chosen mod; `None` is the first one listed.
    row: Option<usize>,
    sorting: ChoiceSorting,
    custom: String,
}

/// What the user did with the popup in a frame.
pub enum PopupResult {
    Open,
    Cancelled,
    /// The changed item.
    Done(Box<ParsedItem>),
}

impl AddModPopup {
    pub fn new(item: &ParsedItem, data: &ItemData) -> Self {
        Self {
            sources: item.added_sources(data),
            source: 0,
            row: None,
            sorting: ChoiceSorting::default(),
            custom: String::new(),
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
        egui::Window::new("Add Modifier to Item")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                let (area, _) = ui.allocate_exact_size(vec2(710.0, 85.0), egui::Sense::hover());
                let at = |x: f32, y: f32, width: f32| {
                    Rect::from_min_size(area.min + vec2(x, y), vec2(width, 18.0))
                };
                w::label(ui, area.min + vec2(20.0, 6.0), "^7Source:", style::TEXT_SIZE);
                w::label(ui, area.min + vec2(20.0, 31.0), "^7Modifier:", style::TEXT_SIZE);
                let names: Vec<&str> =
                    self.sources.iter().map(|s| s.name).chain(["Custom"]).collect();
                let rect = at(100.0, 5.0, 180.0);
                if let Some(n) =
                    w::dropdown(ui, rect, "added_source", &names, Some(self.source), true)
                {
                    (self.source, self.row) = (n, None);
                }
                let source = self.sources.get(self.source);
                let mut row = None;
                if let Some(source) = source {
                    w::label(ui, area.min + vec2(290.0, 6.0), "^7Sort by:", style::TEXT_SIZE);
                    if self.sorting.ui(ui, at(355.0, 5.0, 240.0), "added_sort") {
                        self.row = None;
                    }
                    let mods = source.mods.iter().map(|m| Choice::Explicit(m.into()));
                    let order = self.sorting.order(ui.ctx(), input, item, mods.collect());
                    row = self.row.or(order.first().copied());
                    let label = row.map_or("", |r| source.mods[r].label.as_str());
                    let rect = at(100.0, 30.0, 600.0);
                    let picked = w::dropdown_with(ui, rect, "added_mod", label, true, |ui| {
                        let mut picked = None;
                        for i in order {
                            let added = &source.mods[i];
                            let text = crate::text::job(&added.label, style::TEXT_SIZE);
                            let response = ui.selectable_label(Some(i) == row, text);
                            if response.clicked() {
                                picked = Some(i);
                            }
                            input.tip(&response, item, || {
                                (mod_lines(&added.lines), Some(Choice::Explicit(added.into())))
                            });
                        }
                        picked
                    });
                    self.row = picked.flatten().or(self.row);
                } else {
                    let hint = "e.g. +50 to maximum Life";
                    w::edit(ui, at(100.0, 30.0, 440.0), "added_text", "", &mut self.custom, hint);
                }
                let button =
                    |x: f32| Rect::from_min_size(area.min + vec2(x, 60.0), vec2(80.0, 20.0));
                let changed = || {
                    let mut new = item.clone();
                    match source.zip(row).map(|(s, row)| &s.mods[row]) {
                        Some(added) => new.add_mod(data, added),
                        None => new.add_custom_mod(data, &self.custom),
                    }
                    new
                };
                let add = w::button(ui, button(270.0), "Add", true, false);
                input.item_tip(&add, item, || Choice::Changed(changed().build_raw()));
                if add.clicked() {
                    let new = changed();
                    result = PopupResult::Done(Box::new(new));
                }
                if w::button(ui, button(360.0), "Cancel", true, false).clicked() {
                    result = PopupResult::Cancelled;
                }
            });
        result
    }
}
