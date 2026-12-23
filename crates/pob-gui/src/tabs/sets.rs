//! The controls for a build's passive trees, skill sets, item sets and config sets: the drop-down
//! that chooses one, and Path of Building's (PoB's) "Manage..." windows, which are all alike: a
//! list with Copy, Delete, New and Rename above it.
//!
//! The controls only say what the user wants ([`SetAction`]). `app/sets.rs` does it.

use eframe::egui::{self, Key, Modifiers, Rect, pos2, vec2};
use pob_build::sets::{SetChange, SetInfo, SetKind};

use super::item_enchant::window;
use crate::ui::{style, widgets as w};

/// What the user wants done with the sets of a kind.
#[derive(Debug, Clone, PartialEq)]
pub enum SetAction {
    /// Open the "Manage..." window.
    Manage,
    Change(SetChange),
    /// Copy the active passive tree's link.
    ExportTree,
}

/// The kind's name in titles and labels.
fn noun(kind: SetKind) -> [&'static str; 2] {
    match kind {
        SetKind::Tree => ["Tree", "passive tree"],
        SetKind::Skills => ["Skill Set", "skill set"],
        SetKind::Items => ["Item Set", "item set"],
        SetKind::Config => ["Config Set", "config set"],
    }
}

/// A passive tree's title, after its version when that isn't the newest.
pub fn tree_title(tree: &SetInfo, newest: &str) -> String {
    if tree.tree_version == newest {
        return tree.title.clone();
    }
    format!("[{}] {}", tree.tree_version.replace('_', "."), tree.title)
}

/// Draws a kind's drop-down (`width` wide, from `pos`), its label and its "Manage..." button.
/// `tip` gives a set's tooltip.
pub fn set_choice(
    ui: &mut egui::Ui,
    pos: egui::Pos2,
    width: f32,
    label: &str,
    kind: SetKind,
    sets: &[(String, bool)],
    tip: impl Fn(usize) -> String,
) -> Option<SetAction> {
    let font = egui::FontId::proportional(style::TEXT_SIZE);
    let left = pos.x - 2.0 - w::text_width(ui, label, font);
    w::label(ui, pos2(left, pos.y + 2.0), &format!("^7{label}"), style::TEXT_SIZE);
    let titles: Vec<&str> = sets.iter().map(|(title, _)| title.as_str()).collect();
    let active = sets.iter().position(|(_, active)| *active);
    let rect = Rect::from_min_size(pos, vec2(width, 20.0));
    let id = format!("set_choice_{kind:?}");
    let show_tip = |i: usize, row: &egui::Response| {
        if row.hovered() {
            show_tooltip(row, &tip(i));
        }
    };
    let picked = w::dropdown_tips(ui, rect, &id, &titles, active, sets.len() > 1, show_tip);
    let manage = Rect::from_min_size(pos + vec2(width + 4.0, 0.0), vec2(90.0, 20.0));
    if w::button(ui, manage, "Manage...", true, false).clicked() {
        return Some(SetAction::Manage);
    }
    let picked = picked.filter(|i| Some(*i) != active)?;
    Some(SetAction::Change(SetChange::Select(picked)))
}

fn show_tooltip(response: &egui::Response, text: &str) {
    if !text.is_empty() {
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(420.0);
            ui.label(crate::text::job(text, 14.0));
        });
    }
}

/// What the popup that asks for a name is for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Naming {
    New,
    Copy(usize),
    Rename(usize),
}

/// The popup that asks for a name.
struct NamePopup {
    naming: Naming,
    text: String,
    /// Saving needs an edit first, as in PoB.
    edited: bool,
    /// The text box still has to get the keyboard.
    new: bool,
}

/// A "Manage..." window while it is open.
pub struct SetManager {
    pub kind: SetKind,
    selected: Option<usize>,
    /// The row that is being dragged to another place.
    dragged: Option<usize>,
    name: Option<NamePopup>,
    /// The set that "Are you sure..." asks about.
    delete: Option<usize>,
}

impl SetManager {
    pub fn new(kind: SetKind) -> SetManager {
        SetManager { kind, selected: None, dragged: None, name: None, delete: None }
    }

    /// Draws the window, or the popup it opened. `rows` are the sets' texts in the list and `tip`
    /// gives a row's tooltip. Returns what to do, and whether the window stays open.
    ///
    /// Call it before the tabs are drawn: it takes the keys it uses.
    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        sets: &[SetInfo],
        rows: &[String],
        tip: impl Fn(usize) -> String,
    ) -> (Option<SetAction>, bool) {
        self.selected = self.selected.filter(|i| *i < sets.len());
        if let Some(popup) = self.name.take() {
            return (self.name_popup(ctx, popup).map(SetAction::Change), true);
        }
        if let Some(i) = self.delete.take().filter(|i| *i < sets.len()) {
            return (self.delete_popup(ctx, i, &sets[i].title).map(SetAction::Change), true);
        }
        self.list_window(ctx, sets, rows, tip)
    }

    fn ask_name(&mut self, naming: Naming, text: &str) {
        self.name = Some(NamePopup { naming, text: text.into(), edited: false, new: true });
    }

    fn list_window(
        &mut self,
        ctx: &egui::Context,
        sets: &[SetInfo],
        rows: &[String],
        tip: impl Fn(usize) -> String,
    ) -> (Option<SetAction>, bool) {
        let (kind, mut action, mut open) = (self.kind, None, true);
        let pressed = |key| {
            !ctx.egui_wants_keyboard_input()
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key))
        };
        let (up, down) = (pressed(Key::ArrowUp), pressed(Key::ArrowDown));
        let (mut rename, mut delete) =
            (pressed(Key::F2), pressed(Key::Delete) | pressed(Key::Backspace));
        if pressed(Key::Escape) {
            open = false;
        }
        if up || down {
            let last = sets.len().saturating_sub(1);
            self.selected = Some(match self.selected {
                Some(i) if up => i.checked_sub(1).unwrap_or(last),
                Some(i) if i < last => i + 1,
                _ => 0,
            });
        }
        let title = match kind {
            SetKind::Tree => "Manage Passive Trees".to_string(),
            _ => format!("Manage {}s", noun(kind)[0]),
        };
        window(ctx, &title, vec2(350.0, 250.0), |ui, area| {
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
            };
            let some = self.selected.is_some();
            if w::button(ui, at(2.0, 0.0, 60.0, 18.0), "Copy", some, false).clicked()
                && let Some(i) = self.selected
            {
                self.ask_name(Naming::Copy(i), &sets[i].title);
            }
            let more = some && sets.len() > 1;
            delete |= w::button(ui, at(66.0, 0.0, 60.0, 18.0), "Delete", more, false).clicked();
            if w::button(ui, at(224.0, 0.0, 60.0, 18.0), "New", true, false).clicked() {
                self.ask_name(Naming::New, &format!("New {}", noun(kind)[0]));
            }
            rename |= w::button(ui, at(288.0, 0.0, 60.0, 18.0), "Rename", some, false).clicked();

            let list = at(0.0, 22.0, 350.0, 200.0);
            let id = format!("sets_{kind:?}");
            let res = w::list(ui, list, &id, rows.len(), 16.0, self.selected, |i| rows[i].clone());
            if let Some(i) = res.clicked {
                self.selected = Some(i);
            }
            if let Some(i) = res.double_clicked.filter(|i| !sets[*i].active) {
                action = Some(SetAction::Change(SetChange::Select(i)));
            }
            // A row dragged onto another takes its place.
            let (down, up) =
                ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
            if down {
                self.dragged = res.hovered;
            }
            if let (Some(from), Some(to)) = (self.dragged, res.hovered)
                && from != to
            {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                if up {
                    action = Some(SetAction::Change(SetChange::Move { from, to }));
                    self.selected = Some(to);
                }
            }
            if up {
                self.dragged = None;
            }
            if let Some(i) = res.hovered {
                show_tooltip(&res.response, &tip(i));
            }

            let mut done = at(130.0, 230.0, 90.0, 20.0);
            if kind == SetKind::Tree {
                w::button(ui, at(31.0, 230.0, 90.0, 20.0), "Import Tree", false, false)
                    .on_disabled_hover_text("Importing a tree's link isn't available yet.");
                if w::button(ui, at(129.0, 230.0, 90.0, 20.0), "Export Tree", true, false)
                    .on_hover_text("Copies the current tree's link.")
                    .clicked()
                {
                    action = Some(SetAction::ExportTree);
                }
                done = at(227.0, 230.0, 90.0, 20.0);
            }
            if w::button(ui, done, "Done", true, false).clicked() {
                open = false;
            }
        });
        if let Some(i) = self.selected {
            if rename {
                self.ask_name(Naming::Rename(i), &sets[i].title);
            } else if delete && sets.len() > 1 {
                self.delete = Some(i);
            }
        }
        (action, open)
    }

    fn name_popup(&mut self, ctx: &egui::Context, mut popup: NamePopup) -> Option<SetChange> {
        let [title, name] = noun(self.kind);
        let verb = match popup.naming {
            Naming::New if self.kind == SetKind::Tree => "New",
            Naming::New => "Create",
            Naming::Copy(_) => "Copy",
            Naming::Rename(_) => "Rename",
        };
        let which = match popup.naming {
            Naming::New if self.kind != SetKind::Tree => "new",
            _ => "this",
        };
        // Read before the text box, which takes the Enter key.
        let (enter, escape) =
            ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        let (mut save, mut cancel) = (enter, escape);
        window(ctx, &format!("{verb} {title}"), vec2(350.0, 78.0), |ui, area| {
            let at = |x: f32, y: f32, width: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, 20.0))
            };
            let label = format!("^7Enter name for {which} {name}:");
            let x = (area.width() - w::coded_text_width(ui, &label, style::TEXT_SIZE)) / 2.0;
            w::label(ui, area.min + vec2(x, 0.0), &label, style::TEXT_SIZE);
            let resp = w::edit(ui, at(0.0, 20.0, 350.0), "set_name", "", &mut popup.text, "");
            if resp.changed() {
                popup.text = popup.text.chars().filter(|c| !c.is_control()).take(100).collect();
                popup.edited = true;
            }
            if std::mem::take(&mut popup.new) {
                resp.request_focus();
            }
            let ready = popup.edited && !popup.text.trim().is_empty();
            save |= w::button(ui, at(90.0, 52.0, 80.0), "Save", ready, false).clicked();
            save &= ready;
            cancel |= w::button(ui, at(180.0, 52.0, 80.0), "Cancel", true, false).clicked();
        });
        if !(save || cancel) {
            // The Enter key makes the text box let go of the keyboard.
            popup.new = enter;
            self.name = Some(popup);
            return None;
        }
        let title = popup.text;
        save.then_some(match popup.naming {
            Naming::New => SetChange::New { title },
            Naming::Copy(index) => SetChange::Copy { index, title },
            Naming::Rename(index) => SetChange::Rename { index, title },
        })
    }

    fn delete_popup(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        title: &str,
    ) -> Option<SetChange> {
        let mut text = format!("^7Are you sure you want to delete '{title}^7'?");
        if self.kind == SetKind::Items {
            text.push_str("\n^7This will not delete any items used by the set.");
        }
        let (mut delete, mut cancel) =
            ctx.input_mut(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        let name = format!("Delete {}", noun(self.kind)[0]);
        window(ctx, &name, vec2(400.0, 70.0), |ui, area| {
            for (i, line) in text.split('\n').enumerate() {
                let width = w::coded_text_width(ui, line, style::TEXT_SIZE);
                let x = ((area.width() - width) / 2.0).max(0.0);
                w::label(ui, area.min + vec2(x, 16.0 * i as f32), line, style::TEXT_SIZE);
            }
            let at = |x: f32| Rect::from_min_size(area.min + vec2(x, 46.0), vec2(80.0, 20.0));
            delete |= w::button(ui, at(116.0), "Delete", true, false).clicked();
            cancel |= w::button(ui, at(204.0), "Cancel", true, false).clicked();
        });
        if delete {
            self.selected = None;
            return Some(SetChange::Delete(index));
        }
        if !cancel {
            self.delete = Some(index);
        }
        None
    }

    /// Selects a set that was just added to the end of the list.
    pub fn select(&mut self, index: usize) {
        self.selected = Some(index);
    }
}

/// What the lists and tooltips say about a passive tree.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TreeInfo {
    pub class: String,
    /// "None" without one.
    pub ascendancy: String,
    /// The passive points used.
    pub used: u32,
    pub sockets: usize,
    /// The game version (`3.28`).
    pub version: String,
    /// The current tree's passives and ascendancy passives that this one doesn't have, and the gold
    /// that unallocating them takes. All zero for another class.
    pub refund: (u32, u32),
    pub gold: u64,
}

impl TreeInfo {
    /// A tree's row in the list, after its title.
    pub fn summary(&self) -> String {
        let class = if self.ascendancy == "None" { &self.class } else { &self.ascendancy };
        format!(" ({class}, {} points)", self.used)
    }

    /// The tooltip's lines before and after the stat differences.
    pub fn tooltip(&self) -> [String; 2] {
        let mut before = format!(
            "Class: {}\nAscendancy: {}\nPoints used: {}",
            self.class, self.ascendancy, self.used
        );
        if self.sockets > 0 {
            before.push_str(&format!("\nJewel sockets: {}", self.sockets));
        }
        let mut after = String::new();
        let (passives, ascendancy) = self.refund;
        if self.refund != (0, 0) {
            let gold = pob_calc::sidebar::format_num_sep(
                &self.gold.to_string(),
                &pob_calc::sidebar::NumberFormat::default(),
            );
            after = format!("^xFFD700{gold} Gold ^7required to switch to this tree.\n");
            for (count, kind) in [(passives, "Passive"), (ascendancy, "Ascendancy")] {
                if count > 0 {
                    let s = if count == 1 { "" } else { "s" };
                    after.push_str(&format!("^7    {count} {kind} node{s} to be refunded.\n"));
                }
            }
        }
        after.push_str(&format!("^7Game Version: {}", self.version));
        [before, after]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_tree_tooltip_says() {
        let mut info = TreeInfo {
            class: "Witch".into(),
            ascendancy: "None".into(),
            used: 12,
            version: "3.28".into(),
            ..Default::default()
        };
        assert_eq!(info.summary(), " (Witch, 12 points)");
        let expected = ["Class: Witch\nAscendancy: None\nPoints used: 12", "^7Game Version: 3.28"];
        assert_eq!(info.tooltip(), expected);
        info = TreeInfo {
            ascendancy: "Elementalist".into(),
            sockets: 2,
            refund: (1, 4),
            gold: 12600,
            ..info
        };
        assert_eq!(info.summary(), " (Elementalist, 12 points)");
        assert_eq!(
            info.tooltip(),
            [
                "Class: Witch\nAscendancy: Elementalist\nPoints used: 12\nJewel sockets: 2",
                "^xFFD70012,600 Gold ^7required to switch to this tree.\n\
                 ^7    1 Passive node to be refunded.\n\
                 ^7    4 Ascendancy nodes to be refunded.\n^7Game Version: 3.28"
            ]
        );
    }
}
