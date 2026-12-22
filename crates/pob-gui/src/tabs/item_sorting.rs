//! "Sort by" a stat: orders the items of the item browser, or the choices of a popup, by what they
//! do for a stat of the build (`pob_calc::item_sort` and `pob_calc::item_choice`).
//!
//! Calculating every unique can take a second or more, so on native targets another thread does it
//! and the list shows how far it is ([`Worker`]). In the browser, which has no threads, each frame
//! calculates a few. Finished values are kept, so another filter or search only needs the items
//! that weren't listed before.

use std::collections::HashMap;
// `Arc` is a shared pointer: the worker thread and the tab use the same list, not a copy.
use std::sync::Arc;

use eframe::egui;
use pob_build::model::LoadContext;
use pob_calc::item_choice::choice_powers;
use pob_calc::item_sort::{Progress, item_power, power_order};
use pob_calc::power::{PowerStat, power_stats};
use pob_items::ParsedItem;
use pob_items::choice::Choice;
use pob_items::db::ItemDb;

use super::item_choices::ChoiceInput;
use crate::ui::widgets as w;

/// Items by place in the list, with their power.
type Powers = Vec<(usize, Option<f64>)>;

/// The stats to sort by: node power's, without "Offence/Defence".
fn stats() -> impl Iterator<Item = &'static PowerStat> {
    power_stats().iter().filter(|s| s.stat.is_some())
}

/// PoB's choices for the browser's drop-down.
pub fn labels() -> Vec<String> {
    std::iter::once("Name")
        .chain(stats().map(|s| s.label))
        .map(|l| format!("Sort by {l}"))
        .collect()
}

/// Works out the values of the rows (places in a list) it's given. `Arc<dyn Fn>` is a function that
/// is chosen while the program runs and that threads can share.
type Work = Arc<dyn Fn(&[usize], &Progress) -> Vec<Option<f64>> + Send + Sync>;

/// The values of a list's rows, calculated in the background.
#[derive(Default)]
struct Worker {
    powers: HashMap<usize, Option<f64>>,
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<Job>,
}

/// Rows being calculated on another thread.
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    rows: Vec<usize>,
    progress: Arc<Progress>,
    result: std::sync::mpsc::Receiver<Powers>,
}

/// Stops the calculation when its result isn't wanted any more.
#[cfg(not(target_arch = "wasm32"))]
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// Calculates rows. If the calculation fails they have no value, so they aren't tried again on
/// every frame.
fn calculate(work: &Work, rows: &[usize], progress: &Progress) -> Powers {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(rows, progress)));
    let powers = result.unwrap_or_else(|_| vec![None; rows.len()]);
    rows.iter().copied().zip(powers).collect()
}

impl Worker {
    /// Forgets the values and stops the job.
    fn clear(&mut self) {
        *self = Self::default();
    }

    /// The rows, most first. While they are being calculated it gives how much is done instead, in
    /// percent. Rows with the same value stay in the order they are given in.
    fn order(
        &mut self,
        rows: &[usize],
        egui_ctx: &egui::Context,
        work: impl FnOnce() -> Work,
    ) -> Result<Vec<usize>, usize> {
        let missing = |powers: &HashMap<usize, Option<f64>>| -> Vec<usize> {
            rows.iter().copied().filter(|i| !powers.contains_key(i)).collect()
        };
        let mut left = missing(&self.powers);
        if !left.is_empty() {
            self.advance(&left, egui_ctx, work);
            left = missing(&self.powers);
        }
        if !left.is_empty() {
            let done = rows.len() - left.len() + self.job_done();
            return Err((done * 100 / rows.len()).min(99));
        }
        let mut order = rows.to_vec();
        order.sort_by(|a, b| power_order(self.powers[a], self.powers[b]));
        Ok(order)
    }

    /// How many rows the running job has done.
    fn job_done(&self) -> usize {
        #[cfg(not(target_arch = "wasm32"))]
        return self.job.as_ref().map_or(0, |j| j.progress.done());
        #[cfg(target_arch = "wasm32")]
        0
    }

    /// Calculates a few of the rows that are left.
    #[cfg(target_arch = "wasm32")]
    fn advance(&mut self, left: &[usize], egui_ctx: &egui::Context, work: impl FnOnce() -> Work) {
        let batch = &left[..left.len().min(40)];
        self.powers.extend(calculate(&work(), batch, &Progress::default()));
        egui_ctx.request_repaint();
    }

    /// Takes the running job's result if it's ready, or starts a job for the rows left.
    #[cfg(not(target_arch = "wasm32"))]
    fn advance(&mut self, left: &[usize], egui_ctx: &egui::Context, work: impl FnOnce() -> Work) {
        use std::sync::mpsc::{TryRecvError, channel};
        egui_ctx.request_repaint_after(std::time::Duration::from_millis(100));
        if let Some(job) = &self.job {
            match job.result.try_recv() {
                Ok(powers) => self.powers.extend(powers),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.powers.extend(job.rows.iter().map(|i| (*i, None)));
                }
            }
            self.job = None;
            return;
        }
        let (tx, result) = channel();
        let progress = Arc::new(Progress::default());
        let (work, rows, shared) = (work(), left.to_vec(), Arc::clone(&progress));
        self.job = Some(Job { rows: rows.clone(), progress, result });
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let powers = calculate(&work, &rows, &shared);
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("{} rows sorted in {} ms", rows.len(), started.elapsed().as_millis());
            }
            let _ = tx.send(powers);
        });
    }
}

/// The item browser's sorting.
#[derive(Default)]
pub struct ItemSorting {
    /// The choice in [`labels`]; 0 is by name.
    pub choice: usize,
    /// The choice and the build (its XML) that `worker`'s values are for.
    key: (usize, String),
    worker: Worker,
}

impl ItemSorting {
    /// The listed items (`found`, places in the list, by name) in the chosen order. While they
    /// are being calculated it gives how much is done instead, in percent.
    pub fn order(
        &mut self,
        found: &[usize],
        list: &Arc<ItemDb>,
        ctx: &'static LoadContext<'static>,
        xml: &str,
        egui_ctx: &egui::Context,
    ) -> Result<Vec<usize>, usize> {
        if self.key.0 != self.choice || self.key.1 != xml {
            self.key = (self.choice, xml.to_string());
            self.worker.clear();
        }
        let Some(stat) = self.choice.checked_sub(1).and_then(|n| stats().nth(n)) else {
            return Ok(found.to_vec());
        };
        self.worker.order(found, egui_ctx, || {
            let (list, xml) = (Arc::clone(list), xml.to_string());
            Arc::new(move |places, progress| {
                let Ok(build) = pob_build::model::load_build(&xml, ctx) else {
                    return vec![None; places.len()];
                };
                let items: Vec<&ParsedItem> = places.iter().map(|i| &list.items[*i]).collect();
                item_power(&build, ctx, &items, stat, progress)
            })
        })
    }
}

/// What a popup's sorted list depends on.
#[derive(PartialEq)]
struct ChoiceKey {
    stat: usize,
    xml: String,
    item: String,
    choices: Vec<Choice>,
}

/// The "Sort by" box of a popup that changes the shown item, or of its affix lists.
#[derive(Default)]
pub struct ChoiceSorting {
    /// 0 is the usual order, then the stats.
    stat: usize,
    key: Option<ChoiceKey>,
    worker: Worker,
    /// How much is calculated, in percent, until all is.
    progress: Option<usize>,
}

impl ChoiceSorting {
    /// Draws the box. Returns whether another stat was chosen.
    pub fn ui(&mut self, ui: &mut egui::Ui, rect: egui::Rect, id: &str) -> bool {
        let labels: Vec<&str> =
            std::iter::once("Default").chain(stats().map(|s| s.label)).collect();
        let mut text = labels[self.stat].to_string();
        if let Some(percent) = self.progress {
            text.push_str(&format!(" ({percent}%)"));
        }
        let picked = w::dropdown_with(ui, rect, id, &text, true, |ui| {
            let mut picked = None;
            for (i, label) in labels.iter().enumerate() {
                if ui.selectable_label(i == self.stat, *label).clicked() {
                    picked = Some(i);
                }
            }
            picked
        });
        let picked = picked.flatten();
        self.stat = picked.unwrap_or(self.stat);
        picked.is_some()
    }

    /// The places of the choices for `item` in the chosen order: the usual one until the values
    /// are known.
    pub fn order(
        &mut self,
        egui_ctx: &egui::Context,
        input: &ChoiceInput<'_>,
        item: &ParsedItem,
        choices: Vec<Choice>,
    ) -> Vec<usize> {
        let rows: Vec<usize> = (0..choices.len()).collect();
        self.progress = None;
        let stat = self.stat.checked_sub(1).and_then(|n| stats().nth(n));
        let (Some(stat), Some(xml)) = (stat, input.xml) else { return rows };
        let same = self.key.as_ref().is_some_and(|k| k.stat == self.stat && k.xml == xml);
        let raw = item.build_raw();
        if !same || !self.key.as_ref().is_some_and(|k| k.item == raw && k.choices == choices) {
            let xml = xml.to_string();
            self.key =
                Some(ChoiceKey { stat: self.stat, xml, item: raw, choices: choices.clone() });
            self.worker.clear();
        }
        let ctx = input.ctx;
        let order = self.worker.order(&rows, egui_ctx, || {
            let (xml, mut item) = (xml.to_string(), item.clone());
            item.id = input.id;
            Arc::new(move |places, progress| {
                let Ok(build) = pob_build::model::load_build(&xml, ctx) else {
                    return vec![None; places.len()];
                };
                let choices: Vec<&Choice> = places.iter().map(|i| &choices[*i]).collect();
                choice_powers(&build, ctx, &item, &choices, stat, progress)
            })
        });
        order.unwrap_or_else(|percent| {
            self.progress = Some(percent);
            rows
        })
    }

    /// A choice's value next to the highest one, from 0 to 1. `None` in the usual order.
    pub fn share(&self, place: usize) -> Option<f64> {
        let value = |p: &Option<f64>| p.filter(|p| *p > 0.0).unwrap_or(0.0);
        if self.stat == 0 || self.progress.is_some() {
            return None;
        }
        let power = value(self.worker.powers.get(&place)?);
        let finite = self.worker.powers.values().map(value).filter(|p| p.is_finite());
        let max = finite.fold(0.0, f64::max);
        Some(if max > 0.0 { (power / max).min(1.0) } else { 0.0 })
    }
}
