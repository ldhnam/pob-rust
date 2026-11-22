//! The main-area tabs, one module per tab, plus helpers they share.
//!
//! Each tab module exposes a `ui` function that `app.rs` calls every frame while that tab is
//! selected. `tree_art` loads the passive tree's images for the Tree tab.

pub mod config;
pub mod import_export;
pub mod items;
pub mod notes;
pub mod skills;
pub mod tree;
mod tree_art;

use eframe::egui;

use crate::app::Tab;

/// Runs `add` inside the standard panel padding and returns what it returns.
///
/// `impl FnOnce(&mut egui::Ui) -> R` accepts any closure that is called once with a `Ui`;
/// the generic `R` lets the caller get a value back out.
pub fn padded<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::central_panel(ui.style())
        .show(ui, |ui| {
            // Fill the whole tab area, not just the content's size.
            ui.set_min_size(ui.available_size());
            add(ui)
        })
        .inner
}

/// Draws a placeholder for tabs that aren't built yet.
///
/// Only the Calcs tab uses it now; it waits on the calculation engine. Config has its own
/// header in `config.rs`, and the last arm just keeps the `match` complete.
pub fn placeholder(ui: &mut egui::Ui, tab: Tab) {
    let (task, what) = match tab {
        Tab::Calcs => ("M6", "calculations (needs the calc engine)"),
        Tab::Config => ("M6", "configuration options (needs the calc engine)"),
        Tab::Tree | Tab::Notes | Tab::Skills | Tab::Items | Tab::ImportExport => ("", ""),
    };
    ui.heading(tab.label());
    ui.weak(format!("Coming in {task}: {what}."));
}
