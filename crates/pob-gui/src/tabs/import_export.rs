//! Import/Export tab: build files and build codes.

use eframe::egui::{self, Color32};

/// What the user asked for this frame; the app performs it (it owns the build).
pub enum Action {
    OpenFile(String),
    SaveFile(String),
    ImportCode(String),
    CopyCode,
}

#[derive(Default)]
pub struct ImportExportTab {
    path: String,
    code: String,
    pub message: Option<(String, bool)>,
}

impl ImportExportTab {
    pub fn set_code(&mut self, code: &str) {
        self.code = code.to_string();
    }

    pub fn set_path(&mut self, path: &str) {
        self.path = path.to_string();
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let mut action = None;
        // The whole tab scrolls, and the code box has a fixed height with its own scrollbar, so a
        // long pasted code can never push the buttons out of reach.
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.heading("Build code or link");
            ui.label("Paste a build code, or a pobb.in / poe.ninja link, then click Import:");
            ui.horizontal(|ui| {
                if ui.button("Import").clicked() {
                    action = Some(Action::ImportCode(self.code.trim().to_string()));
                }
                if ui.button("Copy code for this build").clicked() {
                    action = Some(Action::CopyCode);
                }
                if ui.add_enabled(!self.code.is_empty(), egui::Button::new("Clear")).clicked() {
                    self.code.clear();
                }
            });
            if let Some((msg, is_error)) = &self.message {
                let color = if *is_error {
                    Color32::from_rgb(0xff, 0x70, 0x60)
                } else {
                    Color32::from_rgb(0x80, 0xd0, 0x80)
                };
                ui.colored_label(color, msg);
            }
            egui::ScrollArea::vertical().id_salt("code_box").max_height(160.0).show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.code)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY)
                        .hint_text("Build code or link"),
                );
            });

            ui.add_space(16.0);
            ui.heading("Build file");
            ui.label("Path to a Path of Building build (.xml):");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.path)
                        .desired_width(520.0)
                        .hint_text("/path/to/build.xml"),
                );
                if ui.button("Open").clicked() {
                    action = Some(Action::OpenFile(self.path.trim().to_string()));
                }
                if ui.button("Save").clicked() {
                    action = Some(Action::SaveFile(self.path.trim().to_string()));
                }
            });
        });
        action
    }
}
