//! Lookups into upstream's `data.highPrecisionMods` (generated table).

use std::collections::HashMap;
use std::sync::OnceLock;

use pob_types::{ModName, ModType};

pub use crate::generated::precision::DEFAULT_HIGH_PRECISION;
use crate::generated::precision::HIGH_PRECISION_MODS;

/// Decimal digits upstream keeps for this mod name and type (`data.highPrecisionMods`).
pub fn high_precision(name: ModName, ty: ModType) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(ModName, ModType), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            HIGH_PRECISION_MODS.iter().map(|(n, t, d)| ((ModName::new(n), *t), *d)).collect()
        })
        .get(&(name, ty))
        .copied()
}

/// Upstream `round(val, dec)` (`Modules/Common.lua`): `floor(val * 10^dec + 0.5) / 10^dec`.
pub fn round(val: f64, dec: u32) -> f64 {
    let p = 10f64.powi(dec as i32);
    (val * p + 0.5).floor() / p
}
