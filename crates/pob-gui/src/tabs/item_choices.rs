//! What the popups that change the shown item, and its affix lists, need for the stat changes in
//! their tooltips and for sorting (`item_sorting.rs`).

use eframe::egui;
use pob_build::model::LoadContext;
use pob_items::ParsedItem;
use pob_items::choice::Choice;

use super::item_browser::header;
use super::item_craft::tooltip_text;
use super::items::item_tooltip;
use crate::compare::{CompareRequest, Comparisons};

/// The build the choices are calculated with, and the stat changes known so far.
pub struct ChoiceInput<'a> {
    pub ctx: &'static LoadContext<'static>,
    /// The calculated build's XML; `None` when it has no calculation.
    pub xml: Option<&'a str>,
    /// The shown item's id when it's one of the build's.
    pub id: Option<u32>,
    pub compare: &'a mut Comparisons,
    /// The tab's switch for stat differences.
    pub show_differences: bool,
}

impl ChoiceInput<'_> {
    fn request(&self, item: &ParsedItem, choice: Choice) -> CompareRequest {
        CompareRequest::Choice { id: self.id, item: item.build_raw(), choice }
    }

    /// A row's tooltip: some text of its own, then what the choice changes. `row` is only asked
    /// while the pointer is on the row.
    pub fn tip(
        &mut self,
        response: &egui::Response,
        item: &ParsedItem,
        row: impl FnOnce() -> (Vec<String>, Option<Choice>),
    ) {
        if !response.hovered() {
            return;
        }
        let (text, choice) = row();
        let request = choice.map(|c| self.request(item, c));
        self.show(response, text, request, Vec::new());
    }

    /// The tooltip of a cluster jewel's notable: `text`, what the passive changes, then `end`.
    pub fn notable_tip(
        &mut self,
        response: &egui::Response,
        name: &str,
        text: Vec<String>,
        end: Vec<String>,
    ) {
        self.show(response, text, Some(CompareRequest::Notable(name.to_string())), end);
    }

    fn show(
        &mut self,
        response: &egui::Response,
        mut text: Vec<String>,
        request: Option<CompareRequest>,
        end: Vec<String>,
    ) {
        let changes = request.map(|r| self.compare.get(r)).unwrap_or_default();
        // The header has an empty line before it.
        text.extend(changes.iter().flat_map(|l| l.split('\n')).map(str::to_string));
        text.extend(end);
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(440.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            for line in &text {
                if line.is_empty() {
                    ui.add_space(8.0);
                } else {
                    ui.label(crate::text::job(line, 13.0));
                }
            }
        });
    }

    /// The tooltip of the whole item with the choice, compared with the equipped one.
    pub fn item_tip(
        &mut self,
        response: &egui::Response,
        item: &ParsedItem,
        choice: impl FnOnce() -> Choice,
    ) {
        if !response.hovered() {
            return;
        }
        let choice = choice();
        let new = item.with_choice(&self.ctx.items, None, &choice);
        let request = self.request(item, choice);
        self.show_item(response, &new, request);
    }

    /// The tooltip of the changed item, compared in every slot it fits.
    pub fn new_item_tip(&mut self, response: &egui::Response, new: impl FnOnce() -> ParsedItem) {
        if response.hovered() {
            let new = new();
            let request = CompareRequest::Item { id: self.id, text: new.build_raw(), slot: None };
            self.show_item(response, &new, request);
        }
    }

    fn show_item(&mut self, response: &egui::Response, new: &ParsedItem, request: CompareRequest) {
        let mut diff = self.compare.notables(&new.build_raw());
        diff.extend(self.compare.lines(request, self.show_differences));
        let mut header = header(new);
        header.name = new.title.clone().unwrap_or(header.name);
        let text = tooltip_text(new, &self.ctx.items);
        response.clone().on_hover_ui_at_pointer(|ui| item_tooltip(ui, &text, Some(&header), &diff));
    }
}

/// A mod's lines as its row's tooltip shows them.
pub fn mod_lines<S: AsRef<str>>(lines: &[S]) -> Vec<String> {
    lines.iter().map(|l| format!("^7{}", l.as_ref())).collect()
}
