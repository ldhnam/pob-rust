//! Importing a character: what the game says about it (JSON), put into a build.
//!
//! [`Build::import_items_and_skills`] ports Path of Building's `ImportTab:ImportItemsAndSkills`:
//! the equipped items, flasks and abyss jewels, the Animated Guardian's items in an item set of
//! their own, and a socket group for each group of linked gems.
//!
//! The JSON has the shape of the game's API (its `Character` type). It comes from the network, so
//! what doesn't fit is skipped, and the build's [`limits`] hold.

use std::collections::BTreeMap;

use pob_items::{ParsedItem, escape_ggg_string, sanitise_text};
use pob_skills::{GemInstance, SkillData, process_gem};
use serde_json::Value;

use crate::BuildError;
use crate::model::{
    Build, Gem, Group, ItemSetData, LoadContext, cap, find_imbued_support, item_slot_names, limits,
    next_free_id,
};

/// The item set PoB puts the Animated Guardian's items in.
const GUARDIAN_SET: &str = "Animate Guardian";

/// What importing items and skills does with what the build has already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ItemImportOptions {
    /// Delete the equipped items first.
    pub clear_items: bool,
    /// Delete the socket groups first. Groups that come back with the same gems keep their
    /// settings.
    pub clear_skills: bool,
    /// Leave out the second weapon set.
    pub ignore_weapon_swap: bool,
}

/// The build's slot for the game's `inventoryId` and position (PoB's `slotMap`).
fn slot_for(item: &Value, ignore_weapon_swap: bool) -> Option<String> {
    let id = item["inventoryId"].as_str()?;
    if ignore_weapon_swap && matches!(id, "Weapon2" | "Offhand2") {
        return None;
    }
    let slot = match id {
        "Flask" => return Some(format!("Flask {}", item["x"].as_u64()? + 1)),
        "Weapon" => "Weapon 1",
        "Offhand" => "Weapon 2",
        "Weapon2" => "Weapon 1 Swap",
        "Offhand2" => "Weapon 2 Swap",
        "Helm" => "Helmet",
        "BodyArmour" => "Body Armour",
        "Gloves" => "Gloves",
        "Boots" => "Boots",
        "Amulet" => "Amulet",
        "Ring" => "Ring 1",
        "Ring2" => "Ring 2",
        "Ring3" => "Ring 3",
        "Belt" => "Belt",
        "BrequelGrafts" => "Graft 1",
        "BrequelGrafts2" => "Graft 2",
        "VisceraHead" => "Head",
        "VisceraBody" => "Body",
        "VisceraArm" => "Arm",
        "VisceraLeg" => "Leg",
        _ => return None,
    };
    Some(slot.to_string())
}

/// The entries of a JSON list; none if it isn't one.
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The first run of digits in a text (`"20 (Max)"` gives 20).
fn first_number(text: &str) -> Option<u32> {
    text.split(|c: char| !c.is_ascii_digit()).find(|part| !part.is_empty())?.parse().ok()
}

/// The gem a socketed item is, matched to our data; `None` if we don't know it.
fn read_gem(json: &Value, data: &SkillData) -> Option<Gem> {
    let names = &data.name_index().by_base_name;
    let find = |name: &Value| names.get(&sanitise_text(name.as_str()?).to_lowercase()).cloned();
    let hybrid = &json["hybrid"];
    let id = if hybrid.is_object() {
        // Transfigured gems and gems with two skills go by their second name.
        let id = find(&hybrid["baseTypeName"])?;
        if hybrid["isVaalGem"] == Value::Bool(true) {
            // That is the skill the Vaal gem also grants.
            let skill = &data.gems.get(&id)?.granted_effect_id;
            let (vaal, _) = data.gems.iter().find(|(_, g)| {
                g.vaal_gem == Some(true) && g.secondary_granted_effect_id.as_ref() == Some(skill)
            })?;
            vaal.clone()
        } else {
            id
        }
    } else {
        find(&json["typeLine"])?
    };
    let property = |name: &str| {
        let found = list(&json["properties"]).iter().find(|p| p["name"] == name)?;
        first_number(found["values"][0][0].as_str()?)
    };
    let input = GemInstance::new(&id, "", "", property("Level").unwrap_or(20));
    let mut gem = Gem::from_processed(process_gem(&input, None, data));
    gem.quality = Some(f64::from(property("Quality").unwrap_or(0)));
    Some(gem)
}

/// Whether two socket groups hold the same gems, by name.
fn same_gems(a: &Group, b: &Group) -> bool {
    a.gems.len() == b.gems.len()
        && a.gems
            .iter()
            .zip(&b.gems)
            .all(|(x, y)| x.name_spec.to_lowercase() == y.name_spec.to_lowercase())
}

/// Gives a group the settings it had before (PoB's `applySocketGroupReimportState`); the gems'
/// levels and qualities stay the new ones.
fn restore_settings(group: &mut Group, old: &Group) {
    group.enabled = old.enabled;
    group.include_in_full_dps = old.include_in_full_dps;
    group.group_count = old.group_count;
    group.label = old.label.clone();
    group.main_active_skill = old.main_active_skill;
    group.main_active_skill_calcs = old.main_active_skill_calcs;
    for (gem, old) in group.gems.iter_mut().zip(&old.gems) {
        let new = std::mem::take(gem);
        // Everything the user can choose comes from the old gem, the rest from the new one.
        *gem = Gem {
            name_spec: new.name_spec,
            gem_id: new.gem_id,
            skill_id: new.skill_id,
            level: new.level,
            quality: new.quality,
            err_msg: new.err_msg,
            color: new.color,
            req_level: new.req_level,
            req_str: new.req_str,
            req_dex: new.req_dex,
            req_int: new.req_int,
            ..old.clone()
        };
    }
}

impl Build {
    /// Puts a character's items and gems into the active item set and skill set. An item that was
    /// imported before (same id in the game) is replaced; so are the levels of a socket group that
    /// is there already.
    pub fn import_items_and_skills(
        &mut self,
        character: &Value,
        options: ItemImportOptions,
        ctx: &LoadContext<'_>,
    ) -> Result<(), BuildError> {
        if options.clear_items {
            self.delete_equipped_items();
        }
        let had_no_groups = self.groups_mut().is_empty();
        let old_groups =
            if options.clear_skills { std::mem::take(self.groups_mut()) } else { Vec::new() };
        let no_swap = options.ignore_weapon_swap;
        for item in list(&character["equipment"]) {
            self.import_item(item, slot_for(item, no_swap), None, ctx)?;
        }
        let guardian = list(&character["guardian"]);
        if !guardian.is_empty() {
            let set = self.guardian_item_set()?;
            // PoB means to choose this set for the Animate Guardian gem as well, but never finds
            // the gem (see docs/upstream-quirks.md, Q94).
            for item in guardian {
                self.import_item(item, slot_for(item, no_swap), Some(set), ctx)?;
            }
        }
        for item in list(&character["wickerman"]) {
            self.import_item(item, slot_for(item, false), None, ctx)?;
        }

        // Groups that are back get their settings back, each old group once.
        let mut old_groups: Vec<_> = old_groups.into_iter().enumerate().collect();
        let old_main = self.main_socket_group.wrapping_sub(1);
        let mut main = None;
        for (i, group) in self.groups_mut().iter_mut().enumerate() {
            let same = |old: &Group| {
                // PoB's key makes no difference between no slot and an empty one.
                old.slot.as_deref().unwrap_or_default() == group.slot.as_deref().unwrap_or_default()
                    && old.source.as_deref().unwrap_or_default()
                        == group.source.as_deref().unwrap_or_default()
                    && same_gems(old, group)
            };
            if let Some(found) = old_groups.iter().position(|(_, old)| same(old)) {
                let (old_index, old) = old_groups.remove(found);
                restore_settings(group, &old);
                if old_index == old_main {
                    main = Some(i + 1);
                }
            }
        }
        if let Some(main) = main {
            self.main_socket_group = main;
        }
        if had_no_groups {
            // The first group with the most gems is likely the main skill.
            let sizes: Vec<usize> = self.groups_mut().iter().map(|g| g.gems.len()).collect();
            let most = sizes.iter().max().copied().unwrap_or(0);
            self.main_socket_group = sizes.iter().position(|n| *n == most).unwrap_or(0) + 1;
        }
        self.items.populate_slots(ctx);
        if let Some(level) = character["level"].as_u64() {
            self.level = level.clamp(1, 100) as u32;
        }
        self.rebuild_config(ctx);
        Ok(())
    }

    /// The active skill set's socket groups.
    fn groups_mut(&mut self) -> &mut Vec<Group> {
        let active = self.skills.active_skill_set;
        let sets = &mut self.skills.sets;
        let index = sets.iter().position(|s| s.id == active).unwrap_or(0);
        if sets.is_empty() {
            sets.push(crate::model::SkillSetData { id: active, ..Default::default() });
        }
        &mut sets[index].groups
    }

    /// Deletes every item in a slot of the active item set. (PoB leaves some of them in the item
    /// list, depending on the order of a Lua table; see docs/upstream-quirks.md, Q93.)
    fn delete_equipped_items(&mut self) {
        let active = self.items.active_item_set;
        let sets = &mut self.items.item_sets;
        let Some(set) = sets.iter().find(|s| s.id == active) else { return };
        let equipped: Vec<u32> =
            set.slots.values().map(|s| s.item_id).filter(|i| *i != 0).collect();
        self.items.items.retain(|id, _| !equipped.contains(id));
        self.items.order.retain(|id| !equipped.contains(id));
        for slot in sets.iter_mut().flat_map(|s| s.slots.values_mut()) {
            if equipped.contains(&slot.item_id) {
                slot.item_id = 0;
            }
        }
        for spec in &mut self.tree.specs {
            spec.jewels.retain(|_, id| !equipped.contains(id));
        }
    }

    /// The id of the item set for the Animated Guardian's items, made if there is none.
    fn guardian_item_set(&mut self) -> Result<u32, BuildError> {
        let sets = &mut self.items.item_sets;
        if let Some(set) = sets.iter().find(|s| s.title.as_deref() == Some(GUARDIAN_SET)) {
            return Ok(set.id);
        }
        cap(sets.len() + 1, limits::SETS, "item sets")?;
        // PoB lists the new set twice (see docs/upstream-quirks.md, Q95).
        let id = next_free_id(sets);
        sets.push(ItemSetData {
            id,
            title: Some(GUARDIAN_SET.into()),
            use_second_weapon_set: None,
            slots: BTreeMap::new(),
            socket_urls: BTreeMap::new(),
        });
        Ok(id)
    }

    /// One item with what is in its sockets (PoB's `ImportItem`), into a slot of the item set
    /// `set` (the active one if `None`).
    fn import_item(
        &mut self,
        json: &Value,
        slot: Option<String>,
        set: Option<u32>,
        ctx: &LoadContext<'_>,
    ) -> Result<(), BuildError> {
        // Things for other places, such as the inventory, are left out.
        let Some(slot) = slot else { return Ok(()) };
        let Some(item) = ParsedItem::from_game_json(json, &ctx.items) else { return Ok(()) };
        self.import_sockets(json, &slot, ctx)?;
        let id = self.add_game_item(item, ctx)?;
        let set = set.unwrap_or(self.items.active_item_set);
        if item_slot_names().contains(&slot)
            && let Some(set) = self.items.item_sets.iter_mut().find(|s| s.id == set)
        {
            set.slots.entry(slot).or_default().item_id = id;
        }
        Ok(())
    }

    /// Adds an item to the build, in place of the one with the same id in the game.
    fn add_game_item(
        &mut self,
        mut item: ParsedItem,
        ctx: &LoadContext<'_>,
    ) -> Result<u32, BuildError> {
        let items = &mut self.items;
        let same = items
            .items
            .iter()
            .find(|(_, i)| i.unique_id.is_some() && i.unique_id == item.unique_id)
            .map(|(id, _)| *id);
        let id = match same {
            Some(id) => id,
            None => {
                cap(items.items.len() + 1, limits::ITEMS, "items")?;
                let id = (1..).find(|id| !items.items.contains_key(id)).unwrap_or(1);
                items.order.push(id);
                id
            }
        };
        item.id = Some(id);
        // Its mods name the item by its id.
        item.build_mod_list(&ctx.items);
        items.items.insert(id, item);
        Ok(id)
    }

    /// An item's abyss jewels, and a socket group for each group of linked gems (PoB's
    /// `ImportSocketedItems`).
    fn import_sockets(
        &mut self,
        item: &Value,
        slot: &str,
        ctx: &LoadContext<'_>,
    ) -> Result<(), BuildError> {
        let mut abyssal = 0;
        // By link group: PoB goes through them in a Lua table's order, which for these small
        // numbers is nearly always from the lowest.
        let mut groups: BTreeMap<u64, Group> = BTreeMap::new();
        for socketed in list(&item["socketedItems"]) {
            if socketed["abyssJewel"] == Value::Bool(true) {
                abyssal += 1;
                // Those of the Animated Guardian's items go to the active set too, as in PoB.
                let slot = format!("{slot} Abyssal Socket {abyssal}");
                self.import_item(socketed, Some(slot), None, ctx)?;
                continue;
            }
            let link = socketed["socket"]
                .as_u64()
                .and_then(|i| item["sockets"].get(i as usize))
                .and_then(|socket| socket["group"].as_u64());
            let (Some(link), Some(gem)) = (link, read_gem(socketed, &ctx.skills)) else { continue };
            let group = groups.entry(link).or_insert_with(|| Group {
                enabled: true,
                label: Some(String::new()),
                slot: Some(slot.to_string()),
                main_active_skill: 1,
                main_active_skill_calcs: 1,
                ..Group::default()
            });
            group.gems.push(gem);
            cap(group.gems.len(), limits::GEMS, "gems in a group")?;
            if let Some(support) = socketed["builtInSupport"].as_str() {
                let name = escape_ggg_string(support).replace("Supported by Level 1 ", "");
                group.imbued_support = find_imbued_support(&name, &ctx.skills).or(Some(name));
            }
        }
        for new in groups.into_values() {
            let groups = self.groups_mut();
            let there = groups.iter_mut().find(|g| {
                (g.slot.is_none() || g.slot.as_deref() == Some(slot)) && same_gems(g, &new)
            });
            match there {
                Some(group) => {
                    group.imbued_support = new.imbued_support.filter(|_| group.slot.is_some());
                    for (gem, new) in group.gems.iter_mut().zip(new.gems) {
                        gem.level = new.level;
                        gem.quality = new.quality;
                        // PoB works these out later, when it shows the group.
                        gem.req_level = new.req_level;
                        gem.req_str = new.req_str;
                        gem.req_dex = new.req_dex;
                        gem.req_int = new.req_int;
                    }
                }
                None => {
                    cap(groups.len() + 1, limits::GROUPS, "socket groups")?;
                    groups.push(new);
                }
            }
        }
        Ok(())
    }
}
