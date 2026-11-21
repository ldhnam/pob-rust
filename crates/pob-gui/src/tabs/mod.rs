//! One module per tab.

pub mod notes;
pub mod tree;
mod tree_art;

use eframe::egui;

use crate::app::Tab;

/// Runs `add` inside the standard panel padding.
pub fn padded(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::central_panel(ui.style()).show(ui, add);
}

/// Placeholder for tabs whose task hasn't landed yet.
pub fn placeholder(ui: &mut egui::Ui, tab: Tab) {
    let (task, what) = match tab {
        Tab::Skills => ("T9.5", "socket groups and gem picker"),
        Tab::Items => ("T9.6", "equipment slots, item list and unique browser"),
        Tab::Calcs => ("M6", "calculations (needs the calc engine)"),
        Tab::Config => ("M6", "configuration options (needs the calc engine)"),
        Tab::ImportExport => ("T9.7", "build codes and build files"),
        Tab::Tree | Tab::Notes => ("", ""),
    };
    ui.heading(tab.label());
    ui.weak(format!("Coming in {task}: {what}."));
}
