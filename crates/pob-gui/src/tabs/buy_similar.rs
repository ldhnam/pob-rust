//! The "Buy Similar" window: a search on Path of Exile's trade site for items like one of the
//! Compare tab's ("Buy") or the one shown on the Items tab ("Buy similar").
//!
//! The user ticks what the item must have; "Open URL" opens the search in the browser. The rows and
//! the link come from `pob_build::trade`. The app asks the site for one thing, the names of its
//! leagues, when the window opens.

use std::collections::BTreeMap;

use eframe::egui::{self, Pos2, Rect, vec2};
use pob_build::model::LoadContext;
use pob_build::trade::{BuySearch, LISTED, Limits, REALMS, TradeStats};

use super::item_enchant::window;
use crate::ui::{style, widgets as w};

const WIDTH: f32 = 680.0;
const ROW: f32 = 24.0;
/// The rows above this height scroll.
const TALLEST: f32 = 480.0;
/// The leagues to choose from while the site's list isn't there.
const PERMANENT: [&str; 4] = ["Standard", "Hardcore", "Ruthless", "Hardcore Ruthless"];

/// Where a realm's list of leagues is.
enum Leagues {
    #[cfg(not(target_arch = "wasm32"))]
    Coming(std::sync::mpsc::Receiver<Option<Vec<String>>>),
    Known(Vec<String>),
    /// The site didn't give it.
    Missing,
}

/// The window, and what it remembers from the last time.
#[derive(Default)]
pub struct BuySimilar {
    search: Option<BuySearch>,
    stats: Option<TradeStats>,
    /// Places in [`REALMS`] and [`LISTED`].
    realm: usize,
    listed: usize,
    /// The lists and the last choices, by realm.
    leagues: BTreeMap<usize, Leagues>,
    chosen: BTreeMap<usize, String>,
}

impl BuySimilar {
    /// Opens the window for an item. `slot` is the slot it's in, if it's in one.
    pub fn open(&mut self, text: &str, slot: Option<&str>, ctx: &LoadContext<'_>) {
        let Ok(item) = pob_items::load_item_checked(text, None, false, &ctx.items) else { return };
        let stats = self.stats.get_or_insert_with(|| TradeStats::new(ctx.game));
        let slot = slot.map_or_else(|| item.primary_slot(&ctx.items), String::from);
        self.search = Some(BuySearch::new(&item, &slot, &ctx.items, stats, ctx.game));
        // A list that didn't come is asked for again.
        self.leagues.retain(|_, list| !matches!(list, Leagues::Missing));
    }

    #[cfg(test)]
    pub fn search(&self) -> Option<&BuySearch> {
        self.search.as_ref()
    }

    /// The leagues to choose from, or `None` while they are being asked for.
    fn leagues(&mut self, egui_ctx: &egui::Context) -> Option<Vec<String>> {
        let list = self.leagues.entry(self.realm).or_insert_with(|| ask_for_leagues(self.realm));
        #[cfg(not(target_arch = "wasm32"))]
        if let Leagues::Coming(result) = list {
            use std::sync::mpsc::TryRecvError;
            match result.try_recv() {
                Ok(Some(leagues)) => *list = Leagues::Known(leagues),
                Err(TryRecvError::Empty) => {
                    egui_ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    return None;
                }
                Ok(None) | Err(TryRecvError::Disconnected) => *list = Leagues::Missing,
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = egui_ctx;
        Some(match list {
            Leagues::Known(leagues) => leagues.clone(),
            _ => PERMANENT.map(String::from).to_vec(),
        })
    }

    /// Draws the window while it's open.
    pub fn ui(&mut self, ctx: &egui::Context) {
        if self.search.is_none() {
            return;
        }
        let leagues = self.leagues(ctx);
        let missing = matches!(self.leagues.get(&self.realm), Some(Leagues::Missing));
        let Some(search) = &mut self.search else { return };
        let rows = rows_height(search);
        let height = 32.0 + rows.min(TALLEST) + 12.0 + 20.0;
        let (mut close, mut link) = (false, None);
        window(ctx, "Buy Similar", vec2(WIDTH, height), |ui, area| {
            let at = |x: f32, y: f32, width: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, 20.0))
            };
            let (enter, escape) =
                ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
            let text = |ui: &egui::Ui, x: f32, text: &str| {
                w::label(ui, area.min + vec2(x, 2.0), text, style::TEXT_SIZE);
            };
            text(ui, 0.0, "^7Realm:");
            let names = REALMS.map(|(name, _)| name);
            let realm =
                w::dropdown(ui, at(50.0, 0.0, 80.0), "buy_realm", &names, Some(self.realm), true);
            text(ui, 142.0, "^7League:");
            let known = leagues.is_some();
            let leagues = leagues.unwrap_or_else(|| vec!["Loading...".into()]);
            let chosen = self.chosen.get(&self.realm);
            let league = chosen.and_then(|c| leagues.iter().position(|l| l == c)).unwrap_or(0);
            let rect = at(196.0, 0.0, 160.0);
            let picked = w::dropdown(ui, rect, "buy_league", &leagues, Some(league), known);
            if let Some(i) = picked {
                self.chosen.insert(self.realm, leagues[i].clone());
            }
            text(ui, WIDTH - 242.0 - 50.0, "^7Listed:");
            let names = LISTED.map(|(name, _)| name);
            let rect = at(WIDTH - 242.0, 0.0, 242.0);
            let listed = w::dropdown(ui, rect, "buy_listed", &names, Some(self.listed), true);
            self.listed = listed.unwrap_or(self.listed);

            let body =
                Rect::from_min_size(area.min + vec2(0.0, 32.0), vec2(WIDTH, rows.min(TALLEST)));
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt("buy_rows").max_rect(body));
            child.set_clip_rect(body.expand(1.0).intersect(ui.clip_rect()));
            egui::ScrollArea::vertical().auto_shrink(false).show(&mut child, |ui| {
                let size = vec2(WIDTH - 14.0, rows);
                let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                draw_rows(ui, area.min, search);
            });

            let y = height - 20.0;
            if missing {
                let note = "^8The site's list of leagues couldn't be loaded.";
                w::label(ui, area.min + vec2(0.0, y + 2.0), note, style::TEXT_SIZE);
            }
            let open = w::button(ui, at((WIDTH - 110.0) / 2.0, y, 110.0), "Open URL", true, false)
                .on_hover_text("The URL is also copied to the clipboard.");
            if open.clicked() || enter {
                let league = if known { leagues[league].as_str() } else { "Standard" };
                link = Some(search.url(REALMS[self.realm].1, league, LISTED[self.listed].1));
            }
            close =
                escape || w::button(ui, at(WIDTH - 60.0, y, 60.0), "Close", true, false).clicked();
            self.realm = realm.unwrap_or(self.realm);
        });
        if let Some(link) = link {
            ctx.copy_text(link.clone());
            ctx.open_url(egui::OpenUrl::new_tab(link));
        }
        if close {
            self.search = None;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn ask_for_leagues(realm: usize) -> Leagues {
    // Tests stay away from the network.
    if cfg!(test) {
        return Leagues::Missing;
    }
    let (tx, result) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(pob_import::trade::trade_leagues(REALMS[realm].1).ok());
    });
    Leagues::Coming(result)
}

/// The site doesn't let pages of other sites read its list.
#[cfg(target_arch = "wasm32")]
fn ask_for_leagues(_: usize) -> Leagues {
    Leagues::Missing
}

/// The height of a mod's row: 16 px for each of its lines.
fn mod_height(lines: usize) -> f32 {
    (16.0 * lines as f32 + 8.0).max(ROW)
}

/// The space above the mod at `i`: an empty row where another kind of mods starts.
fn gap_before(search: &BuySearch, i: usize) -> f32 {
    if i > 0 && search.mods[i - 1].kind != search.mods[i].kind { ROW } else { 0.0 }
}

fn rows_height(search: &BuySearch) -> f32 {
    let mods = search.mods.iter().enumerate();
    let mods: f32 = mods.map(|(i, m)| gap_before(search, i) + mod_height(m.lines.len())).sum();
    let defences = search.defences.len() as f32 * ROW;
    let gap = if search.defences.is_empty() { 0.0 } else { 8.0 };
    ROW + if search.unique { 0.0 } else { 2.0 * ROW + 4.0 + defences + gap } + mods
}

fn draw_rows(ui: &mut egui::Ui, o: Pos2, search: &mut BuySearch) {
    let label = |ui: &egui::Ui, x: f32, y: f32, text: &str| {
        w::label(ui, o + vec2(x, y + 2.0), text, style::TEXT_SIZE);
    };
    let mut y = 0.0;
    if search.unique {
        let width = w::coded_text_width(ui, &search.heading, style::TEXT_SIZE);
        label(ui, ((WIDTH - width) / 2.0).max(0.0), y, &search.heading);
        y += ROW;
    } else {
        label(ui, 0.0, y, &search.heading);
        y += ROW;
        tick(ui, o + vec2(0.0, y), "base", &mut search.use_base, true);
        let base = search.base.as_deref().unwrap_or("Unknown");
        label(ui, 24.0, y, &format!("^7Use specific base: {base}"));
        y += ROW + 4.0;
        label(ui, 0.0, y, "^7Item Level:");
        limits(ui, o + vec2(0.0, y), "level", &mut search.item_level, (4, false));
        y += ROW;
        for row in &mut search.defences {
            tick(ui, o + vec2(0.0, y), row.label, &mut row.on, true);
            label(ui, 24.0, y, &format!("^7{}", row.label));
            limits(ui, o + vec2(0.0, y), row.label, &mut row.limits, (6, false));
            y += ROW;
        }
        if !search.defences.is_empty() {
            y += 8.0;
        }
    }
    for i in 0..search.mods.len() {
        y += gap_before(search, i);
        let row = &mut search.mods[i];
        let lines = row.labels();
        let can_search = row.can_search();
        // The box is beside the middle of the lines.
        let middle = y + (lines.len() - 1) as f32 * 8.0;
        let salt = format!("mod{i}");
        let ticked = tick(ui, o + vec2(0.0, middle), &salt, &mut row.on, can_search);
        if !can_search {
            ticked.on_disabled_hover_text("The trade site can't search for this.");
        }
        for (n, line) in lines.iter().enumerate() {
            label(ui, 24.0, y + 16.0 * n as f32, line);
        }
        if can_search && row.has_limits() {
            limits(ui, o + vec2(0.0, middle), &salt, &mut row.limits, (8, true));
        }
        y += mod_height(lines.len());
    }
}

/// A check box without a label of its own; `id` tells it from the others.
fn tick(ui: &mut egui::Ui, at: Pos2, id: &str, on: &mut bool, enabled: bool) -> egui::Response {
    let rect = Rect::from_min_size(at, vec2(18.0, 18.0));
    ui.push_id(id, |ui| w::checkbox(ui, rect, "", on, enabled)).inner
}

/// The boxes for the lowest and highest value, at the right end of the row at `row`. They take
/// digits, up to `length` of them, and with `any` a point and a minus sign too.
fn limits(
    ui: &mut egui::Ui,
    row: Pos2,
    id: &str,
    limits: &mut Limits,
    (length, any): (usize, bool),
) {
    let boxes = [("Min", &mut limits.min, 172.0), ("Max", &mut limits.max, 92.0)];
    for (hint, text, from_right) in boxes {
        let rect = Rect::from_min_size(row + vec2(WIDTH - from_right, 0.0), vec2(74.0, 20.0));
        if w::edit(ui, rect, &format!("buy_{id}_{hint}"), "", text, hint).changed() {
            text.retain(|c| c.is_ascii_digit() || (any && matches!(c, '.' | '-')));
            text.truncate(length);
        }
    }
}
