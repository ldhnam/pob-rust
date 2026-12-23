//! The Items tab, laid out like Path of Building's (PoB's): equipment slots, the build's items,
//! pasting item text, the item browser (`item_browser.rs`) and crafting (`item_craft.rs`).
//!
//! [`BuildItems`] is the build's data (its items and which slot holds which). [`ItemsTab`] is
//! the tab's own UI state. Its `ui` draws, from left to right: the equipped slots, the item
//! list with the item browser below it, and the selected item with its buttons. Items are
//! stored as PoB item text; a *base* is the item type an item is built on (e.g. "Iron Ring").

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};
use pob_build::sets::SetKind;
use pob_build::sockets::{jewel_fits, tree_sockets};
use pob_data::GameData;
use pob_data::raw::RawItemBase;
use pob_items::{Item, ItemData, ItemHeader, ItemSet, Rarity, SLOTS};

pub use super::item_browser::BrowserInput;
use super::item_browser::{BrowserAction, ItemBrowser};
use super::item_choices::ChoiceInput;
use super::item_craft::{CraftPopup, ItemControls};
use super::sets::{SetAction, set_choice};
use super::tree::SocketInput;
use crate::compare::{CompareRequest, Comparisons};

/// The build's items and equipped set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BuildItems {
    pub items: Vec<Item>,
    /// Which item id is equipped in each slot.
    pub set: ItemSet,
    /// The jewels in the tree's sockets: item id by the socket's node id.
    pub jewels: BTreeMap<u32, u32>,
}

impl BuildItems {
    /// One more than the highest id in use.
    fn next_id(&self) -> u32 {
        self.items.iter().map(|i| i.id).max().unwrap_or(0) + 1
    }

    /// Whether an item is equipped or in a jewel socket.
    fn in_use(&self, id: u32) -> bool {
        self.set.slots.values().chain(self.jewels.values()).any(|v| *v == id)
    }

    /// Adds an item from its text and returns its new id.
    pub fn add(&mut self, text: String) -> u32 {
        let id = self.next_id();
        self.items.push(Item { id, text });
        id
    }
}

/// What the tab shows of the build's other sets.
pub struct OtherSets {
    /// The passive trees: their titles, and which one is open.
    pub trees: Vec<(String, bool)>,
    /// The items that sets and trees other than the open ones hold, with one's title.
    pub used: BTreeMap<u32, String>,
}

/// The Items tab's state between frames.
pub struct ItemsTab {
    /// Every base name, sorted; used to find an item's base in its text.
    base_names: Vec<String>,
    /// "Import from:" under the item list.
    browser: ItemBrowser,
    /// Selected row in the item list.
    selected: Option<usize>,
    /// The item shown on the right: its text and, for an item in the build, its id.
    display: Option<(String, Option<u32>)>,
    /// The controls that change the shown item.
    controls: ItemControls,
    /// "Craft item...".
    craft: CraftPopup,
    /// The item text editor popup, when open ("Create custom..." / "Edit..."): text and error.
    editor: Option<(String, Option<String>)>,
    /// Result of the last action: (text, is it an error).
    message: Option<(String, bool)>,
    /// The jewel sockets of the newest tree, which PoB has slots for (listed when first shown).
    sockets: Option<Vec<u32>>,
    /// A socket whose list to open: it was right-clicked on the tree.
    open_socket: Option<u32>,
    /// Item tooltips show stat differences (Ctrl+D switches them, as in PoB).
    show_differences: bool,
    /// "Buy similar" was clicked: the item's text and the slot it's in, if any. The app takes it.
    pub buy: Option<(String, Option<String>)>,
}

impl ItemsTab {
    /// Forgets what pointed into the item list: it was put back to an earlier state. The item
    /// shown on the right stays, as in PoB; it is a copy.
    pub fn items_restored(&mut self) {
        self.selected = None;
        self.open_socket = None;
    }

    pub fn new(data: &GameData) -> Self {
        let mut base_names: Vec<String> = data.bases.keys().cloned().collect();
        base_names.sort();
        Self {
            base_names,
            browser: ItemBrowser::default(),
            selected: None,
            // Debug hook (see `debug.rs`).
            display: std::env::var("POB_GUI_SHOW_ITEM")
                .ok()
                .map(|text| (text.replace("\\n", "\n"), None)),
            controls: ItemControls::default(),
            craft: CraftPopup::default(),
            editor: None,
            message: None,
            sockets: None,
            open_socket: None,
            show_differences: true,
            buy: None,
        }
    }

    /// Opens the list of a jewel socket's slot the next time the tab is drawn.
    pub fn open_socket(&mut self, node: u32) {
        self.open_socket = Some(node);
    }

    /// Reads an item's rarity, name and base from its text.
    fn header(&self, text: &str) -> Option<ItemHeader> {
        pob_items::parse_header(text, self.base_names.iter().map(String::as_str))
    }

    /// Draws the Items tab and edits `items` in place. `compare` holds the stat differences
    /// for tooltips and collects the ones still to work out. `browser` is for the item browser, and
    /// has what reading an item in full needs (there from the first calculation on). Returns what to
    /// do with the passive trees.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        data: &GameData,
        browser: Option<BrowserInput<'_>>,
        items: &mut BuildItems,
        mut sockets: Option<SocketInput<'_>>,
        others: &OtherSets,
        compare: &mut Comparisons,
    ) -> Option<SetAction> {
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

        // The app draws the item set's drop-down above this.
        w::button(ui, at(96.0, 32.0, 310.0, 20.0), "Trade for these items", false, false)
            .on_disabled_hover_text("Trade search isn't available.");

        // Equipped items.
        w::label(ui, o + vec2(96.0, 58.0), "^7Equipped items:", style::TEXT_SIZE);
        right_label(ui, 364.0, 55.0, "Weapon Set:");
        w::button(ui, at(368.0, 56.0, 18.0, 18.0), "I", true, true);
        w::button(ui, at(388.0, 56.0, 18.0, 18.0), "II", false, false)
            .on_disabled_hover_text("The second weapon set isn't available yet.");
        let slots = Rect::from_min_max(o + vec2(0.0, 76.0), pos2(o.x + 416.0, bottom));
        let action = self.slots(ui, slots, data, items, sockets.as_mut(), others, compare);

        let list = at(426.0, 28.0, 360.0, 308.0);
        let deleted = self.item_list(ui, list, data, items, &others.used, compare);
        if let Some(id) = deleted {
            items.set.slots.retain(|_, v| *v != id);
            // PoB also unallocates the sockets it was in, with what depends on them.
            let had = items.jewels.iter().filter(|(_, v)| **v == id).map(|(node, _)| *node);
            for node in had.collect::<Vec<_>>() {
                items.jewels.remove(&node);
                if let Some(s) = &mut sockets {
                    s.spec.dealloc_node(s.graph, node);
                }
            }
        }
        let item_data = browser.map(|b| &b.ctx.items);
        if let Some(input) = browser {
            let place = (o + vec2(426.0, 350.0), bottom);
            match self.browser.ui(ui, place, input, compare, self.show_differences) {
                Some(BrowserAction::Add(text, name)) => {
                    items.add(normalised(&text, item_data));
                    self.message = Some((format!("Added {name} to the build"), false));
                }
                Some(BrowserAction::Show(text)) => {
                    self.display = Some((normalised(&text, item_data), None));
                }
                None => {}
            }
        }
        let area = Rect::from_min_max(o + vec2(806.0, 8.0), pos2(ui.max_rect().right(), bottom));
        // A long item with many controls can be larger than the window.
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        egui::ScrollArea::vertical()
            .id_salt("shown_item")
            .auto_shrink(false)
            .show(&mut child, |ui| self.display_item(ui, data, browser, items, compare));
        self.editor_popup(ui, item_data);
        if let Some(item) = item_data.and_then(|d| self.craft.ui(ui.ctx(), d)) {
            let text = item.build_raw();
            // A new unique has no affixes to choose, so its lines are typed in.
            if item.crafted != Some(true) && item.rarity != "NORMAL" {
                self.editor = Some((text.clone(), None));
            }
            self.display = Some((text, None));
        }
        action
    }

    /// An item's name in its rarity's colour (colour-coded text).
    pub fn item_name(&self, text: &str) -> Option<String> {
        self.header(text).map(|header| coded_name(&header))
    }

    /// Draws the equipment slots, then PoB's "Socket #n" for each allocated jewel socket and the
    /// passive tree they are in. Returns what to do with the trees.
    #[allow(clippy::too_many_arguments)]
    fn slots(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        data: &GameData,
        items: &mut BuildItems,
        mut sockets: Option<&mut SocketInput<'_>>,
        others: &OtherSets,
        compare: &mut Comparisons,
    ) -> Option<SetAction> {
        use crate::ui::widgets as w;
        const ROW: f32 = 22.0;
        let mut action = None;
        // Each item with its base and its coloured name.
        let read: Vec<(u32, String, String)> = items
            .items
            .iter()
            .filter_map(|item| {
                let h = self.header(&item.text)?;
                Some((item.id, coded_name(&h), h.base))
            })
            .collect();
        let fitting = |fits: &dyn Fn(&str, &RawItemBase) -> bool| -> Vec<(u32, String)> {
            read.iter()
                .filter(|(_, _, base)| data.bases.get(base).is_some_and(|b| fits(base, b)))
                .map(|(id, name, _)| (*id, name.clone()))
                .collect()
        };
        let tree = sockets.as_ref().and_then(|s| data.trees.get(s.version));
        let shown: Vec<u32> = match (&sockets, data.trees.values().next_back()) {
            (Some(s), Some(latest)) => {
                let all = self.sockets.get_or_insert_with(|| tree_sockets(latest));
                // The sockets inside cluster jewels are kept apart from the tree's own passives.
                let taken =
                    |id: &u32| s.spec.alloc.contains(id) || s.spec.subgraph_nodes.contains(id);
                all.iter().copied().filter(taken).collect()
            }
            _ => Vec::new(),
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        // Many sockets don't fit in a small window.
        egui::ScrollArea::vertical().id_salt("slots").auto_shrink(false).show(&mut child, |ui| {
            let rows = (SLOTS.len() + shown.len()) as f32;
            let (area, _) = ui
                .allocate_exact_size(vec2(rect.width() - 12.0, rows * ROW + 28.0), Sense::hover());
            let at = |row: usize| {
                let corner = area.min + vec2(96.0, row as f32 * ROW);
                Rect::from_min_size(corner, vec2(310.0, 20.0))
            };
            for (n, slot) in SLOTS.iter().enumerate() {
                let current = items.set.slots.get(*slot).copied();
                let fitting = fitting(&|_, base| pob_items::slot_accepts(slot, &base.item_type));
                let picked =
                    self.slot(ui, at(n), (slot, slot), current, &fitting, &items.items, compare);
                match picked {
                    Some(Some(id)) => {
                        items.set.slots.insert((*slot).to_string(), id);
                    }
                    Some(None) => {
                        items.set.slots.remove(*slot);
                    }
                    None => {}
                }
            }
            for (n, &node) in shown.iter().enumerate() {
                let (row, name) = (at(SLOTS.len() + n), format!("Jewel {node}"));
                if self.open_socket == Some(node) {
                    self.open_socket = None;
                    w::open_dropdown(ui, &format!("slot_{name}"));
                    ui.scroll_to_rect(row, None);
                }
                let current = items.jewels.get(&node).copied();
                let fitting =
                    fitting(&|name, base| tree.is_some_and(|t| jewel_fits(t, node, name, base)));
                let label = format!("Socket #{}", n + 1);
                let picked =
                    self.slot(ui, row, (&label, &name), current, &fitting, &items.items, compare);
                match picked {
                    Some(Some(id)) => {
                        items.jewels.insert(node, id);
                    }
                    Some(None) => {
                        items.jewels.remove(&node);
                    }
                    None => {}
                }
                // Where the socket is on the tree, above the slot.
                let open = w::dropdown_is_open(ui, &format!("slot_{name}"));
                if (open || ui.rect_contains_pointer(row))
                    && let Some(sockets) = &mut sockets
                {
                    let size = vec2(308.0, 280.0);
                    let top = (row.top() - size.y - 4.0).max(ui.ctx().content_rect().top() + 1.0);
                    let place = Rect::from_min_size(pos2(row.left(), top), size);
                    sockets.draw(ui.ctx(), place, node);
                }
            }
            let pos = area.min + vec2(96.0, rows * ROW + 6.0);
            let (kind, label) = (SetKind::Tree, "Passive tree:");
            action = set_choice(ui, pos, 216.0, label, kind, &others.trees, |_| String::new());
        });
        // The socket isn't in the list (not allocated, or not on the newest tree).
        self.open_socket = None;
        action
    }

    /// Draws a slot (`names`: its label and its name): a drop-down of the items that fit, with the
    /// current item's tooltip. Returns the item picked: `Some(None)` is "None", and `None` means
    /// that nothing was clicked.
    #[allow(clippy::too_many_arguments)]
    fn slot(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        (label, name): (&str, &str),
        current: Option<u32>,
        fitting: &[(u32, String)],
        items: &[Item],
        compare: &mut Comparisons,
    ) -> Option<Option<u32>> {
        use crate::ui::{style, widgets as w};
        ui.painter().text(
            pos2(rect.left() - 2.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            format!("{label}:"),
            FontId::proportional(style::TEXT_SIZE),
            Color32::WHITE,
        );
        let text = current
            .and_then(|id| fitting.iter().find(|(i, _)| *i == id))
            .map_or_else(|| "None".to_string(), |(_, n)| n.clone());
        let picked =
            w::dropdown_with(ui, rect, &format!("slot_{name}"), &text, !fitting.is_empty(), |ui| {
                let mut picked = None;
                if ui.selectable_label(current.is_none(), "None").clicked() {
                    picked = Some(None);
                }
                for (id, name) in fitting {
                    let runs = crate::text::parse(name);
                    let colour = runs.first().map_or(Color32::WHITE, |(c, _)| *c);
                    let plain: String = runs.into_iter().map(|(_, r)| r).collect();
                    let text = egui::RichText::new(plain).color(colour);
                    if ui.selectable_label(current == Some(*id), text).clicked() {
                        picked = Some(Some(*id));
                    }
                }
                picked
            });
        // The pointer on a closed slot shows its item, compared with that slot only.
        if picked.is_none()
            && let Some(item) = current.and_then(|id| items.iter().find(|i| i.id == id))
            && ui.rect_contains_pointer(rect)
        {
            let header = self.header(&item.text);
            let request = CompareRequest::Item {
                id: Some(item.id),
                text: item.text.clone(),
                slot: Some(name.to_string()),
            };
            let mut diff = compare.notables(&item.text);
            diff.extend(compare.lines(request, self.show_differences));
            ui.interact(rect, ui.scope_id().with(("slot_tip", name)), Sense::hover())
                .on_hover_ui_at_pointer(|ui| item_tooltip(ui, &item.text, header.as_ref(), &diff));
        }
        // `dropdown_with` wraps the closure's result in another `Option`, which `flatten` removes.
        picked.flatten()
    }

    /// Draws the list of the build's items, with Sort and Del Unused buttons, like PoB. Returns
    /// the id of an item that was deleted while it may still be in a slot.
    fn item_list(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        data: &GameData,
        items: &mut BuildItems,
        used: &BTreeMap<u32, String>,
        compare: &mut Comparisons,
    ) -> Option<u32> {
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
        let equipped = |id: u32, items: &BuildItems| items.in_use(id) || used.contains_key(&id);
        let unused = items.items.iter().any(|i| !equipped(i.id, items));
        if w::button(
            ui,
            Rect::from_min_size(pos2(rect.left() + 160.0, top), vec2(84.0, 18.0)),
            "Del Unused",
            unused,
            false,
        )
        .on_hover_text("Delete the items that no item set or passive tree uses.")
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
                let used = match used.get(&item.id) {
                    _ if items.in_use(item.id) => String::new(),
                    Some(title) => format!("  ^9(Used in '{title}')"),
                    None => "  ^9(Unused)".into(),
                };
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
            let mut diff = compare.notables(&text);
            diff.extend(compare.lines(request, self.show_differences));
            res.response
                .on_hover_ui_at_pointer(|ui| item_tooltip(ui, &text, header.as_ref(), &diff));
        }
        // The Delete key removes the selected item, as in PoB, unless a text box has focus.
        if let Some(i) = self.selected.filter(|i| *i < items.items.len())
            && ui.memory(|m| m.focused().is_none())
            && ui.input(|inp| inp.key_pressed(egui::Key::Delete))
        {
            self.selected = None;
            return Some(items.items.remove(i).id);
        }
        None
    }

    /// Draws the right column: Craft / Create custom and a tip, or the shown item and its
    /// buttons.
    fn display_item(
        &mut self,
        ui: &mut egui::Ui,
        data: &GameData,
        browser: Option<BrowserInput<'_>>,
        items: &mut BuildItems,
        compare: &mut Comparisons,
    ) {
        let item_data = browser.map(|b| &b.ctx.items);
        use crate::ui::{style, widgets as w};
        let o = ui.max_rect().min;
        ui.set_min_width(470.0);
        let at =
            |x: f32, y: f32, width: f32| Rect::from_min_size(o + vec2(x, y), vec2(width, 20.0));
        // Clone so the match doesn't keep `self.display` borrowed; the arms assign to it.
        match self.display.clone() {
            None => {
                let ready = item_data.is_some();
                if w::button(ui, at(0.0, 0.0, 120.0), "Craft item...", ready, false).clicked() {
                    self.craft.open = true;
                }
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
                    "^7Control + Click in the lower list adds",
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
                        None => self.add_and_equip(text.clone(), data, items),
                    }
                    self.display = None;
                }
                if w::button(ui, at(108.0, 0.0, 60.0), "Edit...", true, false).clicked() {
                    self.editor = Some((text.clone(), None));
                }
                if w::button(ui, at(176.0, 0.0, 60.0), "Cancel", true, false).clicked() {
                    self.display = None;
                }
                let ready = item_data.is_some();
                if w::button(ui, at(244.0, 0.0, 100.0), "Buy similar", ready, false)
                    .on_hover_text("Searches for an item like this one on the trade site.")
                    .clicked()
                {
                    let slots = items.set.slots.iter().find(|(_, item)| Some(**item) == id);
                    let socket = items.jewels.iter().find(|(_, item)| Some(**item) == id);
                    let slot = slots.map(|(name, _)| name.clone());
                    let slot = slot.or_else(|| socket.map(|(node, _)| format!("Jewel {node}")));
                    self.buy = Some((text.clone(), slot));
                }
                let (mut height, mut shown) = (0.0, None);
                if let Some(input) = browser {
                    let new;
                    let mut choices = ChoiceInput {
                        ctx: input.ctx,
                        xml: input.xml,
                        id,
                        compare,
                        show_differences: self.show_differences,
                    };
                    let o = o + vec2(0.0, 28.0);
                    (height, new) = self.controls.ui(ui, o, &text, data, input, &mut choices);
                    shown = self.controls.tooltip_text(&input.ctx.items);
                    if let Some(new) = new {
                        // The buttons above may have closed the item in this very frame.
                        if self.display.is_some() {
                            self.display = Some((new, id));
                        }
                    }
                }
                let header = self.header(&text);
                // The shown item is a copy, as in PoB: compared as a new item, even with the
                // one it was opened from.
                let request = CompareRequest::Item { id: None, text: text.clone(), slot: None };
                let mut diff = compare.notables(&text);
                diff.extend(compare.lines(request, self.show_differences));
                // Text boxes move the place where egui puts the next widget, the other controls
                // don't.
                let below = o.y + 28.0 + height - ui.cursor().top();
                ui.add_space(below.max(0.0));
                egui::Frame::NONE
                    .fill(Color32::BLACK)
                    .stroke(Stroke::new(
                        1.0,
                        header.as_ref().map_or(style::BORDER, |h| rarity_color(h.rarity)),
                    ))
                    .inner_margin(8)
                    .show(ui, |ui| {
                        item_tooltip(ui, shown.as_ref().unwrap_or(&text), header.as_ref(), &diff);
                    });
            }
        }
    }

    /// Adds a new item to the build and, as PoB does, equips it in the first empty slot it fits.
    fn add_and_equip(&self, text: String, data: &GameData, items: &mut BuildItems) {
        let base = |text: &str| data.bases.get(&self.header(text)?.base);
        let slot = base(&text).and_then(|new| {
            let main_hand = (items.set.slots.get("Weapon 1"))
                .and_then(|id| items.items.iter().find(|i| i.id == *id))
                .and_then(|item| base(&item.text));
            let hand = main_hand.map(|b| b.item_type.as_str());
            SLOTS.iter().find(|slot| {
                !items.set.slots.contains_key(**slot)
                    && pob_items::slot_accepts(slot, &new.item_type)
                    && (**slot != "Weapon 2" || off_hand_fits(&new.item_type, hand))
            })
        });
        let id = items.add(text);
        if let Some(slot) = slot {
            items.set.slots.insert((*slot).to_string(), id);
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

/// Whether an item can go in the off hand next to the main hand's weapon type.
fn off_hand_fits(new: &str, main_hand: Option<&str>) -> bool {
    let two_handed = |ty: &str| {
        ty.starts_with("Two Handed") || matches!(ty, "Bow" | "Staff" | "Warstaff" | "Fishing Rod")
    };
    match (new, main_hand) {
        ("Quiver", hand) => hand == Some("Bow"),
        (_, Some(hand)) if two_handed(hand) => false,
        _ => !two_handed(new),
    }
}

/// A new item's text as PoB takes it in: a weapon, armour piece, flask or tincture that could
/// still be crafted gets 20% quality (`NormaliseQuality`). Text that can't be read stays as is.
pub fn normalised(text: &str, data: Option<&ItemData>) -> String {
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
pub(super) fn coded_name(h: &ItemHeader) -> String {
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
pub(super) fn item_tooltip(
    ui: &mut egui::Ui,
    text: &str,
    header: Option<&ItemHeader>,
    diff: &[String],
) {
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
    fn the_off_hand_depends_on_the_main_hand() {
        assert!(off_hand_fits("Shield", None));
        assert!(off_hand_fits("Claw", Some("Claw")));
        assert!(off_hand_fits("Quiver", Some("Bow")));
        assert!(!off_hand_fits("Quiver", None));
        assert!(!off_hand_fits("Shield", Some("Bow")));
        assert!(!off_hand_fits("Shield", Some("Two Handed Axe")));
        assert!(!off_hand_fits("Staff", None));
    }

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
