//! Gems and socket groups: the skill setup of a build.
//!
//! A *socket group* is a set of linked gems in one item, such as an active skill gem plus the
//! support gems that modify it. [`SkillSet`] holds [`SocketGroup`]s, and each group holds
//! [`GemInstance`]s. The fields mirror the `<SkillSet>`, `<Skill>` and `<Gem>` elements of
//! Path of Building's build XML, and its skills tab.
//!
//! The `rules` module matches gems to game data and checks which supports apply to which
//! skills, like PoB's skills tab does.

pub mod rules;

pub use rules::{
    ActiveSkillView, GemNameIndex, ProcessedGem, SkillData, can_support, find_skill_gem,
    gem_stat_requirement, process_gem, type_expression_matches,
};

/// Item slots a socket group can be in, by PoB's slot names. The empty string means the group
/// isn't in an item.
pub const SLOTS: &[&str] = &[
    "",
    "Weapon 1",
    "Weapon 2",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Belt",
    "Weapon 1 Swap",
    "Weapon 2 Swap",
];

/// One gem in a socket group.
#[derive(Debug, Clone, PartialEq)]
pub struct GemInstance {
    /// Gem id (metadata path), e.g. `Metadata/Items/Gems/SkillGemFireball`.
    pub gem_id: String,
    /// Granted effect id, e.g. `Fireball`.
    pub skill_id: String,
    /// Display name as written in the build (`nameSpec`). Empty for skills granted by items or
    /// the passive tree (PoB saves them with `nameSpec=""`).
    pub name_spec: String,
    /// The granted skill's name from game data, used for display when `name_spec` is empty.
    /// Not saved.
    pub skill_name: String,
    pub level: u32,
    pub quality: u32,
    /// Quality type (`Default` for regular quality).
    pub quality_id: String,
    pub enabled: bool,
    /// Whether the gem's first/second granted effect is enabled (Vaal gems have two).
    pub enable_global1: bool,
    pub enable_global2: bool,
    /// Number of copies (e.g. for minion counts); PoB defaults to 1.
    pub count: u32,
}

impl GemInstance {
    /// Name to show: `name_spec`, else the granted skill's name, else the skill id.
    pub fn display_name(&self) -> &str {
        [self.name_spec.as_str(), self.skill_name.as_str(), self.skill_id.as_str()]
            .into_iter()
            .find(|n| !n.trim().is_empty())
            .unwrap_or("")
    }

    /// A gem with default settings (enabled, no quality, count 1). `name` sets both
    /// `name_spec` and `skill_name`.
    pub fn new(gem_id: &str, skill_id: &str, name: &str, level: u32) -> Self {
        Self {
            gem_id: gem_id.to_string(),
            skill_id: skill_id.to_string(),
            name_spec: name.to_string(),
            skill_name: name.to_string(),
            level,
            quality: 0,
            quality_id: "Default".into(),
            enabled: true,
            enable_global1: true,
            enable_global2: true,
            count: 1,
        }
    }
}

/// A socket group (PoB's `<Skill>` element).
#[derive(Debug, Clone, PartialEq)]
pub struct SocketGroup {
    pub label: String,
    /// One of [`SLOTS`].
    pub slot: String,
    pub enabled: bool,
    pub include_in_full_dps: bool,
    pub gems: Vec<GemInstance>,
    /// 1-based index of the main active skill within the group (PoB's `mainActiveSkill`).
    pub main_active_skill: usize,
}

/// Written by hand instead of derived, because a new group starts enabled with main active
/// skill 1, not `false` and 0.
impl Default for SocketGroup {
    fn default() -> Self {
        Self {
            label: String::new(),
            slot: String::new(),
            enabled: true,
            include_in_full_dps: false,
            gems: Vec::new(),
            main_active_skill: 1,
        }
    }
}

impl SocketGroup {
    /// Display name: the label, else the gem names joined with `" + "`, else `"<No gems>"`.
    pub fn display_name(&self) -> String {
        if !self.label.trim().is_empty() {
            return self.label.clone();
        }
        if self.gems.is_empty() {
            return "<No gems>".into();
        }
        self.gems.iter().map(GemInstance::display_name).collect::<Vec<_>>().join(" + ")
    }
}

/// A set of socket groups (PoB's `<SkillSet>` element).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SkillSet {
    pub id: u32,
    pub title: String,
    pub groups: Vec<SocketGroup>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names() {
        let mut g = SocketGroup::default();
        assert_eq!(g.display_name(), "<No gems>");
        g.gems.push(GemInstance::new(
            "Metadata/Items/Gems/SkillGemFireball",
            "Fireball",
            "Fireball",
            20,
        ));
        g.gems.push(GemInstance::new("x", "SupportAddedFireDamage", "Added Fire Damage", 20));
        assert_eq!(g.display_name(), "Fireball + Added Fire Damage");
        g.label = "Main".into();
        assert_eq!(g.display_name(), "Main");

        // Tree/item-granted skills have no nameSpec: show the skill name.
        let mut granted = GemInstance::new("", "AilmentBearer", "", 20);
        assert_eq!(granted.display_name(), "AilmentBearer");
        granted.skill_name = "Ailment Bearer".into();
        assert_eq!(granted.display_name(), "Ailment Bearer");
    }
}
