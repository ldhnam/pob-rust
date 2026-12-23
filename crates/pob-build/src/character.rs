//! Importing a character: what the game says about it (JSON), put into a build.
//!
//! [`Build::import_items_and_skills`] ports Path of Building's `ImportTab:ImportItemsAndSkills`:
//! the equipped items, flasks and abyss jewels, the Animated Guardian's items in an item set of
//! their own, and a socket group for each group of linked gems.
//!
//! [`Build::import_passive_tree`] ports `ImportTab:ImportPassiveTreeAndJewels`: the class, the
//! passives with their masteries and tattoos, the jewels in the tree with the passives that cluster
//! jewels add, the level and the quest choices.
//!
//! The JSON has the shape of the game's API (its `Character` type). It comes from the network, so
//! what doesn't fit is skipped, and the build's [`limits`] hold.

use std::collections::BTreeMap;

use pob_items::{ParsedItem, escape_ggg_string, sanitise_text};
use pob_skills::{GemInstance, SkillData, process_gem};
use pob_tree::import::ClassChoice;
use pob_tree::{GameClusters, PassiveSpec, TreeGraph};
use serde_json::Value;

use crate::BuildError;
use crate::model::{
    Build, ConfigValue, Gem, Group, ItemSetData, LoadContext, TreeData, cap, cluster_jewel_data,
    find_imbued_support, item_slot_names, limits, next_free_id, radius_jewel, tattoo_by_name,
};
use crate::sockets::jewel_fits;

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

/// What importing the passive tree does with what the build has already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TreeImportOptions {
    /// Delete the jewels in the tree first.
    pub delete_jewels: bool,
    /// The passive points the build gets from something else than levels and quests (`ExtraPoints`
    /// in the output), to work out which act the character is in.
    pub extra_points: u32,
}

/// The level a character has at the start of each act, and the passive points it has from quests
/// by then (PoB's `acts`). The 11th is the endgame.
const ACTS: [(u32, u32); 11] = [
    (1, 0),
    (12, 2),
    (22, 4),
    (32, 6),
    (40, 7),
    (44, 9),
    (50, 12),
    (54, 15),
    (60, 18),
    (64, 20),
    (67, 23),
];

/// The resistance penalty of the act a character with this many passives is likely in (the end of
/// PoB's `EstimatePlayerProgress` and what the import makes of it).
fn resistance_penalty(points_used: u32, extra_points: u32) -> f64 {
    let (mut act, mut level) = (0, 1);
    for (i, (act_level, quest_points)) in ACTS.iter().enumerate() {
        act = i + 1;
        let extra = if act > 2 { extra_points } else { 0 };
        level = (points_used + 1).saturating_sub(quest_points + extra).max(*act_level).min(100);
        if ACTS.get(i + 1).is_none_or(|(next, _)| level <= *next) {
            break;
        }
    }
    match act {
        // Act 5 itself gets the endgame's, as in PoB (see docs/upstream-quirks.md, Q96).
        1..=4 if level < 90 => 0.0,
        6..=10 if level < 90 => -30.0,
        _ => -60.0,
    }
}

/// A map with node ids as keys, as JSON has it: with texts.
fn by_node(v: &Value) -> impl Iterator<Item = (u32, &Value)> {
    let entries = v.as_object().into_iter().flatten();
    entries.filter_map(|(id, value)| Some((id.parse().ok()?, value)))
}

/// A whole number that fits.
fn number(v: &Value) -> Option<u32> {
    v.as_u64()?.try_into().ok()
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

    /// Puts a character's passive tree and the jewels in it into the active passive tree, with its
    /// level and quest choices. A character whose class isn't in the newest tree (as in an event
    /// with other ascendancies) is an error, and changes nothing.
    pub fn import_passive_tree(
        &mut self,
        character: &Value,
        options: TreeImportOptions,
        ctx: &LoadContext<'_>,
    ) -> Result<(), BuildError> {
        let passives = &character["passives"];
        let class = character["class"].as_str().unwrap_or_default();
        let load = |version: &str| {
            ctx.tree(version).ok_or_else(|| BuildError::UnknownTreeVersion(version.to_string()))
        };
        let latest = load(&ctx.latest_tree)?;
        // The game doesn't say which tree it means, only the league and the class do.
        let mut version = ctx.latest_tree.clone();
        if character["league"].as_str().is_some_and(|league| league.contains("Ruthless")) {
            version += "_ruthless";
        }
        if latest.graph.find_class(class).is_none() {
            version += "_alternate";
        }
        let tree = load(&version)?;
        let graph = &tree.graph;
        let index = self.tree.active_spec.saturating_sub(1);
        let old = self.tree.specs.get(index).ok_or(BuildError::Missing("Spec"))?;
        let same_version = old.tree_version == version;
        let old_tree = ctx.tree(&old.tree_version);
        // Cluster jewel passives of the build stay allocated where the rings are the same, as PoB
        // remembers them (see docs/upstream-quirks.md, Q97).
        let mut kept: Vec<u32> = old.spec.alloc.iter().copied().collect();
        kept.retain(|id| same_version && !graph.nodes.contains_key(id));

        let nodes: Vec<u32> = list(&passives["hashes"]).iter().filter_map(number).collect();
        let masteries: BTreeMap<u32, u32> = by_node(&passives["mastery_effects"])
            .filter_map(|(node, effect)| Some((node, number(effect)?)))
            .collect();
        // The site gives the bloodline as a number, the API by its id.
        let bloodline = match &passives["alternate_ascendancy"] {
            Value::Null => Some(0),
            Value::String(id) => {
                let known = &latest.graph.alternate_ascendancies;
                known.iter().position(|b| b == id).and_then(|i| u8::try_from(i + 1).ok())
            }
            number => number.as_u64().and_then(|n| u8::try_from(n).ok()),
        };

        // Checked before anything changes.
        let (class_id, ascend_id) = graph
            .find_class(class)
            .ok_or(BuildError::Invalid("the character's class is unknown"))?;

        if options.delete_jewels {
            let jewels: Vec<u32> = self.tree.specs[index].jewels.values().copied().collect();
            self.delete_items(&jewels);
        }
        for item in list(&character["jewels"]) {
            let position = item["x"].as_u64().and_then(|x| usize::try_from(x).ok());
            let socket = position.and_then(|x| latest.raw.jewel_slots.get(x));
            let Some(&socket) = socket.filter(|_| item["inventoryId"] == "PassiveJewels") else {
                continue;
            };
            let Some(item) = ParsedItem::from_game_json(item, &ctx.items) else { continue };
            let id = self.add_game_item(item, ctx)?;
            self.tree.specs[index].jewels.insert(socket, id);
        }
        // What doesn't fit its socket is taken out.
        let items = &self.items.items;
        let fits = |tree: &TreeData, socket: u32, id: u32| {
            let Some(name) = items.get(&id).and_then(|item| item.base_name.as_deref()) else {
                return false;
            };
            let base = ctx.items.bases.get(name);
            base.is_some_and(|base| jewel_fits(&tree.raw, socket, name, base))
        };
        let spec = &mut self.tree.specs[index];
        spec.jewels.retain(|socket, id| {
            fits(&tree, *socket, *id) && old_tree.as_ref().is_none_or(|t| fits(t, *socket, *id))
        });

        let held: BTreeMap<_, _> =
            spec.jewels.iter().map(|(socket, id)| (*socket, radius_jewel(&items[id]))).collect();
        // PoB empties the sockets when it changes to another tree, so passives that a jewel holds
        // (Thread of Hope) are lost (see docs/upstream-quirks.md, Q98).
        let at_first = if same_version { held.clone() } else { BTreeMap::new() };
        let choice = ClassChoice::Ids { class_id, ascend_id };
        let bloodline_id = bloodline.unwrap_or(0);
        spec.spec =
            PassiveSpec::from_node_list(graph, choice, bloodline_id, &nodes, &masteries, at_first)
                .map_err(|_| BuildError::Invalid("the character's class is unknown"))?;
        spec.spec.jewels = held;
        spec.spec.subgraph_nodes.extend(kept);
        spec.tree_version = version;
        spec.secondary_ascend_unset = bloodline.is_none() || !graph.has_bloodlines();
        spec.cluster_hash_format_version = 2;
        spec.overrides = by_node(&passives["skill_overrides"])
            .filter_map(|(node, tattoo)| {
                let known = tattoo_by_name(ctx, tattoo["name"].as_str()?)?;
                Some((node, known["dn"].as_str()?.to_string()))
            })
            .collect();
        let clusters = spec
            .jewels
            .iter()
            .filter_map(|(socket, id)| Some((*socket, cluster_jewel_data(items.get(id)?)?)))
            .collect();
        let game = GameClusters::from_json(passives);
        let (with_clusters, _): (TreeGraph, _) =
            spec.spec.import_cluster_graphs(graph, &tree.raw, &ctx.clusters, &clusters, &game);
        let (points_used, _) = spec.spec.count_alloc(&with_clusters);

        self.level = character["level"].as_u64().map_or(100, |level| level.clamp(1, 100) as u32);
        self.level_auto_mode = false;
        let penalty = resistance_penalty(points_used, options.extra_points);
        self.choose("resistancePenalty", ConfigValue::Number(penalty), ctx);
        let quest = |choice: &str| {
            let choice = passives[choice].as_str().filter(|c| *c != "Eramir");
            ConfigValue::String(choice.unwrap_or("None").to_string())
        };
        self.choose("bandit", quest("bandit_choice"), ctx);
        self.choose("pantheonMajorGod", quest("pantheon_major"), ctx);
        self.choose("pantheonMinorGod", quest("pantheon_minor"), ctx);
        self.rebuild_config(ctx);
        Ok(())
    }

    /// Fills in the quest choices that are missing in a character's `passives` from the build, so
    /// that importing the tree keeps them: public profiles don't have them.
    pub fn keep_quest_choices(&self, passives: &mut Value) {
        let set = self.config.sets.get(&self.config.active_config_set);
        let (Some(set), Some(passives)) = (set, passives.as_object_mut()) else { return };
        for (choice, option) in [
            ("bandit_choice", "bandit"),
            ("pantheon_major", "pantheonMajorGod"),
            ("pantheon_minor", "pantheonMinorGod"),
        ] {
            if passives.get(choice).is_none_or(Value::is_null)
                && let Some(ConfigValue::String(chosen)) = set.input.get(option)
            {
                passives.insert(choice.to_string(), Value::String(chosen.clone()));
            }
        }
    }

    /// Chooses a value in a list of the configuration tab, if it is one of the choices.
    fn choose(&mut self, option: &str, value: ConfigValue, ctx: &LoadContext<'_>) {
        let known = ctx.config_options.iter().find(|o| o.var == option);
        if known.is_some_and(|o| o.list.contains(&value))
            && let Some(set) = self.config.sets.get_mut(&self.config.active_config_set)
        {
            set.input.insert(option.to_string(), value);
        }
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
        let sets = &self.items.item_sets;
        let Some(set) = sets.iter().find(|s| s.id == active) else { return };
        let equipped: Vec<u32> =
            set.slots.values().map(|s| s.item_id).filter(|i| *i != 0).collect();
        self.delete_items(&equipped);
    }

    /// Takes items out of the build, and out of every slot and socket.
    fn delete_items(&mut self, ids: &[u32]) {
        self.items.items.retain(|id, _| !ids.contains(id));
        self.items.order.retain(|id| !ids.contains(id));
        for slot in self.items.item_sets.iter_mut().flat_map(|s| s.slots.values_mut()) {
            if ids.contains(&slot.item_id) {
                slot.item_id = 0;
            }
        }
        for spec in &mut self.tree.specs {
            spec.jewels.retain(|_, id| !ids.contains(id));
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
