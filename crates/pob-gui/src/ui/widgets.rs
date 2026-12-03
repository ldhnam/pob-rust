//! Path of Building's (PoB's) controls, drawn at exact pixel positions the way PoB lays them out.
//!
//! Each function draws one control in a given `Rect` and returns what the user did with it this
//! frame: a `Response` (clicked, changed, hovered...), a picked index, or a [`ListResult`].
//! Controls: `button`, `dropdown`, `edit` and `edit_number`, `checkbox`, `label`, `section`,
//! `list`. egui needs a stable `Id` per control to remember hover and focus between frames, so
//! each control builds one from an `id_salt` string or its label and position.

use eframe::egui::{self, Align2, Color32, FontId, Rect, Response, Sense, Ui, pos2, vec2};

use super::style::*;

/// Border and fill colours for a control's state, as PoB's buttons pick them.
///
/// `hot` means hovered or selected.
fn colours(enabled: bool, hot: bool, pressed: bool) -> (Color32, Color32) {
    let border = if !enabled {
        BORDER_OFF
    } else if hot {
        BORDER_HOT
    } else {
        BORDER
    };
    let fill = if !enabled {
        FILL
    } else if pressed {
        FILL_PRESSED
    } else if hot {
        FILL_HOT
    } else {
        FILL
    };
    (border, fill)
}

/// White text, or grey when disabled.
fn text_colour(enabled: bool) -> Color32 {
    if enabled { Color32::WHITE } else { BORDER_OFF }
}

/// Draws a 1 px bordered box.
pub fn frame_box(ui: &Ui, rect: Rect, border: Color32, fill: Color32) {
    let p = ui.painter();
    p.rect_filled(rect, 0.0, border);
    p.rect_filled(rect.shrink(1.0), 0.0, fill);
}

/// Text size for a control of the given height.
///
/// PoB draws `height - 4` px text. Our font looks larger at the same size (see `TEXT_SIZE`),
/// so we use `height - 6`, kept between 10 and `TEXT_SIZE`.
fn font_for(height: f32) -> FontId {
    FontId::proportional((height - 6.0).clamp(10.0, TEXT_SIZE))
}

/// A push button. `locked` draws it as selected (PoB uses this for the open tab's button).
///
/// A disabled button only senses hover, so callers can still show a hover text explaining
/// why it's off.
pub fn button(ui: &mut Ui, rect: Rect, label: &str, enabled: bool, locked: bool) -> Response {
    // Hash the label and position into the id, so two buttons with the same label differ.
    let id = ui.scope_id().with(("button", label, rect.min.x as i32, rect.min.y as i32));
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (border, fill) = colours(enabled, resp.hovered() || locked, pressed);
    frame_box(ui, rect, border, fill);
    if enabled && label.contains('^') {
        // Colour-coded label (the Notes tab's colour buttons), centred.
        let plain: String = crate::text::parse(label).into_iter().map(|(_, r)| r).collect();
        let w = text_width(ui, &plain, font_for(rect.height()));
        coded_text(
            ui,
            pos2(rect.center().x - w / 2.0, rect.center().y),
            label,
            font_for(rect.height()).size,
            rect,
        );
    } else {
        ui.painter().with_clip_rect(rect).text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font_for(rect.height()),
            text_colour(enabled),
        );
    }
    resp
}

/// Draws a small downward triangle centred at `c`, like PoB's drop-down arrow.
fn down_arrow(ui: &Ui, c: egui::Pos2, size: f32, colour: Color32) {
    let h = size / 2.0;
    let points =
        vec![pos2(c.x - h, c.y - h / 2.0), pos2(c.x + h, c.y - h / 2.0), pos2(c.x, c.y + h / 2.0)];
    ui.painter().add(egui::Shape::convex_polygon(points, colour, egui::Stroke::NONE));
}

/// A drop-down list. Returns the index picked this frame, if any.
///
/// `S: AsRef<str>` lets callers pass `&[&str]` or `&[String]` alike.
pub fn dropdown<S: AsRef<str>>(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    items: &[S],
    selected: Option<usize>,
    enabled: bool,
) -> Option<usize> {
    dropdown_with(
        ui,
        rect,
        id_salt,
        selected.and_then(|i| items.get(i)).map_or("", |s| s.as_ref()),
        enabled,
        |ui| {
            let mut picked = None;
            for (i, item) in items.iter().enumerate() {
                if ui.selectable_label(Some(i) == selected, item.as_ref()).clicked() {
                    picked = Some(i);
                }
            }
            picked
        },
    )
    // `dropdown_with` gives `Some(contents result)` while open; our result is itself an
    // `Option`, so `flatten` merges the two.
    .flatten()
}

/// A drop-down whose list is drawn by `contents`.
///
/// Shows `text` in the closed box. Returns `Some(contents' result)` on frames when the list is
/// open, and `None` when it's closed or disabled.
pub fn dropdown_with<R>(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    text: &str,
    enabled: bool,
    contents: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let id = ui.scope_id().with(("dropdown", id_salt));
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let (border, fill) = colours(enabled, resp.hovered() || open, false);
    frame_box(ui, rect, border, fill);
    let h = rect.height();
    let colour = if !enabled {
        BORDER_OFF
    } else if resp.hovered() || open {
        Color32::WHITE
    } else {
        BORDER
    };
    down_arrow(ui, pos2(rect.right() - h / 2.0, rect.center().y), h / 2.0, colour);
    let text_rect =
        Rect::from_min_max(rect.min + vec2(3.0, 0.0), pos2(rect.right() - h, rect.bottom()));
    if enabled {
        coded_text(ui, pos2(text_rect.left(), rect.center().y), text, font_for(h).size, text_rect);
    } else {
        let plain: String = crate::text::parse(text).into_iter().map(|(_, run)| run).collect();
        ui.painter().with_clip_rect(text_rect).text(
            pos2(text_rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            plain,
            font_for(h),
            BORDER_OFF,
        );
    }
    if !enabled {
        return None;
    }
    egui::Popup::from_toggle_button_response(&resp)
        .width(rect.width())
        .gap(0.0)
        .show(|ui| {
            ui.set_min_width(rect.width() - 8.0);
            egui::ScrollArea::vertical().max_height(400.0).show(ui, contents).inner
        })
        .map(|r| r.inner)
}

/// A single-line text box with PoB's `prompt:` label drawn inside it, on the left.
pub fn edit(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    prompt: &str,
    text: &mut String,
    hint: &str,
) -> Response {
    edit_coloured(ui, rect, id_salt, prompt, text, hint, Color32::WHITE)
}

/// A number box, like PoB's digits-only text box: at most `max_len` digits, clamped to `range`.
///
/// While focused, the typed text is kept in egui's memory, so the box can be cleared and
/// retyped without snapping back to the old value.
pub fn edit_number(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    prompt: &str,
    value: &mut u32,
    max_len: usize,
    range: std::ops::RangeInclusive<u32>,
) -> Response {
    let id = egui::Id::unique(("edit_number", id_salt));
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| value.to_string());
    let resp = edit(ui, rect, id_salt, prompt, &mut text, "");
    if resp.changed() {
        text.retain(|c| c.is_ascii_digit());
        text.truncate(max_len);
        if let Ok(v) = text.parse::<u32>() {
            *value = v.clamp(*range.start(), *range.end());
        }
    }
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    resp
}

/// [`edit`] with a text colour (the Skills tab colours gem names by their attribute).
pub fn edit_coloured(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    prompt: &str,
    text: &mut String,
    hint: &str,
    colour: Color32,
) -> Response {
    let font = font_for(rect.height());
    let mut text_left = rect.left() + 4.0;
    if !prompt.is_empty() {
        let galley =
            ui.painter().layout_no_wrap(format!("{prompt}:"), font.clone(), Color32::WHITE);
        text_left += galley.size().x + rect.height() / 2.0 - 2.0;
    }
    let inner = Rect::from_min_max(
        pos2(text_left, rect.top() + 1.0),
        pos2(rect.right() - 2.0, rect.bottom() - 1.0),
    );
    // Reserve the frame's place below the text edit; its colour depends on the edit's state,
    // which we only know after drawing the edit. A `Noop` shape holds the slot in the paint
    // order, and `painter().set` fills it in afterwards.
    let frame_idx = ui.painter().add(egui::Shape::Noop);
    let resp = ui.put(
        inner,
        egui::TextEdit::singleline(text)
            .id_salt(id_salt)
            .frame(egui::Frame::NONE)
            .font(font.clone())
            .text_color(colour)
            .hint_text(hint)
            .align(Align2::LEFT_CENTER)
            .desired_width(inner.width()),
    );
    let (border, _) = colours(true, resp.hovered() || resp.has_focus(), false);
    ui.painter().set(
        frame_idx,
        egui::Shape::Vec(vec![
            egui::Shape::rect_filled(rect, 0.0, border),
            egui::Shape::rect_filled(rect.shrink(1.0), 0.0, FILL),
        ]),
    );
    if !prompt.is_empty() {
        ui.painter().text(
            pos2(rect.left() + 4.0, rect.center().y),
            Align2::LEFT_CENTER,
            format!("{prompt}:"),
            font,
            Color32::WHITE,
        );
    }
    resp
}

/// A plain text label with its top-left at `pos`; `^` colour codes are supported.
pub fn label(ui: &Ui, pos: egui::Pos2, text: &str, size: f32) {
    let mut x = pos.x;
    for (colour, run) in crate::text::parse(text) {
        let g = ui.painter().layout_no_wrap(run, FontId::proportional(size), colour);
        let w = g.size().x;
        ui.painter().galley(pos2(x, pos.y), g, colour);
        x += w;
    }
}

/// Text width in the proportional font.
pub fn text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_string(), font, Color32::WHITE).size().x
}

/// A check box with its label to the left, like PoB's. Clicking flips `value`.
pub fn checkbox(ui: &mut Ui, rect: Rect, label: &str, value: &mut bool, enabled: bool) -> Response {
    let id = ui.scope_id().with(("checkbox", label));
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    if resp.clicked() {
        *value = !*value;
    }
    let (border, fill) = colours(enabled, resp.hovered(), resp.is_pointer_button_down_on());
    frame_box(ui, rect, border, fill);
    if *value {
        let c = text_colour(enabled);
        let r = rect.shrink(rect.height() / 4.0);
        ui.painter()
            .line_segment([r.left_center(), pos2(r.center().x - 1.0, r.bottom())], (2.0, c));
        ui.painter().line_segment([pos2(r.center().x - 1.0, r.bottom()), r.right_top()], (2.0, c));
    }
    if !label.is_empty() {
        ui.painter().text(
            pos2(rect.left() - 4.0, rect.center().y),
            Align2::RIGHT_CENTER,
            label,
            font_for(rect.height()),
            text_colour(enabled),
        );
    }
    resp
}

/// A titled box, like PoB's sections: a grey frame with its title on a tab at the top left.
pub fn section(ui: &Ui, rect: Rect, title: &str) {
    let p = ui.painter();
    p.rect_filled(rect, 0.0, grey(0.66));
    p.rect_filled(rect.shrink(2.0), 0.0, grey(0.1));
    let font = FontId::proportional(TEXT_SIZE - 1.0);
    let w = text_width(ui, title, font.clone());
    let tab = Rect::from_min_size(rect.min + vec2(6.0, -8.0), vec2(w + 6.0, 18.0));
    p.rect_filled(tab, 0.0, grey(0.66));
    p.rect_filled(tab.shrink(1.0), 0.0, Color32::BLACK);
    p.text(
        pos2(tab.left() + 3.0, tab.center().y),
        Align2::LEFT_CENTER,
        title,
        font,
        Color32::WHITE,
    );
}

/// Draws one list row's highlight, like PoB's lists.
///
/// Selected rows get a white border and grey 0.33 fill; hovered rows a grey 0.8 border.
pub fn list_row(ui: &Ui, rect: Rect, selected: bool, hovered: bool) {
    if !(selected || hovered) {
        return;
    }
    let border = if selected { Color32::WHITE } else { grey(0.8) };
    frame_box(ui, rect, border, FILL_HOT);
}

/// Colour-coded text (`^7`, `^xRRGGBB`) from `pos`, vertically centred, clipped to `clip`.
pub fn coded_text(ui: &Ui, pos: egui::Pos2, text: &str, size: f32, clip: Rect) {
    let painter = ui.painter().with_clip_rect(clip);
    let mut x = pos.x;
    for (colour, run) in crate::text::parse(text) {
        let g = painter.layout_no_wrap(run, FontId::proportional(size), colour);
        let size = g.size();
        painter.galley(pos2(x, pos.y - size.y / 2.0), g, colour);
        x += size.x;
    }
}

/// The width of colour-coded text (the codes themselves take no space).
pub fn coded_text_width(ui: &Ui, text: &str, size: f32) -> f32 {
    crate::text::parse(text)
        .into_iter()
        .map(|(_, run)| text_width(ui, &run, FontId::proportional(size)))
        .sum()
}

/// What happened in a [`list`] this frame.
/// Row indices are `None` when nothing happened on a row.
pub struct ListResult {
    pub response: Response,
    pub hovered: Option<usize>,
    pub clicked: Option<usize>,
    pub double_clicked: Option<usize>,
    pub secondary_clicked: Option<usize>,
}

/// A scrolling list, like PoB's: 1 px border, rows `row_h` tall of colour-coded text,
/// selected and hovered rows highlighted, scrolled by whole rows with the mouse wheel.
///
/// Only visible rows are drawn, and `row_text` is called just for those, so long lists stay
/// cheap. `impl Fn(usize) -> String` accepts any closure that maps a row index to its text.
pub fn list(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    len: usize,
    row_h: f32,
    selected: Option<usize>,
    row_text: impl Fn(usize) -> String,
) -> ListResult {
    let id = egui::Id::unique(("list", id_salt));
    frame_box(ui, rect, BORDER, Color32::BLACK);
    let response = ui.interact(rect, id, Sense::click());
    let inner = rect.shrink(2.0);
    let visible = (inner.height() / row_h).floor().max(1.0) as usize;
    // Scroll state lives in egui's memory: the first visible row, plus leftover wheel pixels
    // that don't yet add up to a whole row.
    let (mut scroll, mut scroll_px) =
        ui.data(|d| d.get_temp::<(usize, f32)>(id)).unwrap_or((0, 0.0));
    if response.hovered() {
        scroll_px -= ui.input(|i| i.smooth_scroll_delta.y);
        let rows = (scroll_px / row_h) as isize;
        scroll_px -= rows as f32 * row_h;
        scroll = scroll.saturating_add_signed(rows);
    }
    scroll = scroll.min(len.saturating_sub(visible));
    ui.data_mut(|d| d.insert_temp(id, (scroll, scroll_px)));
    let scrollbar = len > visible;
    let text_w = inner.width() - if scrollbar { 14.0 } else { 0.0 };
    // The row under the pointer, if any (ignoring the scrollbar).
    let hovered = response
        .hover_pos()
        .filter(|p| p.x < inner.left() + text_w)
        .map(|p| ((p.y - inner.top()) / row_h).max(0.0) as usize + scroll)
        .filter(|i| *i < len);
    for i in scroll..len.min(scroll + visible) {
        let row = Rect::from_min_size(
            pos2(inner.left(), inner.top() + (i - scroll) as f32 * row_h),
            vec2(text_w, row_h),
        );
        list_row(ui, row, Some(i) == selected, Some(i) == hovered);
        coded_text(ui, pos2(row.left() + 2.0, row.center().y), &row_text(i), row_h - 3.0, row);
    }
    if scrollbar {
        let track = Rect::from_min_max(pos2(inner.right() - 12.0, inner.top()), inner.max);
        frame_box(ui, track, BORDER, Color32::BLACK);
        let h = (track.height() * visible as f32 / len as f32).max(12.0);
        let top = track.top() + (track.height() - h) * scroll as f32 / (len - visible) as f32;
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(track.left() + 2.0, top), vec2(track.width() - 4.0, h))
                .shrink2(vec2(0.0, 1.0)),
            0.0,
            BORDER,
        );
    }
    ListResult {
        hovered,
        clicked: hovered.filter(|_| response.clicked()),
        double_clicked: hovered.filter(|_| response.double_clicked()),
        secondary_clicked: hovered.filter(|_| response.secondary_clicked()),
        response,
    }
}

/// Text wrapped to `width`, drawn from `pos`. Returns its height.
pub fn wrapped(ui: &Ui, pos: egui::Pos2, width: f32, text: &str, colour: Color32) -> f32 {
    let galley =
        ui.painter().layout(text.to_string(), FontId::proportional(TEXT_SIZE), colour, width);
    let h = galley.size().y;
    ui.painter().galley(pos, galley, colour);
    h
}
