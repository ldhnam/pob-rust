//! The "Corrupt..." and "Add Crucible mod..." popups of the shown item, laid out like Path of
//! Building's (PoB's). What they offer and what they do to the item is in `pob_items::corrupt`
//! and `pob_items::crucible`.

use eframe::egui::{self, Rect, vec2};
use pob_data::raw::RawTree;
use pob_items::choice::Choice;
use pob_items::corrupt::{CorruptSource, corrupt_knob, corrupt_scale};
use pob_items::crucible::CrucibleChoices;
use pob_items::item::AffixInfo;
use pob_items::{ItemData, ParsedItem};

use super::item_added::PopupResult;
use super::item_choices::{ChoiceInput, mod_lines};
use super::item_enchant::window;
use super::item_sorting::ChoiceSorting;
use crate::ui::{style, widgets as w};

/// The corruption popup while it's open.
pub struct CorruptPopup {
    sources: Vec<CorruptSource>,
    source: usize,
    /// For each new implicit: the mods to choose from, and the chosen one.
    slots: Vec<(Vec<AffixInfo>, Option<usize>)>,
    sorting: ChoiceSorting,
    /// Uniques: a unique's lines whose numbers can be scaled, with their scale.
    rolls: Vec<(usize, f64)>,
    /// Whether the scales are shown instead of the implicits.
    show_rolls: bool,
}

impl CorruptPopup {
    pub fn new(item: &ParsedItem, data: &ItemData) -> Self {
        let mut popup = Self {
            sources: item.corrupt_sources(),
            source: 0,
            slots: Vec::new(),
            sorting: ChoiceSorting::default(),
            rolls: item.corrupt_rolls(data),
            show_rolls: false,
        };
        popup.load_slots(item, data);
        popup
    }

    /// Looks up the mods of the chosen source.
    fn load_slots(&mut self, item: &ParsedItem, data: &ItemData) {
        let source = self.sources[self.source];
        let choices = |n| item.corrupt_choices(data, source, n).into_iter().cloned().collect();
        self.slots = (0..item.corrupt_slots(source)).map(|n| (choices(n), None)).collect();
    }

    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        item: &ParsedItem,
        data: &ItemData,
        input: &mut ChoiceInput<'_>,
    ) -> PopupResult {
        let mut result = PopupResult::Open;
        let rows = if self.show_rolls { self.rolls.len() } else { self.slots.len().max(1) };
        let height = 85.0 + 22.0 * rows as f32;
        window(ctx, "Corrupt Item", vec2(605.0, height), |ui, area| {
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
            };
            if item.is_unique {
                let tabs = [("Implicits", 5.0, false), ("Roll Ranges", 90.0, true)];
                for (label, x, rolls) in tabs {
                    let rect = at(x, 0.0, 80.0, 20.0);
                    if w::button(ui, rect, label, true, self.show_rolls == rolls).clicked() {
                        self.show_rolls = rolls;
                    }
                }
            }
            if self.show_rolls {
                self.rolls_ui(ui, area, item, data);
            } else {
                self.implicits_ui(ui, area, item, data, input);
            }
            let y = height - 25.0;
            let changed = || {
                let mut new = item.clone();
                if self.show_rolls || self.slots.is_empty() {
                    new.corrupt_with_rolls(data, &self.rolls);
                } else {
                    new.corrupt(data, self.sources[self.source], &self.chosen_mods());
                }
                new
            };
            let save = w::button(ui, at(217.0, y, 80.0, 20.0), "Corrupt", true, false);
            input.item_tip(&save, item, || Choice::Changed(changed().build_raw()));
            if save.clicked() {
                let new = changed();
                result = PopupResult::Done(Box::new(new));
            }
            if w::button(ui, at(307.0, y, 80.0, 20.0), "Cancel", true, false).clicked() {
                result = PopupResult::Cancelled;
            }
        });
        result
    }

    /// The chosen mod of each implicit.
    fn chosen(&self) -> Vec<Option<&AffixInfo>> {
        self.slots.iter().map(|(mods, row)| row.and_then(|r| mods.get(r))).collect()
    }

    fn chosen_mods(&self) -> Vec<&AffixInfo> {
        self.chosen().into_iter().flatten().collect()
    }

    fn implicits_ui(
        &mut self,
        ui: &mut egui::Ui,
        area: Rect,
        item: &ParsedItem,
        data: &ItemData,
        input: &mut ChoiceInput<'_>,
    ) {
        let place = |x: f32, y: f32| area.min + vec2(x, y);
        w::label(ui, place(20.0, 26.0), "^7Source:", style::TEXT_SIZE);
        let names: Vec<&str> = self.sources.iter().map(|s| s.name()).collect();
        let rect = Rect::from_min_size(place(100.0, 25.0), vec2(150.0, 18.0));
        if let Some(n) = w::dropdown(ui, rect, "corrupt_source", &names, Some(self.source), true) {
            self.source = n;
            self.load_slots(item, data);
        }
        if self.slots.is_empty() {
            let text = "^7This item's implicits can't be changed";
            w::label(ui, place(20.0, 51.0), text, style::TEXT_SIZE);
        }
        w::label(ui, place(290.0, 26.0), "^7Sort by:", style::TEXT_SIZE);
        let rect = Rect::from_min_size(place(355.0, 25.0), vec2(240.0, 18.0));
        self.sorting.ui(ui, rect, "corrupt_sort");
        let source = self.sources[self.source];
        // The implicits share a list of mods; a scourge's downsides have one of their own, whose
        // mods come after the upsides' here.
        let mods = |slot: usize| self.slots.get(slot).map_or(&[][..], |(mods, _)| &mods[..]);
        let (first, second) =
            (mods(0), mods(if source == CorruptSource::Scourge { 2 } else { usize::MAX }));
        let choices = first.iter().chain(second).map(|m| source.choice(m.into())).collect();
        let order = self.sorting.order(ui.ctx(), input, item, choices);
        let upsides = first.len();
        let mut picked = None;
        let chosen = self.chosen();
        for (n, (mods, row)) in self.slots.iter().enumerate() {
            let y = 50.0 + 22.0 * n as f32;
            w::label(ui, place(5.0, y + 1.0), &format!("^7Implicit #{}:", n + 1), style::TEXT_SIZE);
            let text = |m: &AffixInfo| m.lines.join("/");
            let label = chosen[n].map_or_else(|| "None".to_string(), text);
            let rect = Rect::from_min_size(place(95.0, y), vec2(500.0, 18.0));
            let choice = w::dropdown_with(ui, rect, &format!("corrupt_{n}"), &label, true, |ui| {
                let mut choice = None;
                if ui.selectable_label(row.is_none(), "None").clicked() {
                    choice = Some(None);
                }
                let start = if second.is_empty() || n < 2 { 0 } else { upsides };
                for i in order.iter().filter_map(|i| i.checked_sub(start)) {
                    // A group that another implicit has isn't offered.
                    let Some(m) = mods.get(i) else { continue };
                    if !ParsedItem::corrupt_allows(source, n, &chosen, m) {
                        continue;
                    }
                    let response = ui.selectable_label(*row == Some(i), text(m));
                    if response.clicked() {
                        choice = Some(Some(i));
                    }
                    input.tip(&response, item, || {
                        (mod_lines(&m.lines), Some(Choice::Implicit(m.into())))
                    });
                }
                choice
            });
            picked = choice.flatten().map(|row| (n, row)).or(picked);
        }
        if let Some((n, row)) = picked {
            self.slots[n].1 = row;
        }
    }

    fn rolls_ui(&mut self, ui: &mut egui::Ui, area: Rect, item: &ParsedItem, data: &ItemData) {
        for (n, (line, scale)) in self.rolls.iter_mut().enumerate() {
            let o = area.min + vec2(10.0, 28.0 + 22.0 * n as f32);
            w::label(ui, o + vec2(0.0, 1.0), &format!("^7{scale:.2}"), style::TEXT_SIZE);
            let rect = Rect::from_min_size(o + vec2(36.0, 0.0), vec2(80.0, 18.0));
            let id = format!("corrupt_roll_{n}");
            if let (_, _, Some(knob)) = w::slider(ui, rect, &id, corrupt_knob(*scale), 1) {
                *scale = corrupt_scale(knob);
            }
            let text = item.corrupt_roll_text(data, *line, *scale).replace('\n', " ");
            w::label(ui, o + vec2(122.0, 2.0), &format!("^7{text}"), 12.0);
        }
    }
}

/// The crucible popup while it's open: a mod for each of the five nodes.
pub struct CruciblePopup {
    choices: CrucibleChoices,
}

impl CruciblePopup {
    pub fn new(item: &ParsedItem, data: &ItemData, tree: Option<&RawTree>) -> Self {
        Self { choices: item.crucible_choices(data, tree) }
    }

    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        item: &ParsedItem,
        data: &ItemData,
        tree: Option<&RawTree>,
        input: &mut ChoiceInput<'_>,
    ) -> PopupResult {
        let mut result = PopupResult::Open;
        window(ctx, "Add Crucible Modifier to Item", vec2(665.0, 150.0), |ui, area| {
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
            };
            let CrucibleChoices { nodes, selected } = &mut self.choices;
            for (n, (rows, selected)) in nodes.iter().zip(selected.iter_mut()).enumerate() {
                let y = 5.0 + 22.0 * n as f32;
                let label = format!("^7Node {}:", n + 1);
                w::label(ui, area.min + vec2(20.0, y + 1.0), &label, style::TEXT_SIZE);
                let labels: Vec<&str> =
                    std::iter::once("None").chain(rows.iter().map(|(l, _)| l.as_str())).collect();
                let current = Some(selected.map_or(0, |r| r + 1));
                let rect = at(90.0, y, 565.0, 18.0);
                let id = format!("crucible_{n}");
                let tip = |i: usize, response: &egui::Response| {
                    let Some((_, place)) = i.checked_sub(1).and_then(|i| rows.get(i)) else {
                        return;
                    };
                    input.tip(response, item, || {
                        let info = &data.crucible[*place].info;
                        (mod_lines(&info.lines), Some(Choice::Explicit(info.into())))
                    });
                };
                if let Some(row) = w::dropdown_tips(ui, rect, &id, &labels, current, true, tip) {
                    *selected = row.checked_sub(1);
                }
            }
            let changed = || {
                let rows = nodes.iter().zip(selected.iter());
                let mods: Vec<usize> =
                    rows.filter_map(|(list, r)| Some(list.get((*r)?)?.1)).collect();
                let mut new = item.clone();
                new.set_crucible(data, tree, &mods);
                new
            };
            let add = w::button(ui, at(247.0, 122.0, 80.0, 20.0), "Add", true, false);
            input.item_tip(&add, item, || Choice::Changed(changed().build_raw()));
            if add.clicked() {
                let new = changed();
                result = PopupResult::Done(Box::new(new));
            }
            if w::button(ui, at(337.0, 122.0, 80.0, 20.0), "Cancel", true, false).clicked() {
                result = PopupResult::Cancelled;
            }
        });
        result
    }
}
