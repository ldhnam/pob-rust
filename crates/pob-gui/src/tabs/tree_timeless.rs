//! The timeless jewel search on the Tree tab (PoB's "Find a Timeless Jewel" popup): the settings,
//! the two lists of wanted passives, and the seeds found. The search itself is in
//! `pob_calc::timeless_search`; it and the fallback weights are worked out on another thread on
//! native targets.
//!
//! PoB's buttons to search for the jewels on the trade site aren't here yet.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, Rect, pos2, vec2};
use pob_build::model::{Build, LoadContext, TimelessData, load_build};
use pob_calc::item_sort::Progress;
use pob_calc::power::PowerStat;
use pob_calc::timeless_search::{
    self as engine, DEVOTION, JEWELS, MILITANT_FAITH, Results, Settings, Socket, Wanted,
};
use pob_data::timeless::ZORATH;

use super::item_enchant::window;
use crate::compare::{CompareRequest, Comparisons};
use crate::ui::{style, widgets as w};

/// What the user did in the window this frame.
pub enum SearchResult {
    Open,
    Closed,
    /// Add this jewel to the build, and put it in a socket.
    Add {
        text: String,
        socket: Option<u32>,
    },
}

/// What a thread worked out.
enum Done {
    /// The results; `None` when the socket can't be searched.
    Found(Option<Results>),
    Weights(String),
}

/// The search's results and what the jewels are made with.
struct Shown {
    results: Results,
    conqueror: usize,
    devotion: [usize; 2],
    /// The rows whose jewel was added.
    added: BTreeSet<usize>,
    selected: Option<usize>,
}

/// The window's state.
pub struct JewelSearch {
    ctx: &'static LoadContext<'static>,
    /// The build file last calculated, and the build in it. `Arc` lets a thread use it too.
    xml: String,
    build: Arc<Build>,
    granted: Arc<BTreeSet<u32>>,
    sockets: Vec<Socket>,
    passives: Vec<Wanted>,
    outcomes: Vec<Wanted>,
    /// The notables that can be protected, and the ticked ones' places.
    offered: Vec<String>,
    protected: BTreeSet<usize>,
    jewel: u8,
    /// These count from 1, as in the build file.
    conqueror: usize,
    devotion: [usize; 2],
    /// `None` searches all sockets.
    socket: Option<u32>,
    filter: bool,
    distance: u32,
    allocate: bool,
    stat: usize,
    minimum: String,
    lists: [String; 2],
    /// Which of the lists is shown: 0 the wanted passives, 1 the fallback ones.
    list: usize,
    passive: Option<usize>,
    /// The sliders, from 0 to 1.
    weights: [f64; 3],
    /// How many weights the chosen passive has, and what they stand for.
    stats: (usize, String, String),
    job: Option<Receiver<Done>>,
    shown: Option<Shown>,
    message: Option<String>,
}

/// The stats the fallback weights can go by: PoB's list without "Offence/Defence".
fn stats() -> impl Iterator<Item = &'static PowerStat> {
    pob_calc::power::power_stats().iter().filter(|s| s.stat.is_some())
}

/// A build, the passives its items grant, and its sockets.
type Loaded = (Arc<Build>, Arc<BTreeSet<u32>>, Vec<Socket>);

/// Reads the build in `xml`.
fn read_build(ctx: &'static LoadContext<'static>, xml: &str) -> Option<Loaded> {
    // A bug in the engine shouldn't take the whole app down.
    std::panic::catch_unwind(|| {
        let build = load_build(xml, ctx).ok()?;
        let granted = engine::granted_passives(&build, ctx);
        let sockets = engine::sockets(&build, ctx);
        Some((Arc::new(build), Arc::new(granted), sockets))
    })
    .ok()?
}

impl JewelSearch {
    /// Opens the window for the build in `xml`, with the settings of last time.
    pub fn open(
        ctx: &'static LoadContext<'static>,
        xml: &str,
        saved: &TimelessData,
    ) -> Option<JewelSearch> {
        let (build, granted, sockets) = read_build(ctx, xml)?;
        // Saved numbers count from 1; anything out of place gives the first.
        let place = |n: Option<f64>, len: usize| match n {
            Some(n) if n >= 1.0 && n <= len as f64 => n as usize,
            _ => 1,
        };
        let jewel = place(saved.jewel_type_id, JEWELS.len()) as u8;
        let mut search = JewelSearch {
            ctx,
            xml: xml.to_string(),
            build,
            granted,
            socket: saved
                .jewel_socket_id
                .and_then(|id| sockets.iter().find(|s| f64::from(s.id) == id).map(|s| s.id)),
            sockets,
            passives: engine::wanted_passives(&ctx.game.timeless, jewel),
            outcomes: engine::ascendancy_outcomes(&ctx.game.timeless),
            offered: Vec::new(),
            protected: BTreeSet::new(),
            jewel,
            conqueror: place(saved.conqueror_type_id, engine::jewel(jewel).conquerors.len()),
            devotion: [saved.devotion_variant1, saved.devotion_variant2]
                .map(|d| place(Some(d), DEVOTION.len())),
            filter: saved.socket_filter == Some(true),
            distance: saved.socket_filter_distance.map_or(0, |d| d.clamp(0.0, 10.0) as u32),
            allocate: saved.socket_allocate == Some(true),
            stat: place(saved.fallback_weight_mode_idx, stats().count()) - 1,
            minimum: String::new(),
            lists: [&saved.search_list, &saved.search_list_fallback]
                .map(|l| l.clone().unwrap_or_default()),
            list: 0,
            passive: None,
            weights: [0.1, 0.1, 0.0],
            stats: (0, "None".into(), "None".into()),
            job: None,
            shown: None,
            message: None,
        };
        search.offer_protected();
        Some(search)
    }

    /// Follows the build: reads it again when it was calculated anew, as after adding a jewel.
    pub fn refresh(&mut self, xml: &str) {
        if self.xml == xml {
            return;
        }
        self.xml = xml.to_string();
        let Some((build, granted, sockets)) = read_build(self.ctx, xml) else { return };
        (self.build, self.granted, self.sockets) = (build, granted, sockets);
        self.socket = self.socket.filter(|id| self.sockets.iter().any(|s| s.id == *id));
        let (offered, ticked) = (std::mem::take(&mut self.offered), self.protected.clone());
        self.offer_protected();
        if self.offered == offered {
            self.protected = ticked;
        }
    }

    /// The settings as the build file keeps them.
    pub fn saved(&self) -> TimelessData {
        TimelessData {
            jewel_type_id: Some(self.jewel.into()),
            conqueror_type_id: Some(self.conqueror as f64),
            devotion_variant1: self.devotion[0] as f64,
            devotion_variant2: self.devotion[1] as f64,
            jewel_socket_id: Some(self.socket.map_or(-1.0, f64::from)),
            fallback_weight_mode_idx: Some(self.stat as f64 + 1.0),
            socket_filter: Some(self.filter),
            socket_allocate: Some(self.allocate),
            socket_filter_distance: Some(self.distance.into()),
            search_list: Some(self.lists[0].clone()),
            search_list_fallback: Some(self.lists[1].clone()),
        }
    }

    /// Lists the notables to protect again: the socket, jewel type or filter changed.
    fn offer_protected(&mut self) {
        self.protected.clear();
        let shown = self.filter && [MILITANT_FAITH, ZORATH].contains(&self.jewel);
        self.offered = if shown {
            engine::protectable(&self.build, self.ctx, &self.granted, self.jewel, self.socket)
        } else {
            Vec::new()
        };
    }

    fn choose_jewel(&mut self, ty: u8) {
        self.jewel = ty;
        self.conqueror = 1;
        self.passive = None;
        self.passives = engine::wanted_passives(&self.ctx.game.timeless, ty);
        self.lists = Default::default();
        self.offer_protected();
    }

    /// The weights and minimum on the sliders, as the lists have them.
    fn slider_texts(&self) -> [String; 3] {
        let weight = |v: f64| ((v * 10_000.0).round() / 1000.0).to_string();
        let minimum = if self.weights[2] >= 1.0 {
            "required".into()
        } else {
            (self.weights[2] * 500.0).round().to_string()
        };
        [weight(self.weights[0]), weight(self.weights[1]), minimum]
    }

    /// Chooses a passive: adds it to the shown list, or takes the sliders' places from there.
    fn choose_passive(&mut self, i: usize) {
        self.passive = Some(i);
        let id = self.passives[i].id.clone();
        self.stats = engine::weight_labels(&self.ctx.game.timeless, self.jewel, &id);
        if self.stats.0 <= 1 {
            self.weights[1] = 0.0;
        }
        let list = &self.lists[self.list];
        if let Some(texts) = engine::listed_weights(list, &id) {
            let place = |text: &str, most: f64| match text {
                "required" => 1.0,
                t => (t.parse::<f64>().unwrap_or(0.0) / most).clamp(0.0, 1.0),
            };
            self.weights[0] = place(&texts[0], 10.0);
            if self.stats.0 > 1 {
                self.weights[1] = place(&texts[1], 10.0);
            }
            self.weights[2] = place(&texts[2], 500.0);
            return;
        }
        let line = format!("{id}, {}", self.slider_texts().join(", "));
        let list = &mut self.lists[self.list];
        if !list.is_empty() {
            list.push('\n');
        }
        list.push_str(&line);
    }

    /// Works something out: on another thread, or right away in the browser.
    fn start(&mut self, egui_ctx: &egui::Context, work: impl FnOnce() -> Done + Send + 'static) {
        let (tx, rx) = channel();
        let egui_ctx = egui_ctx.clone();
        let run = move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            if let Ok(done) = result {
                let _ = tx.send(done);
            }
            // Also after a failure: the closed channel tells.
            drop(tx);
            egui_ctx.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(run);
        #[cfg(target_arch = "wasm32")]
        run();
        self.job = Some(rx);
        self.message = None;
    }

    fn search(&mut self, egui_ctx: &egui::Context) {
        let names = self.protected.iter().filter_map(|i| self.offered.get(*i).cloned());
        let settings = Settings {
            jewel: self.jewel,
            socket: self.socket,
            filter: self.filter,
            distance: self.distance,
            list: self.lists[0].clone(),
            fallback: self.lists[1].clone(),
            minimum: self.minimum.parse().ok(),
            protected: names.collect(),
        };
        let (ctx, build, granted) = (self.ctx, Arc::clone(&self.build), Arc::clone(&self.granted));
        self.start(egui_ctx, move || {
            let started = web_time::Instant::now();
            let found = engine::search(&build, ctx, &granted, &settings);
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("timeless jewel search in {} ms", started.elapsed().as_millis());
            }
            Done::Found(found)
        });
    }

    fn generate(&mut self, egui_ctx: &egui::Context) {
        let Some(stat) = stats().nth(self.stat) else { return };
        let (ctx, build, ty) = (self.ctx, Arc::clone(&self.build), self.jewel);
        self.start(egui_ctx, move || {
            let started = web_time::Instant::now();
            let text = engine::fallback_weights(&build, ctx, ty, stat, &Progress::default());
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("fallback weights in {} ms", started.elapsed().as_millis());
            }
            Done::Weights(text)
        });
    }

    /// Takes a finished job's result.
    fn poll(&mut self) {
        let Some(rx) = self.job.take() else { return };
        match rx.try_recv() {
            Ok(Done::Found(Some(results))) => {
                if results.hits.is_empty() {
                    self.message = Some("No seed gives what you want.".into());
                }
                self.shown = Some(Shown {
                    results,
                    conqueror: self.conqueror,
                    devotion: self.devotion,
                    added: BTreeSet::new(),
                    selected: None,
                });
            }
            Ok(Done::Found(None)) => {
                self.message = Some(
                    "This jewel needs a socket connected to your class start by allocated passives."
                        .into(),
                );
            }
            Ok(Done::Weights(text)) => {
                if text.is_empty() {
                    self.message = Some("No passive of this jewel changes that stat.".into());
                }
                self.lists[1] = text;
                self.list = 1;
            }
            Err(TryRecvError::Empty) => self.job = Some(rx),
            Err(TryRecvError::Disconnected) => {
                self.message = Some("Something went wrong while working this out.".into());
            }
        }
    }

    /// Draws the window.
    pub fn ui(&mut self, ctx: &egui::Context, compare: &mut Comparisons) -> SearchResult {
        self.poll();
        let mut result = SearchResult::Open;
        window(ctx, "Find a Timeless Jewel", vec2(1012.0, 560.0), |ui, area| {
            // PoB's places, from the window's top left corner.
            let at = |x: f32, y: f32, width: f32, height: f32| {
                Rect::from_min_size(area.min + vec2(x, y), vec2(width, height))
            };
            self.settings(ui, &at);
            self.weight_controls(ui, &at);
            self.left_column(ui, &at);
            self.list_box(ui, &at);
            if let Some(add) = self.result_list(ui, &at, compare) {
                result = add;
            }
            let y = 536.0;
            let ready = self.job.is_none() && self.table_ready();
            if w::button(ui, at(376.0, y, 80.0, 20.0), "Search", ready, false).clicked() {
                self.search(ui.ctx());
            }
            if w::button(ui, at(466.0, y, 80.0, 20.0), "Reset", true, false).clicked() {
                self.lists = Default::default();
                self.shown = None;
                self.message = None;
                self.offer_protected();
            }
            if w::button(ui, at(556.0, y, 80.0, 20.0), "Close", true, false).clicked() {
                result = SearchResult::Closed;
            }
        });
        let typing = ctx.egui_wants_keyboard_input();
        if !typing && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            result = SearchResult::Closed;
        }
        result
    }

    /// Whether the jewel type's table is here. Asking makes the app download a missing one.
    fn table_ready(&self) -> bool {
        self.ctx.game.timeless_tables.has(&self.ctx.game.timeless, self.jewel)
    }

    /// The jewel, the socket and which passives count.
    fn settings(&mut self, ui: &mut egui::Ui, at: &impl Fn(f32, f32, f32, f32) -> Rect) {
        let label = |ui: &egui::Ui, y: f32, text: &str| {
            let width = w::text_width(ui, text, egui::FontId::proportional(style::TEXT_SIZE));
            w::label(ui, at(X - 6.0 - width, y + 2.0, 0.0, 0.0).min, text, style::TEXT_SIZE);
        };
        let row = |i: usize| i as f32 * 24.0;
        label(ui, row(0), "Jewel Type:");
        let names: Vec<&str> = JEWELS.iter().map(|j| j.label).collect();
        let selected = Some(usize::from(self.jewel) - 1);
        if let Some(i) =
            w::dropdown(ui, at(X, row(0), 200.0, 20.0), "timeless_type", &names, selected, true)
            && Some(i) != selected
        {
            self.choose_jewel(i as u8 + 1);
        }
        label(ui, row(1), "Conqueror:");
        let names = engine::jewel(self.jewel).conquerors;
        let rect = at(X, row(1), 200.0, 20.0);
        if let Some(i) =
            w::dropdown(ui, rect, "timeless_conqueror", names, Some(self.conqueror - 1), true)
        {
            self.conqueror = i + 1;
        }
        label(ui, row(2), "Jewel Socket:");
        let all = std::iter::once("All Sockets");
        let names: Vec<&str> = all.chain(self.sockets.iter().map(|s| s.label.as_str())).collect();
        let selected = self.sockets.iter().position(|s| Some(s.id) == self.socket);
        let selected = Some(selected.map_or(0, |i| i + 1));
        let rect = at(X, row(2), 200.0, 20.0);
        if let Some(i) = w::dropdown(ui, rect, "timeless_socket", &names, selected, true) {
            self.socket = i.checked_sub(1).map(|i| self.sockets[i].id);
            self.offer_protected();
        }
        let mut filter = self.filter;
        w::checkbox(ui, at(X, row(3), 20.0, 20.0), "Filter Nodes:", &mut filter, true)
            .on_hover_text(
                "Leaves out passives you haven't allocated. Useful if you will never take them and \
                 don't care what happens to them.",
            );
        if filter != self.filter {
            self.filter = filter;
            self.offer_protected();
        }
        if self.filter {
            w::label(ui, at(X + 30.0, row(3) + 2.0, 0.0, 0.0).min, "Node Distance:", 14.0);
            let rect = at(X + 136.0, row(3), 60.0, 20.0);
            let value = f64::from(self.distance) / 10.0;
            let (slider, _, changed) = w::slider(ui, rect, "timeless_distance", value, 1);
            if let Some(v) = changed {
                self.distance = (v * 10.0).round() as u32;
            }
            slider.on_hover_text(
                "The most points you'd spend to reach a passive before it's left out.",
            );
            let text = self.distance.to_string();
            w::label(ui, at(X + 202.0, row(3) + 2.0, 0.0, 0.0).min, &text, 14.0);
        }
        w::checkbox(ui, at(X, row(4), 20.0, 20.0), "Socket Jewel:", &mut self.allocate, true)
            .on_hover_text(
                "Double clicking a result also puts the jewel in its socket, in place of the one \
                 there. If the socket isn't allocated, the jewel is only added to your items.",
            );
        if self.jewel == MILITANT_FAITH {
            w::label(ui, at(790.0, 2.0, 0.0, 0.0).min, "Devotion modifiers:", 14.0);
            let names: Vec<&str> = DEVOTION.iter().map(|d| d.1).collect();
            for (i, chosen) in self.devotion.iter_mut().enumerate() {
                let rect = at(790.0, row(i + 1), 200.0, 20.0);
                let id = ["timeless_devotion1", "timeless_devotion2"][i];
                if let Some(n) = w::dropdown(ui, rect, id, &names, Some(*chosen - 1), true) {
                    *chosen = n + 1;
                }
            }
        }
    }

    /// The passive to add, its weights, the fallback weights and the least total.
    fn weight_controls(&mut self, ui: &mut egui::Ui, at: &impl Fn(f32, f32, f32, f32) -> Rect) {
        let label = |ui: &egui::Ui, y: f32, text: &str| {
            let width = w::text_width(ui, text, egui::FontId::proportional(style::TEXT_SIZE));
            w::label(ui, at(X - 6.0 - width, y + 2.0, 0.0, 0.0).min, text, style::TEXT_SIZE);
        };
        let row = |i: usize| i as f32 * 24.0;
        label(ui, row(5), "Search for Node:");
        let names: Vec<String> =
            self.passives.iter().map(|p| p.label.replacen(&" ".repeat(48), "   ", 1)).collect();
        let tip = |i: usize, row: &egui::Response| {
            if let Some(p) = self.passives.get(i) {
                row.clone().on_hover_text(p.lines.join("\n"));
            }
        };
        let rect = at(X, row(5), 200.0, 20.0);
        let picked =
            w::dropdown_tips(ui, rect, "timeless_passive", &names, self.passive, true, tip);
        if let Some(i) = picked {
            self.choose_passive(i);
        }
        let (count, first, second) = self.stats.clone();
        let texts = self.slider_texts();
        let tips = [
            format!("The weight of the passive's first stat: {first}"),
            format!("The weight of the passive's second stat: {second}"),
            "Seeds that give less than this of the passive are left out.".to_string(),
        ];
        let names = ["Primary Node Weight:", "Secondary Node Weight:", "Minimum Node Weight:"];
        for i in 0..3 {
            let y = row(6 + i);
            label(ui, y, names[i]);
            let id = ["timeless_weight1", "timeless_weight2", "timeless_minimum"][i];
            let rect = at(X, y, 200.0, 20.0);
            let (slider, _, changed) = w::slider(ui, rect, id, self.weights[i], 1);
            slider.on_hover_text(&tips[i]);
            let text = if texts[i] == "required" { "Required" } else { &texts[i] };
            w::label(ui, at(X + 206.0, y + 2.0, 0.0, 0.0).min, text, 14.0);
            // One stat has no second weight.
            if let Some(v) = changed.filter(|_| i != 1 || count != 1) {
                self.weights[i] = v;
                if let Some(id) = self.passive.and_then(|p| self.passives.get(p)).map(|p| &p.id) {
                    let texts = self.slider_texts();
                    let list = &mut self.lists[self.list];
                    *list = engine::with_weights(list, id, &texts);
                }
            }
        }
        label(ui, row(9), "Fallback Weight Mode:");
        let names: Vec<String> = stats().map(|s| format!("Sort by {}", s.label)).collect();
        let rect = at(X, row(9), 200.0, 20.0);
        if let Some(i) = w::dropdown(ui, rect, "timeless_stat", &names, Some(self.stat), true) {
            self.stat = i;
        }
        let rect = at(X + 206.0, row(9), 74.0, 20.0);
        let button = w::button(ui, rect, "Generate", self.job.is_none(), false);
        if button
            .on_hover_text(
                "Weighs every passive of this jewel by what it gives your build of the stat, and \
                 replaces the fallback nodes with the result.",
            )
            .clicked()
        {
            self.generate(ui.ctx());
        }
        label(ui, row(10), "Total Minimum Weight:");
        let rect = at(X, row(10), 200.0, 20.0);
        let edit = w::edit(ui, rect, "timeless_total", "", &mut self.minimum, "");
        if edit.changed() {
            self.minimum.retain(|c| c.is_ascii_digit());
        }
        edit.on_hover_text("Optional: only shows results with at least this total weight.");
    }

    /// The outcome wanted for the ascendancy, and the notables to protect.
    fn left_column(&mut self, ui: &mut egui::Ui, at: &impl Fn(f32, f32, f32, f32) -> Rect) {
        let mut y = 2.0;
        if self.jewel == ZORATH {
            w::label(ui, at(4.0, y, 0.0, 0.0).min, "Required ascendancy outcome:", 14.0);
            let wanted = engine::listed_outcome(&self.lists[0]);
            let any = std::iter::once("Any");
            let names: Vec<&str> =
                any.chain(self.outcomes.iter().map(|o| o.label.as_str())).collect();
            let selected = self.outcomes.iter().position(|o| Some(&o.id) == wanted.as_ref());
            let selected = Some(selected.map_or(0, |i| i + 1));
            let tip = |i: usize, row: &egui::Response| {
                if let Some(o) = i.checked_sub(1).and_then(|i| self.outcomes.get(i)) {
                    row.clone().on_hover_text(o.lines.join("\n"));
                }
            };
            let rect = at(4.0, y + 20.0, 200.0, 20.0);
            let picked =
                w::dropdown_tips(ui, rect, "timeless_outcome", &names, selected, true, tip);
            if let Some(i) = picked {
                let id = i.checked_sub(1).map(|i| self.outcomes[i].id.as_str());
                self.lists[0] = engine::with_outcome(&self.lists[0], id);
            }
            y += 48.0;
        }
        if self.offered.is_empty() {
            return;
        }
        w::label(ui, at(4.0, y, 0.0, 0.0).min, "Protect allocated nodes from changing:", 14.0);
        for (i, name) in self.offered.iter().enumerate() {
            let y = y + 20.0 + i as f32 * 21.0;
            let mut ticked = self.protected.contains(&i);
            // An empty label, as the name goes on the right.
            if w::checkbox(ui, at(4.0, y, 18.0, 18.0), "", &mut ticked, true).clicked() {
                if ticked {
                    self.protected.insert(i)
                } else {
                    self.protected.remove(&i)
                };
            }
            w::label(ui, at(28.0, y + 1.0, 0.0, 0.0).min, name, 14.0);
        }
    }

    /// The lists of wanted passives, which can be edited as text.
    fn list_box(&mut self, ui: &mut egui::Ui, at: &impl Fn(f32, f32, f32, f32) -> Rect) {
        let tips = [
            "The passives you want: id, weight, second weight and minimum, one passive per line. \
             Choose one in \"Search for Node\" to add it.",
            "Used for passives that the desired nodes don't have. \"Generate\" fills this list \
             with weights for your build.",
        ];
        for (i, name) in ["Desired Nodes", "Fallback Nodes"].iter().enumerate() {
            let rect = at(i as f32 * 118.0, 292.0, 112.0, 20.0);
            let button = w::button(ui, rect, name, true, self.list == i);
            if button.on_hover_text(tips[i]).clicked() {
                self.list = i;
            }
        }
        let rect = at(0.0, 318.0, 500.0, 206.0);
        w::frame_box(ui, rect, style::RULE, egui::Color32::BLACK);
        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(3.0)));
        // Each list its own cursor and scroll place.
        let id = ["timeless_list", "timeless_fallback_list"][self.list];
        egui::ScrollArea::vertical().id_salt(id).auto_shrink(false).show(&mut inside, |ui| {
            let edit = egui::TextEdit::multiline(&mut self.lists[self.list])
                .id_salt(id)
                .frame(egui::Frame::NONE)
                .desired_width(f32::INFINITY)
                .desired_rows(11);
            ui.add(edit);
        });
    }

    /// The seeds found. A double click gives the jewel to add.
    fn result_list(
        &mut self,
        ui: &mut egui::Ui,
        at: &impl Fn(f32, f32, f32, f32) -> Rect,
        compare: &mut Comparisons,
    ) -> Option<SearchResult> {
        let count = self.shown.as_ref().map(|s| s.results.hits.len());
        let note = if self.job.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            "Working...".to_string()
        } else if !self.table_ready() {
            // The app fetches it, and says so (or why it failed) under the stats.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            "^xFF9922This jewel's table isn't on this computer yet; downloading it...".to_string()
        } else if let Some(message) = &self.message {
            format!("^xFF9922{message}")
        } else {
            count.map(|n| format!("{n} results")).unwrap_or_default()
        };
        let line = at(512.0, 292.0, 500.0, 20.0);
        w::coded_text(ui, pos2(line.left(), line.center().y), &note, 14.0, line);
        let rect = at(512.0, 318.0, 500.0, 206.0);
        let empty = |_: usize| String::new();
        let Some(shown) = &mut self.shown else {
            w::list(ui, rect, "timeless_results", 0, 16.0, None, empty);
            return None;
        };
        let results = &shown.results;
        let row = |i: usize| {
            let colour = if shown.added.contains(&i) { "^xB2B2B2" } else { "^7" };
            format!("{colour}{}", results.label(&results.hits[i]))
        };
        let len = results.hits.len();
        let list = w::list(ui, rect, "timeless_results", len, 16.0, shown.selected, row);
        let hovered = list.hovered.map(|i| (i, &results.hits[i]));
        let text = |hit| results.item_text(hit, shown.conqueror, shown.devotion);
        if let Some((i, hit)) = hovered {
            let mut lines = results.tooltip(&self.build, self.ctx, hit, self.allocate);
            if shown.added.contains(&i) {
                lines = vec![format!(
                    "^7{} {} was successfully added to your build.",
                    engine::jewel(results.jewel).label,
                    hit.seed
                )];
            }
            let socket = results.sockets.get(hit.socket).map(|s| format!("Jewel {}", s.id));
            let request = CompareRequest::Item { id: None, text: text(hit), slot: socket };
            let changes = compare.get(request);
            if !changes.is_empty() {
                lines.push(String::new());
                lines.extend(changes);
            }
            list.response.clone().on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(480.0);
                ui.label(crate::text::job(&lines.join("\n"), 14.0));
            });
        }
        let add = list.double_clicked.filter(|i| !shown.added.contains(i)).map(|i| {
            let hit = &results.hits[i];
            let socket = results.sockets.get(hit.socket).map(|s| s.id).filter(|id| {
                let spec = self.build.tree.specs.get(self.build.tree.active_spec.wrapping_sub(1));
                self.allocate && spec.is_some_and(|s| s.spec.alloc.contains(id))
            });
            (i, SearchResult::Add { text: text(hit), socket })
        });
        if list.clicked.is_some() {
            shown.selected = list.clicked;
        }
        let (i, add) = add?;
        shown.added.insert(i);
        Some(add)
    }
}

/// Where the middle column's controls start.
const X: f32 = 508.0;

#[cfg(test)]
mod tests {
    use super::*;
    use pob_data::GameData;

    /// Choosing passives fills the list, the sliders change it, and the settings are kept.
    #[test]
    fn the_controls_write_the_list() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
        let game: &'static GameData = Box::leak(Box::new(GameData::load(&dir).unwrap()));
        let ctx: &'static LoadContext<'static> = Box::leak(Box::new(LoadContext::new(game)));
        let xml = "<PathOfBuilding><Build level=\"1\"/></PathOfBuilding>";
        let mut search = JewelSearch::open(ctx, xml, &TimelessData::default()).unwrap();
        assert_eq!((search.jewel, search.conqueror, search.socket), (1, 1, None));
        search.choose_jewel(2);
        search.choose_passive(0);
        assert_eq!(search.lists[0], "total_strength, 1, 0, 0");
        search.choose_passive(1);
        let id = search.passives[1].id.clone();
        search.weights = [0.25, 0.0, 1.0];
        search.lists[0] = engine::with_weights(&search.lists[0], &id, &search.slider_texts());
        assert_eq!(search.lists[0], format!("total_strength, 1, 0, 0\n{id}, 2.5, 0, required"));
        // Choosing the first again takes its weights from the list.
        search.choose_passive(0);
        assert_eq!(search.weights, [0.1, 0.0, 0.0]);
        search.socket = Some(54127);
        search.filter = true;
        search.distance = 3;
        let again = JewelSearch::open(ctx, xml, &search.saved()).unwrap();
        assert_eq!(again.saved(), search.saved());
        assert_eq!(again.socket, Some(54127));
    }
}
