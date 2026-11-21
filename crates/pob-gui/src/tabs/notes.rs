//! Notes tab: free text saved with the build.

use eframe::egui;

pub fn ui(ui: &mut egui::Ui, notes: &mut String) {
    ui.heading("Notes");
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.add_sized(
            ui.available_size(),
            egui::TextEdit::multiline(notes).hint_text("Notes about this build"),
        );
    });
}
