//! The "Add Implicit..." popup of the shown item, laid out like Path of Building's (PoB's). What it
//! offers and what it does to the item is in `pob_items::implicit`.

use eframe::egui::{self, Rect, vec2};
use pob_items::implicit::{ImplicitKind, ImplicitMod, ImplicitSource};
use pob_items::{ItemData, ParsedItem};

use super::item_added::PopupResult;
use super::item_choices::{ChoiceInput, mod_lines};
use super::item_enchant::window;
use super::item_sorting::ChoiceSorting;
use crate::ui::{style, widgets as w};

/// The popup while it's open.
pub struct ImplicitPopup {
    sources: Vec<ImplicitSource>,
    /// The chosen source; one past the last is "Custom".
    source: usize,
    /// The chosen mod, by its place in the source's choices; `None` is the first one listed.
    place: Option<usize>,
    sorting: ChoiceSorting,
    custom: String,
}

impl ImplicitPopup {
    pub fn new(item: &ParsedItem, data: &ItemData) -> Self {
        Self {
            sources: item.implicit_sources(data),
            source: 0,
            place: None,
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
        // Eldritch mods are chosen in two steps: the type, then one of its mods.
        let two_steps =
            self.sources.get(self.source).is_some_and(|s| s.kind != ImplicitKind::Vestigial);
        let height = if two_steps { 110.0 } else { 85.0 };
        window(ctx, "Add Implicit to Item", vec2(710.0, height), |ui, area| {
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
            };
            w::label(ui, area.min + vec2(20.0, 6.0), "^7Source:", style::TEXT_SIZE);
            let names: Vec<&str> =
                self.sources.iter().map(|s| s.kind.name()).chain(["Custom"]).collect();
            let (rect, more) = (at(100.0, 5.0, 150.0, 18.0), names.len() > 1);
            let current = Some(self.source);
            if let Some(n) = w::dropdown(ui, rect, "implicit_source", &names, current, more) {
                (self.source, self.place) = (n, None);
            }
            let first = if two_steps { "^7Type:" } else { "^7Modifier:" };
            w::label(ui, area.min + vec2(20.0, 31.0), first, style::TEXT_SIZE);
            let mut place = None;
            if self.source < self.sources.len() {
                place = self.mods_ui(ui, area, item, input);
            } else {
                let hint = "e.g. +50 to maximum Life";
                let rect = at(100.0, 30.0, 440.0, 18.0);
                w::edit(ui, rect, "implicit_text", "", &mut self.custom, hint);
            }
            let changed = || {
                let mut new = item.clone();
                match self.sources.get(self.source) {
                    Some(source) => {
                        if let Some(m) = place.and_then(|p| source.get(p)) {
                            new.add_implicit(data, source.kind, &m.text);
                        }
                    }
                    None => new.add_custom_implicit(data, &self.custom),
                }
                new
            };
            let y = height - 25.0;
            let add = w::button(ui, at(270.0, y, 80.0, 20.0), "Add", true, false);
            input.new_item_tip(&add, changed);
            if add.clicked() {
                result = PopupResult::Done(Box::new(changed()));
            }
            if w::button(ui, at(360.0, y, 80.0, 20.0), "Cancel", true, false).clicked() {
                result = PopupResult::Cancelled;
            }
        });
        result
    }

    /// The sorting and the lists of the chosen source's mods. Returns the chosen mod's place.
    fn mods_ui(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        item: &ParsedItem,
        input: &mut ChoiceInput<'_>,
    ) -> Option<usize> {
        let source = &self.sources[self.source];
        let at =
            |x: f32, y: f32, width| Rect::from_min_size(area.min + vec2(x, y), vec2(width, 18.0));
        w::label(ui, area.min + vec2(290.0, 6.0), "^7Sort by:", style::TEXT_SIZE);
        if self.sorting.ui(ui, at(355.0, 5.0, 240.0), "implicit_sort") {
            self.place = None;
        }
        let order = self.sorting.order(ui.ctx(), input, item, source.choices());
        // The places of the mods by type, in the order of the list.
        let groups = source.sorted(&order);
        let first = groups.first().and_then(|g| g.first())?;
        // Until the user picks one, the first row is chosen, also after sorting.
        let place = self.place.unwrap_or(*first);
        let mut picked = None;
        let tip = |m: &ImplicitMod| {
            let mut lines = mod_lines(&m.text.lines);
            lines.extend(m.unique.iter().map(|unique| format!("^7Source: ^xAF6025{unique}^7")));
            lines
        };

        let vestigial = source.kind == ImplicitKind::Vestigial;
        let label = source.group_of(place).map_or("", |g| &g.label);
        w::dropdown_with(ui, at(100.0, 30.0, 600.0), "implicit_type", label, true, |ui| {
            for places in &groups {
                let Some(group) = source.group_of(places[0]) else { continue };
                let text = crate::text::job(&group.label, style::TEXT_SIZE);
                let response = ui.selectable_label(places.contains(&place), text);
                if response.clicked() {
                    picked = Some(places[0]);
                }
                input.tip(&response, item, || {
                    let lines =
                        if vestigial { tip(&group.mods[0]) } else { mod_lines(&group.shown.lines) };
                    (lines, Some(source.kind.tip(group.shown.clone())))
                });
            }
        });
        if !vestigial {
            w::label(ui, area.min + vec2(20.0, 56.0), "^7Modifier:", style::TEXT_SIZE);
            let label = source.get(place).map_or("", |m| &m.label);
            w::dropdown_with(ui, at(100.0, 55.0, 600.0), "implicit_mod", label, true, |ui| {
                let places = groups.iter().find(|g| g.contains(&place));
                for i in places.into_iter().flatten() {
                    let Some(m) = source.get(*i) else { continue };
                    let response = ui.selectable_label(*i == place, m.label.as_str());
                    if response.clicked() {
                        picked = Some(*i);
                    }
                    input.tip(&response, item, || (tip(m), Some(source.kind.tip(m.text.clone()))));
                }
            });
        }
        self.place = picked.or(self.place);
        Some(picked.unwrap_or(place))
    }
}
