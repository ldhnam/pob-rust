//! The Compare tab's pages (but the tree): stats, socket groups, items, calcs and configuration.
//!
//! Each page has a row of controls and names that stays, and a part that scrolls below it. The rows
//! come from `pob_calc::build_compare`, with their colours.

use eframe::egui::{self, FontFamily, FontId, Pos2, Rect, Vec2, pos2, vec2};
use pob_build::sets::SetKind;
use pob_calc::build_compare::{
    CalcsSection, ConfigSection, SlotItem, StatRow, config_rows, only_different,
};

use super::{Action, CompareTab, NAME_SIZE, OPEN, OTHER, OpenBuild, choice};
use crate::compare::{CompareRequest, tooltip};
use crate::tabs::calcs::{colour, label_font, size, text, text_width};
use crate::tabs::config::{control_size, draw_input};
use crate::ui::{style, widgets as w};

const TEXT: f32 = style::TEXT_SIZE;
/// PoB's 14 px text in our font.
const SMALL: f32 = 12.0;
/// The space between the two builds' columns.
const GAP: f32 = 48.0;

/// Draws a part that scrolls, below `top`. `contents` gets its top left corner and returns its
/// size. Returns how far it is scrolled to the right.
fn scrolled(
    ui: &mut egui::Ui,
    top: f32,
    id: &str,
    contents: impl FnOnce(&mut egui::Ui, Pos2) -> Vec2,
) -> f32 {
    let area = Rect::from_min_max(ui.max_rect().min + vec2(0.0, top), ui.max_rect().max);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(area));
    child.set_clip_rect(area.intersect(ui.clip_rect()));
    let scroll = egui::ScrollArea::both().id_salt(id).auto_shrink(false);
    let output = scroll.show(&mut child, |ui| {
        let origin = ui.max_rect().min;
        let size = contents(ui, origin);
        // All is drawn at fixed places; this tells the scroll area how much it is.
        let end = Rect::from_min_size(origin + size, vec2(1.0, 1.0));
        ui.allocate_rect(end, egui::Sense::hover());
    });
    output.state.clamped_offset().x
}

/// A line of colour-coded text with its top left at `pos`, unless it's scrolled out of view.
fn line(ui: &egui::Ui, pos: Pos2, text: &str, size: f32) {
    let clip = ui.clip_rect();
    if pos.y < clip.bottom() && pos.y + 20.0 > clip.top() {
        w::label(ui, pos, text, size);
    }
}

fn rule(ui: &egui::Ui, y: f32) {
    let area = ui.max_rect();
    let rect = Rect::from_min_size(pos2(area.left() + 4.0, y), vec2(area.width() - 8.0, 2.0));
    ui.painter().rect_filled(rect, 0.0, style::grey(0.5));
}

impl CompareTab {
    /// The names of both builds in their colours.
    fn names(&self, open: &str) -> [String; 2] {
        let other = self.builds.get(self.active).map_or("", |b| b.label.as_str());
        [format!("{OPEN}{open}"), format!("{OTHER}{other}")]
    }

    /// The stats of both builds and the change from yours to the other.
    pub(super) fn summary(&mut self, ui: &mut egui::Ui, open: &OpenBuild<'_>) {
        let Some(result) = &self.result else { return };
        let o = ui.max_rect().min;
        let names = self.names(open.name);
        let width = |ui: &egui::Ui, text: &str, size| w::coded_text_width(ui, text, size);
        // PoB's columns: the values end at these.
        let first = 440.0;
        let second = (first + width(ui, &names[1], NAME_SIZE) + 16.0).max(580.0);
        let heads = [
            (10.0, "^7Stat"),
            (first - width(ui, &names[0], NAME_SIZE), names[0].as_str()),
            (second - width(ui, &names[1], NAME_SIZE), names[1].as_str()),
            (second + 20.0, "^7Difference"),
        ];
        for (x, text) in heads {
            w::label(ui, o + vec2(x, 6.0), text, NAME_SIZE);
        }
        rule(ui, o.y + 28.0);
        let tooltip = |id: u32| {
            let ((view, _), (_, tree)) = (open.tree.as_ref()?, self.tree.as_ref()?);
            view.other_tooltip(tree, id)
        };
        let report = &mut self.report;
        scrolled(ui, 32.0, "cmp_summary", |ui, o| {
            let mut y = 4.0;
            for row in &result.comparison.stats {
                let StatRow::Stat { label, values, difference } = row else {
                    y += 6.0;
                    continue;
                };
                line(ui, o + vec2(10.0, y), &format!("{label}^7:"), TEXT);
                for (value, right) in values.iter().zip([first, second]) {
                    line(ui, o + vec2(right - width(ui, value, TEXT), y), value, TEXT);
                }
                if let Some(difference) = difference {
                    line(ui, o + vec2(second + 20.0, y), difference, TEXT);
                }
                y += 17.0;
            }
            y += 16.0;
            rule(ui, o.y + y);
            y += 10.0;
            y += report.ui(ui, o + vec2(0.0, y), &tooltip);
            vec2((second + 180.0).max(760.0), y + 20.0)
        });
    }

    /// The socket groups, each next to the one of the other build that is most like it.
    pub(super) fn skills(&self, ui: &mut egui::Ui, open: &str) {
        let Some(result) = &self.result else { return };
        let o = ui.max_rect().min;
        let names = self.names(open);
        let groups = &result.comparison.groups;
        let first = groups.iter().filter_map(|pair| pair.sides[0].as_ref());
        let widest = first
            .flat_map(|group| std::iter::once(&group.title).chain(&group.gems))
            .map(|text| w::coded_text_width(ui, text, TEXT + 1.0) + 28.0)
            .fold(w::coded_text_width(ui, &names[0], NAME_SIZE) + 10.0, f32::max);
        let column = widest + GAP;
        let scroll = scrolled(ui, 28.0, "cmp_skills", |ui, o| {
            let mut y = 4.0;
            for (i, pair) in groups.iter().enumerate() {
                if i > 0 {
                    rule_at(ui, o.y + y);
                    y += 2.0;
                }
                let mut end = y;
                for (side, group) in pair.sides.iter().enumerate() {
                    let Some(group) = group else { continue };
                    let x = 10.0 + side as f32 * column;
                    line(ui, o + vec2(x, y), &group.title, TEXT + 1.0);
                    for (i, gem) in group.gems.iter().enumerate() {
                        line(ui, o + vec2(x + 18.0, y + 18.0 * (i + 1) as f32), gem, TEXT);
                    }
                    end = end.max(y + 18.0 * (group.gems.len() + 1) as f32);
                }
                y = end + 6.0;
            }
            vec2(column * 2.0, y + 20.0)
        });
        for (side, name) in names.iter().enumerate() {
            let x = 10.0 + side as f32 * column - scroll;
            w::label(ui, o + vec2(x, 4.0), name, NAME_SIZE);
        }
        rule(ui, o.y + 24.0);
    }

    /// Both items of every slot.
    pub(super) fn items(&mut self, ui: &mut egui::Ui, open: &mut OpenBuild<'_>) -> Option<Action> {
        let mut action = None;
        let names = self.names(open.name);
        let o = ui.max_rect().min;
        let expanded = self.expanded;
        let rows = &self.result.as_ref()?.comparison.items;
        let other = self.builds.get_mut(self.active)?;
        let texts = other.data.items.clone();

        let label_width = rows
            .iter()
            .map(|row| w::coded_text_width(ui, &format!("^7{}:", row.label), TEXT))
            .fold(0.0, f32::max);
        let box_x = 10.0 + label_width + 6.0;
        let column = if expanded {
            let lines = rows.iter().filter_map(|row| row.items[0].as_ref());
            let lines = lines.flat_map(|item| item.card.iter().flatten());
            let widest = lines.map(|l| w::coded_text_width(ui, l, SMALL)).fold(320.0, f32::max);
            20.0 + widest + 10.0 + GAP
        } else {
            box_x + BOX + 8.0 + 90.0 + GAP / 2.0
        };
        let scroll = scrolled(ui, 80.0, "cmp_items", |ui, o| {
            let mut y = 4.0;
            let mut jewels = false;
            for row in rows {
                if row.node.is_some() && !jewels {
                    jewels = true;
                    y += 20.0;
                    // Jewels depend on the tree, so it can be chosen here too.
                    let row_y = o.y + y;
                    for (side, x) in [10.0, column + 10.0].into_iter().enumerate() {
                        let at = pos2(o.x + x, row_y);
                        w::label(ui, at + vec2(0.0, 2.0), "^7Tree set:", TEXT);
                        let rect = Rect::from_min_size(at + vec2(64.0, 0.0), vec2(216.0, 20.0));
                        if side == 1 {
                            other.set_choice(ui, rect, "cmp_jewels", SetKind::Tree, open.data);
                        } else if let Some(i) = choice(ui, rect, "cmp_open_jewels", &open.trees) {
                            action = Some(Action::Select(SetKind::Tree, i));
                        }
                    }
                    y += 28.0;
                    line(ui, o + vec2(10.0, y), "^7-- Jewels --", TEXT);
                    y += 20.0;
                }
                let unallocated = |item: &Option<SlotItem>| {
                    let warn = item.as_ref().is_some_and(|item| item.unallocated);
                    if warn { "^xFF9922  (tree missing allocated node)" } else { "" }
                };
                let [own, theirs] = &row.items;
                let mut label = format!("^7{}:", row.label);
                if expanded {
                    label.push_str(unallocated(own));
                }
                line(ui, o + vec2(10.0, y + 2.0), &label, TEXT);
                let buttons_x;
                let start = y;
                if expanded {
                    let x = 10.0 + w::coded_text_width(ui, &label, TEXT) + 8.0;
                    line(ui, o + vec2(x, y + 3.0), &row.difference, SMALL);
                    buttons_x = column + 20.0;
                    let ends = [(20.0, own), (column + 20.0, theirs)].map(|(x, item)| {
                        let mut y = start + 24.0;
                        let Some(item) = item else {
                            line(ui, o + vec2(x, y), "^8(empty)", SMALL);
                            return y + 16.0;
                        };
                        for (i, group) in item.card.iter().enumerate() {
                            y += if i > 0 { 6.0 } else { 0.0 };
                            for text in group {
                                line(ui, o + vec2(x, y), text, SMALL);
                                y += 16.0;
                            }
                        }
                        y
                    });
                    y = ends[0].max(ends[1]) + 8.0;
                    let divider = Rect::from_min_max(
                        o + vec2(column, start + 24.0),
                        o + vec2(column + 1.0, y - 8.0),
                    );
                    ui.painter().rect_filled(divider, 0.0, style::grey(0.33));
                } else {
                    for (x, item) in [(box_x, own), (column + 10.0, theirs)] {
                        let rect = Rect::from_min_size(o + vec2(x, y), vec2(BOX, 20.0));
                        item_box(ui, rect, item.as_ref(), unallocated(item));
                    }
                    let x = box_x + BOX + 8.0;
                    line(ui, o + vec2(x, y + 3.0), &row.difference, SMALL);
                    buttons_x = column + 10.0 + BOX + 8.0;
                    y += 22.0;
                }
                let raw = theirs.as_ref().and_then(|i| texts.iter().find(|t| t.id == i.id));
                let Some(raw) = raw else { continue };
                let button = |i: f32| {
                    let at = o + vec2(buttons_x + i * 64.0, start + 1.0);
                    Rect::from_min_size(at, vec2(60.0, 18.0))
                };
                if !ui.clip_rect().intersects(button(0.0)) {
                    continue;
                }
                let copy = |slot| Action::CopyItem { text: raw.text.clone(), slot };
                if w::button(ui, button(0.0), "Buy", true, false)
                    .on_hover_text("Searches for an item like this one on the trade site.")
                    .clicked()
                {
                    action =
                        Some(Action::BuyItem { text: raw.text.clone(), slot: row.slot.clone() });
                }
                if w::button(ui, button(1.0), "Copy", true, false)
                    .on_hover_text("Adds this item to your build.")
                    .clicked()
                {
                    action = Some(copy(None));
                }
                let equip = w::button(ui, button(2.0), "Equip", !row.missing, false);
                if row.missing {
                    equip.on_disabled_hover_text("Your build doesn't have this slot.");
                    continue;
                }
                let request = CompareRequest::Item {
                    id: None,
                    text: raw.text.clone(),
                    slot: Some(row.slot.clone()),
                };
                tooltip(
                    &equip,
                    "^7Adds this item to your build and equips it.",
                    open.compare,
                    Some(request),
                );
                if equip.clicked() {
                    action = Some(copy(Some(row.slot.clone())));
                }
            }
            vec2(column + 10.0 + BOX + 214.0, y + 20.0)
        });

        let toggle = Rect::from_min_size(o + vec2(114.0, 6.0), vec2(20.0, 20.0));
        w::checkbox(ui, toggle, "Expanded mode", &mut self.expanded, true)
            .on_hover_text("Shows the items' stats, with + for what only one of them has.");
        for (side, name) in names.iter().enumerate() {
            let at = o + vec2(10.0 + side as f32 * column - scroll, 30.0);
            w::label(ui, at, name, NAME_SIZE);
            w::label(ui, at + vec2(0.0, 23.0), "^7Item set:", TEXT);
            let rect = Rect::from_min_size(at + vec2(64.0, 21.0), vec2(216.0, 20.0));
            if side == 1 {
                let other = &mut self.builds[self.active];
                other.set_choice(ui, rect, "cmp_items", SetKind::Items, open.data);
            } else if let Some(i) = choice(ui, rect, "cmp_open_items", &open.item_sets) {
                action = Some(Action::Select(SetKind::Items, i));
            }
        }
        rule(ui, o.y + 76.0);
        action
    }

    /// The Calcs tab's rows with both builds' values.
    pub(super) fn calcs(&mut self, ui: &mut egui::Ui, open: &str) {
        let Some(result) = &self.result else { return };
        let area = ui.max_rect();
        let sections = only_different(&result.comparison.calcs, !self.show_same);
        // PoB's columns: up to 400 pixels, as many as fit.
        let columns = (((area.width() - 14.0) / (CARD + 8.0)).floor() as usize).max(1);
        scrolled(ui, 30.0, "cmp_calcs", |ui, o| {
            let mut ends = vec![2.0_f32; columns];
            for section in &sections {
                let lines = section.subsections.iter().map(|s| s.rows.len()).filter(|n| *n > 0);
                let rows: f32 = lines.map(|n| n as f32 * 18.0 + 2.0).sum();
                let height = 2.0 + 22.0 * section.subsections.len() as f32 + rows;
                let shortest = (0..columns).min_by(|a, b| ends[*a].total_cmp(&ends[*b]));
                let column = shortest.unwrap_or(0);
                let at = o + vec2(4.0 + column as f32 * (CARD + 8.0), ends[column]);
                ends[column] += height + 8.0;
                let card = Rect::from_min_size(at, vec2(CARD, height));
                if card.intersects(ui.clip_rect()) {
                    calcs_card(ui, card, section);
                }
            }
            if sections.is_empty() {
                line(ui, o + vec2(10.0, 10.0), "^7Everything is the same.", TEXT);
            }
            vec2(columns as f32 * (CARD + 8.0), ends.into_iter().fold(0.0, f32::max) + 20.0)
        });
        let toggle = Rect::from_min_size(area.min + vec2(156.0, 5.0), vec2(20.0, 20.0));
        let mut only = !self.show_same;
        w::checkbox(ui, toggle, "Show only differences", &mut only, true);
        self.show_same = !only;
        let text = self.names(open).join("  ^8|  ");
        w::label(ui, area.min + vec2(196.0, 6.0), &text, NAME_SIZE);
    }

    /// The options of both builds, those with different values first. Both can be edited.
    pub(super) fn config(&mut self, ui: &mut egui::Ui, open: &mut OpenBuild<'_>) -> Option<Action> {
        let mut action = None;
        let names = self.names(open.name);
        let area = ui.max_rect();
        let o = area.min;
        let result = self.result.as_ref()?;
        let other = &mut self.builds.get_mut(self.active)?.data.config;
        let sections = config_rows(
            open.entries,
            [&*open.config, &*other],
            &result.comparison.config_relevant,
            self.show_all_options,
            &self.config_search,
        );
        let height = |section: &ConfigSection| 28.0 + 22.0 * section.rows.len() as f32;
        let columns = (((area.width() - 10.0) / (SECTION + 10.0)).floor() as usize).max(1);
        scrolled(ui, 82.0, "cmp_config", |ui, o| {
            let mut ends = vec![0.0_f32; columns];
            for section in &sections {
                // Its own column if it still fits there, else the shortest one.
                let height = height(section);
                let own = section.col.map(|c| (c as usize).saturating_sub(1));
                let fits =
                    |c: &usize| *c < columns && ends[*c] + height + 28.0 <= area.height() - 82.0;
                let shortest = || (0..columns).min_by(|a, b| ends[*a].total_cmp(&ends[*b]));
                let column = own.filter(fits).or_else(shortest).unwrap_or(0);
                let at = o + vec2(10.0 + column as f32 * (SECTION + 10.0), ends[column] + 24.0);
                ends[column] += height + 24.0;
                let differences = section.rows.iter().filter(|row| row.differs).count();
                let title = match differences {
                    0 => section.name.clone(),
                    n => format!("{}  ({n} diff)", section.name),
                };
                w::section(ui, Rect::from_min_size(at, vec2(SECTION, height)), &title);
                for (i, row) in section.rows.iter().enumerate() {
                    let entry = &open.entries[row.entry];
                    let at = at + vec2(0.0, 20.0 + 22.0 * i as f32);
                    let whole = Rect::from_min_size(at + vec2(3.0, 0.0), vec2(SECTION - 6.0, 22.0));
                    if !whole.intersects(ui.clip_rect()) {
                        continue;
                    }
                    if row.differs {
                        let brown = egui::Color32::from_rgb(46, 36, 20);
                        ui.painter().rect_filled(whole, 0.0, brown);
                    }
                    let label = format!("^7{}", entry.label.as_deref().unwrap_or_default());
                    let clip = Rect::from_min_size(at + vec2(10.0, 0.0), vec2(220.0, 22.0));
                    let size = w::fitting_size(ui, &label, SMALL, clip.width());
                    let clip = clip.intersect(ui.clip_rect());
                    w::coded_text(ui, at + vec2(10.0, 11.0), &label, size, clip);
                    let tip = entry.tooltip.as_deref().unwrap_or_default();
                    let placeholder = |side: usize| {
                        let made =
                            entry.var.as_ref().and_then(|v| result.placeholders[side].get(v));
                        made.or(entry.default_placeholder.as_ref())
                    };
                    let input = |x: f32| {
                        let size = control_size(entry);
                        Rect::from_min_size(at + vec2(x, 11.0 - size.y / 2.0), size)
                    };
                    let (rect, grey) = (input(234.0), placeholder(0));
                    let (config, compare) = (&mut *open.config, &mut *open.compare);
                    draw_input(ui, entry, rect, "cmp_open", tip, grey, config, compare, true);
                    let (rect, grey) = (input(400.0), placeholder(1));
                    draw_input(ui, entry, rect, "cmp_other", tip, grey, other, compare, false);
                }
            }
            vec2(columns as f32 * (SECTION + 10.0), ends.into_iter().fold(0.0, f32::max) + 24.0)
        });

        let at =
            |x: f32, y: f32, width: f32| Rect::from_min_size(o + vec2(x, y), vec2(width, 20.0));
        if w::button(ui, at(10.0, 6.0, 240.0), "Copy Config from Compare Build", true, false)
            .on_hover_text("Sets your options to the other build's.")
            .clicked()
        {
            open.config.extend(other.iter().map(|(var, value)| (var.clone(), value.clone())));
        }
        let label = if self.show_all_options {
            "Hide Ineligible Configurations"
        } else {
            "Show All Configurations"
        };
        if w::button(ui, at(258.0, 6.0, 200.0), label, true, false).clicked() {
            self.show_all_options = !self.show_all_options;
        }
        let search = &mut self.config_search;
        w::edit(ui, at(10.0, 30.0, 240.0), "cmp_config_search", "Search", search, "");
        w::label(ui, o + vec2(258.0, 32.0), "^7Config set:", TEXT);
        if let Some(i) = choice(ui, at(334.0, 30.0, 210.0), "cmp_open_config", &open.config_sets) {
            action = Some(Action::Select(SetKind::Config, i));
        }
        let right = 402.0 - w::coded_text_width(ui, &names[0], NAME_SIZE);
        w::label(ui, o + vec2(right, 56.0), &names[0], NAME_SIZE);
        w::label(ui, o + vec2(410.0, 56.0), &names[1], NAME_SIZE);
        rule(ui, o.y + 78.0);
        action
    }
}

/// The widths of the item boxes, the calcs cards and the config sections.
const BOX: f32 = 310.0;
const CARD: f32 = 385.0;
const SECTION: f32 = 560.0;

/// A thin line across the whole part that scrolls.
fn rule_at(ui: &egui::Ui, y: f32) {
    let clip = ui.clip_rect();
    let rect = Rect::from_min_size(pos2(clip.left(), y), vec2(clip.width(), 1.0));
    ui.painter().rect_filled(rect, 0.0, style::grey(0.3));
}

/// An item's name in a box, with the whole item as its tooltip.
fn item_box(ui: &mut egui::Ui, rect: Rect, item: Option<&SlotItem>, warning: &str) {
    if !rect.intersects(ui.clip_rect()) {
        return;
    }
    let id = ui.scope_id().with(("item_box", rect.min.x as i32, rect.min.y as i32));
    let resp = ui.interact(rect, id, egui::Sense::hover());
    let hot = resp.hovered() && item.is_some();
    let border = if hot { style::BORDER_HOT } else { style::BORDER };
    w::frame_box(ui, rect, border, style::FILL);
    let clip = rect.shrink(2.0).intersect(ui.clip_rect());
    let text = item.map_or("^8(empty)".into(), |item| format!("{}{warning}", item.name));
    w::coded_text(ui, pos2(rect.left() + 4.0, rect.center().y), &text, SMALL + 1.0, clip);
    if let Some(item) = item {
        resp.on_hover_ui_at_pointer(|ui| card_tooltip(ui, &item.card));
    }
}

/// A whole item in a tooltip, with a line between its parts.
pub(super) fn card_tooltip(ui: &mut egui::Ui, card: &[Vec<String>]) {
    ui.set_max_width(440.0);
    for (i, group) in card.iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        ui.label(crate::text::job(&group.join("\n"), TEXT));
    }
}

/// A section of the Calcs page with both builds' values.
fn calcs_card(ui: &egui::Ui, card: Rect, section: &CalcsSection) {
    let clip = ui.clip_rect();
    let p = ui.painter();
    let border = colour(&section.colour);
    p.rect_filled(card, 0.0, border);
    p.rect_filled(card.shrink(2.0), 0.0, style::grey(0.1));
    let bold = FontId::new(size(16.0), FontFamily::Name("bold".into()));
    let normal = FontId::proportional(size(16.0));
    let value_width = ((CARD - 140.0) / 2.0).floor();
    let (label_end, left) = (card.left() + 132.0, card.left());
    let across = |y: f32| Rect::from_min_size(pos2(left + 2.0, y), vec2(CARD - 4.0, 2.0));
    let mut y = card.top();
    for sub in &section.subsections {
        p.rect_filled(across(y), 0.0, border);
        let title = format!("^7{}:", sub.label);
        text(ui, left + 3.0, y + 11.0, &title, &bold, clip.intersect(card));
        if let Some([own, theirs]) = &sub.extra {
            let x = left + 3.0 + text_width(ui, &title, &bold) + 8.0;
            let extra = format!("{OPEN}{own}  ^8|  {OTHER}{theirs}");
            text(ui, x, y + 11.0, &extra, &normal, clip.intersect(card.shrink(2.0)));
        }
        p.rect_filled(across(y + 20.0), 0.0, border);
        y += 22.0;
        for row in &sub.rows {
            let fill = row.background.as_deref().map_or(egui::Color32::BLACK, colour);
            let label = Rect::from_min_size(pos2(left + 2.0, y), vec2(130.0, 18.0));
            p.rect_filled(label, 0.0, fill);
            let shown = format!("{}^7:", row.label);
            let font = label_font(ui, &shown);
            let x = label_end - text_width(ui, &shown, &font);
            text(ui, x, y + 9.0, &shown, &font, clip.intersect(card));
            let font = FontId::proportional(size(row.text_size));
            for (i, value) in row.values.iter().enumerate() {
                let x = label_end + 4.0 + i as f32 * (value_width + 2.0);
                let line = Rect::from_min_size(pos2(x - 2.0, y), vec2(2.0, 18.0));
                p.rect_filled(line, 0.0, border);
                let cell = Rect::from_min_size(pos2(x, y), vec2(value_width, 18.0));
                p.rect_filled(cell, 0.0, fill);
                text(ui, x + 2.0, y + 9.0, &format!("^7{value}"), &font, clip.intersect(cell));
            }
            y += 18.0;
        }
        if !sub.rows.is_empty() {
            y += 2.0;
        }
    }
}
