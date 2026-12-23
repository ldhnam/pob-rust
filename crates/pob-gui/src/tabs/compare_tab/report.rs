//! The "Compare Power Report" below the stats of the Compare tab's Summary page: what each passive,
//! item, gem and option of the other build would do for a stat of yours
//! (`pob_calc::build_compare::power_report`).
//!
//! It takes thousands of calculations, so on native targets another thread works it out and the
//! list shows how far it is. In the browser, which has no threads, the page stands still meanwhile.

use eframe::egui::{self, Pos2, Rect, vec2};
use pob_build::model::{LoadContext, load_build};
use pob_calc::build_compare::{
    Categories, PowerRow, SortBy, power_report, prepare, sort_power_rows,
};
use pob_calc::item_sort::Progress;
use pob_calc::power::{PowerStat, power_stats};
use pob_calc::sidebar::NumberFormat;
use pob_items::side_by_side::card;

use super::pages::card_tooltip;
use crate::ui::{style, widgets as w};

/// PoB's list is 740 × 250; its columns take these shares of the width.
const LIST: egui::Vec2 = vec2(740.0, 250.0);
const COLUMNS: [(&str, f32); 5] =
    [("Category", 0.10), ("Name", 0.44), ("", 0.22), ("Points", 0.06), ("Per Point", 0.14)];

/// Gives a passive's tooltip by its node id.
type Tooltip<'a> = &'a dyn Fn(u32) -> Option<String>;

/// What a report is made from: both build files, the chosen stat and the ticked boxes.
#[derive(Clone, PartialEq)]
struct Key {
    files: (String, String),
    choice: usize,
    look_at: Categories,
}

/// A report being worked out on another thread.
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    progress: std::sync::Arc<Progress>,
    result: std::sync::mpsc::Receiver<Option<Vec<PowerRow>>>,
}

/// Stops the calculation when its result isn't wanted any more.
#[cfg(not(target_arch = "wasm32"))]
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// The report and its controls.
#[derive(Default)]
pub struct PowerReport {
    /// The game data, once a report was asked for.
    ctx: Option<&'static LoadContext<'static>>,
    /// The chosen stat; 0 is none.
    choice: usize,
    look_at: Categories,
    sort: SortBy,
    /// What `rows` or the running job is for.
    key: Option<Key>,
    /// `None` until it's done.
    rows: Option<Vec<PowerRow>>,
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<Job>,
}

/// The stats to choose from: node power's, without "Offence/Defence".
fn stats() -> impl Iterator<Item = &'static PowerStat> {
    power_stats().iter().filter(|s| s.stat.is_some())
}

/// Works the report out. A failure gives an empty one.
fn work_out(ctx: &LoadContext<'_>, key: &Key, progress: &Progress) -> Option<Vec<PowerRow>> {
    let stat = stats().nth(key.choice.checked_sub(1)?)?;
    // A bug in the engine shouldn't take the whole app down.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let open = load_build(&key.files.0, ctx).ok()?;
        let mut other = load_build(&key.files.1, ctx).ok()?;
        prepare(&mut other);
        power_report(&open, &other, ctx, stat, key.look_at, &NumberFormat::default(), progress)
    }));
    result.ok().flatten()
}

impl PowerReport {
    /// Chooses the stat with this label (a debug hook, see `debug.rs`).
    pub fn choose(&mut self, label: &str) {
        self.choice = stats().position(|s| s.label == label).map_or(0, |i| i + 1);
    }

    /// The chosen stat's name, as in the list's title.
    #[cfg(test)]
    pub fn stat(&self) -> Option<&'static str> {
        Some(stats().nth(self.choice.checked_sub(1)?)?.label)
    }

    /// The report for the chosen stat, once it's there.
    #[cfg(test)]
    pub fn rows(&self) -> Option<&[PowerRow]> {
        self.rows.as_deref()
    }

    /// Starts the report again when something it's made from changed, and takes a finished one.
    /// `files` are the open build and the other one.
    pub fn refresh(
        &mut self,
        ctx: &'static LoadContext<'static>,
        files: &(String, String),
        egui_ctx: &egui::Context,
    ) {
        self.ctx = Some(ctx);
        let current =
            |k: &Key| k.choice == self.choice && k.look_at == self.look_at && k.files == *files;
        if !self.key.as_ref().is_some_and(current) {
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.job = None;
            }
            self.rows = None;
            self.key = (self.choice > 0).then(|| Key {
                files: files.clone(),
                choice: self.choice,
                look_at: self.look_at,
            });
            // The next frame starts it: this one shows that it's coming.
            egui_ctx.request_repaint();
            return;
        }
        if self.rows.is_none()
            && let Some(key) = self.key.clone()
        {
            self.advance(ctx, key, egui_ctx);
        }
    }

    fn finish(&mut self, rows: Option<Vec<PowerRow>>) {
        let mut rows = rows.unwrap_or_default();
        self.sort = SortBy::Impact;
        sort_power_rows(&mut rows, self.sort);
        self.rows = Some(rows);
    }

    #[cfg(target_arch = "wasm32")]
    fn advance(&mut self, ctx: &'static LoadContext<'static>, key: Key, egui: &egui::Context) {
        self.finish(work_out(ctx, &key, &Progress::default()));
        egui.request_repaint();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn advance(&mut self, ctx: &'static LoadContext<'static>, key: Key, egui: &egui::Context) {
        use std::sync::mpsc::{TryRecvError, channel};
        egui.request_repaint_after(std::time::Duration::from_millis(60));
        if let Some(job) = &self.job {
            let rows = match job.result.try_recv() {
                Ok(rows) => rows,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
            };
            self.job = None;
            self.finish(rows);
            return;
        }
        let (tx, result) = channel();
        let progress = std::sync::Arc::new(Progress::default());
        self.job = Some(Job { progress: progress.clone(), result });
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let rows = work_out(ctx, &key, &progress);
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("compare power report in {} ms", started.elapsed().as_millis());
            }
            let _ = tx.send(rows);
        });
    }

    /// How much is done, in percent.
    fn percent(&self) -> usize {
        #[cfg(not(target_arch = "wasm32"))]
        return self.job.as_ref().map_or(0, |job| job.progress.percent().min(99));
        #[cfg(target_arch = "wasm32")]
        0
    }

    /// Draws the report with its top left at `o`. Returns its height. `tooltip` gives
    /// the text for a passive of the other build.
    pub fn ui(&mut self, ui: &mut egui::Ui, o: Pos2, tooltip: Tooltip<'_>) -> f32 {
        w::label(ui, o + vec2(10.0, 0.0), "^7Compare Power Report", 16.0);
        let y = 26.0;
        w::label(ui, o + vec2(10.0, y + 2.0), "^7Metric:", style::TEXT_SIZE);
        let labels: Vec<&str> =
            std::iter::once("-- Select Metric --").chain(stats().map(|s| s.label)).collect();
        let list = Rect::from_min_size(o + vec2(70.0, y), vec2(200.0, 20.0));
        let picked = w::dropdown(ui, list, "cmp_power_stat", &labels, Some(self.choice), true);
        self.choice = picked.unwrap_or(self.choice);

        let boxes = [
            ("Tree:", "Include passive tree nodes from the compared build", &mut self.look_at.tree),
            ("Items:", "Include items from the compared build", &mut self.look_at.items),
            ("Skill gems:", "Include skill gems from the compared build", {
                &mut self.look_at.skill_gems
            }),
            ("Support gems:", "Include support gems from the compared build", {
                &mut self.look_at.support_gems
            }),
            ("Config:", "Include config option differences from the compared build", {
                &mut self.look_at.config
            }),
        ];
        let mut x = 290.0;
        for (label, tip, on) in boxes {
            // The label is left of its box.
            x += w::coded_text_width(ui, label, style::TEXT_SIZE) + 8.0;
            let rect = Rect::from_min_size(o + vec2(x, y + 1.0), vec2(18.0, 18.0));
            w::checkbox(ui, rect, label, on, true).on_hover_text(tip);
            x += 18.0 + 12.0;
        }

        let rect = Rect::from_min_size(o + vec2(10.0, y + 28.0), LIST);
        self.list(ui, rect, tooltip);
        y + 28.0 + LIST.y
    }

    fn list(&mut self, ui: &mut egui::Ui, rect: Rect, tooltip: Tooltip<'_>) {
        let stat = self.choice.checked_sub(1).and_then(|n| stats().nth(n));
        let columns = COLUMNS.map(|(label, share)| w::Column {
            label: if label.is_empty() { stat.map_or("", |s| s.label) } else { label },
            width: LIST.x * share,
            sortable: label != "Name",
        });
        let rows = self.rows.as_deref().unwrap_or_default();
        let id = "compare_power";
        let drawn = w::column_list(ui, rect, id, &columns, rows.len(), 16.0, None, |i, column| {
            let row = &rows[i];
            match column {
                0 => format!("{}{}", row.color, row.category.label()),
                1 => row.name.clone(),
                2 => row.impact_text.clone(),
                3 => row.points.map(|n| format!("^7{n}")).unwrap_or_default(),
                _ => row.per_point_text.clone(),
            }
        });
        let status = match (&self.rows, stat) {
            (_, None) => "Select a metric above to generate the power report.".to_string(),
            (None, _) => format!("Calculating... {}%", self.percent()),
            (Some(rows), _) if rows.is_empty() => "No differences found.".to_string(),
            _ => String::new(),
        };
        w::label(ui, rect.min + vec2(6.0, 24.0), &format!("^7{status}"), style::TEXT_SIZE);
        if let Some(row) = drawn.list.hovered.map(|i| &rows[i]) {
            row_tooltip(drawn.list.response, row, tooltip, self.ctx);
        }
        if let Some(column) = drawn.sort {
            self.sort = match column {
                0 => SortBy::Category,
                3 => SortBy::Points,
                4 => SortBy::PerPoint,
                _ => SortBy::Impact,
            };
            if let Some(rows) = &mut self.rows {
                sort_power_rows(rows, self.sort);
            }
        }
    }
}

/// A passive's or an item's own tooltip.
fn row_tooltip(
    response: egui::Response,
    row: &PowerRow,
    tooltip: Tooltip<'_>,
    ctx: Option<&LoadContext<'_>>,
) {
    if let Some(text) = row.node.and_then(tooltip) {
        response.on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(420.0);
            ui.label(crate::text::job(&text, 14.0));
        });
    } else if let (Some(item), Some(ctx)) = (&row.item, ctx) {
        // Next to itself, so that no line is marked as different.
        let card = card(item, Some(item), &ctx.items);
        response.on_hover_ui_at_pointer(|ui| card_tooltip(ui, &card));
    }
}
