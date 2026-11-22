//! GUI toolkit trial, egui version.
//!
//! Shows a tab bar, a passive tree canvas (zoom, pan, hover tooltip with Path of Building colour
//! codes) and a sortable, filterable gem table. [`App`] holds the state; eframe calls its `ui`
//! method every frame (egui is an *immediate mode* GUI: the whole UI is rebuilt each frame).
//! Environment variables `TRIAL_BENCH`, `TRIAL_SCREENSHOT` and `TRIAL_STRESS` drive benchmarks.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, text::LayoutJob};
use trial_common::{EDGE_COLOR, FrameStats, GEM_COLUMNS, GemRow, Rgb, TrialData};

fn main() -> eframe::Result<()> {
    let data = trial_common::load();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 900.0]),
        ..Default::default()
    };
    eframe::run_native(
        "PoB Rust: egui trial",
        options,
        // eframe wants a boxed closure that creates the app; `Box<dyn App>` lets it hold any type.
        Box::new(|_cc| Ok(Box::new(App::new(data)))),
    )
}

/// The selected tab.
#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Tree,
    Gems,
}

/// All app state, kept between frames.
struct App {
    data: TrialData,
    tab: Tab,
    // Tree view: screen = (tree - center) * zoom + rect.center
    zoom: f32,
    center: Vec2,
    fit_done: bool,
    benchmark: bool,
    frames: FrameStats,
    fps: f64,
    // Gem table
    filter: String,
    sort_col: usize,
    sort_asc: bool,
    rows: Vec<GemRow>,
    /// Set by `TRIAL_BENCH=1`: redraw continuously, print the average fps after 5 s, then quit.
    bench_until: Option<std::time::Instant>,
    /// Set by `TRIAL_SCREENSHOT=<path>`: save a PNG of the window after a few frames, then quit.
    screenshot: Option<(String, u32)>,
    /// Set by the screenshot callback, which runs later, possibly on another thread.
    /// `Arc<AtomicBool>` is a flag that can be shared and set safely across threads.
    screenshot_done: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl App {
    fn new(data: TrialData) -> Self {
        let rows = data.gems.clone();
        Self {
            data,
            tab: Tab::Tree,
            zoom: 0.05,
            center: Vec2::ZERO,
            fit_done: false,
            benchmark: false,
            frames: FrameStats::default(),
            fps: 0.0,
            filter: String::new(),
            sort_col: 0,
            sort_asc: true,
            rows,
            bench_until: std::env::var_os("TRIAL_BENCH")
                .map(|_| std::time::Instant::now() + std::time::Duration::from_secs(5)),
            screenshot: std::env::var("TRIAL_SCREENSHOT").ok().map(|p| (p, 0)),
            screenshot_done: Default::default(),
        }
    }

    /// Draws the tree canvas and handles drag (pan), scroll (zoom) and hover.
    fn tree_view(&mut self, ui: &mut egui::Ui) {
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let layout = &self.data.layout;
        let (x0, y0, x1, y1) = layout.bounds;
        if !self.fit_done {
            self.center = Vec2::new(((x0 + x1) / 2.0) as f32, ((y0 + y1) / 2.0) as f32);
            self.zoom =
                (rect.width() / (x1 - x0) as f32).min(rect.height() / (y1 - y0) as f32) * 0.95;
            self.fit_done = true;
        }
        if response.dragged() {
            self.center -= response.drag_delta() / self.zoom;
        }
        if let Some(pointer) = response.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                // Zoom around the cursor.
                let before = self.to_tree(pointer, rect);
                self.zoom = (self.zoom * (1.0 + scroll * 0.002)).clamp(0.01, 2.0);
                let after = self.to_tree(pointer, rect);
                self.center += before - after;
            }
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(0x10, 0x0e, 0x0c));
        let to_screen = |x: f64, y: f64| -> Pos2 {
            rect.center() + (Vec2::new(x as f32, y as f32) - self.center) * self.zoom
        };
        // Skip drawing anything well outside the canvas.
        let visible = rect.expand(100.0);
        let hovered = response.hover_pos().and_then(|p| {
            let t = self.to_tree(p, rect);
            trial_common::node_at(layout, t.x as f64, t.y as f64)
        });
        let edge_stroke = Stroke::new((6.0 * self.zoom).max(1.0), rgb(EDGE_COLOR));
        for _ in 0..trial_common::stress_factor() {
            for &(a, b) in &layout.edges {
                let (na, nb) = (&layout.nodes[a], &layout.nodes[b]);
                let (pa, pb) = (to_screen(na.x, na.y), to_screen(nb.x, nb.y));
                if visible.contains(pa) || visible.contains(pb) {
                    painter.line_segment([pa, pb], edge_stroke);
                }
            }
            for (i, n) in layout.nodes.iter().enumerate() {
                let p = to_screen(n.x, n.y);
                if !visible.contains(p) {
                    continue;
                }
                let (r, color) = trial_common::node_style(n.kind);
                let radius = (r * self.zoom).max(1.5);
                painter.circle_filled(p, radius, rgb(color));
                if Some(i) == hovered {
                    painter.circle_stroke(p, radius + 2.0, Stroke::new(2.0, Color32::WHITE));
                }
            }
        }
        if let Some(i) = hovered {
            let text = trial_common::node_tooltip(&layout.nodes[i]);
            response.on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(420.0);
                ui.label(colored_job(&text));
            });
        }
    }

    /// Converts a screen position to tree coordinates (the inverse of `to_screen`).
    fn to_tree(&self, screen: Pos2, rect: Rect) -> Vec2 {
        (screen - rect.center()) / self.zoom + self.center
    }

    /// Draws the search box and the gem table. Clicking a header sorts by that column, or
    /// flips the order if it is already the sort column.
    fn gem_table(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Search:");
            ui.text_edit_singleline(&mut self.filter);
            ui.label(format!(
                "{} gems",
                self.rows.iter().filter(|r| r.matches(&self.filter)).count()
            ));
        });
        let filtered: Vec<usize> =
            (0..self.rows.len()).filter(|&i| self.rows[i].matches(&self.filter)).collect();
        // Remember the click and sort once the table is drawn, so the rows don't change while
        // the table is being built.
        let mut clicked_col = None;
        egui_extras::TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .column(egui_extras::Column::initial(260.0))
            .columns(egui_extras::Column::initial(70.0), 5)
            .column(egui_extras::Column::remainder())
            .header(22.0, |mut header| {
                for (c, name) in GEM_COLUMNS.iter().enumerate() {
                    header.col(|ui| {
                        let arrow = if c == self.sort_col {
                            if self.sort_asc { " ▲" } else { " ▼" }
                        } else {
                            ""
                        };
                        if ui.button(format!("{name}{arrow}")).clicked() {
                            clicked_col = Some(c);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(20.0, filtered.len(), |mut row| {
                    let gem = &self.rows[filtered[row.index()]];
                    for c in 0..GEM_COLUMNS.len() {
                        row.col(|ui| {
                            if c == 0 {
                                ui.colored_label(gem_color(gem.color), &gem.name);
                            } else {
                                ui.label(gem.cell(c));
                            }
                        });
                    }
                });
            });
        if let Some(c) = clicked_col {
            self.sort_asc = if c == self.sort_col { !self.sort_asc } else { true };
            self.sort_col = c;
            GemRow::sort(&mut self.rows, self.sort_col, self.sort_asc);
        }
    }
}

/// The trait eframe uses to run the app.
impl eframe::App for App {
    /// Called once per frame: draws the UI and handles screenshot and benchmark modes.
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.fps = self.frames.tick();
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Tree, "Tree");
                ui.selectable_value(&mut self.tab, Tab::Gems, "Gems");
                ui.separator();
                ui.checkbox(&mut self.benchmark, "Continuous redraw (benchmark)");
                ui.label(format!(
                    "{:.0} fps · {} nodes · {} connections · data load {:.0} ms",
                    self.fps,
                    self.data.layout.nodes.len(),
                    self.data.layout.edges.len(),
                    self.data.load_ms
                ));
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| match self.tab {
            Tab::Tree => self.tree_view(ui),
            Tab::Gems => {
                egui::Frame::central_panel(ui.style()).show(ui, |ui| self.gem_table(ui));
            }
        });
        if let Some((path, frame)) = &mut self.screenshot {
            *frame += 1;
            if *frame == 10 {
                let path = path.clone();
                let done = self.screenshot_done.clone();
                let ctx = ui.ctx().clone();
                // A `move` closure owns `path`, `done` and `ctx`, because it runs later, when
                // the screenshot is ready.
                let callback = egui::ScreenshotCallback::new(move |img| {
                    let [w, h] = img.size;
                    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    image::save_buffer(
                        &path,
                        &bytes,
                        w as u32,
                        h as u32,
                        image::ExtendedColorType::Rgba8,
                    )
                    .expect("saving screenshot");
                    println!("saved {path}");
                    done.store(true, std::sync::atomic::Ordering::SeqCst);
                    ctx.request_repaint();
                });
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
            }
            if self.screenshot_done.load(std::sync::atomic::Ordering::SeqCst) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ui.ctx().request_repaint();
        }
        if let Some(until) = self.bench_until {
            self.benchmark = true;
            if std::time::Instant::now() >= until {
                println!("egui: {} (stress x{})", self.frames.summary(), trial_common::stress_factor());
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if self.benchmark {
            ui.ctx().request_repaint();
        }
    }
}

/// Converts a shared [`Rgb`] colour to egui's colour type.
fn rgb(c: Rgb) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Display colour for a gem colour letter (`R`, `G`, `B`, anything else white).
fn gem_color(c: char) -> Color32 {
    match c {
        'R' => Color32::from_rgb(0xe0, 0x50, 0x50),
        'G' => Color32::from_rgb(0x50, 0xd0, 0x50),
        'B' => Color32::from_rgb(0x70, 0x90, 0xf0),
        _ => Color32::from_rgb(0xe0, 0xe0, 0xe0),
    }
}

/// PoB colour-coded text as an egui layout job.
fn colored_job(text: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (color, run) in trial_common::parse_color_codes(text) {
        job.append(
            &run,
            0.0,
            egui::TextFormat {
                color: rgb(color),
                font_id: egui::FontId::proportional(14.0),
                ..Default::default()
            },
        );
    }
    job
}
