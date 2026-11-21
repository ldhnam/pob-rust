//! Ids shared across crates.

/// One of the actors a calculation tracks (upstream `env.player`, `env.minion`, `env.enemy`,
/// and tag `actor = "enemy"` / `"parent"` / `"player"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ActorId {
    Player,
    Minion,
    Enemy,
}

impl ActorId {
    /// Parses an upstream actor name as written in tags (`"player"`, `"minion"`, `"enemy"`).
    /// `"parent"` is relative to the current actor and is resolved by the calc, not here.
    pub fn from_name(s: &str) -> Option<ActorId> {
        match s {
            "player" => Some(ActorId::Player),
            "minion" => Some(ActorId::Minion),
            "enemy" => Some(ActorId::Enemy),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ActorId::Player => "player",
            ActorId::Minion => "minion",
            ActorId::Enemy => "enemy",
        }
    }
}

/// A passive tree node id (`nodes` keys in the tree data, e.g. `47175`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

/// An item id within a build (`<Item id="3">`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ItemId(pub u32);
