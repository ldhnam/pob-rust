//! Crafting cluster jewels: the small passives' bonus and how many passives the jewel adds, as
//! Path of Building's (PoB's) controls for them do (`CraftClusterJewel` in `ItemsTab.lua`), and
//! which jewels a notable can be on.
//!
//! A *cluster jewel* adds its own passives to the tree. Its enchantments say how many there are,
//! how many of them are jewel sockets and what the small ones grant; its affixes add notables. The
//! small passives' bonus (the jewel's *skill* in PoB's data) decides which notables can roll.

use crate::craft::AffixSlot;
use crate::item::{ClusterJewelInfo, ItemData, ModLine, ParsedItem};

/// Bonuses in PoB's data that jewels don't have any more.
const UNAVAILABLE: [&str; 3] =
    ["affliction_strength", "affliction_dexterity", "affliction_intelligence"];

/// The notable that an affix of a cluster jewel adds, from the affix's text.
pub fn added_notable(line: &str) -> Option<&str> {
    line.strip_prefix("1 Added Passive Skill is ").filter(|name| *name != "a Jewel Socket")
}

impl ClusterJewelInfo {
    /// The bonuses to choose from, each with its id and name, by name.
    pub fn choices(&self) -> Vec<(&str, &str)> {
        let skills = self.skills.iter().filter(|(id, _)| !UNAVAILABLE.contains(&id.as_str()));
        let mut list: Vec<(&str, &str)> =
            skills.map(|(id, s)| (id.as_str(), s.name.as_str())).collect();
        list.sort_by_key(|(_, name)| *name);
        list
    }
}

impl ItemData {
    /// The cluster jewels a notable can be on: each base with the names of the bonuses that let
    /// it roll, by name.
    pub fn jewels_with_notable(&self, notable: &str) -> Vec<(&str, Vec<&str>)> {
        let Some(affixes) = self.item_mods.get("JewelCluster") else { return Vec::new() };
        let line = format!("1 Added Passive Skill is {notable}");
        // The bonuses' tags with which the notable's affix has a chance to roll.
        let tags: Vec<&str> = affixes
            .values()
            .filter(|m| m.lines.first() == Some(&line))
            .flat_map(|m| m.weight_key.iter().zip(&m.weight_val))
            .filter(|(_, weight)| **weight > 0.0)
            .map(|(tag, _)| tag.as_str())
            .collect();
        let mut out = Vec::new();
        for (base, info) in &self.cluster_jewels {
            // PoB looks the tags up as bonus ids.
            let skills = info.skills.iter().filter(|(id, _)| tags.contains(&id.as_str()));
            let mut names: Vec<&str> = skills.map(|(_, s)| s.name.as_str()).collect();
            names.sort_unstable();
            if !names.is_empty() {
                out.push((base.as_str(), names));
            }
        }
        // "Large Cluster Jewel", "Medium ...", "Small ...".
        out.sort_unstable();
        out
    }
}

impl ParsedItem {
    /// The limits of the jewel's base when this is a cluster jewel whose parts can be chosen.
    pub fn cluster_info<'d>(&self, data: &'d ItemData) -> Option<&'d ClusterJewelInfo> {
        let base = self.base_name.as_deref().filter(|_| self.crafted == Some(true))?;
        data.cluster_jewels.get(base)
    }

    /// Writes the enchantments for the jewel's bonus and number of passives (PoB does this
    /// whenever it shows a crafted cluster jewel). Without a valid bonus it takes the first one.
    pub fn craft_cluster(&mut self, data: &ItemData) {
        let Some(info) = self.cluster_info(data) else { return };
        let chosen = self.cluster_jewel_skill.take().filter(|id| info.skills.contains_key(id));
        let first = || info.choices().first().map(|(id, _)| id.to_string());
        self.cluster_jewel_skill = chosen.or_else(first);
        let count = self.cluster_jewel_node_count.unwrap_or(info.min_nodes);
        let count = count.max(info.min_nodes).min(info.max_nodes);
        self.cluster_jewel_node_count = Some(count);

        let skill = self.cluster_jewel_skill.as_ref().and_then(|id| info.skills.get(id));
        let sockets = match info.size.as_str() {
            "Large" => Some("2 Added Passive Skills are Jewel Sockets"),
            "Medium" => Some("1 Added Passive Skill is a Jewel Socket"),
            _ => None,
        };
        let lines = std::iter::once(format!("Adds {count} Passive Skills"))
            .chain(sockets.map(String::from))
            .chain(skill.map(|s| s.enchant.join("\n")));
        let line = |line| {
            let mut m = ModLine { line, ..ModLine::default() };
            m.set("crafted");
            m
        };
        self.enchant_mod_lines = lines.map(line).collect();
        self.rebuild(data);
        self.choose_affixes_again(data);
    }

    /// Chooses the bonus of the small passives, by its id.
    pub fn set_cluster_skill(&mut self, data: &ItemData, id: &str) {
        self.cluster_jewel_skill = Some(id.to_string());
        self.craft_cluster(data);
    }

    /// Chooses how many passives the jewel adds.
    pub fn set_cluster_passives(&mut self, data: &ItemData, count: u32) {
        self.cluster_jewel_node_count = Some(f64::from(count));
        self.craft_cluster(data);
    }

    /// Picks each affix again in its list, as PoB does after the jewel changed.
    fn choose_affixes_again(&mut self, data: &ItemData) {
        let slots: Vec<AffixSlot> = self.affix_slots();
        for slot in slots {
            let Some(pool) = self.affix_pool(data) else { return };
            let again = self.affix(slot).and_then(|affix| {
                let groups = self.affix_choices(data, slot);
                let group = groups.iter().find(|g| g.mods.contains(&affix.mod_id))?;
                Some(group.roll(group.slider(affix), pool))
            });
            self.set_affix(data, slot, again);
        }
    }
}
