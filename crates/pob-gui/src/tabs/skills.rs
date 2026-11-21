//! Skills tab: socket groups and gems (no DPS until the calc engine).

use eframe::egui::{self, Color32, FontId, Rect, Sense, pos2, vec2};
use pob_data::GameData;
use pob_skills::{GemInstance, SLOTS, SkillSet, SocketGroup};

/// A gem as the picker lists it.
struct GemChoice {
    gem_id: String,
    skill_id: String,
    name: String,
    tags: String,
    color: Color32,
    support: bool,
    max_level: u32,
    legacy: bool,
    /// An awakened version of another support (upstream `plusVersionOf`).
    plus_version: bool,
    exceptional: bool,
}

pub struct SkillsTab {
    choices: Vec<GemChoice>,
    /// Selected socket group (upstream `displayGroup`).
    selected: usize,
    /// Socket group list scroll offset, in rows.
    list_scroll: usize,
    list_scroll_px: f32,
    /// Gem name being typed into a gem slot: (slot index, text) (upstream `GemSelectControl`).
    gem_edit: Option<(usize, String)>,
    /// Upstream gem options.
    default_level: usize,
    default_quality: u32,
    show_support: usize,
    show_legacy: bool,
}

/// Upstream `defaultGemLevelList`.
const DEFAULT_LEVELS: [&str; 5] =
    ["Normal Maximum", "Corrupted Maximum", "Awakened Maximum", "Match Character Level", "Level 1"];
/// Upstream `showSupportGemTypeList`.
const SUPPORT_TYPES: [&str; 3] = ["All", "Non-Exceptional", "Exceptional"];

impl SkillsTab {
    pub fn new(data: &GameData) -> Self {
        let mut choices: Vec<GemChoice> = data
            .gems
            .iter()
            .map(|(id, g)| {
                let skill = data.skills.get(&g.granted_effect_id);
                GemChoice {
                    gem_id: id.clone(),
                    skill_id: g.granted_effect_id.clone(),
                    name: g.name.clone(),
                    tags: g.tag_string.clone(),
                    color: gem_color(skill.and_then(|s| s.color)),
                    support: skill.and_then(|s| s.support).unwrap_or(false),
                    max_level: g.natural_max_level.max(1),
                    legacy: skill.and_then(|s| s.legacy).unwrap_or(false),
                    plus_version: skill.is_some_and(|s| s.plus_version_of.is_some()),
                    exceptional: g.tag_string.contains("Exceptional"),
                }
            })
            .filter(|c| {
                !data.skills.get(&c.skill_id).is_some_and(|s| s.hide_from_gem_list == Some(true))
            })
            .collect();
        choices.sort_by(|a, b| a.name.cmp(&b.name).then(a.gem_id.cmp(&b.gem_id)));
        Self {
            choices,
            selected: 0,
            list_scroll: 0,
            list_scroll_px: 0.0,
            gem_edit: None,
            default_level: 0,
            default_quality: 0,
            show_support: 0,
            show_legacy: false,
        }
    }

    /// Default level for a newly added gem (upstream `SkillsTab:ProcessGemLevel`).
    fn default_gem_level(&self, data: &GameData, c: &GemChoice, character_level: u32) -> u32 {
        match self.default_level {
            1 if c.plus_version => c.max_level,
            1 | 2 => c.max_level + 1,
            3 => {
                let levels =
                    data.skills.get(&c.skill_id).map(|s| s.levels.as_slice()).unwrap_or(&[]);
                levels
                    .iter()
                    .filter(|l| l.level <= c.max_level)
                    .filter(|l| l.level_requirement.unwrap_or(0) <= character_level)
                    .map(|l| l.level)
                    .max()
                    .unwrap_or(1)
            }
            4 => 1,
            _ => c.max_level,
        }
    }

    /// Gems the picker offers for `query` (upstream `GemSelectControl:BuildList`).
    fn matches(&self, query: &str) -> Vec<&GemChoice> {
        let query = query.trim().to_lowercase();
        self.choices
            .iter()
            .filter(|c| self.show_legacy || !c.legacy)
            .filter(|c| {
                !c.support
                    || match self.show_support {
                        1 => !c.exceptional && !(c.legacy && c.plus_version),
                        2 => c.exceptional || (c.legacy && c.plus_version),
                        _ => true,
                    }
            })
            .filter(|c| {
                query.is_empty()
                    || c.name.to_lowercase().contains(&query)
                    || c.tags.to_lowercase().contains(&query)
            })
            .collect()
    }

    /// The Skills tab, laid out like upstream `SkillsTab.lua`.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        data: &GameData,
        skills: &mut SkillSet,
        main_socket_group: &mut usize,
        character_level: u32,
    ) {
        use crate::ui::{style, widgets as w};
        let o = ui.max_rect().min;
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };

        // Skill set selector (one set until skill sets are modelled).
        let label_w = w::text_width(ui, "Skill set:", FontId::proportional(style::TEXT_SIZE));
        w::label(ui, o + vec2(74.0 - label_w, 10.0), "^7Skill set:", style::TEXT_SIZE);
        w::dropdown(ui, at(76.0, 8.0, 210.0, 20.0), "skill_set", &["Default"], Some(0), true);
        w::button(ui, at(290.0, 8.0, 90.0, 20.0), "Manage...", false, false)
            .on_disabled_hover_text("Several skill sets per build aren't available yet.");

        self.group_list(ui, at(20.0, 54.0, 360.0, 300.0), skills, main_socket_group);

        let tips = [
            "^7Usage Tips:",
            "^7- Ctrl + Click to enable/disable socket groups.",
            "^7- Ctrl + Right click to include/exclude in FullDPS calculations.",
            "^7- Right click to set as the Main skill group.",
        ];
        for (i, line) in tips.iter().enumerate() {
            w::label(ui, o + vec2(20.0, 362.0 + 14.0 * i as f32), line, style::TEXT_SIZE - 2.0);
        }

        // Gem options.
        let options_y = 354.0 + 45.0;
        w::section(ui, at(20.0, options_y + 50.0, 360.0, 156.0), "Gem Options");
        let opt = |y: f32, width: f32| at(190.0, options_y + y, width, 20.0);
        let label_left = |ui: &egui::Ui, rect: Rect, text: &str| {
            ui.painter().text(
                pos2(rect.left() - 4.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                text,
                FontId::proportional(style::TEXT_SIZE),
                Color32::WHITE,
            );
        };
        let mut sort_dps = false;
        w::checkbox(ui, opt(70.0, 20.0), "Sort gems by DPS:", &mut sort_dps, false)
            .on_disabled_hover_text("Sorting by DPS needs the calculation engine (milestone M6).");
        w::dropdown(
            ui,
            at(220.0, options_y + 70.0, 140.0, 20.0),
            "sort_gems",
            &["Full DPS"],
            Some(0),
            false,
        );
        let r = opt(94.0, 170.0);
        label_left(ui, r, "Default gem level:");
        if let Some(i) =
            w::dropdown(ui, r, "default_level", &DEFAULT_LEVELS, Some(self.default_level), true)
        {
            self.default_level = i;
        }
        let r = opt(118.0, 60.0);
        label_left(ui, r, "Default gem quality:");
        w::edit_number(ui, r, "default_quality", "", &mut self.default_quality, 2, 0..=23);
        let r = opt(142.0, 170.0);
        label_left(ui, r, "Show support gems:");
        if let Some(i) =
            w::dropdown(ui, r, "show_support", &SUPPORT_TYPES, Some(self.show_support), true)
        {
            self.show_support = i;
        }
        w::checkbox(ui, opt(166.0, 20.0), "Show legacy gems:", &mut self.show_legacy, true);

        // Socket group details.
        if self.selected < skills.groups.len() {
            self.group_detail(
                ui,
                o + vec2(400.0, 54.0),
                data,
                &mut skills.groups[self.selected],
                character_level,
            );
        }
    }

    /// Upstream `SkillListControl`: "Socket Groups:" list with New / Delete All / Delete.
    fn group_list(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        skills: &mut SkillSet,
        main: &mut usize,
    ) {
        use crate::ui::{style, widgets as w};
        w::label(ui, rect.min - vec2(0.0, 18.0), "^7Socket Groups:", style::TEXT_SIZE);
        let btn = |right: f32, width: f32| {
            Rect::from_min_size(pos2(right - width, rect.top() - 20.0), vec2(width, 18.0))
        };
        let delete = btn(rect.right(), 60.0);
        let delete_all = btn(delete.left() - 4.0, 70.0);
        let new = btn(delete_all.left() - 4.0, 60.0);
        let has = self.selected < skills.groups.len();
        if w::button(ui, delete, "Delete", has, false).clicked() {
            skills.groups.remove(self.selected);
            if *main > self.selected {
                *main -= 1;
            }
            self.selected = self.selected.min(skills.groups.len().saturating_sub(1));
            self.gem_edit = None;
        }
        if w::button(ui, delete_all, "Delete All", !skills.groups.is_empty(), false).clicked() {
            skills.groups.clear();
            *main = 0;
            self.selected = 0;
            self.gem_edit = None;
        }
        if w::button(ui, new, "New", true, false).clicked() {
            skills.groups.push(SocketGroup::default());
            self.selected = skills.groups.len() - 1;
            self.gem_edit = None;
        }

        w::frame_box(ui, rect, style::BORDER, Color32::BLACK);
        let resp = ui.interact(rect, ui.scope_id().with("group_list"), Sense::click());
        let row_h = 16.0;
        let visible = ((rect.height() - 4.0) / row_h) as usize;
        if resp.hovered() {
            // Whole rows, like upstream's list scrolling.
            self.list_scroll_px -= ui.input(|i| i.smooth_scroll_delta.y);
            let rows = (self.list_scroll_px / row_h) as isize;
            self.list_scroll_px -= rows as f32 * row_h;
            self.list_scroll = self.list_scroll.saturating_add_signed(rows);
        }
        self.list_scroll = self.list_scroll.min(skills.groups.len().saturating_sub(visible));
        let inner = rect.shrink(2.0);
        let hover_row = resp
            .hover_pos()
            .map(|p| ((p.y - inner.top()) / row_h) as usize + self.list_scroll)
            .filter(|i| *i < skills.groups.len());
        if let Some(i) = hover_row {
            let ctrl = ui.input(|inp| inp.modifiers.command);
            if resp.clicked() {
                if ctrl {
                    skills.groups[i].enabled = !skills.groups[i].enabled;
                } else {
                    self.selected = i;
                    self.gem_edit = None;
                }
            }
            if resp.secondary_clicked() {
                if ctrl {
                    skills.groups[i].include_in_full_dps = !skills.groups[i].include_in_full_dps;
                } else {
                    *main = i;
                }
            }
        }
        for (i, g) in skills.groups.iter().enumerate().skip(self.list_scroll).take(visible) {
            let row = Rect::from_min_size(
                pos2(inner.left(), inner.top() + (i - self.list_scroll) as f32 * row_h),
                vec2(inner.width(), row_h),
            );
            w::list_row(ui, row, i == self.selected, Some(i) == hover_row);
            w::coded_text(
                ui,
                pos2(row.left() + 2.0, row.center().y),
                &group_row_text(g, i == *main),
                row_h - 3.0,
                row,
            );
        }
    }

    /// The selected socket group: label, slot, enabled flags and gem slots.
    fn group_detail(
        &mut self,
        ui: &mut egui::Ui,
        o: egui::Pos2,
        data: &GameData,
        group: &mut SocketGroup,
        character_level: u32,
    ) {
        use crate::ui::{style, widgets as w};
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };
        w::edit(ui, at(0.0, 0.0, 380.0, 20.0), "group_label", "Label", &mut group.label, "");
        w::label(ui, o + vec2(0.0, 32.0), "^7Socketed in:", style::TEXT_SIZE);
        let slots: Vec<&str> =
            SLOTS.iter().map(|s| if s.is_empty() { "None" } else { s }).collect();
        let current = SLOTS.iter().position(|s| *s == group.slot);
        if let Some(i) =
            w::dropdown(ui, at(85.0, 28.0, 130.0, 20.0), "group_slot", &slots, current, true)
        {
            group.slot = SLOTS[i].to_string();
        }
        w::checkbox(ui, at(285.0, 28.0, 20.0, 20.0), "Enabled:", &mut group.enabled, true);
        w::checkbox(
            ui,
            at(450.0, 28.0, 20.0, 20.0),
            "Include in Full DPS:",
            &mut group.include_in_full_dps,
            true,
        );

        // Gem slots (upstream `CreateGemSlot`): one row per gem plus an empty row to add one.
        let top = 100.0;
        let cols = [
            ("^7Gem name:", 22.0),
            ("^7Level:", 324.0),
            ("^7Quality:", 386.0),
            ("^7Enabled:", 448.0),
            ("^7Count:", 510.0),
        ];
        for (text, x) in cols {
            w::label(ui, o + vec2(x, top - 18.0), text, style::TEXT_SIZE);
        }
        let mut remove = None;
        let mut picked: Option<(usize, usize)> = None;
        let rows = group.gems.len() + 1;
        for i in 0..rows {
            let y = top + i as f32 * 22.0;
            if w::button(ui, at(0.0, y, 20.0, 20.0), "x", i < group.gems.len(), false)
                .on_hover_text("Remove this gem.")
                .clicked()
            {
                remove = Some(i);
            }
            let name_rect = at(22.0, y, 300.0, 20.0);
            let editing = self.gem_edit.as_ref().filter(|(s, _)| *s == i).map(|(_, t)| t.clone());
            let gem = group.gems.get(i);
            let colour = gem
                .and_then(|g| self.choices.iter().find(|c| c.gem_id == g.gem_id))
                .map_or(Color32::WHITE, |c| c.color);
            let mut text = editing
                .clone()
                .unwrap_or_else(|| gem.map(|g| g.display_name().to_string()).unwrap_or_default());
            let resp = w::edit_coloured(
                ui,
                name_rect,
                &format!("gem_name_{i}"),
                "",
                &mut text,
                "",
                if editing.is_some() { Color32::WHITE } else { colour },
            );
            if resp.changed() || (resp.gained_focus() && editing.is_none()) {
                self.gem_edit = Some((i, text.clone()));
            }
            if let Some((_, query)) = self.gem_edit.as_ref().filter(|(s, _)| *s == i) {
                let query = query.clone();
                let enter = resp.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter));
                let (choice, over) = self.gem_list(ui, name_rect, &query, enter);
                if let Some(c) = choice {
                    picked = Some((i, c));
                } else if !resp.has_focus() && !over {
                    self.gem_edit = None;
                }
            }
            let Some(gem) = group.gems.get_mut(i) else { continue };
            w::edit_number(
                ui,
                at(324.0, y, 60.0, 20.0),
                &format!("gem_level_{i}"),
                "",
                &mut gem.level,
                2,
                1..=40,
            );
            w::edit_number(
                ui,
                at(386.0, y, 60.0, 20.0),
                &format!("gem_quality_{i}"),
                "",
                &mut gem.quality,
                2,
                0..=23,
            );
            w::checkbox(ui, at(464.0, y, 20.0, 20.0), "", &mut gem.enabled, true);
            w::edit_number(
                ui,
                at(502.0, y, 60.0, 20.0),
                &format!("gem_count_{i}"),
                "",
                &mut gem.count,
                2,
                1..=99,
            );
        }
        if let Some((slot, c)) = picked {
            let c = &self.choices[c];
            let level = self.default_gem_level(data, c, character_level);
            let mut gem = GemInstance::new(&c.gem_id, &c.skill_id, &c.name, level);
            gem.quality = self.default_quality;
            match group.gems.get_mut(slot) {
                Some(old) => {
                    gem.enabled = old.enabled;
                    gem.count = old.count;
                    *old = gem;
                }
                None => group.gems.push(gem),
            }
            self.gem_edit = None;
            ui.memory_mut(|m| m.stop_text_input());
        }
        if let Some(i) = remove {
            group.gems.remove(i);
            self.gem_edit = None;
        }
    }

    /// The gem picker list under a gem name box. Returns the picked choice index and whether the
    /// pointer is over the list.
    fn gem_list(
        &self,
        ui: &egui::Ui,
        below: Rect,
        query: &str,
        enter: bool,
    ) -> (Option<usize>, bool) {
        use crate::ui::{style, widgets as w};
        let matches = self.matches(query);
        let row_h = 18.0;
        let height = (matches.len().min(20) as f32 * row_h + 4.0).max(row_h + 4.0);
        let mut picked = None;
        let area = egui::Area::new(egui::Id::unique("gem_select_list"))
            .order(egui::Order::Foreground)
            .fixed_pos(below.left_bottom())
            .show(ui.ctx(), |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(below.width(), height), Sense::hover());
                w::frame_box(ui, rect, style::BORDER_HOT, Color32::BLACK);
                if matches.is_empty() {
                    w::label(ui, rect.min + vec2(4.0, 2.0), "^8No gems match", style::TEXT_SIZE);
                    return;
                }
                egui::ScrollArea::vertical().max_height(height - 2.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for c in &matches {
                        let (row, resp) = ui
                            .allocate_exact_size(vec2(below.width() - 2.0, row_h), Sense::click());
                        w::list_row(ui, row, false, resp.hovered());
                        let name = if c.support {
                            format!("{} (support)", c.name)
                        } else {
                            c.name.clone()
                        };
                        ui.painter().with_clip_rect(row).text(
                            pos2(row.left() + 4.0, row.center().y),
                            egui::Align2::LEFT_CENTER,
                            name,
                            FontId::proportional(style::TEXT_SIZE),
                            c.color,
                        );
                        if resp.on_hover_text(&c.tags).clicked() {
                            picked = Some(*c as *const GemChoice);
                        }
                    }
                });
            });
        if enter && picked.is_none() {
            picked = matches.first().map(|c| *c as *const GemChoice);
        }
        let index = picked.and_then(|p| self.choices.iter().position(|c| std::ptr::eq(c, p)));
        (index, area.response.contains_pointer())
    }
}

/// A socket group's row in the list (upstream `SkillListControl:GetRowValue`).
fn group_row_text(g: &SocketGroup, main: bool) -> String {
    let mut label = g.display_name();
    if !g.enabled {
        label = format!("{}{label} (Disabled)", if main { "" } else { "^x7F7F7F" });
    }
    if main {
        label.push_str(if g.enabled { "^x60C060 (Active)" } else { "^x60C060 (Forced Active)" });
    }
    if g.include_in_full_dps {
        label.push_str("^x5CF0BB (FullDPS)");
    }
    label
}

fn gem_color(color: Option<u8>) -> Color32 {
    match color {
        // upstream colorCodes.STRENGTH / DEXTERITY / INTELLIGENCE
        Some(1) => Color32::from_rgb(0xe0, 0x50, 0x30),
        Some(2) => Color32::from_rgb(0x70, 0xff, 0x70),
        Some(3) => Color32::from_rgb(0x70, 0x70, 0xff),
        _ => Color32::from_gray(0xe0),
    }
}

/// Active (non-support) skill names of enabled groups, for the main skill selector:
/// (group index, display text).
pub fn main_skill_options(data: &GameData, skills: &SkillSet) -> Vec<(usize, String)> {
    skills
        .groups
        .iter()
        .enumerate()
        .filter(|(_, g)| g.enabled)
        .filter(|(_, g)| {
            g.gems.iter().any(|gem| {
                gem.enabled
                    && !data.skills.get(&gem.skill_id).and_then(|s| s.support).unwrap_or(false)
            })
        })
        .map(|(i, g)| (i, g.display_name()))
        .collect()
}
