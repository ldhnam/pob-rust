//! The Import/Export Build tab, laid out like Path of Building's (PoB's).
//!
//! Sections: import with a sign-in (not available yet), import by account name (in
//! `account_import.rs`), Build Sharing (generate or copy a build code, import a code or link), and
//! Build File for opening and saving files by path. PoB opens and
//! saves through its build list instead, which we don't have yet.
//!
//! [`ImportExportTab`] holds the tab's text boxes. Its `ui` draws the tab and returns an
//! [`Action`] for `app.rs` to carry out.

use eframe::egui::{self, Color32, Rect, pos2, vec2};

use crate::ui::{style, widgets as w};

/// What the user asked for this frame; the app performs it (it owns the build).
pub enum Action {
    /// Open the build file at this path.
    OpenFile(String),
    /// Save the build to this path.
    SaveFile(String),
    /// Import a code or link.
    ImportCode(String, ImportMode),
    /// Fill the code box with this build's code.
    GenerateCode,
    /// Copy the code to the clipboard, generating it first if needed.
    CopyCode,
}

/// What an import does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMode {
    ThisBuild,
    NewBuild,
    /// Adds the build to the Compare tab.
    Compare,
}

/// PoB's import mode choices.
const IMPORT_MODES: [(ImportMode, &str); 3] = [
    (ImportMode::ThisBuild, "Import to this build"),
    (ImportMode::NewBuild, "Import to a new build"),
    (ImportMode::Compare, "Import as comparison"),
];

/// The tab's state between frames.
#[derive(Default)]
pub struct ImportExportTab {
    /// Build File path box.
    path: String,
    /// Import box: a pasted code or link.
    code: String,
    /// The generated code for this build.
    pub generated: String,
    /// Index into `IMPORT_MODES`.
    import_mode: usize,
    /// Result of the last action: (text, is it an error).
    pub message: Option<(String, bool)>,
    /// The "Import By Account Name" section.
    #[cfg(not(target_arch = "wasm32"))]
    pub account: super::account_import::AccountImport,
}

impl ImportExportTab {
    pub fn set_code(&mut self, code: &str) {
        self.code = code.to_string();
    }

    pub fn set_path(&mut self, path: &str) {
        self.path = path.to_string();
    }

    /// Draws the tab; returns the action the user asked for this frame, if any. `has_passives`
    /// says whether the build has a tree that an import would replace; `export_party` is the build's
    /// "Export Support".
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        has_passives: bool,
        export_party: &mut bool,
    ) -> Option<Action> {
        let mut action = None;
        let o = ui.max_rect().min;
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };
        let font = egui::FontId::proportional(style::TEXT_SIZE);

        // Import with a sign-in: needs access to pathofexile.com's API that we don't have.
        w::section(ui, at(10.0, 18.0, 650.0, 200.0), "Import From Your Account");
        w::label(
            ui,
            o + vec2(16.0, 32.0),
            "^7Signing in to pathofexile.com, for private profiles, isn't available yet.",
            style::TEXT_SIZE,
        );
        w::button(ui, at(16.0, 56.0, 200.0, 20.0), "Authorize with Path of Exile", false, false)
            .on_disabled_hover_text("Account import isn't available yet.");
        let by_name = at(10.0, 236.0, 650.0, 250.0);
        #[cfg(not(target_arch = "wasm32"))]
        self.account.ui(ui, by_name, has_passives);
        #[cfg(target_arch = "wasm32")]
        {
            let _ = has_passives;
            w::section(ui, by_name, "Import By Account Name");
            w::label(
                ui,
                o + vec2(16.0, 250.0),
                "^7Importing characters by account name isn't available in the browser version.",
                style::TEXT_SIZE,
            );
            w::label(
                ui,
                o + vec2(16.0, 270.0),
                "^7To import a character, copy its PoB code from a build site and paste it below.",
                style::TEXT_SIZE,
            );
        }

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
        // PoB has it right of "Generate"; there is no room with our wider letters.
        let export = Rect::from_min_size(pos2(s.right() - 26.0, y + 24.0), vec2(18.0, 18.0));
        if w::checkbox(ui, export, "Export Support", export_party, true)
            .on_hover_text("This is for party play, to export support character, it enables the exporting of auras, curses and modifiers to the enemy")
            .clicked()
        {
            // The shown code was made without the choice.
            self.generated.clear();
        }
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
            &IMPORT_MODES.map(|(_, label)| label),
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
            action = Some(Action::ImportCode(
                self.code.trim().to_string(),
                IMPORT_MODES[self.import_mode].0,
            ));
        }

        // Build File (PoB opens and saves builds through its build list instead).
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

/// Checks whether the pasted text looks importable, like PoB's import box does.
///
/// Returns the status text and whether importing is allowed, or `None` for an empty box. The
/// code check is only a quick character check; decoding happens on import.
pub(super) fn import_state(text: &str) -> Option<(&'static str, bool)> {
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
