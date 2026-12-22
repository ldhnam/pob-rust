//! The "Add modifier..." popup of the shown item, laid out like Path of Building's (PoB's).
//!
//! It lists the mods of a source (crafting bench, essences, ...) or takes a typed-in one. Which
//! mods there are is worked out once, when the popup opens (`pob_items::added`).

use eframe::egui::{self, Rect, vec2};
use pob_items::added::AddedSource;
use pob_items::{ItemData, ParsedItem};

use crate::ui::{style, widgets as w};

/// The popup while it's open.
pub struct AddModPopup {
    sources: Vec<AddedSource>,
    /// The chosen source; one past the last is "Custom".
    source: usize,
    row: usize,
    custom: String,
}

/// What the user did with the popup in a frame.
pub enum PopupResult {
    Open,
    Cancelled,
    /// The item with the mod on it.
    Added(Box<ParsedItem>),
}

impl AddModPopup {
    pub fn new(item: &ParsedItem, data: &ItemData) -> Self {
        Self { sources: item.added_sources(data), source: 0, row: 0, custom: String::new() }
    }

    pub fn ui(&mut self, ctx: &egui::Context, item: &ParsedItem, data: &ItemData) -> PopupResult {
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
                    (self.source, self.row) = (n, 0);
                }
                let source = self.sources.get(self.source);
                if let Some(source) = source {
                    let label = source.mods.get(self.row).map_or("", |m| m.label.as_str());
                    let rect = at(100.0, 30.0, 600.0);
                    let picked = w::dropdown_with(ui, rect, "added_mod", label, true, |ui| {
                        let mut picked = None;
                        for (i, added) in source.mods.iter().enumerate() {
                            let text = crate::text::job(&added.label, style::TEXT_SIZE);
                            if ui.selectable_label(i == self.row, text).clicked() {
                                picked = Some(i);
                            }
                        }
                        picked
                    });
                    self.row = picked.flatten().unwrap_or(self.row);
                } else {
                    let hint = "e.g. +50 to maximum Life";
                    w::edit(ui, at(100.0, 30.0, 440.0), "added_text", "", &mut self.custom, hint);
                }
                let button =
                    |x: f32| Rect::from_min_size(area.min + vec2(x, 60.0), vec2(80.0, 20.0));
                if w::button(ui, button(270.0), "Add", true, false).clicked() {
                    let mut new = item.clone();
                    match source.and_then(|s| s.mods.get(self.row)) {
                        Some(added) => new.add_mod(data, added),
                        None => new.add_custom_mod(data, &self.custom),
                    }
                    result = PopupResult::Added(Box::new(new));
                }
                if w::button(ui, button(360.0), "Cancel", true, false).clicked() {
                    result = PopupResult::Cancelled;
                }
            });
        result
    }
}
