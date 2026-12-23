//! The item browser's "Sort by" a stat: a port of the calculation in Path of Building's (PoB's)
//! `ItemDBControl:ListBuilder`.
//!
//! Each item is calculated in every slot it fits, one at a time, in place of what is equipped
//! there; flasks and tinctures are switched on instead. The item's power is the best value of
//! the stat. An item that fits nowhere (a jewel when no socket is allocated) has none, and is
//! listed last.
//!
//! The calculations run in parallel on native targets (rayon), each worker with its own misc
//! calculator, and one after another in the browser.

use std::cmp::Ordering;
// Numbers and flags that threads can share without a lock.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use pob_build::model::{Build, LoadContext};
use pob_items::ParsedItem;

use crate::compare::Slots;
use crate::env::CalcOverride;
use crate::output::MiscCalculator;
use crate::power::{Outputs, PowerStat, stat_value};

/// How far [`item_power`] is, for another thread to watch, and that thread's way to stop it.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicUsize,
    /// How many there are, once that is known.
    total: AtomicUsize,
    cancelled: AtomicBool,
}

impl Progress {
    /// How many items are done.
    pub fn done(&self) -> usize {
        self.done.load(Relaxed)
    }

    /// Whole percents done of [`Self::expect`]'s number.
    pub fn percent(&self) -> usize {
        self.done() * 100 / self.total.load(Relaxed).max(1)
    }

    pub(crate) fn expect(&self, total: usize) {
        self.total.store(total, Relaxed);
    }

    /// Notes one more as done.
    pub(crate) fn step(&self) {
        self.done.fetch_add(1, Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }

    /// Skips the items that are left: their power comes back as `None`.
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }
}

/// Each item's power for the stat (PoB's `measuredPower`): the most the build's stat can be
/// with the item in one of its slots, or `None` when it fits nowhere.
pub fn item_power(
    build: &Build,
    ctx: &LoadContext<'_>,
    items: &[&ParsedItem],
    stat: &PowerStat,
    progress: &Progress,
) -> Vec<Option<f64>> {
    for_each_calculator(
        build,
        ctx,
        items,
        progress,
        |_| (),
        |calc, (), item| best_power(calc, item, stat),
    )
}

/// Runs `work` for each of `items`: in parallel on native targets, each worker with its own misc
/// calculator and what `prepare` makes with it. Items left when the user cancels give `None`.
pub(crate) fn for_each_calculator<T: Sync, P>(
    build: &Build,
    ctx: &LoadContext<'_>,
    items: &[T],
    progress: &Progress,
    prepare: impl Fn(&MiscCalculator<'_>) -> P + Sync + Send,
    work: impl Fn(&MiscCalculator<'_>, &P, &T) -> Option<f64> + Sync + Send,
) -> Vec<Option<f64>> {
    let start = || {
        let calc = MiscCalculator::new(build, ctx);
        let prepared = prepare(&calc);
        (calc, prepared)
    };
    let run = |(calc, prepared): &mut (MiscCalculator<'_>, P), item: &T| {
        if progress.is_cancelled() {
            return None;
        }
        let power = work(calc, prepared, item);
        progress.step();
        power
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        // `map_init` makes a calculator per piece of work rayon splits off, not per item.
        items.par_iter().map_init(start, run).collect()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let mut calc = start();
        items.iter().map(|item| run(&mut calc, item)).collect()
    }
}

/// The best value over the slots one item fits.
fn best_power(calc: &MiscCalculator<'_>, item: &ParsedItem, stat: &PowerStat) -> Option<f64> {
    let use_full_dps = stat.stat == Some("FullDPS");
    let slots = Slots::new(calc);
    let base = slots.base(item)?;
    let value = |ov: CalcOverride| stat_value(&Outputs::of(&calc.calc(ov, use_full_dps)), stat);
    if base.flask.is_some() || base.tincture.is_some() {
        // The same in every flask slot, so once is enough.
        let toggle_flask = Some(item.clone());
        return Some(value(CalcOverride { toggle_flask, ..CalcOverride::default() }));
    }
    let fitting = slots.shown().into_iter().filter(|s| slots.fits(item, &s.name));
    fitting
        .map(|slot| {
            let rep_slot = Some((slot.name, Some(item.clone())));
            value(CalcOverride { rep_slot, ..CalcOverride::default() })
        })
        .reduce(f64::max)
}

/// The order of two powers in the list: most first, items that fit nowhere last. PoB orders
/// the ones with the same power by name, which a stable sort of the list by name gives.
pub fn power_order(a: Option<f64>, b: Option<f64>) -> Ordering {
    let value = |p: Option<f64>| p.unwrap_or(f64::NEG_INFINITY);
    value(b).partial_cmp(&value(a)).unwrap_or(Ordering::Equal)
}
