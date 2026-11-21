//! Skills tab: socket groups and gems (no DPS until the calc engine).

use eframe::egui::{self, Color32, RichText};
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
}

pub struct SkillsTab {
    choices: Vec<GemChoice>,
    selected: usize,
    search: String,
}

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
                }
            })
            .filter(|c| {
                !data.skills.get(&c.skill_id).is_some_and(|s| s.hide_from_gem_list == Some(true))
            })
            .collect();
        choices.sort_by(|a, b| a.name.cmp(&b.name).then(a.gem_id.cmp(&b.gem_id)));
        Self { choices, selected: 0, search: String::new() }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, skills: &mut SkillSet) {
        egui::Panel::left("socket_groups").resizable(true).default_size(280.0).show(ui, |ui| {
            ui.heading("Socket groups");
            ui.horizontal(|ui| {
                if ui.button("New group").clicked() {
                    skills.groups.push(SocketGroup::default());
                    self.selected = skills.groups.len() - 1;
                }
                let can_delete = self.selected < skills.groups.len();
                if ui.add_enabled(can_delete, egui::Button::new("Delete")).clicked() {
                    skills.groups.remove(self.selected);
                    self.selected = self.selected.saturating_sub(1);
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (i, g) in skills.groups.iter().enumerate() {
                    let mut text = RichText::new(g.display_name());
                    if !g.enabled {
                        text = text.weak().strikethrough();
                    }
                    if ui.selectable_label(i == self.selected, text).clicked() {
                        self.selected = i;
                    }
                }
                if skills.groups.is_empty() {
                    ui.weak("No socket groups yet. Click \"New group\".");
                }
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(group) = skills.groups.get_mut(self.selected) {
                self.group_editor(ui, group);
            } else {
                ui.weak("Select or create a socket group.");
            }
        });
    }

    fn group_editor(&mut self, ui: &mut egui::Ui, group: &mut SocketGroup) {
        egui::Grid::new("group_props").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Label");
            ui.add(
                egui::TextEdit::singleline(&mut group.label)
                    .hint_text("(gem names)")
                    .desired_width(260.0),
            );
            ui.end_row();
            ui.label("Slot");
            let shown = if group.slot.is_empty() { "None" } else { group.slot.as_str() };
            egui::ComboBox::from_id_salt("slot").selected_text(shown).show_ui(ui, |ui| {
                for slot in SLOTS {
                    ui.selectable_value(
                        &mut group.slot,
                        (*slot).to_string(),
                        if slot.is_empty() { "None" } else { slot },
                    );
                }
            });
            ui.end_row();
            ui.label("");
            ui.horizontal(|ui| {
                ui.checkbox(&mut group.enabled, "Enabled");
                ui.checkbox(&mut group.include_in_full_dps, "Include in Full DPS");
            });
            ui.end_row();
        });
        ui.separator();

        let mut remove = None;
        egui::Grid::new("gems").num_columns(5).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
            ui.strong("Gem");
            ui.strong("Level");
            ui.strong("Quality");
            ui.strong("Enabled");
            ui.label("");
            ui.end_row();
            for (i, gem) in group.gems.iter_mut().enumerate() {
                let color = self
                    .choices
                    .iter()
                    .find(|c| c.gem_id == gem.gem_id)
                    .map_or(Color32::GRAY, |c| c.color);
                ui.colored_label(color, gem.display_name());
                ui.add(egui::DragValue::new(&mut gem.level).range(1..=40));
                ui.add(egui::DragValue::new(&mut gem.quality).range(0..=23));
                ui.checkbox(&mut gem.enabled, "");
                if ui.small_button("x").on_hover_text("Remove gem").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            group.gems.remove(i);
        }

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Add gem:");
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search by name or tag")
                    .desired_width(260.0),
            );
        });
        let query = self.search.trim().to_lowercase();
        if !query.is_empty() {
            let matches: Vec<&GemChoice> = self
                .choices
                .iter()
                .filter(|c| {
                    c.name.to_lowercase().contains(&query) || c.tags.to_lowercase().contains(&query)
                })
                .take(40)
                .collect();
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for c in &matches {
                    let label = format!("{}{}", c.name, if c.support { "  (support)" } else { "" });
                    let resp = ui
                        .selectable_label(false, RichText::new(label).color(c.color))
                        .on_hover_text(&c.tags);
                    if resp.clicked() {
                        group.gems.push(GemInstance::new(
                            &c.gem_id,
                            &c.skill_id,
                            &c.name,
                            c.max_level.min(20),
                        ));
                    }
                }
                if matches.is_empty() {
                    ui.weak("No gems match.");
                }
            });
        }
    }
}

fn gem_color(color: Option<u8>) -> Color32 {
    match color {
        Some(1) => Color32::from_rgb(0xe0, 0x50, 0x50),
        Some(2) => Color32::from_rgb(0x50, 0xd0, 0x50),
        Some(3) => Color32::from_rgb(0x70, 0x90, 0xf0),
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
