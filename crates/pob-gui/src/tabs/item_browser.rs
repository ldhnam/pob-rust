//! The item browser on the Items tab ("Import from:"): Path of Building's (PoB's) uniques and
//! rare templates and the plain bases, with PoB's filters (`ItemDBControl`).
//!
//! The lists and filters are `pob_items::db`; this draws them. The lists are read in full once,
//! when the tab is first shown. "Sort by" a stat is in `item_sorting.rs`.

use std::sync::Arc;

use eframe::egui::{self, FontId, Rect, pos2, vec2};
use pob_build::model::LoadContext;
use pob_items::db::{self, DbCharacter, DbFilter, ItemDb};
use pob_items::{ItemHeader, ParsedItem, Rarity};

use super::item_sorting::{self, ItemSorting};
use super::items::{coded_name, item_tooltip};
use crate::compare::{CompareRequest, Comparisons};
use crate::ui::{style, widgets as w};

/// The lists to choose from. PoB also has the Wickerman's viscera, but no list of bases.
const LISTS: [&str; 3] = ["Uniques", "Rare Templates", "Bases"];

/// What the user did with an item of the list.
pub enum BrowserAction {
    /// Ctrl + click: add it to the build. Its text and name.
    Add(String, String),
    /// Double click: show it on the right, to look at or change.
    Show(String),
}

/// The items that pass the filters, kept until a filter, the list or the character changes.
type Matches = (usize, DbFilter, DbCharacter, Vec<usize>);

/// What the browser needs to know about the open build.
#[derive(Clone, Copy)]
pub struct BrowserInput<'a> {
    pub ctx: &'static LoadContext<'static>,
    /// For the requirement filter.
    pub character: DbCharacter,
    /// The calculated build's XML, for sorting by a stat; `None` when it has no calculation.
    pub xml: Option<&'a str>,
    /// For the enchantment popup, which lists the build's skills.
    pub skills: &'a pob_skills::SkillSet,
    /// For the anoint popup, e.g. `3_30`.
    pub tree_version: &'a str,
}

/// The browser's state between frames.
#[derive(Default)]
pub struct ItemBrowser {
    /// In the order of [`LISTS`]; empty until the tab is first shown.
    lists: Vec<Arc<ItemDb>>,
    /// The lists being read on another thread (native only).
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<std::sync::mpsc::Receiver<Vec<Arc<ItemDb>>>>,
    /// The list shown.
    index: usize,
    filter: DbFilter,
    /// The selected item's place in the list (not its row, which the filters and order change).
    selected: Option<usize>,
    matches: Option<Matches>,
    sorting: ItemSorting,
}

/// Reads every item of the three lists, which takes about half a second.
fn read_lists(ctx: &LoadContext<'_>) -> Vec<Arc<ItemDb>> {
    let started = web_time::Instant::now();
    let (game, data) = (ctx.game, &ctx.items);
    let lists = vec![ItemDb::uniques(game, data), ItemDb::rares(game, data), ItemDb::bases(data)];
    if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
        println!("item lists read in {} ms", started.elapsed().as_millis());
    }
    lists.into_iter().map(Arc::new).collect()
}

impl ItemBrowser {
    /// Reads the lists if they aren't yet: on another thread on native targets, right away in
    /// the browser, which has no threads. Returns whether they are ready.
    fn load(&mut self, ctx: &'static LoadContext<'static>, egui_ctx: &egui::Context) -> bool {
        if !self.lists.is_empty() {
            return true;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = egui_ctx;
            self.lists = read_lists(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let job = self.job.get_or_insert_with(|| {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(read_lists(ctx));
                });
                rx
            });
            if let Ok(lists) = job.try_recv() {
                self.lists = lists;
                self.job = None;
                // Debug hook (see debug.rs): start with one of the lists.
                let index = std::env::var("POB_GUI_ITEM_LIST").ok().and_then(|v| v.parse().ok());
                self.index = index.filter(|i| *i < LISTS.len()).unwrap_or(0);
                let sort = std::env::var("POB_GUI_ITEM_SORT").ok().map(|s| format!("Sort by {s}"));
                let choice = item_sorting::labels().iter().position(|l| Some(l) == sort.as_ref());
                self.sorting.choice = choice.unwrap_or(0);
            } else {
                // Look again soon.
                egui_ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
        !self.lists.is_empty()
    }

    /// Draws the browser with its top left at `o`, down to `bottom` at most. `shown` is the
    /// tab's switch for stat differences.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        (o, bottom): (egui::Pos2, f32),
        input: BrowserInput<'_>,
        compare: &mut Comparisons,
        shown: bool,
    ) -> Option<BrowserAction> {
        let BrowserInput { ctx, character, xml, .. } = input;
        if !self.load(ctx, ui.ctx()) {
            w::label(ui, o + vec2(0.0, 1.0), "^7Loading the item lists...", style::TEXT_SIZE);
            return None;
        }
        let data = &ctx.items;
        let at =
            |x: f32, y: f32, width: f32| Rect::from_min_size(o + vec2(x, y), vec2(width, 18.0));

        w::label(ui, o + vec2(0.0, 1.0), "^7Import from:", style::TEXT_SIZE);
        let label_w = w::text_width(ui, "Import from:", FontId::proportional(style::TEXT_SIZE));
        if let Some(i) = w::dropdown(
            ui,
            at(label_w + 4.0, 0.0, 150.0),
            "item_db",
            &LISTS,
            Some(self.index),
            true,
        ) && i != self.index
        {
            self.index = i;
            // The type and league choices are the list's own.
            self.filter.item_type = 0;
            self.filter.league = 0;
            self.selected = None;
        }
        let list = &self.lists[self.index];
        let filter = &mut self.filter;
        // One filter: a drop-down that stores the picked place.
        let mut choice = |rect: Rect, id: &str, items: &[String], value: &mut usize| {
            if let Some(i) = w::dropdown(ui, rect, id, items, Some(*value), true) {
                *value = i;
            }
        };
        let owned = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        choice(at(0.0, 24.0, 179.0), "db_slot", &owned(&db::SLOTS), &mut filter.slot);
        choice(at(181.0, 24.0, 179.0), "db_type", &list.types, &mut filter.item_type);
        let mut y = 44.0;
        if list.unique {
            let sort = &mut self.sorting.choice;
            choice(at(0.0, y, 179.0), "db_sort", &item_sorting::labels(), sort);
            choice(at(181.0, y, 179.0), "db_league", &list.leagues, &mut filter.league);
            let (requirements, sources) = (owned(&db::REQUIREMENTS), owned(&db::SOURCES));
            choice(at(0.0, y + 20.0, 179.0), "db_req", &requirements, &mut filter.requirement);
            choice(at(181.0, y + 20.0, 179.0), "db_source", &sources, &mut filter.source);
            y += 40.0;
        }
        let modes = owned(&db::SEARCH_MODES);
        choice(at(260.0, y, 100.0), "db_search_mode", &modes, &mut filter.search_mode);
        w::edit(ui, at(0.0, y, 258.0), "db_search", "Search", &mut filter.search, "")
            .on_hover_text("Use | for either of two words: (fire|cold) damage");

        // Filtering looks at every line of every item, so its result is kept.
        let current = |m: &Matches| m.0 == self.index && m.1 == self.filter && m.2 == character;
        if !self.matches.as_ref().is_some_and(current) {
            let found = list.matching(&self.filter, &character, data);
            self.matches = Some((self.index, self.filter.clone(), character, found));
        }
        let found = self.matches.as_ref().map_or(&[][..], |m| &m.3);
        // Only the uniques can be sorted by a stat, as in PoB.
        let ordered = match xml.filter(|_| list.unique) {
            Some(xml) => self.sorting.order(found, list, ctx, xml, ui.ctx()),
            None => Ok(found.to_vec()),
        };
        // Nothing is listed until the order is known.
        let (found, empty_text) = match ordered {
            Ok(found) => (found, "^7No items found that match those filters.".to_string()),
            Err(percent) => (Vec::new(), format!("^7Sorting... ({percent}%)")),
        };

        let top = o.y + y + 22.0;
        let rect = Rect::from_min_max(
            pos2(o.x, top),
            pos2(o.x + 360.0, (top + 260.0).min(bottom - 4.0).max(top + 40.0)),
        );
        let name = |i: usize| coded_name(&header(&list.items[found[i]]));
        let salt = format!("item_db_{}", self.index);
        let selected = found.iter().position(|i| Some(*i) == self.selected);
        let res = w::list(ui, rect, &salt, found.len(), 16.0, selected, name);
        if found.is_empty() {
            w::label(ui, rect.min + vec2(4.0, 4.0), &empty_text, 14.0);
        }
        let mut action = None;
        if let Some(i) = res.clicked {
            self.selected = Some(found[i]);
            if ui.input(|inp| inp.modifiers.command) {
                let item = &list.items[found[i]];
                action = Some(BrowserAction::Add(ItemDb::text(item), item.name.clone()));
            }
        }
        if let Some(i) = res.double_clicked {
            action = Some(BrowserAction::Show(ItemDb::text(&list.items[found[i]])));
        }
        if let Some(i) = res.hovered {
            let item = &list.items[found[i]];
            let text = ItemDb::text(item);
            let request = CompareRequest::Item { id: None, text: text.clone(), slot: None };
            let mut diff = compare.notables(&text);
            diff.extend(compare.lines(request, shown));
            let mut header = header(item);
            header.name = item.title.clone().unwrap_or(header.name);
            let lines = tooltip_text(item, &header);
            res.response
                .on_hover_ui_at_pointer(|ui| item_tooltip(ui, &lines, Some(&header), &diff));
        }
        action
    }
}

/// The text for an item's tooltip: its header, level and the mod lines of its current variant
/// (many uniques list lines from older game versions too).
fn tooltip_text(item: &ParsedItem, header: &ItemHeader) -> String {
    let mut out = vec![format!("Rarity: {}", item.rarity), header.name.clone()];
    if header.base != header.name {
        out.push(header.base.clone());
    }
    if let Some(level) = item.requirements.level.filter(|l| *l > 1.0) {
        out.push(format!("Requires Level {level}"));
    }
    let lines = [&item.enchant_mod_lines, &item.implicit_mod_lines, &item.explicit_mod_lines];
    let shown = lines.into_iter().flatten().filter(|m| item.check_line(m));
    out.extend(shown.map(|m| m.line.clone()));
    out.join("\n")
}

/// An item's rarity, full name and base, for its colours and tooltip.
pub(super) fn header(item: &ParsedItem) -> ItemHeader {
    ItemHeader {
        rarity: Rarity::parse(&item.rarity).unwrap_or(Rarity::Normal),
        name: item.name.clone(),
        base: item.base_name.clone().unwrap_or_default(),
    }
}
