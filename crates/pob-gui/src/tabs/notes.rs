//! The Notes tab, laid out like Path of Building's (PoB's): free text notes for the build.
//!
//! Colour buttons insert PoB colour codes (`^x...`, see `text.rs`) at the cursor. The text box
//! draws the text in those colours and hides the codes unless "Show Color Codes" is on. `ui`
//! draws the tab and `notes_job` does the coloured text layout.

use std::sync::Arc;

use eframe::egui::{self, Color32, FontId, Rect, pos2, text::LayoutJob, vec2};

use crate::ui::{style, widgets as w};

/// PoB's colour buttons: (label, colour code), drawn in rows of four.
const COLOURS: [(&str, &str); 12] = [
    ("NORMAL", "^xC8C8C8"),
    ("MAGIC", "^x8888FF"),
    ("RARE", "^xFFFF77"),
    ("UNIQUE", "^xAF6025"),
    ("FIRE", "^xB97123"),
    ("COLD", "^x3F6DB3"),
    ("LIGHTNING", "^xADAA47"),
    ("CHAOS", "^xD02090"),
    ("STRENGTH", "^xE05030"),
    ("DEXTERITY", "^x70FF70"),
    ("INTELLIGENCE", "^x7070FF"),
    ("DEFAULT", "^7"),
];

/// Draws the tab and edits `notes` in place.
pub fn ui(ui: &mut egui::Ui, notes: &mut String) {
    let area = ui.max_rect();
    let o = area.min;
    // Small UI state like this toggle can live in egui's memory, keyed by an `Id`, instead of
    // in our own structs. It survives between frames but isn't saved with the build.
    let show_id = egui::Id::unique("notes_show_codes");
    let mut show_codes = ui.data(|d| d.get_temp::<bool>(show_id)).unwrap_or(false);

    for (i, line) in [
        "^7You can use Ctrl +/- (or Ctrl+Scroll) to zoom in and out and Ctrl+0 to reset.",
        "^7This field also supports different colors.  Using the caret symbol (^) followed by a Hex code or a number (0-9) will set the color.",
        "^7Below are some common color codes PoB uses:",
    ]
    .iter()
    .enumerate()
    {
        w::label(ui, o + vec2(8.0, 8.0 + 16.0 * i as f32), line, style::TEXT_SIZE);
    }

    // A fixed id for the text box, so we can find its cursor state when inserting a code.
    let edit_id = egui::Id::unique("notes_edit");
    // Remember which button was clicked and insert after the loop.
    let mut insert = None;
    for (i, (label, code)) in COLOURS.iter().enumerate() {
        let rect = Rect::from_min_size(
            o + vec2(8.0 + 120.0 * (i % 4) as f32, 56.0 + 18.0 * (i / 4) as f32),
            vec2(100.0, 18.0),
        );
        if w::button(ui, rect, &format!("{code}{label}"), true, false).clicked() {
            insert = Some(*code);
        }
    }
    let toggle = Rect::from_min_size(pos2(area.right() - 170.0, o.y + 70.0), vec2(160.0, 20.0));
    let toggle_label = if show_codes { "Hide Color Codes" } else { "Show Color Codes" };
    if w::button(ui, toggle, toggle_label, true, false).clicked() {
        show_codes = !show_codes;
        ui.data_mut(|d| d.insert_temp(show_id, show_codes));
    }

    // Insert a colour code at the cursor, as PoB does, then put the cursor after it.
    // egui's cursor counts `char`s, but `insert_str` needs a byte offset, so we convert.
    if let Some(code) = insert {
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), edit_id).unwrap_or_default();
        let at_char = state
            .cursor
            .char_range()
            .map_or(notes.chars().count(), |r| r.primary.index.0.max(r.secondary.index.0));
        let byte = notes.char_indices().nth(at_char).map_or(notes.len(), |(b, _)| b);
        notes.insert_str(byte, code);
        let cursor = egui::text::CCursor::new(at_char + code.chars().count());
        state.cursor.set_char_range(Some(egui::text_selection::CCursorRange::one(cursor)));
        state.store(ui.ctx(), edit_id);
        ui.memory_mut(|m| m.request_focus(edit_id));
    }

    let rect =
        Rect::from_min_max(o + vec2(8.0, 122.0), pos2(area.right() - 8.0, area.bottom() - 6.0));
    w::frame_box(ui, rect, style::BORDER, Color32::BLACK);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(2.0)));
    // A custom layouter: the text box calls it to turn its text into a laid-out `Galley`.
    // `&dyn egui::TextBuffer` is a trait object, so any text buffer type can be passed in.
    let mut layouter =
        |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| -> Arc<egui::Galley> {
            let mut job = notes_job(text.as_str(), show_codes);
            job.wrap.max_width = wrap;
            ui.fonts_mut(|f| f.layout_job(job))
        };
    egui::ScrollArea::vertical().id_salt("notes_scroll").auto_shrink([false, false]).show(
        &mut child,
        |ui| {
            ui.add_sized(
                ui.available_size(),
                egui::TextEdit::multiline(notes)
                    .id(edit_id)
                    .frame(egui::Frame::NONE)
                    .layouter(&mut layouter),
            );
        },
    );
}

/// Lays out notes text with PoB colour codes applied.
///
/// Codes stay in the text (the cursor needs every character) but are drawn tiny and transparent
/// unless `show_codes`. Unlike `text::parse`, this also accepts `^X` and only hex digits after
/// it.
fn notes_job(text: &str, show_codes: bool) -> LayoutJob {
    let font = FontId::proportional(style::TEXT_SIZE);
    let mut job = LayoutJob::default();
    let mut colour = Color32::WHITE;
    let bytes = text.as_bytes();
    let (mut i, mut run_start) = (0, 0);
    // Appends `text[from..to]` as one run in `colour`. It takes `job` as a parameter rather
    // than capturing it, so the loop can still use `job` between calls.
    let flush = |job: &mut LayoutJob, from: usize, to: usize, colour: Color32| {
        if to > from {
            job.append(&text[from..to], 0.0, egui::TextFormat::simple(font.clone(), colour));
        }
    };
    while i < bytes.len() {
        let code_len = if bytes[i] == b'^' {
            match bytes.get(i + 1) {
                Some(b'0'..=b'9') => 2,
                Some(b'x') | Some(b'X')
                    if bytes.len() >= i + 8
                        && bytes[i + 2..i + 8].iter().all(u8::is_ascii_hexdigit) =>
                {
                    8
                }
                _ => 0,
            }
        } else {
            0
        };
        if code_len == 0 {
            i += 1;
            continue;
        }
        flush(&mut job, run_start, i, colour);
        let code = &text[i..i + code_len];
        // Reuse `text::parse` to read the code's colour. The trailing "." gives it a character
        // to colour, since a code with nothing after it produces no run.
        colour = crate::text::parse(&format!("{code}.")).first().map_or(colour, |(c, _)| *c);
        let format = if show_codes {
            egui::TextFormat::simple(font.clone(), Color32::from_gray(140))
        } else {
            egui::TextFormat::simple(FontId::proportional(0.5), Color32::TRANSPARENT)
        };
        job.append(code, 0.0, format);
        i += code_len;
        run_start = i;
    }
    flush(&mut job, run_start, text.len(), colour);
    job
}
