//! Where a mod came from (upstream `mod.source`, a string like `"Tree:47175"` or
//! `"Item:3:Kaom's Heart"`).

use pob_types::{ItemId, NodeId};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ModSource {
    /// No source set.
    #[default]
    Unset,
    /// `"Tree:<node id>"`.
    Tree(NodeId),
    /// `"Item:<item id>:<item name>"`.
    Item { id: ItemId, name: String },
    /// `"Skill:<granted effect id>"`.
    Skill(String),
    /// Anything else, kept verbatim (`"Base"`, `"Config"`, `"Kitava's Thirst"`, ...).
    Other(String),
}

impl ModSource {
    /// Parses upstream's source string.
    pub fn parse(s: &str) -> ModSource {
        let (kind, rest) = s.split_once(':').unwrap_or((s, ""));
        match kind {
            "Tree" => rest.parse().map(|id| ModSource::Tree(NodeId(id))).ok(),
            "Item" => rest.split_once(':').and_then(|(id, name)| {
                Some(ModSource::Item { id: ItemId(id.parse().ok()?), name: name.to_string() })
            }),
            "Skill" if !rest.is_empty() => Some(ModSource::Skill(rest.to_string())),
            _ => None,
        }
        .unwrap_or_else(|| ModSource::Other(s.to_string()))
    }

    /// The part before the first `:`, which upstream's source filters compare
    /// (`mod.source:match("[^:]+")`, e.g. `"Tree"`).
    pub fn kind(&self) -> &str {
        match self {
            ModSource::Unset => "",
            ModSource::Tree(_) => "Tree",
            ModSource::Item { .. } => "Item",
            ModSource::Skill(_) => "Skill",
            ModSource::Other(s) => s.split(':').next().unwrap_or(s),
        }
    }
}

impl std::fmt::Display for ModSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModSource::Unset => Ok(()),
            ModSource::Tree(id) => write!(f, "Tree:{}", id.0),
            ModSource::Item { id, name } => write!(f, "Item:{}:{name}", id.0),
            ModSource::Skill(id) => write!(f, "Skill:{id}"),
            ModSource::Other(s) => f.write_str(s),
        }
    }
}
