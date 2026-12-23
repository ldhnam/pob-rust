//! The Skills tab, laid out like Path of Building's (PoB's): socket groups and their gems.
//!
//! A *socket group* is a set of gems linked together in one item; a *support* gem modifies the
//! active skill gems it's linked with. [`SkillsTab`] keeps the tab's own state (the selected
//! group, the gem being typed, gem options). Its `ui` draws the group list on the left and the
//! selected group's gems on the right, with a searchable gem picker.
//!
//! "Sort gems by DPS" works like PoB's: while a gem slot's picker is open, the tab asks the app
//! ([`SkillsTab::sort_request`]) to calculate the build with each gem in that slot
//! (`pob_calc::gem_sort`). The picker lists the supports that fit the group first, sorted by
//! the chosen DPS (or by name), with PoB's coloured mark for a gem that adds or loses DPS.

use eframe::egui::{self, Color32, FontId, Rect, Sense, pos2, vec2};
use pob_calc::compare::BuildChange;
use pob_calc::env::GemOverride;
use pob_data::GameData;
use pob_skills::{GemInstance, SLOTS, SkillSet, SocketGroup};

use crate::compare::{CompareRequest, Comparisons, tooltip};

/// A gem as the picker lists it.
struct GemChoice {
    gem_id: String,
    skill_id: String,
    name: String,
    tags: String,
    color: Color32,
    support: bool,
    /// The gem's normal maximum level.
    max_level: u32,
    /// An old version of a gem, hidden unless "Show legacy gems" is on.
    legacy: bool,
    /// An awakened version of another support (PoB's `plusVersionOf`).
    plus_version: bool,
    /// An exceptional support gem (its tags contain "Exceptional").
    exceptional: bool,
}

/// The Skills tab's state between frames.
pub struct SkillsTab {
    /// Every gem the picker can offer, sorted by name.
    choices: Vec<GemChoice>,
    /// Index of the socket group shown on the right.
    selected: usize,
    /// Gem name being typed into a gem slot: (slot index, text). While set, the picker list is
    /// open under that slot.
    gem_edit: Option<(usize, String)>,
    /// A gem slot whose picker opens on the first frame (debug hook, see `debug.rs`).
    open_picker: Option<usize>,
    /// The "Gem Options" settings, as in PoB. `default_level` indexes `DEFAULT_LEVELS` and
    /// `show_support` indexes `SUPPORT_TYPES`.
    default_level: usize,
    default_quality: u32,
    show_support: usize,
    show_legacy: bool,
    /// "Sort gems by DPS" and the output it sorts by (an index into `SORT_FIELDS`).
    sort_by_dps: bool,
    sort_field: usize,
}

/// A gem slot to sort the picker for, with the options the sort depends on.
#[derive(Debug, Clone, PartialEq)]
pub struct GemSortRequest {
    /// The socket group and the gem slot in it, from 0.
    pub group: usize,
    pub index: usize,
    /// The output to sort by (PoB's `sortGemsByDPSField`).
    pub field: &'static str,
    /// PoB's name for the default gem level choice, and the default gem quality.
    pub default_level: &'static str,
    pub default_quality: u32,
}

/// A worked-out gem sort, for the request it answers.
#[derive(Debug, Clone)]
pub struct GemSortResult {
    pub request: GemSortRequest,
    pub sort: pob_calc::gem_sort::GemSort,
}

/// PoB's choices for the level a newly added gem gets.
const DEFAULT_LEVELS: [&str; 5] =
    ["Normal Maximum", "Corrupted Maximum", "Awakened Maximum", "Match Character Level", "Level 1"];
/// PoB's outputs to sort gems by: (label, output name). Combined DPS is PoB's default.
const SORT_FIELDS: [(&str, &str); 9] = pob_calc::gem_sort::SORT_FIELDS;
const DEFAULT_SORT_FIELD: usize = 1;
/// PoB's filter choices for which support gems the picker shows.
const SUPPORT_TYPES: [&str; 3] = ["All", "Non-Exceptional", "Exceptional"];

impl SkillsTab {
    /// Shows the first socket group: another skill set was chosen.
    pub fn set_switched(&mut self) {
        self.gem_edit = None;
        self.selected = 0;
    }

    /// Closes the gem picker: the socket groups were put back to an earlier state, with this many
    /// of them. The same group stays selected, if it is still there.
    pub fn groups_restored(&mut self, groups: usize) {
        self.gem_edit = None;
        self.selected = self.selected.min(groups.saturating_sub(1));
    }

    /// Builds the gem list from the game data, leaving out gems marked hidden.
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
            gem_edit: None,
            open_picker: std::env::var("POB_GUI_GEM_PICKER").ok().and_then(|v| v.parse().ok()),
            default_level: 0,
            default_quality: 0,
            show_support: 0,
            show_legacy: false,
            sort_by_dps: true,
            sort_field: DEFAULT_SORT_FIELD,
        }
    }

    /// Every gem the picker can offer, by gem id: the gems the sort works out (PoB's list
    /// before its filters for legacy and exceptional gems, which only hide rows).
    pub fn gem_ids(&self) -> Vec<String> {
        self.choices.iter().map(|c| c.gem_id.clone()).collect()
    }

    /// The gem slot whose picker is open, for the app to work out its gem sort (PoB sorts
    /// with or without "Sort gems by DPS": the supports that fit come first either way).
    pub fn sort_request(&self) -> Option<GemSortRequest> {
        let (index, _) = self.gem_edit.as_ref()?;
        Some(GemSortRequest {
            group: self.selected,
            index: *index,
            field: SORT_FIELDS[self.sort_field].1,
            default_level: pob_calc::gem_sort::DEFAULT_GEM_LEVELS[self.default_level].1,
            default_quality: self.default_quality,
        })
    }

    /// The level a newly added gem gets, following the "Default gem level" option.
    ///
    /// Same rules as PoB: corrupted maximum is one above normal (but awakened supports stay at
    /// their maximum), and "Match Character Level" picks the highest level the character can
    /// use.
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

    /// Gems the picker offers for `query`, as in PoB's gem picker.
    ///
    /// Filters by the legacy and support options, then by a case-insensitive match on the
    /// name or tags. Legacy awakened supports count as exceptional.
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

    /// Draws the Skills tab and edits `skills` and `main_socket_group` in place.
    ///
    /// `character_level` is used for the "Match Character Level" gem option. `gem_sort` is
    /// the app's latest answer to [`Self::sort_request`], if any.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        data: &GameData,
        skills: &mut SkillSet,
        main_socket_group: &mut usize,
        character_level: u32,
        gem_sort: Option<&GemSortResult>,
        compare: &mut Comparisons,
    ) {
        use crate::ui::{style, widgets as w};
        let o = ui.max_rect().min;
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };

        // The app draws the skill set's drop-down above this.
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
        w::checkbox(ui, opt(70.0, 20.0), "Sort gems by DPS:", &mut self.sort_by_dps, true);
        let labels: Vec<&str> = SORT_FIELDS.iter().map(|(label, _)| *label).collect();
        let r = at(220.0, options_y + 70.0, 140.0, 20.0);
        if let Some(i) = w::dropdown(ui, r, "sort_gems", &labels, Some(self.sort_field), true) {
            self.sort_field = i;
        }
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
            // The sort for the open picker's slot, if the app has worked it out.
            let request = self.sort_request();
            let sort = gem_sort.filter(|s| Some(&s.request) == request.as_ref()).map(|s| &s.sort);
            self.group_detail(
                ui,
                o + vec2(400.0, 54.0),
                data,
                &mut skills.groups[self.selected],
                character_level,
                sort,
                compare,
            );
        }
    }

    /// Draws the "Socket Groups:" list with its New / Delete All / Delete buttons, like PoB.
    ///
    /// Click selects a group, Ctrl+click toggles it, right click makes it the main group and
    /// Ctrl+right click toggles "Include in Full DPS".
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

        let rows: Vec<String> =
            skills.groups.iter().enumerate().map(|(i, g)| group_row_text(g, i == *main)).collect();
        let selected = Some(self.selected).filter(|i| *i < rows.len());
        let res =
            w::list(ui, rect, "socket_groups", rows.len(), 16.0, selected, |i| rows[i].clone());
        let ctrl = ui.input(|inp| inp.modifiers.command);
        if let Some(i) = res.clicked {
            if ctrl {
                skills.groups[i].enabled = !skills.groups[i].enabled;
            } else {
                self.selected = i;
                self.gem_edit = None;
            }
        }
        if let Some(i) = res.secondary_clicked {
            if ctrl {
                skills.groups[i].include_in_full_dps = !skills.groups[i].include_in_full_dps;
            } else {
                *main = i;
            }
        }
    }

    /// Draws the selected socket group: label, slot, enabled flags and gem slots. `sort` is
    /// the gem sort for the slot whose picker is open; `compare` holds the stat differences
    /// for tooltips and collects the ones still to work out.
    #[allow(clippy::too_many_arguments)]
    fn group_detail(
        &mut self,
        ui: &mut egui::Ui,
        o: egui::Pos2,
        data: &GameData,
        group: &mut SocketGroup,
        character_level: u32,
        sort: Option<&pob_calc::gem_sort::GemSort>,
        compare: &mut Comparisons,
    ) {
        use crate::ui::{style, widgets as w};
        let group_index = self.selected;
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

        // Gem slots, as in PoB: one row per gem plus an empty row to add one. Changes (remove,
        // pick) are recorded in the loop and applied after it, so we don't change
        // `group.gems` while looping over its indices.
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
            // Clone the typed text so we don't keep `self.gem_edit` borrowed while we may
            // replace it below.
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
            // Debug hook: open this slot's picker once, as if its box had been clicked.
            if self.open_picker == Some(i) {
                // The box has the focus a frame after asking; the picker closes without it.
                if resp.has_focus() {
                    self.open_picker = None;
                    self.gem_edit = Some((i, String::new()));
                } else {
                    resp.request_focus();
                    ui.ctx().request_repaint();
                }
            } else if resp.changed() || (resp.gained_focus() && editing.is_none()) {
                self.gem_edit = Some((i, text.clone()));
            }
            if let Some((_, query)) = self.gem_edit.as_ref().filter(|(s, _)| *s == i) {
                let query = query.clone();
                let enter = resp.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter));
                // A row's tooltip: the gem's tags, then what picking it changes. PoB counts
                // the full DPS there only when the gems are sorted by it.
                let mut tip = |c: &GemChoice, row: &egui::Response| {
                    let gem = GemOverride {
                        group: group_index,
                        index: i,
                        gem_id: c.gem_id.clone(),
                        level: self.default_gem_level(data, c, character_level),
                        quality: f64::from(self.default_quality),
                    };
                    let full_dps = SORT_FIELDS[self.sort_field].1 == "FullDPS";
                    tooltip(row, &c.tags, compare, Some(CompareRequest::Gem(gem, full_dps)));
                };
                let (choice, over) = self.gem_list(ui, name_rect, &query, enter, sort, &mut tip);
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
            let quality = w::edit_number(
                ui,
                at(386.0, y, 60.0, 20.0),
                &format!("gem_quality_{i}"),
                "",
                &mut gem.quality,
                2,
                0..=23,
            );
            let change = BuildChange::GemQuality { group: group_index, gem: i };
            tooltip(&quality, "", compare, Some(CompareRequest::Change(change)));
            // Each box needs its own id, which the label (none here) would give it.
            let enabled = ui
                .push_id(("gem_enabled", i), |ui| {
                    w::checkbox(ui, at(464.0, y, 20.0, 20.0), "", &mut gem.enabled, true)
                })
                .inner;
            let change = BuildChange::ToggleGem { group: group_index, gem: i };
            tooltip(&enabled, "", compare, Some(CompareRequest::Change(change)));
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

    /// Draws the gem picker list under a gem name box, in a floating `Area` above other widgets.
    ///
    /// With a gem sort, the gems are in PoB's order (see `pob_calc::gem_sort::sort_gem_list`)
    /// and a gem PoB calculated gets its mark on the right: a check mark for a support that
    /// fits, a "+" for a gem with a global effect, green for more DPS, red for less, yellow
    /// for the same. `tip` gives each row its tooltip.
    ///
    /// Returns the index of the picked gem in `choices` (on click, or the first match on Enter)
    /// and whether the pointer is over the list.
    fn gem_list(
        &self,
        ui: &egui::Ui,
        below: Rect,
        query: &str,
        enter: bool,
        sort: Option<&pob_calc::gem_sort::GemSort>,
        tip: &mut dyn FnMut(&GemChoice, &egui::Response),
    ) -> (Option<usize>, bool) {
        use crate::ui::{style, widgets as w};
        let mut matches = self.matches(query);
        if let Some(sort) = sort {
            let by_id: std::collections::HashMap<&str, &GemChoice> =
                matches.iter().map(|c| (c.gem_id.as_str(), *c)).collect();
            let mut ids: Vec<String> = matches.iter().map(|c| c.gem_id.clone()).collect();
            let name = |id: &str| by_id.get(id).map_or("", |c| c.name.as_str());
            pob_calc::gem_sort::sort_gem_list(&mut ids, sort, self.sort_by_dps, name);
            matches = ids.iter().filter_map(|id| by_id.get(id.as_str()).copied()).collect();
        }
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
                // The rows go inside the frame, not after it, where `ui` would put them.
                let inside = egui::UiBuilder::new().max_rect(rect.shrink(2.0));
                let mut ui = ui.new_child(inside);
                egui::ScrollArea::vertical().max_height(height - 4.0).show(&mut ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for c in &matches {
                        let (row, resp) = ui
                            .allocate_exact_size(vec2(below.width() - 4.0, row_h), Sense::click());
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
                        if let Some(sort) = sort {
                            gem_mark(ui, row, sort, &c.gem_id);
                        }
                        // Store a raw pointer to the clicked choice, not a reference: it's
                        // only compared with `std::ptr::eq` below to find its index, never
                        // read, so no `unsafe` is needed.
                        tip(c, &resp);
                        if resp.clicked() {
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

/// PoB's mark on a gem picker row for a gem the sort calculated: a check mark for a support
/// that fits the group, a "+" for a gem with a global effect, in the gem's DPS colour.
fn gem_mark(ui: &egui::Ui, row: Rect, sort: &pob_calc::gem_sort::GemSort, gem_id: &str) {
    let Some(code) = sort.colours.get(gem_id) else { return };
    let colour = crate::text::parse(&format!("{code}+")).first().map_or(Color32::WHITE, |r| r.0);
    let centre = pos2(row.right() - row.height() / 2.0 - 4.0, row.center().y);
    let size = row.height() * 0.4;
    let painter = ui.painter().with_clip_rect(row);
    if sort.can_support.contains(gem_id) {
        let stroke = egui::Stroke::new(2.0, colour);
        let low = centre + vec2(-size * 0.2, size * 0.5);
        painter.line_segment([centre + vec2(-size * 0.7, 0.0), low], stroke);
        painter.line_segment([low, centre + vec2(size * 0.7, -size * 0.7)], stroke);
    } else {
        painter.text(
            centre,
            egui::Align2::CENTER_CENTER,
            "+",
            FontId::proportional(crate::ui::style::TEXT_SIZE),
            colour,
        );
    }
}

/// The text of a socket group's row in the list, with PoB's colour codes and status tags.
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

/// A gem's text colour from its colour id: 1 red (Strength), 2 green (Dexterity), 3 blue
/// (Intelligence), otherwise white-ish.
fn gem_color(color: Option<u8>) -> Color32 {
    match color {
        // PoB's colours for Strength, Dexterity and Intelligence.
        Some(1) => Color32::from_rgb(0xe0, 0x50, 0x30),
        Some(2) => Color32::from_rgb(0x70, 0xff, 0x70),
        Some(3) => Color32::from_rgb(0x70, 0x70, 0xff),
        _ => Color32::from_gray(0xe0),
    }
}

/// The groups the sidebar's main skill drop-down offers: (group index, group name).
///
/// A group is listed when it's enabled and has at least one enabled active (non-support) gem.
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

/// The drop-downs of a build's main skill: its socket group, and which of the group's skills.
/// `salt` tells those of one build from another's; `main_group` counts from 0.
pub fn main_skill_choice(
    ui: &mut egui::Ui,
    salt: &str,
    [group_rect, skill_rect]: [Rect; 2],
    data: &GameData,
    skills: &mut SkillSet,
    main_group: &mut usize,
) {
    use crate::ui::widgets as w;
    let (group_id, skill_id) = (format!("{salt}_socket_group"), format!("{salt}_skill"));
    let options = main_skill_options(data, skills);
    let names: Vec<&str> = options.iter().map(|(_, n)| n.as_str()).collect();
    let selected = options.iter().position(|(i, _)| i == main_group);
    if options.is_empty() {
        w::dropdown(ui, group_rect, &group_id, &["<No skills added yet>"], Some(0), false);
    } else if let Some(i) =
        w::dropdown(ui, group_rect, &group_id, &names, Some(selected.unwrap_or(0)), true)
    {
        *main_group = options[i].0;
    }
    // The chosen group's active (non-support) skills.
    let group_index =
        options.iter().find(|(i, _)| i == main_group).or(options.first()).map(|(i, _)| *i);
    let Some(group) = group_index.and_then(|i| skills.groups.get_mut(i)) else {
        w::dropdown::<&str>(ui, skill_rect, &skill_id, &[], None, false);
        return;
    };
    let is_support =
        |g: &GemInstance| data.skills.get(&g.skill_id).and_then(|s| s.support).unwrap_or(false);
    let active = group.gems.iter().filter(|g| g.enabled && !is_support(g));
    let active: Vec<String> = active.map(|g| g.display_name().to_string()).collect();
    let current = group.main_active_skill.saturating_sub(1).min(active.len().saturating_sub(1));
    let picked = w::dropdown(ui, skill_rect, &skill_id, &active, Some(current), active.len() > 1);
    if let Some(i) = picked {
        group.main_active_skill = i + 1;
    }
}
