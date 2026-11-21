//! Items tab: equipment slots, the build's items, pasting item text, unique and base browsers.

use eframe::egui::{self, Color32, RichText};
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

#[derive(PartialEq, Clone, Copy)]
enum Browser {
    Uniques,
    Bases,
}

struct UniqueEntry {
    header: ItemHeader,
    text: String,
}

pub struct ItemsTab {
    base_names: Vec<String>,
    uniques: Vec<UniqueEntry>,
    paste: String,
    paste_error: Option<String>,
    browser: Browser,
    search: String,
}

impl ItemsTab {
    pub fn new(data: &GameData) -> Self {
        let mut base_names: Vec<String> = data.bases.keys().cloned().collect();
        base_names.sort();
        let mut uniques: Vec<UniqueEntry> = data
            .uniques
            .values()
            .flatten()
            .filter_map(|text| {
                let full = format!("Rarity: UNIQUE\n{}", text.trim());
                let header = pob_items::parse_header(&full, base_names.iter().map(String::as_str))?;
                Some(UniqueEntry { header, text: full })
            })
            .collect();
        uniques.sort_by(|a, b| a.header.name.cmp(&b.header.name));
        Self {
            base_names,
            uniques,
            paste: String::new(),
            paste_error: None,
            browser: Browser::Uniques,
            search: String::new(),
        }
    }

    fn header(&self, text: &str) -> Option<ItemHeader> {
        pob_items::parse_header(text, self.base_names.iter().map(String::as_str))
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, data: &GameData, items: &mut BuildItems) {
        egui::Panel::left("slots").resizable(true).default_size(320.0).show(ui, |ui| {
            ui.heading("Equipment");
            egui::Grid::new("slot_grid").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                for slot in SLOTS {
                    ui.label(*slot);
                    let current = items.set.slots.get(*slot).copied();
                    let current_name = current
                        .and_then(|id| items.items.iter().find(|i| i.id == id))
                        .and_then(|i| self.header(&i.text))
                        .map_or_else(|| "None".to_string(), |h| h.name);
                    let mut chosen = current;
                    egui::ComboBox::from_id_salt(("slot", *slot))
                        .selected_text(current_name)
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut chosen, None, "None");
                            for item in &items.items {
                                let Some(h) = self.header(&item.text) else { continue };
                                let fits = data
                                    .bases
                                    .get(&h.base)
                                    .is_some_and(|b| pob_items::slot_accepts(slot, &b.item_type));
                                if fits {
                                    ui.selectable_value(
                                        &mut chosen,
                                        Some(item.id),
                                        RichText::new(&h.name).color(rarity_color(h.rarity)),
                                    );
                                }
                            }
                        });
                    if chosen != current {
                        match chosen {
                            Some(id) => items.set.slots.insert((*slot).to_string(), id),
                            None => items.set.slots.remove(*slot),
                        };
                    }
                    ui.end_row();
                }
            });
        });
        egui::Panel::right("browser")
            .resizable(true)
            .default_size(360.0)
            .show(ui, |ui| self.browser_ui(ui, data, items));
        egui::CentralPanel::default().show(ui, |ui| self.item_list(ui, items));
    }

    fn item_list(&mut self, ui: &mut egui::Ui, items: &mut BuildItems) {
        ui.heading("Items in this build");
        let mut remove = None;
        egui::ScrollArea::vertical().max_height(ui.available_height() - 200.0).show(ui, |ui| {
            for item in &items.items {
                let header = self.header(&item.text);
                ui.horizontal(|ui| {
                    if ui.small_button("x").on_hover_text("Delete item").clicked() {
                        remove = Some(item.id);
                    }
                    let (name, color) = header
                        .as_ref()
                        .map_or(("(unreadable item)".to_string(), Color32::GRAY), |h| {
                            (h.name.clone(), rarity_color(h.rarity))
                        });
                    let equipped = items
                        .set
                        .slots
                        .iter()
                        .filter(|(_, id)| **id == item.id)
                        .map(|(s, _)| s.as_str())
                        .collect::<Vec<_>>();
                    ui.label(RichText::new(name).color(color))
                        .on_hover_ui(|ui| item_tooltip(ui, &item.text, header.as_ref()));
                    if let Some(h) = &header {
                        ui.weak(&h.base);
                    }
                    if !equipped.is_empty() {
                        ui.weak(format!("· {}", equipped.join(", ")));
                    }
                });
            }
            if items.items.is_empty() {
                ui.weak("No items yet. Paste an item below, or add one from the browser.");
            }
        });
        if let Some(id) = remove {
            items.items.retain(|i| i.id != id);
            items.set.slots.retain(|_, v| *v != id);
        }
        ui.separator();
        ui.label("Paste item text (Ctrl+C on an item in game, or PoB item text):");
        // Fixed height with its own scrollbar so long item text can't push the button away.
        egui::ScrollArea::vertical().id_salt("paste_box").max_height(140.0).show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.paste)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
        });
        ui.horizontal(|ui| {
            if ui.button("Add item").clicked() {
                if self.header(&self.paste).is_some() {
                    items.add(std::mem::take(&mut self.paste).trim().to_string());
                    self.paste_error = None;
                } else {
                    self.paste_error = Some(
                        "That doesn't look like item text (it should start with \"Rarity:\")."
                            .into(),
                    );
                }
            }
            if let Some(e) = &self.paste_error {
                ui.colored_label(Color32::from_rgb(0xff, 0x70, 0x60), e);
            }
        });
    }

    fn browser_ui(&mut self, ui: &mut egui::Ui, data: &GameData, items: &mut BuildItems) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.browser, Browser::Uniques, "Uniques");
            ui.selectable_value(&mut self.browser, Browser::Bases, "Bases");
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search")
                .desired_width(f32::INFINITY),
        );
        let q = self.search.trim().to_lowercase();
        egui::ScrollArea::vertical().show(ui, |ui| match self.browser {
            Browser::Uniques => {
                for u in self.uniques.iter().filter(|u| {
                    q.is_empty()
                        || u.header.name.to_lowercase().contains(&q)
                        || u.header.base.to_lowercase().contains(&q)
                }) {
                    ui.horizontal(|ui| {
                        if ui.small_button("+").on_hover_text("Add to build").clicked() {
                            items.add(u.text.clone());
                        }
                        ui.label(RichText::new(&u.header.name).color(rarity_color(Rarity::Unique)))
                            .on_hover_ui(|ui| item_tooltip(ui, &u.text, Some(&u.header)));
                        ui.weak(&u.header.base);
                    });
                }
            }
            Browser::Bases => {
                for name in
                    self.base_names.iter().filter(|b| q.is_empty() || b.to_lowercase().contains(&q))
                {
                    let Some(base) = data.bases.get(name) else { continue };
                    if base.hidden == Some(true) {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("+")
                            .on_hover_text("Add a normal item of this base")
                            .clicked()
                        {
                            items.add(format!("Rarity: NORMAL\n{name}"));
                        }
                        ui.label(name);
                        ui.weak(&base.item_type);
                    });
                }
            }
        });
    }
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
