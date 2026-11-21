//! `EvalMod` (upstream `ModStoreClass:EvalMod`): applies a mod's tags. Implemented in T2.5;
//! until then tagged mods evaluate to their plain value.

use crate::query::{GlobalLimits, ModQuery};
use crate::{Mod, ModCfg, ModValue};

impl ModQuery<'_> {
    /// Evaluates a tagged mod: `None` when a tag condition fails, else the (scaled) value.
    pub fn eval_mod(
        &self,
        m: &Mod,
        _cfg: Option<&ModCfg>,
        _global_limits: Option<&mut GlobalLimits>,
    ) -> Option<ModValue> {
        Some(m.value.clone())
    }
}
