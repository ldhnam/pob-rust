//! The controls above the shown item on the Items tab, and the "Craft item..." popup, laid out
//! like Path of Building's (PoB's).
//!
//! [`ItemControls`] reads the shown item's text and draws a control for each thing that can be
//! changed: variants, sockets and links, enchantments, anoints, corruption, implicits, influences,
//! quality, catalyst, cluster jewels, affixes, added mods and rolls. The rules are in `pob_items` (`edit`, `craft`,
//! `enchant`, `corrupt`, `implicit`, `crucible`, `added`); a change gives the item's new text.
//! [`CraftPopup`] makes a new item from a base.

use eframe::egui::{self, Rect, vec2};
use pob_build::model::cluster_jewel_data;
use pob_data::GameData;
use pob_data::raw::RawTree;
use pob_items::added::AddedKind;
use pob_items::choice::Choice;
use pob_items::cluster::added_notable;
use pob_items::craft::{AffixGroup, AffixSlot};
use pob_items::edit::{CATALYST_NAMES, INFLUENCE_NAMES};
use pob_items::item::AffixInfo;
use pob_items::range::{Range, apply_range};
use pob_items::{ItemData, ParsedItem, Rarity};
use pob_tree::NotablePosition;

use super::item_added::{AddModPopup, PopupResult};
use super::item_browser::BrowserInput;
use super::item_choices::ChoiceInput;
use super::item_corrupt::{CorruptPopup, CruciblePopup};
use super::item_enchant::{AnointPopup, EnchantPopup};
use super::item_implicit::ImplicitPopup;
use super::item_sorting::ChoiceSorting;
use crate::ui::{style, widgets as w};

/// Socket colours: the letter in item text, and as shown.
const SOCKET_COLOURS: [(&str, &str); 4] =
    [("R", "^xE05030R"), ("G", "^x70FF70G"), ("B", "^x7070FFB"), ("W", "^xFFFFFFW")];

/// A popup that changes the shown item.
enum Popup {
    Add(AddModPopup),
    Enchant(EnchantPopup),
    Anoint(AnointPopup),
    Corrupt(CorruptPopup),
    Implicit(ImplicitPopup),
    Crucible(CruciblePopup),
}

/// The shown item's controls between frames.
#[derive(Default)]
pub struct ItemControls {
    /// The text `item` was read from; another text means another item is shown.
    text: String,
    item: Option<ParsedItem>,
    /// What each affix place can have. Looking it up goes through thousands of mods, so it's
    /// kept until the item changes.
    affixes: Vec<(AffixSlot, Vec<AffixGroup>)>,
    /// The line chosen in the drop-down of lines with a roll.
    range_line: usize,
    /// "Modifier sorting" of the affix lists.
    sorting: ChoiceSorting,
    popup: Option<Popup>,
}

impl ItemControls {
    /// Reads the shown item, unless it's the one from the last frame. Returns its text when reading
    /// changed it: a crafted cluster jewel gets its enchantments.
    fn load(&mut self, text: &str, data: &ItemData) -> Option<String> {
        if self.text == text {
            return None;
        }
        let item = pob_items::load_item_checked(text, None, false, data).ok();
        let mut item = item.filter(|i| i.base_name.is_some());
        let mut shown = text.to_string();
        if let Some(jewel) = item.as_mut().filter(|i| i.cluster_info(data).is_some()) {
            jewel.craft_cluster(data);
            shown = jewel.build_raw();
        }
        self.range_line = 0;
        self.popup = None;
        self.set(shown.clone(), item, data);
        (shown != text).then_some(shown)
    }

    fn set(&mut self, text: String, item: Option<ParsedItem>, data: &ItemData) {
        self.affixes = match &item {
            Some(item) if item.crafted == Some(true) => {
                let slots = item.affix_slots().into_iter();
                slots.map(|slot| (slot, item.affix_choices(data, slot))).collect()
            }
            _ => Vec::new(),
        };
        self.text = text;
        self.item = item;
    }

    /// The shown item's tooltip text, or `None` when its text can't be read.
    pub fn tooltip_text(&self, data: &ItemData) -> Option<String> {
        self.item.as_ref().map(|item| tooltip_text(item, data))
    }

    /// Draws the controls from `o` down. Returns their height, and the item's new text when the
    /// user changed something.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        o: egui::Pos2,
        text: &str,
        game: &GameData,
        input: BrowserInput<'_>,
        choices: &mut ChoiceInput<'_>,
    ) -> (f32, Option<String>) {
        let data = &input.ctx.items;
        let tree = game.trees.get(input.tree_version);
        let loaded = self.load(text, data);
        let Some(item) = &self.item else { return (0.0, None) };
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };
        let mut y = 0.0;
        // The item after this frame's change. Each control changes a copy.
        let mut changed: Option<ParsedItem> = None;
        let mut change = |edit: &dyn Fn(&mut ParsedItem)| {
            let mut new = item.clone();
            edit(&mut new);
            changed = Some(new);
        };

        // Variants.
        let variants = item.variant_choices();
        for (i, choice) in variants.iter().enumerate() {
            let id = format!("item_variant_{i}");
            let enabled = choice.options.len() > 1;
            let rect = at(0.0, y, 300.0, 20.0);
            if let Some(n) = w::dropdown(ui, rect, &id, &choice.options, choice.selected, enabled) {
                change(&|it| it.choose_variant(data, choice, n));
            }
            y += 24.0;
        }
        if !variants.is_empty() {
            y += 4.0;
        }

        // Sockets and links.
        if item.socket_limit() > 0 {
            let shown = item.coloured_sockets().min(item.socket_limit());
            let names = SOCKET_COLOURS.map(|(letter, _)| letter);
            for i in 0..shown {
                let x = i as f32 * 64.0;
                let current = names.iter().position(|c| *c == item.sockets[i].color);
                let text = current.map_or("", |c| SOCKET_COLOURS[c].1);
                let rect = at(x, y, 36.0, 20.0);
                let picked = w::dropdown_with(ui, rect, &format!("socket_{i}"), text, true, |ui| {
                    let mut picked = None;
                    for (n, (_, label)) in SOCKET_COLOURS.iter().enumerate() {
                        let label = crate::text::job(label, style::TEXT_SIZE);
                        if ui.selectable_label(current == Some(n), label).clicked() {
                            picked = Some(names[n]);
                        }
                    }
                    picked
                });
                if let Some(colour) = picked.flatten() {
                    change(&|it| it.set_socket_colour(data, i, colour));
                }
                if i + 1 < shown {
                    let mut linked = item.linked(i);
                    // Check boxes are told apart by their label, so each gets its own scope.
                    let clicked = ui
                        .push_id(("link", i), |ui| {
                            w::checkbox(ui, at(x + 40.0, y, 20.0, 20.0), "", &mut linked, true)
                                .on_hover_text("Linked")
                                .clicked()
                        })
                        .inner;
                    if clicked {
                        change(&|it| it.set_link(data, i, linked));
                    }
                }
            }
            if shown < item.socket_limit() {
                let rect = at((shown as f32 * 64.0 - 12.0).max(0.0), y, 20.0, 20.0);
                if w::button(ui, rect, "+", true, false).on_hover_text("Add a socket").clicked() {
                    change(&|it| it.add_socket(data));
                }
            }
            y += 28.0;
        }

        // Enchantments, anoints, corruption and implicits.
        let (enchants, anoints) = (item.enchant_slots(data), item.anoint_slots(data));
        let mut x = 0.0;
        for &slot in &enchants {
            let label = ["Change Enchantment...", "Change Enchantment 2..."][slot];
            if w::button(ui, at(x, y, 160.0, 20.0), label, true, false).clicked() {
                let popup = EnchantPopup::new(item, data, slot, game, input.skills);
                self.popup = Some(Popup::Enchant(popup));
            }
            x += 168.0;
        }
        for &slot in &anoints {
            let label = ["Anoint...", "Anoint 2...", "Anoint 3...", "Anoint 4..."][slot];
            if w::button(ui, at(x, y, 100.0, 20.0), label, true, false).clicked() {
                self.popup = Some(Popup::Anoint(AnointPopup::new(slot, game, input.tree_version)));
            }
            x += 108.0;
        }
        if item.can_corrupt() {
            if w::button(ui, at(x, y, 100.0, 20.0), "Corrupt...", true, false).clicked() {
                self.popup = Some(Popup::Corrupt(CorruptPopup::new(item, data)));
            }
            x += 108.0;
        }
        if item.can_add_implicit() {
            // The column is about 380 wide.
            if x > 260.0 {
                (x, y) = (0.0, y + 24.0);
            }
            if w::button(ui, at(x, y, 120.0, 20.0), "Add Implicit...", true, false).clicked() {
                self.popup = Some(Popup::Implicit(ImplicitPopup::new(item, data)));
            }
            x += 128.0;
        }
        if x > 0.0 {
            y += 28.0;
        }

        // Influences.
        if item.can_be_influenced == Some(true) {
            let choices = item.influence_choices();
            let names: Vec<&str> =
                std::iter::once("Influence").chain(choices.iter().map(|(_, name)| *name)).collect();
            let row = |n: usize| {
                let key = item.influences.get(n);
                key.and_then(|k| choices.iter().position(|(c, _)| c == k)).map_or(0, |i| i + 1)
            };
            let rows = [row(0), row(1)];
            for n in 0..2 {
                let rect = at(n as f32 * 108.0, y, 100.0, 20.0);
                let id = format!("influence_{n}");
                if let Some(picked) = w::dropdown(ui, rect, &id, &names, Some(rows[n]), true) {
                    let keys: Vec<&str> = [picked, rows[1 - n]]
                        .iter()
                        .filter_map(|r| Some(choices.get(r.checked_sub(1)?)?.0))
                        .collect();
                    change(&|it| it.set_influences(data, &keys));
                }
            }
            y += 28.0;
        }

        // Quality.
        if let Some(quality) = item.quality {
            let mut value = quality.max(0.0) as u32;
            let rect = at(0.0, y, 116.0, 20.0);
            if w::edit_number(ui, rect, "item_quality", "Quality", &mut value, 2, 0..=99).changed()
                && f64::from(value) != quality
            {
                change(&|it| it.set_quality(data, value));
            }
            y += 28.0;
        }

        // Catalyst.
        if item.takes_catalyst() {
            let catalyst = item.catalyst.unwrap_or(0);
            let rect = at(0.0, y, 250.0, 20.0);
            if let Some(n) =
                w::dropdown(ui, rect, "catalyst", &CATALYST_NAMES, Some(catalyst), true)
            {
                change(&|it| it.set_catalyst(data, n));
            }
            if catalyst > 0 {
                let quality = item.catalyst_quality.unwrap_or(20.0).max(0.0);
                let mut value = quality as u32;
                let rect = at(258.0, y, 110.0, 20.0);
                let edit =
                    w::edit_number(ui, rect, "catalyst_quality", "Quality", &mut value, 2, 0..=99);
                if edit.changed() && f64::from(value) != quality {
                    change(&|it| it.set_catalyst_quality(data, value));
                }
            }
            y += 28.0;
        }

        // What a cluster jewel's small passives grant, and how many passives it adds.
        if let Some(info) = item.cluster_info(data) {
            let choices = info.choices();
            let names: Vec<&str> = choices.iter().map(|(_, name)| *name).collect();
            let chosen = item.cluster_jewel_skill.as_deref();
            let row = choices.iter().position(|(id, _)| Some(*id) == chosen);
            let rect = at(0.0, y, 300.0, 20.0);
            if let Some(n) = w::dropdown(ui, rect, "cluster_skill", &names, row, true) {
                change(&|it| it.set_cluster_skill(data, choices[n].0));
            }
            y += 26.0;
            w::label(ui, o + vec2(0.0, y + 2.0), "^7Added Passives:", 14.0);
            let count = item.cluster_jewel_node_count.unwrap_or(info.min_nodes);
            let more = info.max_nodes - info.min_nodes;
            let (rect, knob) = (at(118.0, y, 150.0, 20.0), (count - info.min_nodes) / more);
            let (_, _, value) = w::slider(ui, rect, "cluster_passives", knob, more as usize);
            if let Some(new) = value.map(|v| (v * more + info.min_nodes).round())
                && new != count
            {
                change(&|it| it.set_cluster_passives(data, new as u32));
            }
            w::label(ui, o + vec2(276.0, y + 2.0), &format!("^7{count}"), 14.0);
            y += 28.0;
        }

        // Affixes, each with its roll below it. Comparing cluster jewels wouldn't say much, so PoB
        // doesn't sort their affixes.
        if !self.affixes.is_empty() && !item.is_cluster_jewel {
            w::label(ui, o + vec2(0.0, y + 3.0), "^7Modifier sorting:", style::TEXT_SIZE);
            self.sorting.ui(ui, at(130.0, y, 200.0, 20.0), "affix_sort");
            y += 28.0;
        }
        for (n, (slot, groups)) in self.affixes.iter().enumerate() {
            let slot = *slot;
            let Some(pool) = item.affix_pool(data) else { break };
            w::label(
                ui,
                o + vec2(0.0, y + 3.0),
                &format!("^7{}:", item.affix_label(data, slot)),
                12.0,
            );
            let affix = item.affix(slot);
            let row = affix.and_then(|a| groups.iter().position(|g| g.mods.contains(&a.mod_id)));
            let group = row.map(|r| &groups[r]);
            // The slider's place carries over to the next affix chosen here, as in PoB.
            let knob = affix.zip(group).map_or(0.5, |(a, g)| g.knob(a, pool));
            let sorting = &mut self.sorting;
            let rect = at(44.0, y, 418.0, 20.0);
            let text = group.map_or("None", |g| g.label.as_str());
            let id = format!("affix_{n}");
            let picked = w::dropdown_with(ui, rect, &id, text, true, |ui| {
                let mut picked = None;
                if ui.selectable_label(row.is_none(), "None").clicked() {
                    picked = Some(None);
                }
                let choice = |g: &AffixGroup| Some(Choice::Explicit(pool.get(g.middle())?.into()));
                let order = if item.is_cluster_jewel {
                    (0..groups.len()).collect()
                } else {
                    // The others replace the affix that is there.
                    let mut bare = item.clone();
                    if affix.is_some() {
                        bare.set_affix(data, slot, None);
                    }
                    let mods = groups.iter().filter_map(choice).collect();
                    sorting.order(ui.ctx(), choices, &bare, mods)
                };
                for i in order {
                    let group = &groups[i];
                    let response = ui.selectable_label(row == Some(i), group.label.as_str());
                    if response.clicked() {
                        picked = Some(Some(i));
                    }
                    // A cluster jewel's notable is compared as a passive.
                    if let Some(name) = added_notable(&group.label) {
                        if response.hovered() {
                            let (mut text, end) = notable_tooltip(name, tree, data);
                            text.splice(0..0, group_tooltip(group, pool));
                            choices.notable_tip(&response, name, text, end);
                        }
                        continue;
                    }
                    choices.tip(&response, item, || (group_tooltip(group, pool), choice(group)));
                }
                picked
            });
            if let Some(picked) = picked.flatten() {
                let choice = picked.map(|i| groups[i].roll(knob, pool));
                change(&|it| it.set_affix(data, slot, choice.clone()));
            }
            y += 24.0;
            if let Some(group) = group.filter(|g| g.has_range) {
                w::label(ui, o + vec2(8.0, y), "^7Roll:", 12.0);
                let tiers = group.mods.len();
                let rect = at(44.0, y - 2.0, if tiers > 1 { 300.0 } else { 100.0 }, 16.0);
                let (response, pointer, value) =
                    w::slider(ui, rect, &format!("affix_roll_{n}"), knob, tiers);
                if let Some(value) = value {
                    let choice = group.roll(value, pool);
                    change(&|it| it.set_affix(data, slot, Some(choice.clone())));
                }
                if let Some(pointer) = pointer {
                    response.on_hover_ui_at_pointer(|ui| {
                        lines(ui, &roll_tooltip(group, pointer, pool, data));
                    });
                }
                y += 18.0;
            }
        }
        if !self.affixes.is_empty() {
            y += 8.0;
        }

        // Added mods, each with a button to take it off.
        let (takes_mods, takes_crucible) =
            (item.takes_added_mods(data), item.takes_crucible_mods(data));
        if takes_mods
            && w::button(ui, at(0.0, y, 120.0, 20.0), "Add modifier...", true, false).clicked()
        {
            self.popup = Some(Popup::Add(AddModPopup::new(item, data)));
        }
        if takes_crucible {
            let rect = at(if takes_mods { 128.0 } else { 0.0 }, y, 150.0, 20.0);
            if w::button(ui, rect, "Add Crucible mod...", true, false).clicked() {
                self.popup = Some(Popup::Crucible(CruciblePopup::new(item, data, tree)));
            }
        }
        if takes_mods || takes_crucible {
            y += 24.0;
        }
        for (place, kind, text) in item.added_lines(data) {
            if w::button(ui, at(0.0, y, 70.0, 20.0), "Remove", true, false).clicked() {
                change(&|it| it.remove_added(data, place));
            }
            let label = match kind {
                AddedKind::Crafted => "^7Crafted: ^xB8DAF1",
                AddedKind::Custom => "^7Custom: ^x5CF0BB",
                AddedKind::Crucible => "^7Crucible: ^xFFA500",
            };
            w::label(ui, o + vec2(76.0, y + 2.0), &format!("{label}{text}"), style::TEXT_SIZE);
            y += 22.0;
        }
        if takes_mods || takes_crucible {
            y += 4.0;
        }
        if let Some(popup) = &mut self.popup {
            let result = match popup {
                Popup::Add(popup) => popup.ui(ui.ctx(), item, data, choices),
                Popup::Enchant(popup) => popup.ui(ui.ctx(), item, data, choices),
                Popup::Anoint(popup) => popup.ui(ui.ctx(), item, data, choices),
                Popup::Corrupt(popup) => popup.ui(ui.ctx(), item, data, choices),
                Popup::Implicit(popup) => popup.ui(ui.ctx(), item, data, choices),
                Popup::Crucible(popup) => popup.ui(ui.ctx(), item, data, tree, choices),
            };
            match result {
                PopupResult::Open => {}
                PopupResult::Cancelled => self.popup = None,
                PopupResult::Done(new) => {
                    self.popup = None;
                    change(&|it| it.clone_from(&new));
                }
            }
        }

        // Where a cluster jewel's notables are in its ring.
        let large = item.cluster_info(data).is_some_and(|info| info.size == "Large");
        if (large || item.title.as_deref() == Some("Megalomaniac"))
            && let Some(jewel) = cluster_jewel_data(item)
        {
            let places = input.ctx.clusters.notable_positions(&jewel);
            if !places.is_empty() {
                let label = "^7Notable positions (relative to entrance):";
                w::label(ui, o + vec2(0.0, y), label, 14.0);
                for (name, place) in &places {
                    y += 18.0;
                    let colour =
                        if *place == NotablePosition::Front { "^x33FF77" } else { "^xC8C8C8" };
                    // `{:?}` writes the variant's name.
                    let line = format!("{colour}{place:?}: ^7{name}");
                    w::label(ui, o + vec2(0.0, y), &line, 14.0);
                }
                y += 24.0;
            }
        }

        // The rolls of the item's other lines.
        let ranges = item.range_lines();
        if !ranges.is_empty() {
            let selected = self.range_line.min(ranges.len() - 1);
            let labels: Vec<&str> = ranges.iter().map(|(_, line, _)| *line).collect();
            let rect = at(0.0, y, 350.0, 18.0);
            if let Some(n) = w::dropdown(ui, rect, "range_line", &labels, Some(selected), true) {
                self.range_line = n;
            }
            let (place, _, range) = ranges[selected];
            let mut x = 358.0;
            if let Some(mut foulborn) = item.foulborn_line(place) {
                let tick = ui.push_id("foulborn", |ui| {
                    w::checkbox(ui, at(x, y, 18.0, 18.0), "", &mut foulborn, true)
                        .on_hover_text("Foulborn: the changed version of this modifier")
                });
                if tick.inner.clicked() {
                    change(&|it| it.switch_foulborn(data, place));
                }
                x += 24.0;
            }
            if place.slider
                && let (_, _, Some(value)) =
                    w::slider(ui, at(x, y, 100.0, 18.0), "range_roll", range, 1)
            {
                change(&|it| it.set_range(data, place, value));
            }
            y += 28.0;
        }

        let text = changed.map(|new| {
            let text = new.build_raw();
            self.set(text.clone(), Some(new), data);
            text
        });
        (y, text.or(loaded))
    }
}

/// Draws colour-coded tooltip lines.
fn lines(ui: &mut egui::Ui, lines: &[String]) {
    ui.set_max_width(440.0);
    for line in lines {
        ui.label(crate::text::job(line, 13.0));
    }
}

/// The tooltip of a row of an affix list: the mod, or its first and last tier.
fn group_tooltip(
    group: &AffixGroup,
    pool: &std::collections::HashMap<String, AffixInfo>,
) -> Vec<String> {
    let tier = |id: Option<&String>| id.and_then(|id| pool.get(id));
    let (Some(first), Some(last)) = (tier(group.mods.first()), tier(group.mods.last())) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let text = |m: &AffixInfo| m.lines.iter().map(|l| format!("^x8888FF{l}")).collect::<Vec<_>>();
    if group.mods.len() == 1 {
        out.push(format!("^7Affix: {}", first.affix));
        out.extend(text(first));
        if first.level > 1.0 {
            out.push(format!("^7Level: {}", first.level));
        }
    } else {
        out.push(format!("^7{} Tiers", group.mods.len()));
        out.extend(text(first));
        out.push("^7to".into());
        out.extend(text(last));
        out.push(format!("^7Level: {} to {}", first.level, last.level));
    }
    if !last.mod_tags.is_empty() {
        out.push(format!("^7Tags: {}", last.mod_tags.join(", ")));
    }
    out
}

/// What the row of a cluster jewel's notable says about the passive, and which jewels it can be on.
fn notable_tooltip(
    name: &str,
    tree: Option<&RawTree>,
    data: &ItemData,
) -> (Vec<String>, Vec<String>) {
    let mut text = vec![String::new(), format!("^xFFD27F{name}")];
    if let Some((_, passive)) = tree.and_then(|t| pob_tree::cluster_passive(t, name)) {
        let lines = |lines: &[String]| -> Vec<String> {
            lines.iter().flat_map(|l| l.split('\n')).map(str::to_string).collect()
        };
        text.extend(lines(&passive.stats).iter().map(|l| format!("^x8888FF{l}")));
        text.extend(lines(&passive.reminder_text).iter().map(|l| format!("^xA0A080{l}")));
    }
    text.push(String::new());
    let mut end = vec![String::new(), format!("^7{name} can appear on:")];
    for (base, skills) in data.jewels_with_notable(name) {
        end.push(format!("^x8888FF{base}:"));
        end.extend(skills.iter().map(|skill| format!("^7    {skill}")));
    }
    (text, end)
}

/// The tooltip of an affix's slider: the mod at the pointer's place.
fn roll_tooltip(
    group: &AffixGroup,
    value: f64,
    pool: &std::collections::HashMap<String, AffixInfo>,
    data: &ItemData,
) -> Vec<String> {
    let (id, range) = group.roll(value, pool);
    let Some(info) = pool.get(&id) else { return Vec::new() };
    let mut out: Vec<String> = info
        .lines
        .iter()
        .map(|line| {
            let rolled = apply_range(line, &Range::All(range), None, None, &data.scalability);
            format!("^x8888FF{}", rolled.unwrap_or_else(|_| line.clone()))
        })
        .collect();
    let tier = group.mods.iter().position(|m| *m == id).unwrap_or(0);
    out.push(if group.mods.len() > 1 {
        format!("^7Affix: Tier {} ({})", group.mods.len() - tier, info.affix)
    } else {
        format!("^7Affix: {}", info.affix)
    });
    out.extend(info.lines.iter().map(|l| format!("^8{l}")));
    if info.level > 1.0 {
        out.push(format!("^7Level: {}", info.level));
    }
    out
}

/// An item's tooltip text: its header, properties, and the lines it has now, at their rolls.
pub(super) fn tooltip_text(item: &ParsedItem, data: &ItemData) -> String {
    let mut out = vec![format!("Rarity: {}", item.rarity), item.name.clone()];
    if let Some(base) = item.base_name.as_ref().filter(|b| **b != item.name) {
        out.push(base.clone());
    }
    for key in &item.influences {
        let name = INFLUENCE_NAMES.iter().find(|(k, _)| k == key);
        out.extend(name.map(|(_, name)| format!("{name} Item")));
    }
    if let Some(quality) = item.quality.filter(|q| *q > 0.0) {
        out.push(format!("Quality: +{quality}%"));
    }
    if let (Some(catalyst), Some(quality)) = (item.catalyst, item.catalyst_quality)
        && let Some(name) = CATALYST_NAMES.get(catalyst).filter(|_| catalyst > 0)
    {
        out.push(format!("Catalyst: {name} +{quality}%"));
    }
    for (key, value) in item.armour_data.iter().flatten() {
        let name = match key.as_str() {
            "EnergyShield" => "Energy Shield",
            "Armour" | "Evasion" | "Ward" => key,
            _ => continue,
        };
        if *value > 0.0 {
            out.push(format!("{name}: {value}"));
        }
    }
    if !item.sockets.is_empty() {
        let mut sockets = String::from("Sockets: ");
        for (i, socket) in item.sockets.iter().enumerate() {
            if i > 0 {
                sockets.push(if item.linked(i - 1) { '-' } else { ' ' });
            }
            sockets.push_str(&socket.color);
        }
        out.push(sockets);
    }
    if let Some(level) = item.requirements.level.filter(|l| *l > 1.0) {
        out.push(format!("Requires Level {level}"));
    }
    let lists = [
        &item.enchant_mod_lines,
        &item.scourge_mod_lines,
        &item.class_requirement_mod_lines,
        &item.implicit_mod_lines,
        &item.explicit_mod_lines,
        &item.crucible_mod_lines,
    ];
    let shown = lists.into_iter().flatten().filter(|line| item.check_line(line));
    out.extend(shown.map(|line| item.rolled_line(line, data)));
    out.extend(item.corrupted.filter(|c| *c).map(|_| "Corrupted".to_string()));
    out.join("\n")
}

/// The rarities of the popup, in PoB's order.
const RARITIES: [(&str, Rarity); 5] = [
    ("^xC8C8C8Normal", Rarity::Normal),
    ("^x8888FFMagic", Rarity::Magic),
    ("^xFFFF77Rare", Rarity::Rare),
    ("^xAF6025Unique", Rarity::Unique),
    ("^x60C060Relic", Rarity::Relic),
];

/// PoB's "Craft Item" popup. The last choices stay for the next time.
pub struct CraftPopup {
    pub open: bool,
    /// Item types and their bases; empty until the popup is first drawn.
    types: Vec<(String, Vec<String>)>,
    rarity: usize,
    title: String,
    item_type: usize,
    base: usize,
}

impl Default for CraftPopup {
    fn default() -> Self {
        let (types, title) = (Vec::new(), String::new());
        Self { open: false, types, rarity: 2, title, item_type: 0, base: 0 }
    }
}

impl CraftPopup {
    /// Draws the popup while it's open. Returns the new item when the user presses "Create".
    pub fn ui(&mut self, ctx: &egui::Context, data: &ItemData) -> Option<ParsedItem> {
        if !self.open {
            return None;
        }
        if self.types.is_empty() {
            let own = |bases: Vec<&str>| bases.into_iter().map(str::to_string).collect();
            self.types = data.base_types().into_iter().map(|(ty, b)| (ty, own(b))).collect();
        }
        let mut created = None;
        egui::Window::new("Craft Item")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                let (area, _) = ui.allocate_exact_size(vec2(370.0, 110.0), egui::Sense::hover());
                let at = |x: f32, y: f32, width: f32, height: f32| {
                    Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
                };
                for (y, label) in [(6.0, "^7Rarity:"), (31.0, "^7Type:"), (56.0, "^7Base:")] {
                    w::label(ui, area.min + vec2(6.0, y), label, style::TEXT_SIZE);
                }
                let (name, _) = RARITIES[self.rarity];
                let picked = w::dropdown_with(
                    ui,
                    at(55.0, 5.0, 100.0, 18.0),
                    "craft_rarity",
                    name,
                    true,
                    |ui| {
                        let mut picked = None;
                        for (i, (name, _)) in RARITIES.iter().enumerate() {
                            let label = crate::text::job(name, style::TEXT_SIZE);
                            if ui.selectable_label(i == self.rarity, label).clicked() {
                                picked = Some(i);
                            }
                        }
                        picked
                    },
                );
                self.rarity = picked.flatten().unwrap_or(self.rarity);
                if self.rarity >= 2 {
                    w::edit(
                        ui,
                        at(160.0, 5.0, 190.0, 18.0),
                        "craft_name",
                        "Name",
                        &mut self.title,
                        "",
                    );
                }
                let types: Vec<&str> = self.types.iter().map(|(ty, _)| ty.as_str()).collect();
                let rect = at(55.0, 30.0, 295.0, 18.0);
                if let Some(n) =
                    w::dropdown(ui, rect, "craft_type", &types, Some(self.item_type), true)
                {
                    (self.item_type, self.base) = (n, 0);
                }
                let (rarity, title) = (RARITIES[self.rarity].1, self.title.as_str());
                let Some((_, bases)) = self.types.get(self.item_type) else { return };
                // PoB leaves out what a base's name has in brackets to tell it apart.
                let labels: Vec<&str> =
                    bases.iter().map(|b| b.split(" (").next().unwrap_or(b)).collect();
                let picked = w::dropdown_tips(
                    ui,
                    at(55.0, 55.0, 200.0, 18.0),
                    "craft_base",
                    &labels,
                    Some(self.base),
                    true,
                    |i, response| {
                        response.clone().on_hover_ui_at_pointer(|ui| {
                            if let Some(item) = data.new_item(&bases[i], rarity, title) {
                                let text = tooltip_text(&item, data);
                                let header = super::item_browser::header(&item);
                                super::items::item_tooltip(ui, &text, Some(&header), &[]);
                            }
                        });
                    },
                );
                self.base = picked.unwrap_or(self.base);
                if w::button(ui, at(100.0, 85.0, 80.0, 20.0), "Create", true, false).clicked() {
                    created = bases.get(self.base).and_then(|b| data.new_item(b, rarity, title));
                    self.open = false;
                }
                if w::button(ui, at(190.0, 85.0, 80.0, 20.0), "Cancel", true, false).clicked() {
                    self.open = false;
                }
            });
        created
    }
}
