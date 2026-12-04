//! Traits for what `EvalMod` and `GetStat` need from the calculation.
//!
//! An *actor* is the player, a minion or the enemy. [`Actor`] gives access to an actor's mods,
//! its links to other actors, its computed outputs and its items ([`ItemView`]). [`GemLookup`]
//! answers questions about skill gems. The calc engine implements these traits; tests use
//! small mocks. Using traits keeps this crate independent of the calc engine.
//!
//! PoB reads gem data from its global `data` table. The calc engine does the same by
//! installing one process-wide [`GemLookup`] ([`install_gem_lookup`]); a query with no lookup
//! of its own falls back to it.

use std::sync::OnceLock;

use pob_types::{StatKey, Var};

use crate::{ActorRef, GemInfo, ModCfg, ModQuery};

/// An item, as `ItemCondition` tags see it.
///
/// `Send + Sync` means items can be shared across threads; the calc runs in parallel.
pub trait ItemView: std::fmt::Debug + Send + Sync {
    fn name(&self) -> &str;
    /// `"NORMAL"`, `"MAGIC"`, `"RARE"`, `"UNIQUE"`, `"RELIC"`.
    fn rarity(&self) -> &str;
    /// Base item type, e.g. `"Jewel"`, `"Graft"`, `"Ring"`.
    fn item_type(&self) -> &str;
    fn corrupted(&self) -> bool;
    fn shaper(&self) -> bool;
    fn elder(&self) -> bool;
    /// True if one of the item's mod lines contains `substring` (both lower case), like PoB's
    /// `Item:FindModifierSubstring`.
    fn find_modifier_substring(&self, substring: &str, slot: &str) -> bool;
}

/// An actor (player, minion or enemy) as seen by `EvalMod` and `GetStat`.
///
/// Methods that return `&dyn Actor` or `&dyn ItemView` hand back a *trait object*: a reference
/// to some type that implements the trait, chosen at runtime.
pub trait Actor {
    /// A query over the actor's mod stores (its `ModDb` and the parents it chains to), with
    /// this actor attached.
    fn mod_query(&self) -> ModQuery<'_>;
    /// The raw link to another actor: `player`, `minion`, `enemy` or `parent`.
    /// See [`get_actor`] for the lookup with fallbacks.
    fn link(&self, which: ActorRef) -> Option<&dyn Actor>;
    /// The actor's computed value for `stat`, if any.
    fn output(&self, stat: StatKey) -> Option<f64>;

    /// `GetStat`'s special cases (`ManaReservedPercent`, `LifeReservedPercent`,
    /// `ManaUnreserved`), which read the actor's active skills. `None` means "use `output`".
    /// The default method bodies here return "nothing", so mocks only override what they need.
    fn special_stat(&self, _stat: StatKey, _cfg: Option<&ModCfg>) -> Option<f64> {
        None
    }
    /// For a weapon with `countsAsAll1H` (Varunastra): its `Added<var>` entry, if any.
    fn all_one_hand_added(&self, _var: Var) -> Option<bool> {
        None
    }
    /// Whether the actor has equipped items at all.
    fn has_item_list(&self) -> bool {
        false
    }
    /// The item in a slot, e.g. `"Ring 1"`.
    fn item(&self, _slot: &str) -> Option<&dyn ItemView> {
        None
    }
    /// Every equipped item with its slot (for tags with `allSlots`).
    fn items(&self) -> Vec<(String, &dyn ItemView)> {
        Vec::new()
    }
    /// The minion's monster tags, for minion actors.
    fn monster_tags(&self) -> Option<&[String]> {
        None
    }
}

/// Finds the actor that `which` refers to, starting from `actor`.
///
/// Like PoB's `getActor`, a missing `Player` link falls back to the parent's player, then the
/// enemy's player. Other kinds use the direct link.
pub fn get_actor(actor: &dyn Actor, which: ActorRef) -> Option<&dyn Actor> {
    match which {
        ActorRef::Player => actor
            .link(ActorRef::Player)
            .or_else(|| actor.link(ActorRef::Parent).and_then(|p| p.link(ActorRef::Player)))
            .or_else(|| actor.link(ActorRef::Enemy).and_then(|e| e.link(ActorRef::Player))),
        other => actor.link(other),
    }
}

/// Skill gem lookups that `EvalMod` needs (PoB's `calcLib.gemIsType` and
/// `calcLib.getGameIdFromGemName`).
pub trait GemLookup {
    /// The game id for a gem name. With `drop_vaal`, a Vaal gem maps to its non-Vaal id.
    fn game_id_for_name(&self, name: &str, drop_vaal: bool) -> Option<String>;

    /// True if `gem` is of type `ty` (see [`gem_is_type`](crate::gem_is_type)). With
    /// `include_transfigured`, a transfigured gem also matches its base gem's name.
    fn gem_is_type(&self, gem: &GemInfo, ty: &str, include_transfigured: bool) -> bool {
        crate::gem_is_type(gem, ty)
            || (include_transfigured && {
                let a = self.game_id_for_name(&gem.name, true);
                a.is_some() && a == self.game_id_for_name(ty, true)
            })
    }
}

/// The process-wide gem lookups. `OnceLock` is a cell that can be set once and then read from
/// any thread; `Send + Sync` is what such a shared value has to be.
static GEM_LOOKUP: OnceLock<Box<dyn GemLookup + Send + Sync>> = OnceLock::new();

/// Installs the process-wide gem lookups that queries without their own fall back to. The
/// first call wins (the game data doesn't change while the program runs).
pub fn install_gem_lookup(lookup: impl FnOnce() -> Box<dyn GemLookup + Send + Sync>) {
    // `get_or_init` only runs the closure on the first call, so later calls cost nothing.
    GEM_LOOKUP.get_or_init(lookup);
}

/// The installed gem lookups, if any.
pub(crate) fn global_gem_lookup() -> Option<&'static dyn GemLookup> {
    // `&**b` turns `&Box<dyn GemLookup + Send + Sync>` into `&dyn GemLookup`.
    GEM_LOOKUP.get().map(|b| &**b as &dyn GemLookup)
}
