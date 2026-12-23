//! The Configuration tab, laid out like Path of Building's (PoB's) Config tab.
//!
//! PoB's options (`pob_calc::config_view::config_entries`) come in sections. An option shows
//! when the last calculation found it relevant to the build (`is_relevant`), when "Show All
//! Configurations" is on, or when it holds a value other than its default (then its label is
//! red: the option has no effect). Sections flow into as many 370 px columns as fit, each in
//! the column that is shortest so far, unless the section asks for a column. Editing a value
//! writes it into the build's config inputs; the app recalculates on the next frame.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use eframe::egui::{self, Color32, FontId, Rect, pos2, text::LayoutJob, vec2};
use pob_build::config_mods::custom_line_works;
use pob_build::model::{ConfigValue, CustomModBlock};
use pob_calc::compare::BuildChange;
use pob_calc::config_view::{ConfigEntry, show_all_excluded};

use crate::compare::{CompareRequest, Comparisons, tooltip};
use crate::ui::{style, widgets as w};

/// The tab's own state, kept between frames.
#[derive(Default)]
pub struct ConfigTab {
    search: String,
    show_all: bool,
    /// How far the sections are scrolled, in pixels.
    scroll: f32,
    /// The heights of the custom modifiers' text boxes that were resized, by group.
    text_heights: HashMap<usize, f32>,
    /// The mouse wheel scrolls such a text box: the pointer is on it, and its text is longer.
    over_text: bool,
    /// Whether each custom modifier line shown works.
    lines: HashMap<String, bool>,
}

/// The section with the groups of custom modifiers. It has no options.
const CUSTOM_SECTION: &str = "Custom Modifiers";
/// A text box's height until it is resized, and the limits for that.
const TEXT_HEIGHT: f32 = 80.0;
const TEXT_HEIGHTS: std::ops::RangeInclusive<f32> = 40.0..=600.0;

/// One control to draw: its entry's index and its height.
struct Row {
    index: usize,
    height: f32,
}

/// The value an option has when the build doesn't set it (PoB's `GetDefaultState`, without
/// placeholders): the default list choice or state, else nothing ticked, zero, the first choice.
fn default_value(entry: &ConfigEntry) -> Option<ConfigValue> {
    entry.default_value().or_else(|| match entry.kind.as_str() {
        "check" => Some(ConfigValue::Bool(false)),
        "count" | "integer" | "countAllowZero" | "float" => Some(ConfigValue::Number(0.0)),
        "list" => entry.list.first().map(|(_, v)| v.clone()),
        _ => None,
    })
}

/// A number the way Lua prints it: whole numbers without a decimal point.
fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 { format!("{}", n as i64) } else { n.to_string() }
}

/// The text without PoB's colour codes, lower-cased (for search).
fn plain_lower(text: &str) -> String {
    crate::text::parse(text).into_iter().map(|(_, run)| run).collect::<String>().to_lowercase()
}

impl ConfigTab {
    /// Draws the tab. `relevant` holds, per entry, whether the last calculation found the
    /// option relevant (none before the first calculation); `placeholders` are the grey values
    /// of empty number boxes from that calculation; `config` is the build's inputs. `compare`
    /// holds the stat differences for tooltips and collects the ones still to work out.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        entries: &[ConfigEntry],
        relevant: Option<&[bool]>,
        placeholders: Option<&BTreeMap<String, ConfigValue>>,
        config: &mut BTreeMap<String, ConfigValue>,
        groups: &mut Vec<CustomModBlock>,
        compare: &mut Comparisons,
    ) {
        // Controls are placed at fixed pixel offsets from the tab's top-left corner `o`, as in
        // PoB. `at` turns an offset and size into a screen rectangle.
        let area = ui.max_rect();
        let o = area.min;
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };

        // Sections first (scrolled, clipped below the header), then the header on top.
        let top = 60.0;
        let clip = Rect::from_min_max(o + vec2(0.0, top), area.max);
        let layout = self.layout(entries, relevant, config, groups.len(), area.width());
        let content = layout.iter().map(|s| s.2 + s.3).fold(0.0_f32, f32::max) + 40.0;
        let wheel = ui.interact(clip, ui.scope_id().with("config_scroll"), egui::Sense::hover());
        if wheel.contains_pointer() && !std::mem::take(&mut self.over_text) {
            self.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.scroll = self.scroll.clamp(0.0, (content - clip.height()).max(0.0));
        let mut sections_ui = ui.new_child(egui::UiBuilder::new().max_rect(clip));
        sections_ui.set_clip_rect(clip);
        for (title, rows, y, height, x) in &layout {
            let sx = o.x + x;
            let sy = o.y + top + y - self.scroll;
            let rect = Rect::from_min_size(pos2(sx, sy), vec2(360.0, *height));
            w::section(&sections_ui, rect, title);
            let mut cy = sy + 14.0;
            if title == CUSTOM_SECTION {
                self.custom_groups(&mut sections_ui, pos2(sx + 8.0, cy), groups, compare);
                continue;
            }
            for row in rows {
                let entry = &entries[row.index];
                let shown_inner = relevant.is_some_and(|r| r[row.index])
                    || (self.show_all && !show_all_excluded(entry));
                let placeholder = entry
                    .var
                    .as_ref()
                    .and_then(|v| placeholders.and_then(|p| p.get(v)))
                    .or(entry.default_placeholder.as_ref());
                draw_control(
                    &mut sections_ui,
                    entry,
                    (sx, cy + 2.0),
                    shown_inner,
                    placeholder,
                    config,
                    compare,
                );
                cy += row.height.max(16.0) + 4.0;
            }
        }

        // The app draws the config set's drop-down above this.
        w::edit(ui, at(8.0, 35.0, 360.0, 20.0), "config_search", "Search", &mut self.search, "");
        let label = if self.show_all {
            "Hide Ineligible Configurations"
        } else {
            "Show All Configurations"
        };
        if w::button(ui, at(378.0, 35.0, 200.0, 20.0), label, true, false)
            .on_hover_text(
                "Show options that don't affect this build, apart from ones tied to a skill.",
            )
            .clicked()
        {
            self.show_all = !self.show_all;
        }
    }

    /// Where each shown section goes (PoB's `ConfigTab:Draw` layout): title, rows, y and
    /// height (relative to the top of the sections) and x.
    fn layout(
        &self,
        entries: &[ConfigEntry],
        relevant: Option<&[bool]>,
        config: &BTreeMap<String, ConfigValue>,
        groups: usize,
        width: f32,
    ) -> Vec<(String, Vec<Row>, f32, f32, f32)> {
        let search = self.search.trim().to_lowercase();
        // Group the entries under their section headings.
        let mut sections: Vec<(String, Option<u32>, Vec<Row>)> = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            if let Some(title) = &entry.section {
                sections.push((title.clone(), entry.col, Vec::new()));
                continue;
            }
            let Some((_, _, rows)) = sections.last_mut() else { continue };
            let label = entry.label.as_deref().unwrap_or_default();
            if !search.is_empty() && !plain_lower(label).contains(&search) {
                continue;
            }
            let shown_inner =
                relevant.is_some_and(|r| r[i]) || (self.show_all && !show_all_excluded(entry));
            // A value other than the default keeps the option on screen (in red).
            let changed = entry.var.as_ref().is_some_and(|var| {
                config.get(var).is_some_and(|cur| Some(cur) != default_value(entry).as_ref())
            });
            if shown_inner || changed {
                let height = match entry.kind.as_str() {
                    "check" | "count" | "integer" | "countAllowZero" | "float" => 18.0,
                    _ => 16.0,
                };
                rows.push(Row { index: i, height });
            }
        }
        let max_col = (((width - 10.0) / 370.0).floor() as usize).max(1);
        let mut col_y = vec![0.0_f32; max_col];
        let mut out = Vec::new();
        for (title, col, rows) in sections {
            let custom = title == CUSTOM_SECTION;
            if rows.is_empty() && !custom {
                continue;
            }
            let mut height = 20.0 + rows.iter().map(|r| r.height.max(16.0) + 4.0).sum::<f32>();
            if custom {
                height += 24.0 + (0..groups).map(|i| self.group_height(i) + 4.0).sum::<f32>();
            }
            let height = height.max(32.0);
            // The section's own column if it fits, else the shortest column.
            let wanted = col.map(|c| c as usize).filter(|c| (1..=max_col).contains(c));
            let column = match wanted {
                Some(c) => c - 1,
                None => (0..max_col).min_by(|a, b| col_y[*a].total_cmp(&col_y[*b])).unwrap_or(0),
            };
            let y = col_y[column] + 18.0;
            col_y[column] += height + 18.0;
            out.push((title, rows, y, height, 10.0 + column as f32 * 370.0));
        }
        out
    }

    /// The height of a group of custom modifiers: a row of controls and the text box.
    fn group_height(&self, group: usize) -> f32 {
        22.0 + self.text_heights.get(&group).unwrap_or(&TEXT_HEIGHT) + 4.0
    }

    /// Draws the groups of custom modifiers from `corner` down (PoB's `CustomModBlockControl`).
    fn custom_groups(
        &mut self,
        ui: &mut egui::Ui,
        corner: egui::Pos2,
        groups: &mut Vec<CustomModBlock>,
        compare: &mut Comparisons,
    ) {
        let add = Rect::from_min_size(corner, vec2(120.0, 20.0));
        if w::button(ui, add, "^7Add Mod Group", true, false).clicked() {
            let title = format!("Group {}", groups.len() + 1);
            groups.push(CustomModBlock { title, enabled: true, text: String::new() });
        }
        let mut top = corner.y + 24.0;
        let mut deleted = None;
        for (i, group) in groups.iter_mut().enumerate() {
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(pos2(corner.x + x, top + y), vec2(width, height))
            };
            if w::button(ui, at(0.0, 0.0, 20.0, 18.0), "^1X", true, false)
                .on_hover_text("Delete this group.")
                .clicked()
            {
                deleted = Some(i);
            }
            let id = format!("mod_group_{i}");
            w::edit(ui, at(26.0, 0.0, 222.0, 18.0), &id, "", &mut group.title, "");
            w::button(ui, at(254.0, 0.0, 58.0, 18.0), "Add Mod", false, false)
                .on_disabled_hover_text(
                    "The list of modifiers isn't available yet. Type them below.",
                );
            let check = at(326.0, 0.0, 18.0, 18.0);
            let resp =
                ui.push_id(&id, |ui| w::checkbox(ui, check, "", &mut group.enabled, true)).inner;
            let request = CompareRequest::Change(BuildChange::ToggleModGroup(i));
            tooltip(&resp, "", compare, Some(request));

            let height = self.group_height(i) - 26.0;
            self.group_text(ui, at(0.0, 22.0, 344.0, height), i, &mut group.text);
            top += height + 30.0;
        }
        if let Some(i) = deleted {
            groups.remove(i);
            // There is always a group to type in.
            if groups.is_empty() {
                groups.push(CustomModBlock::first(""));
            }
            self.text_heights.clear();
        }
    }

    /// Draws a group's text box. While it isn't typed in, lines that work are blue and the others
    /// red. Its corner can be dragged to make it taller.
    fn group_text(&mut self, ui: &mut egui::Ui, rect: Rect, group: usize, text: &mut String) {
        let id = egui::Id::unique(("mod_group_text", group));
        let typing = ui.memory(|m| m.has_focus(id));
        let hovered = ui.rect_contains_pointer(rect);
        let border = if typing || hovered { style::BORDER_HOT } else { style::BORDER };
        w::frame_box(ui, rect, border, style::FILL);
        if self.lines.len() > 1000 {
            self.lines.clear();
        }
        let lines = &mut self.lines;
        // The text box calls this to lay out its text.
        let mut layouter =
            |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| -> Arc<egui::Galley> {
                let mut job = LayoutJob::default();
                job.wrap.max_width = wrap;
                for line in text.as_str().split_inclusive('\n') {
                    let colour = if typing {
                        Color32::WHITE
                    } else {
                        let line = line.trim_end_matches('\n');
                        let known = lines.get(line).copied();
                        let works = known.unwrap_or_else(|| {
                            let works = custom_line_works(line);
                            lines.insert(line.to_string(), works);
                            works
                        });
                        if works { WORKS } else { UNKNOWN }
                    };
                    let font = FontId::proportional(style::TEXT_SIZE);
                    job.append(line, 0.0, egui::TextFormat::simple(font, colour));
                }
                ui.fonts_mut(|f| f.layout_job(job))
            };
        let inside = rect.shrink(2.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inside));
        child.set_clip_rect(inside.intersect(ui.clip_rect()));
        let scroll = egui::ScrollArea::vertical().id_salt(id).auto_shrink(false);
        let output = scroll.show(&mut child, |ui| {
            let edit = egui::TextEdit::multiline(text).id(id).frame(egui::Frame::NONE);
            ui.add_sized(ui.available_size(), edit.layouter(&mut layouter))
        });
        if output.inner.changed() {
            text.retain(|c| !c.is_control() || matches!(c, '\t' | '\n'));
        }
        self.over_text |= hovered && output.content_size.y > inside.height() + 1.0;

        let corner = Rect::from_min_max(rect.max - vec2(12.0, 12.0), rect.max);
        let grip = ui.interact(corner, id.with("resize"), egui::Sense::drag());
        for inset in [3.0, 7.0] {
            let ends = [rect.max - vec2(inset, 2.0), rect.max - vec2(2.0, inset)];
            ui.painter().line_segment(ends, (1.0, style::BORDER));
        }
        if grip.hovered() || grip.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if let Some(pointer) = grip.interact_pointer_pos().filter(|_| grip.dragged()) {
            let height = pointer.y - rect.top();
            let height = height.clamp(*TEXT_HEIGHTS.start(), *TEXT_HEIGHTS.end());
            self.text_heights.insert(group, height);
        }
    }
}

/// PoB's colours for custom modifier lines that work and that don't.
const WORKS: Color32 = Color32::from_rgb(0x88, 0x88, 0xFF);
const UNKNOWN: Color32 = Color32::from_rgb(0xF0, 0x50, 0x50);

/// Draws one option at `(sx, y)` (the section's left edge, the row's top), and applies an edit
/// to `config`. `placeholder` is the grey value of an empty number box.
fn draw_control(
    ui: &mut egui::Ui,
    entry: &ConfigEntry,
    (sx, y): (f32, f32),
    shown_inner: bool,
    placeholder: Option<&ConfigValue>,
    config: &mut BTreeMap<String, ConfigValue>,
    compare: &mut Comparisons,
) {
    let rect = Rect::from_min_size(pos2(sx + 234.0, y), control_size(entry));
    let var = entry.var.clone().unwrap_or_default();
    let default = default_value(entry);
    let current = config.get(&var).cloned();
    // Set to something else than the default but not relevant: shown in red.
    let invalid = !shown_inner && current.is_some() && current != default;

    // The label, right-aligned against the control: 14 px text in PoB, 12 px if it is long.
    if let Some(label) = &entry.label {
        let mut size = 14.0 * style::TEXT_SIZE / 16.0;
        if w::coded_text_width(ui, label, size) > 228.0 {
            size = 12.0 * style::TEXT_SIZE / 16.0;
        }
        let text = if invalid {
            format!(
                "^xDD0022{}",
                crate::text::parse(label).into_iter().map(|(_, r)| r).collect::<String>()
            )
        } else {
            format!("^7{label}")
        };
        let x = rect.left() - 4.0 - w::coded_text_width(ui, &text, size);
        let clip = ui.clip_rect();
        w::coded_text(ui, pos2(x, rect.center().y), &text, size, clip);
    }
    if entry.var.is_none() {
        return;
    }
    // What the tooltip says before the stat differences, which an option without effect and
    // the number boxes don't get (a typed number applies at once).
    let mut text = entry.tooltip.clone().unwrap_or_default();
    if invalid {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(
            "^xDD0022This config option is conditional with missing source and is invalid.",
        );
    }
    draw_input(ui, entry, rect, "config", &text, placeholder, config, compare, !invalid);
}

/// The size of an option's control.
pub(super) fn control_size(entry: &ConfigEntry) -> egui::Vec2 {
    match entry.kind.as_str() {
        "check" => vec2(18.0, 18.0),
        "count" | "integer" | "countAllowZero" | "float" => vec2(90.0, 18.0),
        "list" => vec2(118.0, 16.0),
        _ => vec2(16.0, 16.0),
    }
}

/// Draws an option's control in `rect` and applies an edit to `config`. `salt` tells the controls
/// of one build from another's, `text` is the tooltip, and `stats` adds the stat differences to it.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_input(
    ui: &mut egui::Ui,
    entry: &ConfigEntry,
    rect: Rect,
    salt: &str,
    text: &str,
    placeholder: Option<&ConfigValue>,
    config: &mut BTreeMap<String, ConfigValue>,
    compare: &mut Comparisons,
    stats: bool,
) {
    let var = entry.var.clone().unwrap_or_default();
    let value = config.get(&var).cloned().or_else(|| default_value(entry));
    let change = |value: ConfigValue| {
        let change = BuildChange::Config { var: var.clone(), value };
        stats.then_some(CompareRequest::Change(change))
    };
    let response = match entry.kind.as_str() {
        "check" => {
            let mut on = matches!(value, Some(ConfigValue::Bool(true)));
            // The box makes its id from its label, which is empty here (the label is drawn
            // above), so each option gives it an id of its own.
            let id = (salt, &var);
            let resp = ui.push_id(id, |ui| w::checkbox(ui, rect, "", &mut on, true)).inner;
            if resp.clicked() {
                config.insert(var.clone(), ConfigValue::Bool(on));
            }
            tooltip(&resp, text, compare, change(ConfigValue::Bool(!on)));
            None
        }
        "list" => {
            let labels: Vec<&str> = entry.list.iter().map(|(l, _)| l.as_str()).collect();
            let selected = entry
                .list
                .iter()
                .position(|(_, v)| Some(v) == value.as_ref())
                .or(entry.default_index.map(|i| i.saturating_sub(1)));
            let id = format!("{salt}_{var}");
            let picked = w::dropdown_tips(ui, rect, &id, &labels, selected, true, |i, row| {
                let request =
                    if Some(i) == selected { None } else { change(entry.list[i].1.clone()) };
                tooltip(row, text, compare, request);
            });
            if let Some(i) = picked
                && Some(i) != selected
            {
                config.insert(var.clone(), entry.list[i].1.clone());
            }
            None
        }
        kind => {
            // The box shows the input, or the placeholder in grey when there is none.
            let id = egui::Id::unique(("config_text", salt, &var));
            let mut typed =
                ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| match config.get(&var) {
                    Some(ConfigValue::Number(n)) => number_text(*n),
                    _ => String::new(),
                });
            let hint = match placeholder {
                Some(ConfigValue::Number(n)) => number_text(*n),
                _ => String::new(),
            };
            let resp = w::edit(ui, rect, &format!("{salt}_{var}"), "", &mut typed, &hint);
            if resp.changed() {
                // PoB's filters: digits; a minus sign too for integers; a decimal point for floats.
                typed.retain(|c| {
                    c.is_ascii_digit()
                        || (c == '-' && matches!(kind, "integer" | "countAllowZero"))
                        || (c == '.' && kind == "float")
                });
                typed.truncate(10);
                match typed.parse::<f64>() {
                    Ok(n) => config.insert(var.clone(), ConfigValue::Number(n)),
                    Err(_) => config.remove(&var),
                };
            }
            if resp.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, typed));
            } else {
                ui.data_mut(|d| d.remove::<String>(id));
            }
            Some(resp)
        }
    };
    if let Some(resp) = response {
        tooltip(&resp, text, compare, None);
    }
}
