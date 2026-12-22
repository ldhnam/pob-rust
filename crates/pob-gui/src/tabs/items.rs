//! The Items tab, laid out like Path of Building's (PoB's): equipment slots, the build's items,
//! pasting item text, and browsers for unique items and plain bases.
//!
//! [`BuildItems`] is the build's data (its items and which slot holds which). [`ItemsTab`] is
//! the tab's own UI state. Its `ui` draws, from left to right: the equipped slots, the item
//! list with the item database below it, and the selected item with its buttons. Items are
//! stored as PoB item text; a *base* is the item type an item is built on (e.g. "Iron Ring").

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};
use pob_data::GameData;
use pob_items::{Item, ItemData, ItemHeader, ItemSet, Rarity, SLOTS};

use crate::compare::{CompareRequest, Comparisons};

/// The build's items and equipped set.
#[derive(Default)]
pub struct BuildItems {
    pub items: Vec<Item>,
    /// Which item id is equipped in each slot.
    pub set: ItemSet,
}

impl BuildItems {
    /// One more than the highest id in use.
    fn next_id(&self) -> u32 {
        self.items.iter().map(|i| i.id).max().unwrap_or(0) + 1
    }

    /// Adds an item from its text and returns its new id.
    pub fn add(&mut self, text: String) -> u32 {
        let id = self.next_id();
        self.items.push(Item { id, text });
        id
    }
}

/// An entry in the "Import from" database list.
struct DbEntry {
    header: ItemHeader,
    item_type: String,
    text: String,
}

/// Databases offered by "Import from:". PoB offers Uniques, Rare Templates and Viscera; we
/// have uniques and plain bases.
const DATABASES: [&str; 2] = ["Uniques", "Bases"];
/// Slot filter choices for the database list, as in PoB.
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
/// Where the database search looks: names, mod text, or both.
const SEARCH_MODES: [&str; 3] = ["Anywhere", "Names", "Modifiers"];

/// The Items tab's state between frames.
pub struct ItemsTab {
    /// Every base name, sorted; used to find an item's base in its text.
    base_names: Vec<String>,
    /// The two databases, indexed like `DATABASES`: uniques, then bases.
    db: [Vec<DbEntry>; 2],
    /// Each database's item types for the type filter, starting with "Any type".
    db_types: [Vec<String>; 2],
    /// The database filters' current choices (indices into the lists above).
    db_index: usize,
    db_slot: usize,
    db_type: usize,
    db_search: String,
    db_search_mode: usize,
    db_selected: Option<usize>,
    /// Selected row in the item list.
    selected: Option<usize>,
    /// The item shown on the right: its text and, for an item in the build, its id.
    display: Option<(String, Option<u32>)>,
    /// The item text editor popup, when open ("Create custom..." / "Edit..."): text and error.
    editor: Option<(String, Option<String>)>,
    /// Result of the last action: (text, is it an error).
    message: Option<(String, bool)>,
    /// Item tooltips show stat differences (Ctrl+D switches them, as in PoB).
    show_differences: bool,
}

impl ItemsTab {
    /// Builds the unique and base databases from the game data.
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
            // Debug hook (see `debug.rs`).
            display: std::env::var("POB_GUI_SHOW_ITEM")
                .ok()
                .map(|text| (text.replace("\\n", "\n"), None)),
            editor: None,
            message: None,
            show_differences: true,
        }
    }

    /// Reads an item's rarity, name and base from its text.
    fn header(&self, text: &str) -> Option<ItemHeader> {
        pob_items::parse_header(text, self.base_names.iter().map(String::as_str))
    }

    /// Draws the Items tab and edits `items` in place. `compare` holds the stat differences
    /// for tooltips and collects the ones still to work out. `item_data` is what reading an
    /// item in full needs (there from the first calculation on).
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        data: &GameData,
        item_data: Option<&ItemData>,
        items: &mut BuildItems,
        compare: &mut Comparisons,
    ) {
        use crate::ui::{style, widgets as w};
        if crate::compare::toggle_pressed(ui) {
            self.show_differences = !self.show_differences;
        }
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
            // The build's items whose base fits this slot: (id, coloured name).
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
            // The pointer on a closed slot shows its item, compared with that slot only.
            let box_rect = at(96.0, y, 310.0, 20.0);
            if picked.is_none()
                && let Some(item) = current.and_then(|id| items.items.iter().find(|i| i.id == id))
                && ui.rect_contains_pointer(box_rect)
            {
                let header = self.header(&item.text);
                let request = CompareRequest::Item {
                    id: Some(item.id),
                    text: item.text.clone(),
                    slot: Some((*slot).to_string()),
                };
                let diff = compare.lines(request, self.show_differences);
                ui.interact(box_rect, ui.scope_id().with(("slot_tip", slot)), Sense::hover())
                    .on_hover_ui_at_pointer(|ui| {
                        item_tooltip(ui, &item.text, header.as_ref(), &diff)
                    });
            }
            // The closure returns `Some(None)` for "None", `Some(Some(id))` for an item, and
            // `None` when nothing was clicked. `flatten` removes the extra layer that
            // `dropdown_with` adds.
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

        self.item_list(ui, at(426.0, 28.0, 360.0, 308.0), data, items, compare);
        self.database(ui, (o, bottom), item_data, items, compare);
        self.display_item(ui, o + vec2(806.0, 8.0), items, compare);
        self.editor_popup(ui, item_data);
    }

    /// Draws the list of the build's items, with Sort and Del Unused buttons, like PoB.
    fn item_list(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        data: &GameData,
        items: &mut BuildItems,
        compare: &mut Comparisons,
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
        // Takes `items` as a parameter instead of capturing it, so `items` can still be
        // changed between calls.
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
            // Ctrl + click equips the item in the first slot it fits, as in PoB.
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
            let request = CompareRequest::Item {
                id: Some(items.items[i].id),
                text: text.clone(),
                slot: None,
            };
            let diff = compare.lines(request, self.show_differences);
            res.response
                .on_hover_ui_at_pointer(|ui| item_tooltip(ui, &text, header.as_ref(), &diff));
        }
        // The Delete key removes the selected item, as in PoB, unless a text box has focus.
        // It's also unequipped from any slot.
        if let Some(i) = self.selected.filter(|i| *i < items.items.len())
            && ui.memory(|m| m.focused().is_none())
            && ui.input(|inp| inp.key_pressed(egui::Key::Delete))
        {
            let id = items.items.remove(i).id;
            items.set.slots.retain(|_, v| *v != id);
            self.selected = None;
        }
    }

    /// Draws "Import from:", its filters and the item database list.
    ///
    /// Click selects, double-click shows the item, Ctrl+click adds it to the build.
    fn database(
        &mut self,
        ui: &mut egui::Ui,
        (o, bottom): (egui::Pos2, f32),
        item_data: Option<&ItemData>,
        items: &mut BuildItems,
        compare: &mut Comparisons,
    ) {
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
        // Borrowing one field (`db_types`) still lets us assign other fields like `db_type`.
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

        // Apply the type, slot and search filters.
        let q = self.db_search.trim().to_lowercase();
        let type_filter = (self.db_type > 0).then(|| types[self.db_type].as_str());
        let entries: Vec<&DbEntry> = self.db[self.db_index]
            .iter()
            .filter(|e| type_filter.is_none_or(|t| e.item_type == t))
            .filter(|e| match DB_SLOTS[self.db_slot] {
                "Any slot" => true,
                "Ring" => e.item_type == "Ring",
                "Flask" => pob_items::slot_accepts("Flask 1", &e.item_type),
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
                items.add(normalised(&entries[i].text, item_data));
                self.message =
                    Some((format!("Added {} to the build", entries[i].header.name), false));
            }
        }
        if let Some(i) = res.double_clicked {
            self.display = Some((normalised(&entries[i].text, item_data), None));
        }
        if let Some(i) = res.hovered {
            let (text, header) = (entries[i].text.clone(), entries[i].header.clone());
            let request = CompareRequest::Item { id: None, text: text.clone(), slot: None };
            let diff = compare.lines(request, self.show_differences);
            res.response.on_hover_ui_at_pointer(|ui| item_tooltip(ui, &text, Some(&header), &diff));
        }
    }

    /// Draws the right column: Craft / Create custom and a tip, or the shown item and its
    /// buttons.
    fn display_item(
        &mut self,
        ui: &mut egui::Ui,
        o: egui::Pos2,
        items: &mut BuildItems,
        compare: &mut Comparisons,
    ) {
        use crate::ui::{style, widgets as w};
        let at =
            |x: f32, y: f32, width: f32| Rect::from_min_size(o + vec2(x, y), vec2(width, 20.0));
        // Clone so the match doesn't keep `self.display` borrowed; the arms assign to it.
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
                // The shown item is a copy, as in PoB: compared as a new item, even with the
                // one it was opened from.
                let request = CompareRequest::Item { id: None, text: text.clone(), slot: None };
                let diff = compare.lines(request, self.show_differences);
                let area = Rect::from_min_size(o + vec2(0.0, 28.0), vec2(460.0, 600.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
                egui::Frame::NONE
                    .fill(Color32::BLACK)
                    .stroke(Stroke::new(
                        1.0,
                        header.as_ref().map_or(style::BORDER, |h| rarity_color(h.rarity)),
                    ))
                    .inner_margin(8)
                    .show(&mut child, |ui| item_tooltip(ui, &text, header.as_ref(), &diff));
            }
        }
    }

    /// Draws PoB's item text popup ("Create custom item from text" / "Edit item text").
    ///
    /// "Done" shows the text as the display item if it parses, otherwise keeps the popup open
    /// with an error.
    fn editor_popup(&mut self, ui: &mut egui::Ui, item_data: Option<&ItemData>) {
        use crate::ui::widgets as w;
        // `take` moves the editor state out and leaves `None`. The window closure then owns
        // `text` and can also use `self`; the state is put back at the end if the popup stays
        // open.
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
                        // A new item gets PoB's default quality, an edited one keeps its own.
                        let text = text.trim();
                        let text = match self.display {
                            Some(_) => text.to_string(),
                            None => normalised(text, item_data),
                        };
                        self.display = Some((text, id));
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

/// A new item's text as PoB takes it in: a weapon, armour piece, flask or tincture that could
/// still be crafted gets 20% quality (`NormaliseQuality`). Text that can't be read stays as is.
fn normalised(text: &str, data: Option<&ItemData>) -> String {
    let item =
        data.and_then(|d| Some((d, pob_items::load_item_checked(text, None, false, d).ok()?)));
    match item {
        Some((data, mut item)) if item.base_name.is_some() => {
            item.normalise_quality(data);
            item.build_mod_list(data);
            item.build_raw()
        }
        _ => text.to_string(),
    }
}

/// An item's name prefixed with its rarity's colour code.
fn coded_name(h: &ItemHeader) -> String {
    let c = rarity_color(h.rarity);
    format!("^x{:02X}{:02X}{:02X}{}", c.r(), c.g(), c.b(), h.name)
}

/// PoB's text colour for each item rarity.
fn rarity_color(r: Rarity) -> Color32 {
    match r {
        Rarity::Normal => Color32::from_rgb(0xc8, 0xc8, 0xc8),
        Rarity::Magic => Color32::from_rgb(0x88, 0x88, 0xff),
        Rarity::Rare => Color32::from_rgb(0xff, 0xff, 0x77),
        Rarity::Unique => Color32::from_rgb(0xaf, 0x60, 0x25),
        Rarity::Relic => Color32::from_rgb(0x60, 0xc0, 0x60),
    }
}

/// Draws an item: name and base in its rarity colour, its mod lines, then the stat
/// differences (`diff`, colour-coded).
fn item_tooltip(ui: &mut egui::Ui, text: &str, header: Option<&ItemHeader>, diff: &[String]) {
    ui.set_max_width(440.0);
    if let Some(h) = header {
        ui.label(RichText::new(&h.name).color(rarity_color(h.rarity)).strong());
        if h.base != h.name {
            ui.label(RichText::new(&h.base).color(rarity_color(h.rarity)));
        }
        ui.separator();
    }
    // Mod lines: everything after the header lines (rarity, name, and base when it differs),
    // without PoB's `{tags}` prefixes, for readability.
    for line in text.lines().skip(if header.is_some_and(|h| h.base != h.name) { 3 } else { 2 }) {
        let shown = line.trim().split('}').next_back().unwrap_or(line).trim();
        if !shown.is_empty() {
            ui.label(RichText::new(shown).color(Color32::from_rgb(0x88, 0x88, 0xff)));
        }
    }
    ui.separator();
    ui.spacing_mut().item_spacing.y = 1.0;
    for (i, line) in diff.iter().enumerate() {
        // Some space above each slot's block, like PoB's.
        if i > 0
            && ["Equipping", "Removing", "Activating", "Deactivating"]
                .iter()
                .any(|v| line.strip_prefix("^7").is_some_and(|l| l.starts_with(v)))
        {
            ui.add_space(8.0);
        }
        ui.label(crate::text::job(line, 13.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_items_get_20_quality() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
        let data = ItemData::from_game_data(&GameData::load(&dir).unwrap());
        let quality = |text: &str| {
            let text = normalised(text, Some(&data));
            text.lines().find_map(|l| l.strip_prefix("Quality: ")).map(str::to_string)
        };
        let sword = "Rarity: RARE\nTest Blade\nRusted Sword\nQuality: 0\nImplicits: 0";
        assert_eq!(quality(sword).as_deref(), Some("20"));
        assert_ne!(quality(&format!("{sword}\nCorrupted")).as_deref(), Some("20"));
        assert_eq!(quality(&sword.replace("Quality: 0", "Quality: 28")).as_deref(), Some("28"));
        assert_eq!(quality("Rarity: RARE\nTest Loop\nRuby Ring\nImplicits: 0"), None);
        // Text that isn't an item stays as it is.
        assert_eq!(normalised("hello", Some(&data)), "hello");
    }
}
