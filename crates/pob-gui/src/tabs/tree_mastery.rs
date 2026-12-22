//! The popup to choose a mastery's effect on the Tree tab (PoB's `OpenMasteryPopup`): a click on
//! an unallocated mastery opens it, and a right click on an allocated one to change the effect.

use eframe::egui::{self, Rect, vec2};
use pob_tree::stats::mastery_tooltip;
use pob_tree::{PassiveSpec, TreeGraph};

use super::item_enchant::window;
use crate::compare::{CompareRequest, Comparisons};
use crate::ui::widgets as w;

/// What the user did in the popup this frame.
pub enum MasteryResult {
    Open,
    Cancelled,
    Chosen(u32),
}

/// Whether the popup has something to offer: other masteries can have taken every effect.
pub fn has_choices(graph: &TreeGraph, spec: &PassiveSpec, id: u32) -> bool {
    !spec.mastery_choices(graph, id).is_empty()
}

/// Draws the popup for the mastery `id`. A click on a row chooses its effect.
pub fn popup(
    ctx: &egui::Context,
    graph: &TreeGraph,
    spec: &PassiveSpec,
    id: u32,
    compare: &mut Comparisons,
    show_differences: bool,
) -> MasteryResult {
    let choices = spec.mastery_choices(graph, id);
    // Another build may have been opened since the click.
    let Some(node) = graph.nodes.get(&id).filter(|_| !choices.is_empty()) else {
        return MasteryResult::Cancelled;
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        return MasteryResult::Cancelled;
    }
    let label = |effect: &u32| graph.mastery_effects.get(effect).map(|s| s.join(" / "));
    let labels: Vec<String> = choices.iter().map(|e| label(e).unwrap_or_default()).collect();
    // PoB makes the list as wide as its longest row.
    let width = ctx.fonts_mut(|f| {
        let widths = labels.iter().map(|text| {
            let font = egui::FontId::proportional(13.0);
            f.layout_no_wrap(text.clone(), font, egui::Color32::WHITE).size().x
        });
        widths.fold(200.0, f32::max) + 10.0
    });
    let height = labels.len() as f32 * 16.0 + 4.0;
    let mut result = MasteryResult::Open;
    window(ctx, &node.name, vec2(width, height + 32.0), |ui, area| {
        let rect = Rect::from_min_size(area.min, vec2(width, height));
        let current = spec.mastery_effects.get(&id);
        let selected = choices.iter().position(|e| Some(e) == current);
        let row = |i: usize| format!("^7{}", labels[i]);
        let list = w::list(ui, rect, "mastery_effects", labels.len(), 16.0, selected, row);
        if let Some(effect) = list.hovered.map(|i| choices[i]) {
            let mut lines = vec![format!("^xFFD27F{}", node.name)];
            lines.extend(mastery_tooltip(graph, spec, id, Some(effect)));
            lines.push(String::new());
            let request = CompareRequest::Mastery { node: id, effect };
            lines.extend(compare.lines(request, show_differences));
            list.response.on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(420.0);
                ui.label(crate::text::job(&lines.join("\n"), 14.0));
            });
        }
        if let Some(i) = list.clicked {
            result = MasteryResult::Chosen(choices[i]);
        }
        let cancel = Rect::from_center_size(
            egui::pos2(area.center().x, area.bottom() - 12.0),
            vec2(90.0, 20.0),
        );
        if w::button(ui, cancel, "Cancel", true, false).clicked() {
            result = MasteryResult::Cancelled;
        }
    });
    result
}
