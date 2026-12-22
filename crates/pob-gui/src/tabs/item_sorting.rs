//! "Sort by" in the item browser: orders the listed items by what they do for a stat of the
//! build (`pob_calc::item_sort`).
//!
//! Calculating every unique can take a second or more, so on native targets another thread does it
//! and the list shows how far it is. In the browser, which has no threads, each frame
//! calculates a few items. Finished values are kept, so another filter or search only needs
//! the items that weren't listed before.

use std::collections::HashMap;
// `Arc` is a shared pointer: the worker thread and the tab use the same list, not a copy.
use std::sync::Arc;

use eframe::egui;
use pob_build::model::LoadContext;
use pob_calc::item_sort::{Progress, item_power, power_order};
use pob_calc::power::{PowerStat, power_stats};
use pob_items::ParsedItem;
use pob_items::db::ItemDb;

/// Items by place in the list, with their power.
type Powers = Vec<(usize, Option<f64>)>;

/// The stats to sort by: node power's, without "Offence/Defence".
fn stats() -> impl Iterator<Item = &'static PowerStat> {
    power_stats().iter().filter(|s| s.stat.is_some())
}

/// PoB's choices for the drop-down.
pub fn labels() -> Vec<String> {
    std::iter::once("Name")
        .chain(stats().map(|s| s.label))
        .map(|l| format!("Sort by {l}"))
        .collect()
}

#[derive(Default)]
pub struct ItemSorting {
    /// The choice in [`labels`]; 0 is by name.
    pub choice: usize,
    /// The choice and the build (its XML) that `powers` is for.
    key: (usize, String),
    powers: HashMap<usize, Option<f64>>,
    #[cfg(not(target_arch = "wasm32"))]
    job: Option<Job>,
}

/// Items being calculated on another thread.
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    items: Vec<usize>,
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

/// Calculates the items at these places of the list. If the calculation fails they have no
/// power, so they aren't tried again on every frame.
fn calculate(
    ctx: &LoadContext<'_>,
    list: &ItemDb,
    xml: &str,
    choice: usize,
    places: &[usize],
    progress: &Progress,
) -> Powers {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let build = pob_build::model::load_build(xml, ctx).ok()?;
        let stat = stats().nth(choice.checked_sub(1)?)?;
        let items: Vec<&ParsedItem> = places.iter().map(|i| &list.items[*i]).collect();
        Some(item_power(&build, ctx, &items, stat, progress))
    }));
    let powers = result.ok().flatten().unwrap_or_else(|| vec![None; places.len()]);
    places.iter().copied().zip(powers).collect()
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
        if self.choice == 0 {
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.job = None;
            }
            return Ok(found.to_vec());
        }
        if self.key.0 != self.choice || self.key.1 != xml {
            self.key = (self.choice, xml.to_string());
            self.powers.clear();
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.job = None;
            }
        }
        let missing = |powers: &HashMap<usize, Option<f64>>| -> Vec<usize> {
            found.iter().copied().filter(|i| !powers.contains_key(i)).collect()
        };
        let mut left = missing(&self.powers);
        if !left.is_empty() {
            self.work(&left, list, ctx, egui_ctx);
            left = missing(&self.powers);
        }
        if !left.is_empty() {
            let done = found.len() - left.len() + self.job_done();
            return Err((done * 100 / found.len()).min(99));
        }
        let mut order = found.to_vec();
        // Stable, so items with the same power stay sorted by name.
        order.sort_by(|a, b| power_order(self.powers[a], self.powers[b]));
        Ok(order)
    }

    /// How many items the running job has done.
    fn job_done(&self) -> usize {
        #[cfg(not(target_arch = "wasm32"))]
        return self.job.as_ref().map_or(0, |j| j.progress.done());
        #[cfg(target_arch = "wasm32")]
        0
    }

    /// Calculates a few of the items that are left.
    #[cfg(target_arch = "wasm32")]
    fn work(
        &mut self,
        left: &[usize],
        list: &Arc<ItemDb>,
        ctx: &'static LoadContext<'static>,
        egui_ctx: &egui::Context,
    ) {
        let batch = &left[..left.len().min(40)];
        let (choice, xml) = &self.key;
        let powers = calculate(ctx, list, xml, *choice, batch, &Progress::default());
        self.powers.extend(powers);
        egui_ctx.request_repaint();
    }

    /// Takes the running job's result if it's ready, or starts a job for the items left.
    #[cfg(not(target_arch = "wasm32"))]
    fn work(
        &mut self,
        left: &[usize],
        list: &Arc<ItemDb>,
        ctx: &'static LoadContext<'static>,
        egui_ctx: &egui::Context,
    ) {
        use std::sync::mpsc::{TryRecvError, channel};
        egui_ctx.request_repaint_after(std::time::Duration::from_millis(100));
        if let Some(job) = &self.job {
            match job.result.try_recv() {
                Ok(powers) => self.powers.extend(powers),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.powers.extend(job.items.iter().map(|i| (*i, None)));
                }
            }
            self.job = None;
            return;
        }
        let (tx, result) = channel();
        let progress = Arc::new(Progress::default());
        let (list, (choice, xml)) = (Arc::clone(list), self.key.clone());
        let (items, shared) = (left.to_vec(), Arc::clone(&progress));
        self.job = Some(Job { items: items.clone(), progress, result });
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let powers = calculate(ctx, &list, &xml, choice, &items, &shared);
            if std::env::var_os("POB_GUI_SCREENSHOT").is_some() {
                println!("{} items sorted in {} ms", items.len(), started.elapsed().as_millis());
            }
            let _ = tx.send(powers);
        });
    }
}
