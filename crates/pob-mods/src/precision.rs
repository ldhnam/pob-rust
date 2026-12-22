//! How many decimal places to keep for a mod's value, and the matching rounding.
//!
//! Path of Building rounds most mod values to whole numbers but keeps decimals for some
//! (its `data.highPrecisionMods` table, generated into this crate). [`high_precision`] looks
//! a mod up in that table and [`round`] rounds the same way PoB does.

use std::sync::OnceLock;

// Quicker than the standard hash; the keys are small numbers (interned names).
use pob_types::{ModName, ModType};
use rustc_hash::FxHashMap as HashMap;

pub use crate::generated::precision::DEFAULT_HIGH_PRECISION;
use crate::generated::precision::HIGH_PRECISION_MODS;

/// Decimal digits PoB keeps for this mod name and type, or `None` if it isn't listed.
pub fn high_precision(name: ModName, ty: ModType) -> Option<u32> {
    // `OnceLock` builds the lookup map on the first call and reuses it after that.
    static TABLE: OnceLock<HashMap<(ModName, ModType), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            HIGH_PRECISION_MODS.iter().map(|(n, t, d)| ((ModName::new(n), *t), *d)).collect()
        })
        .get(&(name, ty))
        .copied()
}

/// Rounds `val` to `dec` decimals with halves going up, like PoB's `round`:
/// `floor(val * 10^dec + 0.5) / 10^dec`.
pub fn round(val: f64, dec: u32) -> f64 {
    let p = 10f64.powi(dec as i32);
    (val * p + 0.5).floor() / p
}
