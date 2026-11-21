//! Import/Export Build tab, laid out like upstream `Classes/ImportTab.lua`: the account import
//! sections (not available), Build Sharing (generate / copy a code, import a code or link), and a
//! Build File section for opening and saving build files (upstream uses its build list for that).

use eframe::egui::{self, Color32, Rect, pos2, vec2};

use crate::ui::{style, widgets as w};

/// What the user asked for this frame; the app performs it (it owns the build).
pub enum Action {
    OpenFile(String),
    SaveFile(String),
    /// Import a code or link; `true` imports it as a new build.
    ImportCode(String, bool),
    GenerateCode,
    CopyCode,
}

/// Upstream `importCodeMode` choices (comparison isn't available).
const IMPORT_MODES: [&str; 2] = ["Import to this build", "Import to a new build"];

#[derive(Default)]
pub struct ImportExportTab {
    path: String,
    code: String,
    /// The generated code for this build (upstream `generateCodeOut`).
    pub generated: String,
    import_mode: usize,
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
        let o = ui.max_rect().min;
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };
        let font = egui::FontId::proportional(style::TEXT_SIZE);

        // Account import sections: need pathofexile.com sign-in / API access we don't have.
        w::section(ui, at(10.0, 18.0, 650.0, 200.0), "Import From Your Account");
        w::label(
            ui,
            o + vec2(16.0, 32.0),
            "^7Importing characters from your pathofexile.com account isn't available yet.",
            style::TEXT_SIZE,
        );
        w::button(ui, at(16.0, 56.0, 200.0, 20.0), "Authorize with Path of Exile", false, false)
            .on_disabled_hover_text("Account import isn't available yet.");
        w::section(ui, at(10.0, 236.0, 650.0, 250.0), "Import By Account Name");
        w::label(
            ui,
            o + vec2(16.0, 250.0),
            "^7Importing characters by account name isn't available yet.",
            style::TEXT_SIZE,
        );
        w::label(
            ui,
            o + vec2(16.0, 270.0),
            "^7To import a character, copy its PoB code from a build site and paste it below.",
            style::TEXT_SIZE,
        );

        // Build Sharing.
        let s = at(10.0, 504.0, 650.0, 182.0);
        w::section(ui, s, "Build Sharing");
        let sx = s.left() + 6.0;
        let label = "Generate a code to share this build with other Path of Building users:";
        w::label(ui, pos2(sx, s.top() + 14.0), &format!("^7{label}"), style::TEXT_SIZE);
        let label_w = w::text_width(ui, label, font.clone());
        if w::button(
            ui,
            Rect::from_min_size(pos2(sx + label_w + 4.0, s.top() + 12.0), vec2(80.0, 20.0)),
            "Generate",
            true,
            false,
        )
        .clicked()
        {
            action = Some(Action::GenerateCode);
        }
        let y = s.top() + 38.0;
        w::edit(
            ui,
            Rect::from_min_size(pos2(sx, y), vec2(250.0, 20.0)),
            "generated_code",
            "Code",
            &mut self.generated,
            "",
        );
        if w::button(
            ui,
            Rect::from_min_size(pos2(sx + 258.0, y), vec2(60.0, 20.0)),
            "Copy",
            true,
            false,
        )
        .clicked()
        {
            action = Some(Action::CopyCode);
        }
        w::dropdown(
            ui,
            Rect::from_min_size(pos2(sx + 326.0, y), vec2(120.0, 20.0)),
            "export_site",
            &["pobb.in"],
            Some(0),
            false,
        );
        w::button(
            ui,
            Rect::from_min_size(pos2(sx + 454.0, y), vec2(100.0, 20.0)),
            "Share",
            false,
            false,
        )
        .on_disabled_hover_text("Uploading builds to share sites isn't available yet.");
        w::label(
            ui,
            pos2(sx, y + 24.0),
            "^7Note: this code can be very long; you can use 'Share' to shrink it.",
            style::TEXT_SIZE - 2.0,
        );
        let y = y + 64.0;
        w::label(ui, pos2(sx, y), "^7To import a build, enter URL or code here:", style::TEXT_SIZE);
        let input = Rect::from_min_size(pos2(sx, y + 20.0), vec2(328.0, 20.0));
        let resp = w::edit(
            ui,
            input,
            "import_code",
            "",
            &mut self.code,
            "pobb.in / poe.ninja link or build code",
        );
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let state = import_state(&self.code);
        if let Some((text, ok)) = state {
            let colour = if ok { "^x33FF77" } else { "^xDD0022" };
            w::label(
                ui,
                pos2(input.right() + 8.0, input.top() + 2.0),
                &format!("{colour}{text}"),
                style::TEXT_SIZE,
            );
        }
        let y = y + 44.0;
        if let Some(i) = w::dropdown(
            ui,
            Rect::from_min_size(pos2(sx, y), vec2(200.0, 20.0)),
            "import_mode",
            &IMPORT_MODES,
            Some(self.import_mode),
            true,
        ) {
            self.import_mode = i;
        }
        let can_import = state.is_some_and(|(_, ok)| ok);
        if w::button(
            ui,
            Rect::from_min_size(pos2(sx + 208.0, y), vec2(160.0, 20.0)),
            "Import",
            can_import,
            false,
        )
        .clicked()
            || (enter && can_import)
        {
            action = Some(Action::ImportCode(self.code.trim().to_string(), self.import_mode == 1));
        }

        // Build File (upstream opens and saves builds through its build list).
        let f = at(10.0, 704.0, 650.0, 56.0);
        w::section(ui, f, "Build File");
        let y = f.top() + 18.0;
        w::edit(
            ui,
            Rect::from_min_size(pos2(sx, y), vec2(470.0, 20.0)),
            "build_path",
            "Path",
            &mut self.path,
            "/path/to/build.xml",
        );
        if w::button(
            ui,
            Rect::from_min_size(pos2(sx + 478.0, y), vec2(76.0, 20.0)),
            "Open",
            !self.path.trim().is_empty(),
            false,
        )
        .clicked()
        {
            action = Some(Action::OpenFile(self.path.trim().to_string()));
        }
        if w::button(
            ui,
            Rect::from_min_size(pos2(sx + 560.0, y), vec2(76.0, 20.0)),
            "Save",
            !self.path.trim().is_empty(),
            false,
        )
        .clicked()
        {
            action = Some(Action::SaveFile(self.path.trim().to_string()));
        }

        // Status of the last action, to the right of the sections.
        if let Some((msg, is_error)) = &self.message {
            let colour =
                if *is_error { style::NEGATIVE } else { Color32::from_rgb(0x80, 0xd0, 0x80) };
            w::wrapped(
                ui,
                o + vec2(680.0, 18.0),
                (ui.max_rect().right() - o.x - 700.0).max(200.0),
                msg,
                colour,
            );
        }
        action
    }
}

/// Upstream's `importCodeState`: whether the pasted text looks importable.
fn import_state(text: &str) -> Option<(&'static str, bool)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if pob_import::parse_link(text).is_some() {
            return Some(("URL is valid", true));
        }
        if pob_import::unsupported_link_hint(text).is_some() {
            return Some(("Unsupported link", false));
        }
    }
    if text.starts_with("http://") || text.starts_with("https://") {
        return Some(("Unsupported link", false));
    }
    let code_like =
        text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '='));
    if code_like { Some(("Code looks valid", true)) } else { Some(("Invalid code", false)) }
}
