//! Upstream PoB's controls, drawn at absolute positions like upstream lays them out.
//!
//! upstream: Classes/ButtonControl.lua, DropDownControl.lua, EditControl.lua, CheckBoxControl.lua

use eframe::egui::{self, Align2, Color32, FontId, Rect, Response, Sense, Ui, pos2, vec2};

use super::style::*;

/// Border and fill colours for a control's state (upstream `ButtonControl:Draw`).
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

fn text_colour(enabled: bool) -> Color32 {
    if enabled { Color32::WHITE } else { BORDER_OFF }
}

/// Draws a 1 px bordered box.
pub fn frame_box(ui: &Ui, rect: Rect, border: Color32, fill: Color32) {
    let p = ui.painter();
    p.rect_filled(rect, 0.0, border);
    p.rect_filled(rect.shrink(1.0), 0.0, fill);
}

/// Text size for a control of the given height (upstream draws `height - 4` px text).
fn font_for(height: f32) -> FontId {
    FontId::proportional((height - 6.0).clamp(10.0, TEXT_SIZE))
}

/// A push button. `locked` draws it as selected (upstream's mode buttons for the open tab).
pub fn button(ui: &mut Ui, rect: Rect, label: &str, enabled: bool, locked: bool) -> Response {
    let id = ui.scope_id().with(("button", label, rect.min.x as i32, rect.min.y as i32));
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (border, fill) = colours(enabled, resp.hovered() || locked, pressed);
    frame_box(ui, rect, border, fill);
    ui.painter().with_clip_rect(rect).text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font_for(rect.height()),
        text_colour(enabled),
    );
    resp
}

/// Upstream `main:DrawArrow(x, y, w, h, "DOWN")`: a small downward triangle centred at `c`.
fn down_arrow(ui: &Ui, c: egui::Pos2, size: f32, colour: Color32) {
    let h = size / 2.0;
    let points =
        vec![pos2(c.x - h, c.y - h / 2.0), pos2(c.x + h, c.y - h / 2.0), pos2(c.x, c.y + h / 2.0)];
    ui.painter().add(egui::Shape::convex_polygon(points, colour, egui::Stroke::NONE));
}

/// A drop-down list. Returns the index picked this frame, if any.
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
    .flatten()
}

/// A drop-down whose list is drawn by `contents`.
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
    ui.painter().with_clip_rect(text_rect).text(
        pos2(text_rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font_for(h),
        text_colour(enabled),
    );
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

/// A single-line text box with upstream's `prompt:` label drawn inside it.
pub fn edit(
    ui: &mut Ui,
    rect: Rect,
    id_salt: &str,
    prompt: &str,
    text: &mut String,
    hint: &str,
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
    // Reserve the frame's place below the text edit; its colour depends on the edit's state.
    let frame_idx = ui.painter().add(egui::Shape::Noop);
    let resp = ui.put(
        inner,
        egui::TextEdit::singleline(text)
            .id_salt(id_salt)
            .frame(egui::Frame::NONE)
            .font(font.clone())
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

/// A plain text label (upstream `LabelControl`), `^` colour codes supported.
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

/// A check box with its label to the left (upstream `CheckBoxControl`).
#[allow(dead_code)] // used by the Tree tab bottom bar (T9.12)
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
