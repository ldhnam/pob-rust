//! The Calcs tab, laid out like Path of Building's (PoB's): sections of rows and cells showing
//! the Calcs tab's own calculation (PoB's `CALCS` mode).
//!
//! The texts come from `pob_calc::calc_sections::view`; this file places and draws them the way
//! PoB's `CalcsTab` and `CalcSectionControl` do: 230 px columns, group 1 (offence and wide
//! sections) in the first three columns at the highest free spot, group 2 in the 4th column,
//! group 3 in the 5th (or back in the first columns when the window is narrower), and each
//! subsection collapsible with its "+"/"-" button.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, FontFamily, FontId, Rect, pos2, vec2};
use pob_calc::calc_sections::{CalcSection, SectionView};

use crate::ui::{style, widgets as w};

/// PoB's column width.
const COL_WIDTH: f32 = 230.0;

/// The tab's own state, kept between frames.
#[derive(Default)]
pub struct CalcsTab {
    /// How far the sections are scrolled, in pixels.
    scroll: f32,
    /// Subsections the user collapsed or opened, by section and subsection index (the rest
    /// keep their default).
    collapsed: BTreeMap<(usize, usize), bool>,
}

/// A colour code (`^xRRGGBB` or `^0`-`^9`) as a colour.
pub(super) fn colour(code: &str) -> Color32 {
    crate::text::parse(&format!("{code}x")).first().map_or(Color32::WHITE, |(c, _)| *c)
}

/// PoB's text sizes are pixel heights of its font; ours looks the same at 13/16 of that.
pub(super) fn size(pob: f32) -> f32 {
    pob * style::TEXT_SIZE / 16.0
}

/// Draws colour-coded text with its left edge at `x`, vertically centred on `y`.
pub(super) fn text(ui: &egui::Ui, x: f32, y: f32, s: &str, font: &FontId, clip: Rect) {
    let painter = ui.painter().with_clip_rect(clip);
    let mut x = x;
    for (c, run) in crate::text::parse(s) {
        let g = painter.layout_no_wrap(run, font.clone(), c);
        let w = g.size().x;
        painter.galley(pos2(x, y - g.size().y / 2.0), g, c);
        x += w;
    }
}

/// The width of colour-coded text in `font`.
pub(super) fn text_width(ui: &egui::Ui, s: &str, font: &FontId) -> f32 {
    crate::text::parse(s).into_iter().map(|(_, run)| w::text_width(ui, &run, font.clone())).sum()
}

/// The font for a row's label, small enough that the label stays inside the section's border.
pub(super) fn label_font(ui: &egui::Ui, label: &str) -> FontId {
    FontId::proportional(w::fitting_size(ui, label, size(16.0), 128.0))
}

impl CalcsTab {
    fn is_collapsed(&self, sections: &[CalcSection], s: usize, sub: usize) -> bool {
        self.collapsed
            .get(&(s, sub))
            .copied()
            .unwrap_or_else(|| sections[s].subsections[sub].default_collapsed)
    }

    /// A section's height, and whether it shows (PoB's `CalcSectionControl:UpdateSize`).
    fn size(&self, sections: &[CalcSection], view: &SectionView, s: usize) -> Option<f32> {
        if !view.shown {
            return None;
        }
        let mut height = 2.0;
        let mut enabled = false;
        for (i, sub) in view.subsections.iter().enumerate() {
            let rows = sub.rows.len() as f32 * 18.0;
            enabled |= !sub.rows.is_empty();
            height += rows;
            if enabled && !self.is_collapsed(sections, s, i) {
                height += 22.0;
            } else {
                height = height - rows + 20.0;
            }
        }
        if !enabled {
            return None;
        }
        if self.is_collapsed(sections, s, 0) {
            height = 22.0;
        }
        Some(height)
    }

    /// Draws the tab. `view` is the calculated texts (none before a calculation).
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        sections: &[CalcSection],
        view: Option<&[SectionView]>,
    ) {
        let area = ui.max_rect();
        let Some(view) = view.filter(|v| v.len() == sections.len()) else {
            w::label(ui, area.min + vec2(8.0, 8.0), "^8Calculating...", style::TEXT_SIZE);
            return;
        };
        // Arrange the sections (PoB's `CalcsTab:Draw`).
        let (base_x, base_y) = (area.min.x + 4.0, 30.0);
        let max_col = ((area.width() / (COL_WIDTH + 8.0)).floor() as usize).max(1);
        let mut col_y: BTreeMap<usize, f32> = BTreeMap::new();
        let mut max_y = 0.0_f32;
        let mut placed: Vec<(usize, f32, f32, f32)> = Vec::new(); // section, x, y, height
        let mut sizes = Vec::new();
        for (s, section) in sections.iter().enumerate() {
            let Some(height) = self.size(sections, &view[s], s) else {
                sizes.push(None);
                continue;
            };
            sizes.push(Some(height));
            let widths = section.width as usize;
            let mut col = None;
            match section.group {
                1 => {
                    let mut c = 1;
                    if widths == 1 {
                        let mut min_y = col_y.get(&1).copied().unwrap_or(base_y);
                        for c2 in 2..=3 {
                            let y = col_y.get(&c2).copied().unwrap_or(base_y);
                            if y < min_y {
                                c = c2;
                                min_y = y;
                            }
                        }
                    } else {
                        for c2 in 2..=3 {
                            let y = col_y.get(&c).copied().unwrap_or(base_y);
                            let y2 = col_y.get(&c2).copied().unwrap_or(base_y);
                            col_y.insert(c, y.max(y2));
                        }
                    }
                    col = Some(c);
                }
                2 if max_col >= 4 => col = Some(4),
                3 if max_col >= 5 => col = Some(5),
                _ => {}
            }
            if let Some(c) = col {
                let y = col_y.get(&c).copied().unwrap_or(base_y);
                for c2 in c..c + widths {
                    col_y.insert(c2, y + height + 8.0);
                }
                max_y = max_y.max(y + height + 8.0);
                placed.push((s, base_x + (COL_WIDTH + 8.0) * (c - 1) as f32, y, height));
            }
        }
        if max_col < 5 {
            // No 5th column: group 3 goes into column 3, or the shortest of the first three.
            let top = (1..=3).map(|c| col_y.get(&c).copied().unwrap_or(base_y)).fold(0.0, f32::max);
            for c in 1..=3 {
                col_y.insert(c, top);
            }
            for (s, section) in sections.iter().enumerate() {
                let Some(height) = sizes[s] else { continue };
                if section.group != 3 {
                    continue;
                }
                let mut c = 3;
                if col_y[&c] + height + 4.0 >= area.height().max(max_y) {
                    let mut min_y = col_y[&c];
                    for c2 in (1..=3).rev() {
                        if col_y[&c2] < min_y {
                            c = c2;
                            min_y = col_y[&c2];
                        }
                    }
                }
                let y = col_y[&c];
                col_y.insert(c, y + height + 8.0);
                max_y = max_y.max(y + height + 8.0);
                placed.push((s, base_x + (COL_WIDTH + 8.0) * (c - 1) as f32, y, height));
            }
        }
        // Scrolling.
        let content = max_y - (base_y - 26.0);
        let resp = ui.interact(area, ui.scope_id().with("calcs_scroll"), egui::Sense::hover());
        if resp.hovered() {
            self.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.scroll = self.scroll.clamp(0.0, (content - area.height()).max(0.0));
        for (s, x, y, height) in placed {
            let top = area.min.y + y - self.scroll;
            if top > area.max.y || top + height < area.min.y {
                continue;
            }
            self.draw_section(ui, sections, &view[s], s, pos2(x, top), height);
        }
    }

    /// Draws one section at `pos` (PoB's `CalcSectionControl:Draw` and `DrawContent`).
    fn draw_section(
        &mut self,
        ui: &mut egui::Ui,
        sections: &[CalcSection],
        view: &SectionView,
        s: usize,
        pos: egui::Pos2,
        height: f32,
    ) {
        let section = &sections[s];
        let width = section.width as f32 * COL_WIDTH + 8.0 * (section.width as f32 - 1.0);
        let border = colour(&section.colour);
        let rect = Rect::from_min_size(pos, vec2(width, height));
        let p = ui.painter().with_clip_rect(ui.clip_rect());
        p.rect_filled(rect, 0.0, border);
        p.rect_filled(rect.shrink(2.0), 0.0, Color32::from_gray(26));
        let clip = ui.clip_rect();
        let bold = FontId::new(size(16.0), FontFamily::Name("bold".into()));
        let var = FontId::proportional(size(16.0));
        let mut line_y = pos.y;
        let mut primary = true;
        for (i, sub_view) in view.subsections.iter().enumerate() {
            let sub = &section.subsections[i];
            p.rect_filled(
                Rect::from_min_size(pos2(pos.x + 2.0, line_y), vec2(width - 4.0, 2.0)),
                0.0,
                border,
            );
            text(ui, pos.x + 3.0, line_y + 11.0, &format!("^7{}:", sub.label), &bold, clip);
            if let Some(extra) = &sub_view.extra {
                let x = pos.x + 3.0 + text_width(ui, &sub.label, &bold) + 10.0;
                text(ui, x, line_y + 11.0, &format!("^7{extra}"), &var, clip);
            }
            p.rect_filled(
                Rect::from_min_size(pos2(pos.x + 2.0, line_y + 20.0), vec2(width - 4.0, 2.0)),
                0.0,
                border,
            );
            // The subsection's "+"/"-" button (only the first while the first is collapsed).
            let collapsed = self.is_collapsed(sections, s, i);
            if i == 0 || !self.is_collapsed(sections, s, 0) {
                let button = Rect::from_min_size(
                    pos2(pos.x + width - 3.0 - 16.0, line_y + 3.0),
                    vec2(16.0, 16.0),
                );
                if clip.contains_rect(button)
                    && w::button(ui, button, if collapsed { "+" } else { "-" }, true, false)
                        .clicked()
                {
                    self.collapsed.insert((s, i), !collapsed);
                }
            }
            if collapsed {
                if primary {
                    return;
                }
                line_y += 20.0;
                continue;
            }
            line_y += 20.0;
            primary = false;
            for row_view in &sub_view.rows {
                let row = &sub.rows[row_view.index];
                let bg = row.bg_col.as_deref().map_or(Color32::BLACK, colour);
                if let Some(label) = &row.label {
                    p.rect_filled(
                        Rect::from_min_size(pos2(pos.x + 2.0, line_y + 2.0), vec2(130.0, 18.0)),
                        0.0,
                        bg,
                    );
                    let s = format!("{}{label}^7:", row.color.as_deref().unwrap_or("^7"));
                    let font = label_font(ui, &s);
                    let x = pos.x + 132.0 - text_width(ui, &s, &font);
                    text(ui, x, line_y + 11.0, &s, &font, clip);
                }
                let cell_w = sub.col_width.unwrap_or(width - 136.0);
                let font = FontId::proportional(size(row.text_size.unwrap_or(14.0)));
                for (c, cell) in row_view.cells.iter().enumerate() {
                    let x = pos.x + 134.0 + cell_w * c as f32;
                    p.rect_filled(
                        Rect::from_min_size(pos2(x, line_y + 2.0), vec2(2.0, 18.0)),
                        0.0,
                        border,
                    );
                    if let Some(t) = cell {
                        let cell_rect = Rect::from_min_size(
                            pos2(x + 2.0, line_y + 2.0),
                            vec2(cell_w - 2.0, 18.0),
                        );
                        p.rect_filled(cell_rect, 0.0, bg);
                        let inner = cell_rect.shrink2(vec2(1.0, 0.0)).intersect(clip);
                        text(ui, x + 3.0, line_y + 11.0, &format!("^7{t}"), &font, inner);
                    }
                }
                line_y += 18.0;
            }
            if !sub_view.rows.is_empty() {
                line_y += 2.0;
            }
        }
    }
}
