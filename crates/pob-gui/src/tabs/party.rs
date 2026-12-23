//! The Party tab, laid out like Path of Building's (PoB's): what the party's other members give to
//! this build.
//!
//! A member's build code goes into the box at the top; "Import" takes its auras, curses, warcries,
//! links and what it does to the enemy. The code must be made with "Export Support" ticked (on the
//! Import/Export tab). Below are the lists, or with "Show Advanced Info" their texts to edit.
//!
//! [`PartyUi`] holds what the tab remembers. Its `ui` changes the build's [`PartyTab`] and returns
//! an [`Action`] for `app.rs` when that needs the whole app (a download, a new calculation).
//!
//! Unlike in PoB, an edited text counts at once, without "Rebuild All".

use eframe::egui::{self, Color32, FontId, Rect, pos2, vec2};
use pob_build::party::{PartyBlock, PartyTab, PartyTexts};
use pob_calc::party::PartyLabels;

use super::import_export::import_state;
use crate::ui::{style, widgets as w};

/// What the user asked for this frame; the app performs it.
pub enum Action {
    /// Import a party member's code or link.
    Import(String),
    /// Calculate again with the party's effects.
    Rebuild,
}

/// Rows of the notes and labels.
const ROW: f32 = 16.0;
/// Buttons and the gap to the next one.
const BUTTON: egui::Vec2 = vec2(160.0, 20.0);
const GAP: f32 = 8.0;
/// Up to this width the last buttons go on a line of their own.
const NARROW: f32 = 1350.0;
/// The height of a text box that isn't the one being edited.
const SMALL_BOX: f32 = 106.0;

/// The tab's state between frames.
#[derive(Default)]
pub struct PartyUi {
    /// A pasted code or link.
    code: String,
    /// Result of the last action: (text, is it an error).
    pub message: Option<(String, bool)>,
    /// PoB's "Disable Party Effects": the build is calculated without its party until "Rebuild All"
    /// or the next import. Not saved, as in PoB.
    pub effects_off: bool,
    /// The lists, and the texts they were made from.
    labels: Option<(PartyTexts, PartyLabels)>,
}

impl PartyUi {
    /// Draws the tab; returns what the app has to do, if anything.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        party: &mut PartyTab,
        skills: &pob_skills::SkillData,
    ) -> Option<Action> {
        let area = ui.max_rect();
        let mut action = None;
        // The lists can be longer than the window; the whole tab scrolls then.
        egui::ScrollArea::vertical().id_salt("party_scroll").auto_shrink(false).show(ui, |ui| {
            let origin = ui.max_rect().min;
            let half = area.width() / 2.0;
            let left = pos2(origin.x + 8.0, origin.y + 8.0);
            let right = pos2(origin.x + half + 8.0, origin.y + 8.0);
            let (asked, top) = self.controls(ui, left, area.width(), party);
            action = asked;
            // Without the space at the bottom, a box would touch the window's edge.
            let bottom = origin.y + area.height() - 8.0;
            let width = half - 16.0;
            use PartyBlock::*;
            let left_lists = [Auras, Warcries, Links];
            let right_lists = [MemberStats, EnemyConditions, EnemyMods, Curses];
            let end = if party.show_advanced {
                let texts = &mut party.texts;
                let a = boxes(ui, pos2(left.x, top), width, bottom, &left_lists, Auras, texts);
                a.max(boxes(ui, right, width, bottom, &right_lists, Curses, texts))
            } else {
                let labels = self.labels(&party.texts, skills);
                let a = lists(ui, pos2(left.x, top), width, &left_lists, labels);
                a.max(lists(ui, right, width, &right_lists, labels))
            };
            // Everything above is drawn at fixed places; this tells the scroll area how much it is.
            ui.allocate_rect(
                Rect::from_min_max(origin, pos2(origin.x + 1.0, end)),
                egui::Sense::hover(),
            );
        });
        action
    }

    /// The notes, the code box and the buttons. Returns the action and where the lists start.
    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        at: egui::Pos2,
        tab_width: f32,
        party: &mut PartyTab,
    ) -> (Option<Action>, f32) {
        let mut action = None;
        let width = tab_width / 2.0 - 16.0;
        let mut y = at.y;
        for line in [
            "To import a build it must be exported with \"Export Support\" enabled in the import/export tab",
            "Auras with the highest effect will take priority, your curses will take priority over a support's",
            "",
            "All of these effects can be found in the Calcs tab",
            "",
        ] {
            y += w::wrapped(ui, pos2(at.x, y), width, line, Color32::WHITE).max(ROW);
        }
        w::label(ui, pos2(at.x, y), "^7Enter a build code/URL below:", style::TEXT_SIZE);
        y += ROW + 4.0;

        // The code box, and what is in it.
        let input_width = if tab_width > 880.0 { 328.0 } else { tab_width / 2.0 - 100.0 };
        let input = Rect::from_min_size(pos2(at.x, y), vec2(input_width, 20.0));
        let hint = "pobb.in / poe.ninja link or build code";
        let resp = w::edit(ui, input, "party_code", "", &mut self.code, hint);
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let state = import_state(&self.code);
        if let Some((text, ok)) = state {
            let colour = if ok { "^x33FF77" } else { "^xDD0022" };
            let place = pos2(input.right() + GAP, input.top() + 2.0);
            w::label(ui, place, &format!("{colour}{text}"), style::TEXT_SIZE);
        }
        y += 24.0;

        // Where to import to, "Import", "Append" and "Clear".
        let button = |i: usize, y: f32| {
            Rect::from_min_size(pos2(at.x + i as f32 * (BUTTON.x + GAP), y), BUTTON)
        };
        let names: Vec<&str> =
            ["All"].into_iter().chain(PartyBlock::ALL.map(PartyBlock::label)).collect();
        let chosen = PartyBlock::ALL.iter().position(|b| Some(*b) == party.destination);
        let selected = Some(chosen.map_or(0, |i| i + 1));
        let destination = button(0, y);
        if let Some(i) = w::dropdown(ui, destination, "party_destination", &names, selected, true) {
            party.destination = i.checked_sub(1).map(|i| PartyBlock::ALL[i]);
        }
        tip(
            ui,
            destination,
            "Destination for Import/clear\nCurrently Links Skills do not export",
            "party_destination",
        );
        let can_import = state.is_some_and(|(_, ok)| ok);
        if w::button(ui, button(1, y), "Import", can_import, false).clicked()
            || (enter && can_import)
        {
            action = Some(Action::Import(self.code.trim().to_string()));
        }
        let wide = tab_width > NARROW;
        // On a narrow tab the check box and "Clear" go below, as in PoB.
        let (append_x, append_y) =
            if wide { (button(1, y).right() + 60.0, y) } else { (at.x + 60.0, y + 24.0) };
        let append = Rect::from_min_size(pos2(append_x, append_y), vec2(20.0, 20.0));
        w::checkbox(ui, append, "Append", &mut party.append, true).on_hover_text(
            "This sets the import button to append to the current party lists instead of replacing them (curses will still replace)",
        );
        let clear = Rect::from_min_size(pos2(append.right() + GAP, append_y), BUTTON);
        if w::button(ui, clear, "Clear", true, false)
            .on_hover_text("Clears all the party tab imported data")
            .clicked()
        {
            party.clear();
            self.message = None;
        }
        y = append_y + 24.0;

        // "Show Advanced Info", "Disable Party Effects" and "Rebuild All".
        let advanced = Rect::from_min_size(pos2(at.x + 140.0, y), vec2(20.0, 20.0));
        w::checkbox(ui, advanced, "Show Advanced Info", &mut party.show_advanced, true)
            .on_hover_text(
                "This shows the advanced info like what stats each aura/curse etc are adding, as well as enables the ability to edit them without a re-export\nDo not edit any boxes unless you know what you are doing, use copy/paste or import instead",
            );
        let disable = Rect::from_min_size(pos2(advanced.right() + GAP, y), BUTTON);
        if w::button(ui, disable, "Disable Party Effects", true, self.effects_off)
            .on_hover_text(
                "Removes the effects of the supports, without removing the data\nUse \"rebuild all\" to apply the effects again",
            )
            .clicked()
        {
            self.effects_off = true;
        }
        let rebuild = if wide {
            disable.translate(vec2(BUTTON.x + GAP, 0.0))
        } else {
            y += 24.0;
            Rect::from_min_size(pos2(at.x, y), BUTTON)
        };
        if w::button(ui, rebuild, "Rebuild All", true, false)
            .on_hover_text(
                "Reparse all the inputs in case they have been disabled or they have changed since loading the build or importing",
            )
            .clicked()
        {
            self.effects_off = false;
            action = Some(Action::Rebuild);
        }
        y += 24.0;

        let off = "The party's effects are disabled.".to_string();
        let message = if self.effects_off { Some((off, false)) } else { self.message.clone() };
        if let Some((text, is_error)) = message {
            let good = Color32::from_rgb(0x80, 0xd0, 0x80);
            let colour = if is_error { style::NEGATIVE } else { good };
            y += w::wrapped(ui, pos2(at.x, y), width, &text, colour);
        }
        (action, y + GAP)
    }

    /// The lists for these texts, made again when they changed.
    fn labels(&mut self, texts: &PartyTexts, skills: &pob_skills::SkillData) -> &PartyLabels {
        if self.labels.as_ref().is_some_and(|(of, _)| of != texts) {
            self.labels = None;
        }
        let made = || (texts.clone(), pob_calc::party::labels(texts, skills));
        &self.labels.get_or_insert_with(made).1
    }
}

/// A tooltip for a control that has no response of its own, but not while its list is open.
fn tip(ui: &egui::Ui, rect: Rect, text: &str, list: &str) {
    if !w::dropdown_is_open(ui, list) {
        let id = ui.scope_id().with(("tip", list));
        ui.interact(rect, id, egui::Sense::hover()).on_hover_text(text);
    }
}

/// The title over a list. PoB's names for the choices above are a little different.
fn title(block: PartyBlock) -> &'static str {
    match block {
        PartyBlock::MemberStats => "Party Member Stats",
        PartyBlock::Auras => "Auras",
        PartyBlock::Curses => "Curses",
        PartyBlock::Warcries => "Warcry Skills",
        PartyBlock::Links => "Link Skills",
        PartyBlock::EnemyConditions => "Enemy Conditions",
        PartyBlock::EnemyMods => "Enemy Modifiers",
    }
}

/// The lists of names, one below the other. Returns where they end.
fn lists(
    ui: &egui::Ui,
    at: egui::Pos2,
    width: f32,
    blocks: &[PartyBlock],
    labels: &PartyLabels,
) -> f32 {
    let mut y = at.y;
    for block in blocks {
        let text = match block {
            PartyBlock::Auras => &labels.auras,
            PartyBlock::Curses => &labels.curses,
            PartyBlock::Warcries => &labels.warcries,
            PartyBlock::Links => &labels.links,
            PartyBlock::EnemyMods => &labels.enemy_mods,
            // PoB lists nothing for these two.
            PartyBlock::MemberStats | PartyBlock::EnemyConditions => "---------------------------",
        };
        let text = text.trim_start_matches("^7").trim_end();
        w::label(ui, pos2(at.x, y), &format!("^7{}", title(*block)), style::TEXT_SIZE);
        y += 18.0;
        y += w::wrapped(ui, pos2(at.x, y), width, text, Color32::WHITE).max(ROW) + GAP;
    }
    y
}

/// The texts in boxes, one below the other. The one being edited is large (`large` if none is), the
/// others small. Returns where they end.
fn boxes(
    ui: &mut egui::Ui,
    at: egui::Pos2,
    width: f32,
    bottom: f32,
    blocks: &[PartyBlock],
    large: PartyBlock,
    texts: &mut PartyTexts,
) -> f32 {
    let id = |block: PartyBlock| egui::Id::unique(("party_text", block.name()));
    let focused = blocks.iter().find(|b| ui.memory(|m| m.has_focus(id(**b))));
    let large = focused.copied().unwrap_or(large);
    let titles = blocks.len() as f32 * 18.0 + (blocks.len() - 1) as f32 * GAP;
    let others = (blocks.len() - 1) as f32 * SMALL_BOX;
    let rest = (bottom - at.y - titles - others).max(SMALL_BOX);
    let mut y = at.y;
    for block in blocks {
        w::label(ui, pos2(at.x, y), &format!("^7{}", title(*block)), style::TEXT_SIZE);
        y += 18.0;
        let height = if *block == large { rest } else { SMALL_BOX };
        let rect = Rect::from_min_size(pos2(at.x, y), vec2(width, height));
        text_box(ui, rect, id(*block), &mut texts[*block]);
        y += height + GAP;
    }
    y
}

/// One text in a box that scrolls.
fn text_box(ui: &mut egui::Ui, rect: Rect, id: egui::Id, text: &mut String) {
    w::frame_box(ui, rect, style::BORDER, Color32::BLACK);
    let inside = rect.shrink(2.0);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inside));
    child.set_clip_rect(inside.intersect(ui.clip_rect()));
    let scroll = egui::ScrollArea::vertical().id_salt(id).auto_shrink(false);
    scroll.show(&mut child, |ui| {
        let edit = egui::TextEdit::multiline(text)
            .id(id)
            .font(FontId::proportional(style::TEXT_SIZE - 2.0))
            .frame(egui::Frame::NONE);
        ui.add_sized(ui.available_size(), edit);
    });
}
