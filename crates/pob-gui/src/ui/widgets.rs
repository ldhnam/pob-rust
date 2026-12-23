//! Path of Building's (PoB's) controls, drawn at exact pixel positions the way PoB lays them out.
//!
//! Each function draws one control in a given `Rect` and returns what the user did with it this
//! frame: a `Response` (clicked, changed, hovered...), a picked index, or a [`ListResult`].
//! Controls: `button`, `dropdown`, `edit` and `edit_number`, `checkbox`, `slider`, `label`, `section`,
//! `list` and `column_list`. egui needs a stable `Id` per control to remember hover and focus
//! between frames, so each control builds one from an `id_salt` string or its label and
//! position.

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
    dropdown_tips(ui, rect, id_salt, items, selected, enabled, |_, _| {})
}

/// [`dropdown`] with a tooltip for each choice: `tip` gets a choice's place in the list and its
/// row while the list is open.
pub fn dropdown_tips<S: AsRef<str>>(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    items: &[S],
    selected: Option<usize>,
    enabled: bool,
    mut tip: impl FnMut(usize, &Response),
) -> Option<usize> {
    dropdown_with(
        ui,
        rect,
        id_salt,
        selected.and_then(|i| items.get(i)).map_or("", |s| s.as_ref()),
        enabled,
        |ui| {
            let mut picked = None;
            // The list grows as wide as its longest row, as in PoB.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let size = egui::TextStyle::Button.resolve(ui.style()).size;
            for (i, item) in items.iter().enumerate() {
                let item = item.as_ref();
                let text: egui::WidgetText = match item.contains('^') {
                    true => crate::text::job(item, size).into(),
                    false => item.into(),
                };
                let row = ui.selectable_label(Some(i) == selected, text);
                tip(i, &row);
                if row.clicked() {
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
    let size = fitting_size(ui, text, font_for(h).size, text_rect.width());
    if enabled {
        coded_text(ui, pos2(text_rect.left(), rect.center().y), text, size, text_rect);
    } else {
        let plain: String = crate::text::parse(text).into_iter().map(|(_, run)| run).collect();
        ui.painter().with_clip_rect(text_rect).text(
            pos2(text_rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            plain,
            FontId::proportional(size),
            BORDER_OFF,
        );
    }
    // What is still cut off can be read in a tooltip.
    if !open && coded_text_width(ui, text, size) > text_rect.width() + 1.0 {
        let whole = crate::text::job(text, TEXT_SIZE);
        resp.clone().on_hover_ui(|ui| _ = ui.label(whole));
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

/// Opens a drop-down made with [`dropdown_with`] in this `ui`, as a click on it would.
pub fn open_dropdown(ui: &Ui, id_salt: &str) {
    egui::Popup::open_id(ui.ctx(), dropdown_list_id(ui, id_salt));
}

/// The id egui gives a drop-down's list (`Popup::default_response_id`).
fn dropdown_list_id(ui: &Ui, id_salt: &str) -> egui::Id {
    ui.scope_id().with(("dropdown", id_salt)).with("popup")
}

/// Whether the list of a drop-down made with [`dropdown_with`] in this `ui` is open.
pub fn dropdown_is_open(ui: &Ui, id_salt: &str) -> bool {
    egui::Popup::is_id_open(ui.ctx(), dropdown_list_id(ui, id_salt))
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
        // A pixel higher than the middle, where the numbers look centred.
        pos2(text_left, rect.top()),
        pos2(rect.right() - 2.0, rect.bottom() - 2.0),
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
            .hint_text(egui::RichText::new(hint).font(font.clone()))
            // No room above and below: with egui's, the text is pushed down to the box's edge.
            .margin(egui::Margin::symmetric(4, 0))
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

/// The size for colour-coded text that should fit in `room`: `size`, or as much smaller as it takes.
/// Our font is wider than PoB's, so some texts need it where PoB's fit. A text that would need less
/// than 3/4 keeps its size: it's cut off either way, and small text is hard to read.
pub fn fitting_size(ui: &Ui, text: &str, size: f32, room: f32) -> f32 {
    let scale = room / coded_text_width(ui, text, size).max(1.0);
    if (0.75..1.0).contains(&scale) { size * scale } else { size }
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
    let scroll = scroll_rows(ui, id, &response, len, visible, row_h);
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
        draw_scrollbar(ui, track, len, visible, scroll);
    }
    ListResult {
        hovered,
        clicked: hovered.filter(|_| response.clicked()),
        double_clicked: hovered.filter(|_| response.double_clicked()),
        secondary_clicked: hovered.filter(|_| response.secondary_clicked()),
        response,
    }
}

/// A list's first visible row after this frame's mouse wheel, kept in egui's memory under
/// `id`: the row, plus leftover wheel pixels that don't yet add up to a whole row.
fn scroll_rows(
    ui: &Ui,
    id: egui::Id,
    response: &Response,
    len: usize,
    visible: usize,
    row_h: f32,
) -> usize {
    let (mut scroll, mut scroll_px) =
        ui.data(|d| d.get_temp::<(usize, f32)>(id)).unwrap_or((0, 0.0));
    if response.hovered() {
        scroll_px -= ui.input(|i| i.smooth_scroll_delta.y);
        let rows = (scroll_px / row_h) as isize;
        scroll_px -= rows as f32 * row_h;
        scroll = scroll.saturating_add_signed(rows);
        // A page that scrolls itself stays where it is while the wheel turns this list.
        if len > visible {
            ui.input_mut(|i| i.smooth_scroll_delta.y = 0.0);
        }
    }
    scroll = scroll.min(len.saturating_sub(visible));
    ui.data_mut(|d| d.insert_temp(id, (scroll, scroll_px)));
    scroll
}

/// A list's scrollbar in `track`: the thumb's size and place show the visible rows.
fn draw_scrollbar(ui: &Ui, track: Rect, len: usize, visible: usize, scroll: usize) {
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

/// A column of a [`column_list`]: its header text, its width, and whether clicking the header
/// sorts the list by it.
pub struct Column<'a> {
    pub label: &'a str,
    pub width: f32,
    pub sortable: bool,
}

/// What happened in a [`column_list`] this frame: the rows, and a sortable column whose
/// header was clicked.
pub struct ColumnListResult {
    pub list: ListResult,
    pub sort: Option<usize>,
}

/// A [`list`] with columns under an 18 px header row, like PoB's lists with `colLabels`.
/// Sortable headers light up under the pointer. Each cell's text is clipped to its column.
/// `cell(row, column)` gives a cell's colour-coded text.
#[allow(clippy::too_many_arguments)] // One argument per part of the list, as in `list`.
pub fn column_list(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    columns: &[Column<'_>],
    len: usize,
    row_h: f32,
    selected: Option<usize>,
    cell: impl Fn(usize, usize) -> String,
) -> ColumnListResult {
    const HEADER_H: f32 = 18.0;
    let id = egui::Id::unique(("column_list", id_salt));
    frame_box(ui, rect, BORDER, Color32::BLACK);
    let response = ui.interact(rect, id, Sense::click());
    let inner = rect.shrink(2.0);
    let body = Rect::from_min_max(pos2(inner.left(), inner.top() + HEADER_H), inner.max);
    let visible = (body.height() / row_h).floor().max(1.0) as usize;
    let scroll = scroll_rows(ui, id, &response, len, visible, row_h);
    let scrollbar = len > visible;
    let text_w = inner.width() - if scrollbar { 14.0 } else { 0.0 };
    let pointer = response.hover_pos();
    let hovered = pointer
        .filter(|p| p.x < inner.left() + text_w && p.y >= body.top())
        .map(|p| ((p.y - body.top()) / row_h).max(0.0) as usize + scroll)
        .filter(|i| *i < len);
    // Each column's left edge, from the list's left.
    let lefts: Vec<f32> = columns
        .iter()
        .scan(inner.left(), |x, c| {
            let left = *x;
            *x += c.width;
            Some(left)
        })
        .collect();
    for i in scroll..len.min(scroll + visible) {
        let top = body.top() + (i - scroll) as f32 * row_h;
        let row = Rect::from_min_size(pos2(inner.left(), top), vec2(text_w, row_h));
        list_row(ui, row, Some(i) == selected, Some(i) == hovered);
        for (c, (column, left)) in columns.iter().zip(&lefts).enumerate() {
            let right = (left + column.width - 2.0).min(row.right());
            let clip = Rect::from_min_max(pos2(*left, top), pos2(right, top + row_h));
            if clip.width() > 0.0 {
                coded_text(ui, pos2(left + 2.0, clip.center().y), &cell(i, c), row_h - 3.0, clip);
            }
        }
    }
    // The header: PoB's grey boxes, white-edged under the pointer when the column sorts.
    let mut sort = None;
    let painter = ui.painter().with_clip_rect(inner);
    for (c, (column, left)) in columns.iter().zip(&lefts).enumerate() {
        let head = Rect::from_min_size(pos2(*left, inner.top() + 1.0), vec2(column.width, 18.0));
        let over = pointer.is_some_and(|p| head.contains(p));
        let (border, fill) =
            if over && column.sortable { (Color32::WHITE, FILL_HOT) } else { (BORDER, grey(0.15)) };
        painter.rect_filled(head, 0.0, border);
        painter.rect_filled(head.shrink(1.0), 0.0, fill);
        if !column.label.is_empty() {
            let clip = painter.with_clip_rect(head.shrink(1.0).intersect(inner));
            clip.text(
                head.center(),
                Align2::CENTER_CENTER,
                column.label,
                FontId::proportional(11.0),
                Color32::WHITE,
            );
        }
        if over && column.sortable && response.clicked() {
            sort = Some(c);
        }
    }
    if scrollbar {
        let track = Rect::from_min_max(pos2(inner.right() - 12.0, body.top()), inner.max);
        draw_scrollbar(ui, track, len, visible, scroll);
    }
    let list = ListResult {
        hovered,
        clicked: hovered.filter(|_| response.clicked()),
        double_clicked: hovered.filter(|_| response.double_clicked()),
        secondary_clicked: hovered.filter(|_| response.secondary_clicked()),
        response,
    };
    ColumnListResult { list, sort }
}

/// Text wrapped to `width`, drawn from `pos`. Returns its height.
pub fn wrapped(ui: &Ui, pos: egui::Pos2, width: f32, text: &str, colour: Color32) -> f32 {
    let galley =
        ui.painter().layout(text.to_string(), FontId::proportional(TEXT_SIZE), colour, width);
    let h = galley.size().y;
    ui.painter().galley(pos, galley, colour);
    h
}

/// A slider from 0 to 1, like PoB's. `divisions` over 1 draws a mark between the parts (an
/// affix's tiers).
///
/// Returns the response, the place under the pointer (for a tooltip) and, while the user drags
/// or clicks, the new value.
pub fn slider(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    value: f64,
    divisions: usize,
) -> (Response, Option<f64>, Option<f64>) {
    let id = ui.scope_id().with(("slider", id_salt));
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let hot = resp.hovered() || resp.dragged();
    frame_box(ui, rect, if hot { BORDER_HOT } else { BORDER }, FILL);
    let knob = rect.height() - 2.0;
    let left = rect.left() + 1.0 + knob / 2.0;
    let travel = rect.width() - 2.0 - knob;
    if divisions > 1 {
        for d in 0..=divisions {
            let x = left + travel * d as f32 / divisions as f32;
            let mark = [pos2(x, rect.top() + 1.0), pos2(x, rect.bottom() - 1.0)];
            ui.painter().line_segment(mark, (2.0, BORDER_OFF));
        }
    }
    let at = |p: egui::Pos2| f64::from(((p.x - left) / travel).clamp(0.0, 1.0));
    let pointer = resp.hover_pos().or_else(|| resp.interact_pointer_pos()).map(at);
    let changed = if resp.dragged() || resp.clicked() {
        resp.interact_pointer_pos().map(at).filter(|v| *v != value)
    } else {
        None
    };
    let x = left + travel * changed.unwrap_or(value).clamp(0.0, 1.0) as f32;
    let knob_rect = Rect::from_center_size(pos2(x, rect.center().y), vec2(knob - 2.0, knob - 2.0));
    ui.painter().rect_filled(knob_rect, 0.0, if hot { BORDER_HOT } else { BORDER });
    (resp, pointer, changed)
}
