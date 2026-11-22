//! The Configuration tab's header, laid out like Path of Building's (PoB's) Config tab.
//!
//! It shows the config set selector, the search box and the empty option sections. The options
//! themselves feed the calculations, so they arrive with the calculation engine. Until then the
//! controls are disabled or inert.

use eframe::egui::{self, FontId, Rect, vec2};

use crate::ui::{style, widgets as w};

/// PoB's option section titles, in display order.
const SECTIONS: [&str; 7] = [
    "General",
    "Skill Options",
    "Map Modifiers and Player Debuffs",
    "When In Combat",
    "For Effective DPS",
    "Enemy Stats",
    "Custom Modifiers",
];

/// Draws the tab. `search` is the search box text, kept by the app between frames.
pub fn ui(ui: &mut egui::Ui, search: &mut String) {
    // Controls are placed at fixed pixel offsets from the tab's top-left corner `o`, as in
    // PoB. `at` turns an offset and size into a screen rectangle.
    let o = ui.max_rect().min;
    let at = |x: f32, y: f32, width: f32, height: f32| {
        Rect::from_min_size(o + vec2(x, y), vec2(width, height))
    };
    let label_w = w::text_width(ui, "Config set:", FontId::proportional(style::TEXT_SIZE));
    w::label(ui, o + vec2(74.0 - label_w, 10.0), "^7Config set:", style::TEXT_SIZE);
    w::dropdown(ui, at(76.0, 8.0, 210.0, 20.0), "config_set", &["Default"], Some(0), true);
    w::button(ui, at(290.0, 8.0, 90.0, 20.0), "Manage...", false, false)
        .on_disabled_hover_text("Several config sets per build aren't available yet.");
    w::edit(ui, at(8.0, 35.0, 360.0, 20.0), "config_search", "Search", search, "");
    w::button(ui, at(378.0, 35.0, 200.0, 20.0), "Show All Configurations", false, false)
        .on_disabled_hover_text(
            "Configuration options need the calculation engine (milestone M6).",
        );

    let mut y = 75.0;
    for name in SECTIONS {
        let rect = at(8.0, y, 360.0, 36.0);
        w::section(ui, rect, name);
        w::label(
            ui,
            rect.min + vec2(10.0, 13.0),
            "^8Needs the calculation engine (milestone M6).",
            style::TEXT_SIZE - 1.0,
        );
        y += 54.0;
    }
}
