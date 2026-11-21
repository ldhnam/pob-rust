//! Items tab: equipment slots, the build's items, pasting item text, unique and base browsers.

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};
use pob_data::GameData;
use pob_items::{Item, ItemHeader, ItemSet, Rarity, SLOTS};

/// The build's items and equipped set.
#[derive(Default)]
pub struct BuildItems {
    pub items: Vec<Item>,
    pub set: ItemSet,
}

impl BuildItems {
    fn next_id(&self) -> u32 {
        self.items.iter().map(|i| i.id).max().unwrap_or(0) + 1
    }

    pub fn add(&mut self, text: String) -> u32 {
        let id = self.next_id();
        self.items.push(Item { id, text });
        id
    }
}

/// An entry in the "Import from" database list (upstream `ItemDBControl`).
struct DbEntry {
    header: ItemHeader,
    item_type: String,
    text: String,
}

/// Databases offered by "Import from:" (upstream: Uniques, Rare Templates, Viscera; we have
/// uniques and plain bases).
const DATABASES: [&str; 2] = ["Uniques", "Bases"];
/// Slot filter (upstream `ItemDBControl` slot list).
const DB_SLOTS: [&str; 13] = [
    "Any slot",
    "Weapon 1",
    "Weapon 2",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring",
    "Belt",
    "Flask",
    "Jewel",
    "Other",
];
const SEARCH_MODES: [&str; 3] = ["Anywhere", "Names", "Modifiers"];

pub struct ItemsTab {
    base_names: Vec<String>,
    /// Uniques, then bases.
    db: [Vec<DbEntry>; 2],
    db_types: [Vec<String>; 2],
    db_index: usize,
    db_slot: usize,
    db_type: usize,
    db_search: String,
    db_search_mode: usize,
    db_selected: Option<usize>,
    /// Selected row in the item list.
    selected: Option<usize>,
    /// The item shown on the right (upstream `displayItem`): text and, for build items, its id.
    display: Option<(String, Option<u32>)>,
    /// Item text editor popup (upstream "Create custom" / "Edit..."): text and error.
    editor: Option<(String, Option<String>)>,
    message: Option<(String, bool)>,
}

impl ItemsTab {
    pub fn new(data: &GameData) -> Self {
        let mut base_names: Vec<String> = data.bases.keys().cloned().collect();
        base_names.sort();
        let item_type =
            |base: &str| data.bases.get(base).map(|b| b.item_type.clone()).unwrap_or_default();
        let mut uniques: Vec<DbEntry> = data
            .uniques
            .values()
            .flatten()
            .filter_map(|text| {
                let full = format!("Rarity: UNIQUE\n{}", text.trim());
                let header = pob_items::parse_header(&full, base_names.iter().map(String::as_str))?;
                Some(DbEntry { item_type: item_type(&header.base), header, text: full })
            })
            .collect();
        uniques.sort_by(|a, b| a.header.name.cmp(&b.header.name));
        let bases: Vec<DbEntry> = base_names
            .iter()
            .filter(|n| data.bases.get(*n).is_some_and(|b| b.hidden != Some(true)))
            .map(|n| DbEntry {
                header: ItemHeader { rarity: Rarity::Normal, name: n.clone(), base: n.clone() },
                item_type: item_type(n),
                text: format!("Rarity: NORMAL\n{n}"),
            })
            .collect();
        let types = |db: &[DbEntry]| {
            let mut t: Vec<String> =
                db.iter().map(|e| e.item_type.clone()).filter(|t| !t.is_empty()).collect();
            t.sort();
            t.dedup();
            t.insert(0, "Any type".into());
            t
        };
        let db_types = [types(&uniques), types(&bases)];
        Self {
            base_names,
            db: [uniques, bases],
            db_types,
            db_index: 0,
            db_slot: 0,
            db_type: 0,
            db_search: String::new(),
            db_search_mode: 0,
            db_selected: None,
            selected: None,
            display: None,
            editor: None,
            message: None,
        }
    }

    fn header(&self, text: &str) -> Option<ItemHeader> {
        pob_items::parse_header(text, self.base_names.iter().map(String::as_str))
    }

    /// The Items tab, laid out like upstream `ItemsTab.lua`.
    pub fn ui(&mut self, ui: &mut egui::Ui, data: &GameData, items: &mut BuildItems) {
        use crate::ui::{style, widgets as w};
        let o = ui.max_rect().min;
        let bottom = ui.max_rect().bottom();
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };
        let font = FontId::proportional(style::TEXT_SIZE);
        let right_label = |ui: &egui::Ui, x: f32, y: f32, text: &str| {
            ui.painter().text(
                o + vec2(x, y + 10.0),
                egui::Align2::RIGHT_CENTER,
                text,
                font.clone(),
                Color32::WHITE,
            );
        };

        // Item set and trade.
        right_label(ui, 94.0, 8.0, "Item set:");
        w::dropdown(ui, at(96.0, 8.0, 216.0, 20.0), "item_set", &["Default"], Some(0), true);
        w::button(ui, at(316.0, 8.0, 90.0, 20.0), "Manage...", false, false)
            .on_disabled_hover_text("Several item sets per build aren't available yet.");
        w::button(ui, at(96.0, 32.0, 310.0, 20.0), "Trade for these items", false, false)
            .on_disabled_hover_text("Trade search isn't available.");

        // Equipped items.
        w::label(ui, o + vec2(96.0, 58.0), "^7Equipped items:", style::TEXT_SIZE);
        right_label(ui, 364.0, 55.0, "Weapon Set:");
        w::button(ui, at(368.0, 56.0, 18.0, 18.0), "I", true, true);
        w::button(ui, at(388.0, 56.0, 18.0, 18.0), "II", false, false)
            .on_disabled_hover_text("The second weapon set isn't available yet.");
        for (n, slot) in SLOTS.iter().enumerate() {
            let y = 76.0 + n as f32 * 22.0;
            right_label(ui, 94.0, y, &format!("{slot}:"));
            let fitting: Vec<(u32, String)> = items
                .items
                .iter()
                .filter_map(|item| {
                    let h = self.header(&item.text)?;
                    let fits = data
                        .bases
                        .get(&h.base)
                        .is_some_and(|b| pob_items::slot_accepts(slot, &b.item_type));
                    fits.then(|| (item.id, coded_name(&h)))
                })
                .collect();
            let current = items.set.slots.get(*slot).copied();
            let text = current
                .and_then(|id| fitting.iter().find(|(i, _)| *i == id))
                .map_or_else(|| "None".to_string(), |(_, n)| n.clone());
            let picked = w::dropdown_with(
                ui,
                at(96.0, y, 310.0, 20.0),
                &format!("slot_{slot}"),
                &text,
                !fitting.is_empty(),
                |ui| {
                    let mut picked = None;
                    if ui.selectable_label(current.is_none(), "None").clicked() {
                        picked = Some(None);
                    }
                    for (id, name) in &fitting {
                        let plain: String =
                            crate::text::parse(name).into_iter().map(|(_, r)| r).collect();
                        let colour =
                            crate::text::parse(name).first().map_or(Color32::WHITE, |(c, _)| *c);
                        if ui
                            .selectable_label(
                                current == Some(*id),
                                egui::RichText::new(plain).color(colour),
                            )
                            .clicked()
                        {
                            picked = Some(Some(*id));
                        }
                    }
                    picked
                },
            );
            match picked.flatten() {
                Some(Some(id)) => {
                    items.set.slots.insert((*slot).to_string(), id);
                }
                Some(None) => {
                    items.set.slots.remove(*slot);
                }
                None => {}
            }
        }

        self.item_list(ui, at(426.0, 28.0, 360.0, 308.0), data, items);
        self.database(ui, o, bottom, items);
        self.display_item(ui, o + vec2(806.0, 8.0), items);
        self.editor_popup(ui, items);
    }

    /// Upstream `ItemListControl`: the build's items, with Sort and Del Unused.
    fn item_list(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        data: &GameData,
        items: &mut BuildItems,
    ) {
        use crate::ui::widgets as w;
        let top = rect.top() - 20.0;
        w::dropdown(
            ui,
            Rect::from_min_size(pos2(rect.left(), top), vec2(110.0, 18.0)),
            "item_filter",
            &["All items"],
            Some(0),
            false,
        );
        if w::button(
            ui,
            Rect::from_min_size(pos2(rect.left() + 114.0, top), vec2(42.0, 18.0)),
            "Sort",
            !items.items.is_empty(),
            false,
        )
        .on_hover_text("Sort the items by name.")
        .clicked()
        {
            let names: std::collections::HashMap<u32, String> = items
                .items
                .iter()
                .map(|i| (i.id, self.header(&i.text).map(|h| h.name).unwrap_or_default()))
                .collect();
            items.items.sort_by(|a, b| names[&a.id].cmp(&names[&b.id]));
            self.selected = None;
        }
        let equipped = |id: u32, items: &BuildItems| items.set.slots.values().any(|v| *v == id);
        let unused = items.items.iter().any(|i| !equipped(i.id, items));
        if w::button(
            ui,
            Rect::from_min_size(pos2(rect.left() + 160.0, top), vec2(84.0, 18.0)),
            "Del Unused",
            unused,
            false,
        )
        .on_hover_text("Delete the items that aren't equipped.")
        .clicked()
        {
            let keep: Vec<_> =
                items.items.iter().filter(|i| equipped(i.id, items)).cloned().collect();
            items.items = keep;
            self.selected = None;
        }

        let rows: Vec<String> = items
            .items
            .iter()
            .map(|item| {
                let name = self
                    .header(&item.text)
                    .map_or_else(|| "^8(unreadable item)".into(), |h| coded_name(&h));
                let used = if equipped(item.id, items) { "" } else { "  ^9(Unused)" };
                format!("{name}{used}")
            })
            .collect();
        let res =
            w::list(ui, rect, "item_list", rows.len(), 16.0, self.selected, |i| rows[i].clone());
        if let Some(i) = res.clicked {
            self.selected = Some(i);
            // Ctrl + click equips the item in the first slot it fits (upstream).
            if ui.input(|inp| inp.modifiers.command) {
                let item = &items.items[i];
                if let Some(h) = self.header(&item.text)
                    && let Some(base) = data.bases.get(&h.base)
                    && let Some(slot) =
                        SLOTS.iter().find(|s| pob_items::slot_accepts(s, &base.item_type))
                {
                    items.set.slots.insert((*slot).to_string(), item.id);
                }
            }
        }
        if let Some(i) = res.double_clicked {
            self.display = Some((items.items[i].text.clone(), Some(items.items[i].id)));
        }
        if let Some(i) = res.hovered {
            let text = items.items[i].text.clone();
            let header = self.header(&text);
            res.response.on_hover_ui_at_pointer(|ui| item_tooltip(ui, &text, header.as_ref()));
        }
        // Delete key removes the selected item (upstream `OnSelDelete`).
        if let Some(i) = self.selected.filter(|i| *i < items.items.len())
            && ui.memory(|m| m.focused().is_none())
            && ui.input(|inp| inp.key_pressed(egui::Key::Delete))
        {
            let id = items.items.remove(i).id;
            items.set.slots.retain(|_, v| *v != id);
            self.selected = None;
        }
    }

    /// "Import from:" and the item database list (upstream `ItemDBControl`).
    fn database(&mut self, ui: &mut egui::Ui, o: egui::Pos2, bottom: f32, items: &mut BuildItems) {
        use crate::ui::{style, widgets as w};
        let at = |x: f32, y: f32, width: f32, height: f32| {
            Rect::from_min_size(o + vec2(x, y), vec2(width, height))
        };
        let x = 426.0;
        w::label(ui, o + vec2(x, 351.0), "^7Import from:", style::TEXT_SIZE);
        let label_w = w::text_width(ui, "Import from:", FontId::proportional(style::TEXT_SIZE));
        if let Some(i) = w::dropdown(
            ui,
            at(x + label_w + 4.0, 350.0, 150.0, 18.0),
            "item_db",
            &DATABASES,
            Some(self.db_index),
            true,
        ) && i != self.db_index
        {
            self.db_index = i;
            self.db_type = 0;
            self.db_selected = None;
        }
        if let Some(i) = w::dropdown(
            ui,
            at(x, 374.0, 179.0, 18.0),
            "db_slot",
            &DB_SLOTS,
            Some(self.db_slot),
            true,
        ) {
            self.db_slot = i;
            self.db_selected = None;
        }
        let types = &self.db_types[self.db_index];
        if let Some(i) = w::dropdown(
            ui,
            at(x + 181.0, 374.0, 179.0, 18.0),
            "db_type",
            types,
            Some(self.db_type),
            true,
        ) {
            self.db_type = i;
            self.db_selected = None;
        }
        if w::edit(ui, at(x, 394.0, 258.0, 18.0), "db_search", "Search", &mut self.db_search, "")
            .changed()
        {
            self.db_selected = None;
        }
        if let Some(i) = w::dropdown(
            ui,
            at(x + 260.0, 394.0, 100.0, 18.0),
            "db_search_mode",
            &SEARCH_MODES,
            Some(self.db_search_mode),
            true,
        ) {
            self.db_search_mode = i;
        }

        let q = self.db_search.trim().to_lowercase();
        let type_filter = (self.db_type > 0).then(|| types[self.db_type].as_str());
        let entries: Vec<&DbEntry> = self.db[self.db_index]
            .iter()
            .filter(|e| type_filter.is_none_or(|t| e.item_type == t))
            .filter(|e| match DB_SLOTS[self.db_slot] {
                "Any slot" => true,
                "Ring" => e.item_type == "Ring",
                "Flask" => e.item_type == "Flask",
                "Jewel" => e.item_type.contains("Jewel"),
                "Other" => {
                    !SLOTS.iter().any(|s| pob_items::slot_accepts(s, &e.item_type))
                        && !e.item_type.contains("Jewel")
                }
                slot => pob_items::slot_accepts(slot, &e.item_type),
            })
            .filter(|e| {
                q.is_empty() || {
                    let name = e.header.name.to_lowercase().contains(&q)
                        || e.header.base.to_lowercase().contains(&q);
                    let mods = || e.text.to_lowercase().contains(&q);
                    match self.db_search_mode {
                        1 => name,
                        2 => mods(),
                        _ => name || mods(),
                    }
                }
            })
            .collect();
        let top = o.y + 416.0;
        let rect = Rect::from_min_max(
            pos2(o.x + x, top),
            pos2(o.x + x + 360.0, (top + 260.0).min(bottom - 4.0).max(top + 40.0)),
        );
        let selected = self.db_selected.filter(|i| *i < entries.len());
        let res = w::list(
            ui,
            rect,
            &format!("item_db_{}", self.db_index),
            entries.len(),
            16.0,
            selected,
            |i| coded_name(&entries[i].header),
        );
        if let Some(i) = res.clicked {
            self.db_selected = Some(i);
            if ui.input(|inp| inp.modifiers.command) {
                items.add(entries[i].text.clone());
                self.message =
                    Some((format!("Added {} to the build", entries[i].header.name), false));
            }
        }
        if let Some(i) = res.double_clicked {
            self.display = Some((entries[i].text.clone(), None));
        }
        if let Some(i) = res.hovered {
            let (text, header) = (entries[i].text.clone(), entries[i].header.clone());
            res.response.on_hover_ui_at_pointer(|ui| item_tooltip(ui, &text, Some(&header)));
        }
    }

    /// Right column: Craft / Create custom and the tip, or the display item with its buttons.
    fn display_item(&mut self, ui: &mut egui::Ui, o: egui::Pos2, items: &mut BuildItems) {
        use crate::ui::{style, widgets as w};
        let at =
            |x: f32, y: f32, width: f32| Rect::from_min_size(o + vec2(x, y), vec2(width, 20.0));
        match self.display.clone() {
            None => {
                w::button(ui, at(0.0, 0.0, 120.0), "Craft item...", false, false)
                    .on_disabled_hover_text("Item crafting isn't available yet.");
                if w::button(ui, at(128.0, 0.0, 120.0), "Create custom...", true, false).clicked() {
                    self.editor = Some((String::new(), None));
                }
                let tip = [
                    "^7Double-click an item from one of the lists,",
                    "^7or copy and paste an item from in game",
                    "^7(hover over the item and Ctrl+C) into",
                    "^7\"Create custom...\" to view or edit the item",
                    "^7and add it to your build.",
                    "",
                    "^7You can Control + Click an item to equip it.",
                    "^7Control + Click in the unique/base list adds",
                    "^7the item to your build.",
                ];
                for (i, line) in tip.iter().enumerate() {
                    w::label(ui, o + vec2(0.0, 28.0 + 16.0 * i as f32), line, style::TEXT_SIZE);
                }
                if let Some((msg, err)) = &self.message {
                    let colour = if *err { "^xDD0022" } else { "^8" };
                    w::label(
                        ui,
                        o + vec2(0.0, 28.0 + 16.0 * 10.0),
                        &format!("{colour}{msg}"),
                        style::TEXT_SIZE,
                    );
                }
            }
            Some((text, id)) => {
                let label = if id.is_some() { "Save" } else { "Add to build" };
                if w::button(ui, at(0.0, 0.0, 100.0), label, true, false).clicked() {
                    match id.and_then(|id| items.items.iter_mut().find(|i| i.id == id)) {
                        Some(item) => item.text = text.clone(),
                        None => {
                            items.add(text.clone());
                        }
                    }
                    self.display = None;
                }
                if w::button(ui, at(108.0, 0.0, 60.0), "Edit...", true, false).clicked() {
                    self.editor = Some((text.clone(), None));
                }
                if w::button(ui, at(176.0, 0.0, 60.0), "Cancel", true, false).clicked() {
                    self.display = None;
                }
                let header = self.header(&text);
                let area = Rect::from_min_size(o + vec2(0.0, 28.0), vec2(460.0, 600.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
                egui::Frame::NONE
                    .fill(Color32::BLACK)
                    .stroke(Stroke::new(
                        1.0,
                        header.as_ref().map_or(style::BORDER, |h| rarity_color(h.rarity)),
                    ))
                    .inner_margin(8)
                    .show(&mut child, |ui| item_tooltip(ui, &text, header.as_ref()));
            }
        }
    }

    /// Upstream's item text popup ("Create custom item from text" / "Edit item text").
    fn editor_popup(&mut self, ui: &mut egui::Ui, _items: &mut BuildItems) {
        use crate::ui::widgets as w;
        let Some((mut text, error)) = self.editor.take() else { return };
        let mut keep = true;
        let title =
            if self.display.is_some() { "Edit item text" } else { "Create custom item from text" };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .fixed_size(vec2(500.0, 360.0))
            .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ui.ctx(), |ui| {
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut text).desired_rows(16).desired_width(f32::INFINITY));
                });
                if let Some(e) = &error {
                    ui.colored_label(crate::ui::style::NEGATIVE, e);
                }
                let (row, _) = ui.allocate_exact_size(vec2(500.0, 26.0), Sense::hover());
                let ok = Rect::from_min_size(pos2(row.center().x - 104.0, row.top() + 4.0), vec2(100.0, 20.0));
                let cancel = Rect::from_min_size(pos2(row.center().x + 4.0, row.top() + 4.0), vec2(100.0, 20.0));
                if w::button(ui, ok, "Done", true, false).clicked() {
                    if self.header(&text).is_some() {
                        let id = self.display.as_ref().and_then(|(_, id)| *id);
                        self.display = Some((text.trim().to_string(), id));
                        keep = false;
                    } else {
                        self.editor = Some((text.clone(), Some("That doesn't look like item text (it should start with \"Rarity:\").".into())));
                        return;
                    }
                }
                if w::button(ui, cancel, "Cancel", true, false).clicked() {
                    keep = false;
                }
                if keep {
                    self.editor = Some((text.clone(), error.clone()));
                }
            });
    }
}

/// An item's name with upstream's rarity colour code.
fn coded_name(h: &ItemHeader) -> String {
    let c = rarity_color(h.rarity);
    format!("^x{:02X}{:02X}{:02X}{}", c.r(), c.g(), c.b(), h.name)
}

fn rarity_color(r: Rarity) -> Color32 {
    match r {
        Rarity::Normal => Color32::from_rgb(0xc8, 0xc8, 0xc8),
        Rarity::Magic => Color32::from_rgb(0x88, 0x88, 0xff),
        Rarity::Rare => Color32::from_rgb(0xff, 0xff, 0x77),
        Rarity::Unique => Color32::from_rgb(0xaf, 0x60, 0x25),
        Rarity::Relic => Color32::from_rgb(0x60, 0xc0, 0x60),
    }
}

fn item_tooltip(ui: &mut egui::Ui, text: &str, header: Option<&ItemHeader>) {
    ui.set_max_width(440.0);
    if let Some(h) = header {
        ui.label(RichText::new(&h.name).color(rarity_color(h.rarity)).strong());
        if h.base != h.name {
            ui.label(RichText::new(&h.base).color(rarity_color(h.rarity)));
        }
        ui.separator();
    }
    // Mod lines: everything after the header, minus PoB's {tags} prefixes for readability.
    for line in text.lines().skip(if header.is_some_and(|h| h.base != h.name) { 3 } else { 2 }) {
        let shown = line.trim().split('}').next_back().unwrap_or(line).trim();
        if !shown.is_empty() {
            ui.label(RichText::new(shown).color(Color32::from_rgb(0x88, 0x88, 0xff)));
        }
    }
}
