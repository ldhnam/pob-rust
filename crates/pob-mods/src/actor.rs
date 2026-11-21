//! What `EvalMod` and `GetStat` need from the calculation environment: actors (upstream
//! `modDB.actor` and its `player`/`minion`/`enemy`/`parent` links), their outputs and items, and
//! gem data lookups. The calc engine implements these; tests use small mocks.

use pob_types::{StatKey, Var};

use crate::{ActorRef, GemInfo, ModCfg, ModQuery};

/// An item as `ItemCondition` tags see it (upstream `Item`).
pub trait ItemView: std::fmt::Debug + Send + Sync {
    fn name(&self) -> &str;
    /// `"NORMAL"`, `"MAGIC"`, `"RARE"`, `"UNIQUE"`, `"RELIC"`.
    fn rarity(&self) -> &str;
    /// Base item type, e.g. `"Jewel"`, `"Graft"`, `"Ring"`.
    fn item_type(&self) -> &str;
    fn corrupted(&self) -> bool;
    fn shaper(&self) -> bool;
    fn elder(&self) -> bool;
    /// Upstream `Item:FindModifierSubstring(substring, slotName)` (both lower case).
    fn find_modifier_substring(&self, substring: &str, slot: &str) -> bool;
}

/// An actor (upstream `actor` table) as seen by `EvalMod`/`GetStat`.
pub trait Actor {
    /// The actor's mod store chain (`actor.modDB` and its parents), with this actor attached.
    fn mod_query(&self) -> ModQuery<'_>;
    /// The raw `actor[name]` link: `player`, `minion`, `enemy` or `parent`.
    fn link(&self, which: ActorRef) -> Option<&dyn Actor>;
    /// `actor.output[stat]`.
    fn output(&self, stat: StatKey) -> Option<f64>;

    /// `GetStat`'s special cases (`ManaReservedPercent`, `LifeReservedPercent`,
    /// `ManaUnreserved`), which read the actor's active skills. `None` falls back to the output.
    fn special_stat(&self, _stat: StatKey, _cfg: Option<&ModCfg>) -> Option<f64> {
        None
    }
    /// For a weapon with `countsAsAll1H` (Varunastra): its `Added<var>` entry, if any.
    fn all_one_hand_added(&self, _var: Var) -> Option<bool> {
        None
    }
    /// Whether the actor has an item list (`actor.itemList`).
    fn has_item_list(&self) -> bool {
        false
    }
    /// The item in a slot (`actor.itemList[slot]`).
    fn item(&self, _slot: &str) -> Option<&dyn ItemView> {
        None
    }
    /// Every equipped item with its slot (`actor.itemList`, for `allSlots`).
    fn items(&self) -> Vec<(String, &dyn ItemView)> {
        Vec::new()
    }
    /// The minion's monster tags (`actor.minionData.monsterTags`), for minion actors.
    fn monster_tags(&self) -> Option<&[String]> {
        None
    }
}

/// Upstream `getActor(self, actorType)`: `"player"` falls back to the parent's or enemy's player.
pub fn get_actor(actor: &dyn Actor, which: ActorRef) -> Option<&dyn Actor> {
    match which {
        ActorRef::Player => actor
            .link(ActorRef::Player)
            .or_else(|| actor.link(ActorRef::Parent).and_then(|p| p.link(ActorRef::Player)))
            .or_else(|| actor.link(ActorRef::Enemy).and_then(|e| e.link(ActorRef::Player))),
        other => actor.link(other),
    }
}

/// Gem data lookups `EvalMod` needs (upstream `calcLib.gemIsType` and
/// `calcLib.getGameIdFromGemName`).
pub trait GemLookup {
    /// `calcLib.getGameIdFromGemName(name, dropVaal)`.
    fn game_id_for_name(&self, name: &str, drop_vaal: bool) -> Option<String>;

    /// `calcLib.gemIsType(gem, type, includeTransfigured)`.
    fn gem_is_type(&self, gem: &GemInfo, ty: &str, include_transfigured: bool) -> bool {
        crate::gem_is_type(gem, ty)
            || (include_transfigured && {
                let a = self.game_id_for_name(&gem.name, true);
                a.is_some() && a == self.game_id_for_name(ty, true)
            })
    }
}
