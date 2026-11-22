//! Colour-coded text in the format Path of Building (PoB) uses, turned into egui text.
//!
//! PoB strings embed colour escapes: `^0` to `^9` pick a preset colour and `^xRRGGBB` picks any
//! hex colour. (The format comes from SimpleGraphic, PoB's graphics library.) `parse` splits a
//! string into coloured runs and `job` builds an egui `LayoutJob` from them for drawing.

use eframe::egui::{self, Color32, text::LayoutJob};

/// PoB's default text colour.
pub const DEFAULT: Color32 = Color32::WHITE;

/// Splits text with colour escapes into `(colour, text)` runs.
///
/// Text before the first escape uses [`DEFAULT`]. A `^` that doesn't start a valid escape is
/// kept as plain text.
pub fn parse(text: &str) -> Vec<(Color32, String)> {
    const DIGITS: [Color32; 10] = [
        Color32::from_rgb(0x00, 0x00, 0x00), // ^0 black
        Color32::from_rgb(0xff, 0x00, 0x00), // ^1 red
        Color32::from_rgb(0x00, 0xff, 0x00), // ^2 green
        Color32::from_rgb(0x00, 0x00, 0xff), // ^3 blue
        Color32::from_rgb(0xff, 0xff, 0x00), // ^4 yellow
        Color32::from_rgb(0xff, 0x00, 0xff), // ^5 purple
        Color32::from_rgb(0x00, 0xff, 0xff), // ^6 aqua
        Color32::from_rgb(0xff, 0xff, 0xff), // ^7 white
        Color32::from_rgb(0xb3, 0xb3, 0xb3), // ^8 gray
        Color32::from_rgb(0x66, 0x66, 0x66), // ^9 dark gray
    ];
    let mut runs = Vec::new();
    let mut color = DEFAULT;
    let mut current = String::new();
    // Scan bytes to find escapes quickly, but copy whole `char`s so multi-byte UTF-8 text
    // stays intact.
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'^' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            let found = if next.is_ascii_digit() {
                Some((DIGITS[(next - b'0') as usize], 2))
            } else if next == b'x' && i + 8 <= bytes.len() && text.is_char_boundary(i + 8) {
                u32::from_str_radix(&text[i + 2..i + 8], 16)
                    .ok()
                    .map(|v| (Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8), 8))
            } else {
                None
            };
            if let Some((c, len)) = found {
                if !current.is_empty() {
                    // `mem::take` moves the string out and leaves an empty one behind, so we
                    // don't need to clone it.
                    runs.push((color, std::mem::take(&mut current)));
                }
                color = c;
                i += len;
                continue;
            }
        }
        let ch = text[i..].chars().next().expect("in bounds");
        current.push(ch);
        i += ch.len_utf8();
    }
    if !current.is_empty() {
        runs.push((color, current));
    }
    runs
}

/// Builds an egui `LayoutJob` (a styled text layout) from colour-coded text at `size` px.
pub fn job(text: &str, size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (color, run) in parse(text) {
        job.append(
            &run,
            0.0,
            egui::TextFormat {
                color,
                font_id: egui::FontId::proportional(size),
                ..Default::default()
            },
        );
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_color_codes() {
        let runs = parse("^xFFD27FName\n^8gray ^7end");
        assert_eq!(runs[0], (Color32::from_rgb(0xff, 0xd2, 0x7f), "Name\n".into()));
        assert_eq!(runs[1], (Color32::from_rgb(0xb3, 0xb3, 0xb3), "gray ".into()));
        assert_eq!(runs[2], (DEFAULT, "end".into()));
        assert_eq!(parse("plain ^z"), vec![(DEFAULT, "plain ^z".into())]);
    }
}
