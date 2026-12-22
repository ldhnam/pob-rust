//! Equipped items in the calculation: a port of the item part of PoB's `calcs.initEnv`
//! (`CalcSetup.lua`, "Build and merge item modifiers") and of how it picks the weapon data.
//!
//! The items' own mod lists come from `pob-items` (PoB's `Item:BuildModList`). This file decides
//! which item counts in which slot, and what it adds:
//! - slot rules: weapon swap, grafts (3.27 trees), Wickerman slots (3.30 trees), the third ring,
//!   abyss jewels in their item's abyssal sockets, items that disable other slots;
//! - each item's mods in the item mod database (scaled for abyss jewels, gloves and boots,
//!   Widowhail; special handling for Kalandra's Touch, Necromantic Aegis, The Iron Mass and The
//!   Dancing Dervish);
//! - item conditions and counts (rarities, influences, item types, empty sockets);
//! - flasks and tinctures in use, and attribute requirements.
//!
//! Jewels in tree sockets count when their socket is allocated, within their jewel limits; a
//! jewel with a radius lists its functions for the tree (`crate::tree`).
//!
//! Items also list the skills they grant and whether their kills can explode; the skill setup
//! (`crate::skills`) turns those into socket groups. The gems of the socket groups in a slot
//! count for its socket multipliers.
//!
//! Energy Blade turns the weapons into blades ([`equip_items`]' `energy_blade`).

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::{Build, LoadContext};
use pob_items::ParsedItem;
use pob_mods::{ListValue, Mod, ModDb, ModList, ModQuery, ModStorage, Tag};
use pob_types::{ModType, Var};
use serde_json::Value;

use crate::active_skill::WeaponData;
use crate::tools::names;

/// One item slot (PoB's `ItemSlotControl`).
#[derive(Debug, Clone)]
pub(crate) struct Slot {
    pub(crate) name: String,
    /// 1 or 2 for weapon slots and their abyssal sockets.
    pub(crate) weapon_set: Option<u8>,
    /// For an abyssal socket: the slot of the item it is in.
    pub(crate) parent: Option<String>,
    /// PoB's `slotNum`: the last number in the name (the first one if none ends it).
    pub(crate) num: Option<usize>,
    /// For a jewel socket: the socket's node id.
    pub(crate) node: Option<u32>,
}

/// PoB's base slots, in its order.
const BASE_SLOTS: [&str; 18] = [
    "Weapon 1",
    "Weapon 2",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Ring 3",
    "Belt",
    "Graft 1",
    "Graft 2",
    "Flask 1",
    "Flask 2",
    "Flask 3",
    "Flask 4",
    "Flask 5",
];

/// PoB's `slotNum`: the number ending the slot name, else its first number.
pub(crate) fn slot_num(name: &str) -> Option<usize> {
    let digits = |s: &str| -> Option<usize> { s.parse().ok() };
    let last: String = name
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if !last.is_empty() {
        return digits(&last);
    }
    let first: String =
        name.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
    digits(&first)
}

/// PoB's `itemsTab.orderedSlots`: the equipment slots, then a "Jewel <node id>" slot for each
/// jewel socket of the newest tree (`sockets`, in id order).
pub(crate) fn ordered_slots(sockets: &[u32]) -> Vec<Slot> {
    let mut slots = Vec::new();
    let mut add = |name: String, weapon_set: Option<u8>, parent: Option<String>| {
        let num = slot_num(&name);
        slots.push(Slot { name, weapon_set, parent, num, node: None });
    };
    for base in BASE_SLOTS {
        let weapon = base.starts_with("Weapon");
        add(base.to_string(), weapon.then_some(1), None);
        if weapon {
            let swap = format!("{base} Swap");
            add(swap.clone(), Some(2), None);
            for i in 1..=6 {
                add(format!("{base} Swap Abyssal Socket {i}"), Some(2), Some(swap.clone()));
            }
        }
        let abyssal = ["Weapon 1", "Weapon 2", "Helmet", "Gloves", "Body Armour", "Boots", "Belt"];
        if abyssal.contains(&base) {
            for i in 1..=6 {
                let set = weapon.then_some(1);
                add(format!("{base} Abyssal Socket {i}"), set, Some(base.to_string()));
            }
        }
    }
    // Wickerman (3.30).
    for name in ["Head", "Body", "Arm", "Leg"] {
        add(name.to_string(), None, None);
    }
    for &socket in sockets {
        let name = format!("Jewel {socket}");
        slots.push(Slot {
            num: slot_num(&name),
            name,
            weapon_set: None,
            parent: None,
            node: Some(socket),
        });
    }
    slots
}

/// The jewel sockets of a tree, in id order (every socket node, as PoB's items tab lists them).
pub(crate) fn tree_sockets(tree: &pob_build::model::TreeData) -> Vec<u32> {
    let mut sockets: Vec<u32> = tree
        .raw
        .nodes
        .iter()
        .filter(|(_, n)| pob_tree::layout::node_kind(n) == pob_tree::NodeKind::JewelSocket)
        .filter_map(|(k, _)| k.parse().ok())
        .collect();
    sockets.sort_unstable();
    sockets
}

/// An attribute requirement from an item (PoB's `requirementsTableItems` entry).
#[derive(Debug, Clone, PartialEq)]
pub struct Requirement {
    pub slot: String,
    /// The item's name, or the gem's (PoB's `sourceItem.name` / `sourceGem.nameSpec`), for
    /// the sidebar's "You do not meet the ... requirement of" warnings.
    pub name: String,
    pub str_: f64,
    pub dex: f64,
    pub int: f64,
}

/// A flask or tincture in a flask slot.
#[derive(Debug, Clone)]
pub struct SlotFlask {
    /// The slot's number: 3 for "Flask 3" (PoB's `env.itemSlotIndex` and `env.flaskSlotMap`),
    /// or 0 for one that a comparison switches on without a slot.
    pub slot: u32,
    pub item: ParsedItem,
    /// Switched on (PoB's `env.flasks[item]` or `env.tinctures[item]`). Mageblood switches on
    /// more flasks during the calculation.
    pub active: bool,
    /// The base recovers life or mana (PoB's `item.base.flask.life` and `.mana`).
    pub life: bool,
    pub mana: bool,
}

/// What the equipped items add to a calculation.
#[derive(Debug, Clone, Default)]
pub struct ItemSetup {
    /// PoB's `env.itemModDB`: the items' mods, conditions and multipliers.
    pub db: ModDb,
    /// PoB's `env.player.itemList`: the item counted in each slot (swap slots under their
    /// main names).
    pub items: BTreeMap<String, ParsedItem>,
    /// Every flask in a flask slot, in slot order, switched on or not.
    pub flasks: Vec<SlotFlask>,
    /// Every tincture in a flask slot, in slot order, switched on or not.
    pub tinctures: Vec<SlotFlask>,
    pub requirements: Vec<Requirement>,
    /// The skills the items grant, in slot order (PoB's `env.grantedSkillsItems`).
    pub granted_skills: Vec<crate::skills::GrantedSkill>,
    /// The sources (`Item:<id>:<name>`) of items whose kills can explode (PoB's
    /// `env.explodeSources`).
    pub explode_sources: Vec<String>,
    /// The class an item is restricted to, by the item's name without spaces. PoB stores the
    /// class name as the condition's value (`ForbiddenFlame = "Witch"`); our conditions are
    /// booleans, so the names are kept here.
    pub class_restrictions: BTreeMap<String, String>,
    /// Mods for the player's mod database itself (Widowhail's multiplier).
    pub player_mods: Vec<Mod>,
    /// Necromantic Aegis: the shield's mods, which go to minions (PoB's `env.aegisModList`).
    pub aegis_mods: Option<ModList>,
    /// The Necromantic Aegis shield itself (`env.aegisItem`), which minions count as their
    /// "Weapon 3".
    pub aegis_item: Option<ParsedItem>,
    /// The Iron Mass's mods for its minions (`env.theIronMass`).
    pub iron_mass_mods: Option<ModList>,
    /// The Dancing Dervish's mods for its weapon (`env.weaponModList1`).
    pub dervish_mods: Option<ModList>,
    /// Multipliers for the player's mod database itself (The Adorned's corrupted jewel effect).
    pub player_multipliers: BTreeMap<String, f64>,
    /// Jewels in the tree with a radius (PoB's `env.radiusJewelList`).
    pub radius_jewels: Vec<crate::tree::RadiusJewel>,
    /// Unallocated nodes in the radius of conversion and threshold jewels
    /// (`env.extraRadiusNodeList`).
    pub extra_radius_nodes: BTreeSet<u32>,
    /// The labels of slots whose item can take more anoints, like "Amulet" or
    /// "Amulet (2 missing)" (PoB's `env.itemWarnings.missingAnointWarning`).
    pub missing_anoints: Vec<String>,
    /// Jewels left out for their limit, by limit name (`jewelLimitWarning`).
    pub jewel_limit_warnings: Vec<String>,
    /// Slots with more gems socketed than sockets (`socketLimitWarning`).
    pub socket_limit_warnings: Vec<String>,
}

/// How many more anoints an item can take (PoB's `ItemsTab:getMissingAnointCount`): amulets
/// and items that "can be anointed" take one, or up to four with extra enchantments.
fn missing_anoints(ctx: &LoadContext<'_>, item: &ParsedItem) -> usize {
    let Some(base) = ctx.items.bases.get(base_name(item)) else { return 0 };
    let anointable = base.cannot_be_anointed != Some(true)
        && base.sub_type.as_deref() != Some("Talisman")
        && (item.can_be_anointed == Some(true) || base.item_type == "Amulet");
    if !anointable {
        return 0;
    }
    let max = if item.can_have_four_enchants == Some(true) {
        4
    } else if item.can_have_three_enchants == Some(true) {
        3
    } else if item.can_have_two_enchants == Some(true) {
        2
    } else {
        1
    };
    // PoB's `getAnoint`: lines with "Allocates <name>", or a Putrid Seed's grown passives.
    let blightcore = base.sub_type.as_deref() == Some("Blightcore");
    let anoints = [
        &item.enchant_mod_lines,
        &item.scourge_mod_lines,
        &item.implicit_mod_lines,
        &item.explicit_mod_lines,
        &item.crucible_mod_lines,
    ]
    .into_iter()
    .flatten()
    .filter(|m| {
        // Lua's `line:find("Allocates ([a-zA-Z ]+)")`: "Allocates " and a letter or space.
        let allocates = m.line.match_indices("Allocates ").any(|(i, s)| {
            m.line[i + s.len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == ' ')
        });
        allocates
            || (blightcore && {
                let lower = m.line.to_lowercase();
                lower.strip_prefix("1 added passive skill is ").is_some_and(|rest| !rest.is_empty())
            })
    })
    .count();
    max - anoints.min(max)
}

/// The skills an item grants (PoB's `item.grantedSkills`, into `env.grantedSkillsItems`), and
/// whether monsters it kills can explode (`CanExplode` on its base list, into
/// `env.explodeSources`).
fn granted_and_explode(out: &mut ItemSetup, item: &ParsedItem, slot: &str) {
    let Some(mods) = &item.mods else { return };
    for g in &mods.granted_skills {
        let Some(skill_id) = &g.skill_id else { continue };
        out.granted_skills.push(crate::skills::GrantedSkill {
            skill_id: skill_id.clone(),
            level: g.level.unwrap_or(1),
            no_supports: g.no_supports,
            triggered: g.triggered,
            trigger_chance: g.trigger_chance,
            source: g.source.clone(),
            slot: Some(slot.to_string()),
            from_item: true,
            item_requirement: g.item_requirement.clone(),
        });
    }
    let explodes = mods.base_mods.iter().any(|m| {
        m.name.as_str() == "CanExplode" && matches!(m.value, pob_mods::ModValue::Bool(true))
    });
    if explodes {
        out.explode_sources.push(item.mod_source());
    }
}

/// An item's mod list for a slot (PoB's `item.modList or item.slotModList[slot.slotNum]`).
pub(crate) fn src_list(item: &ParsedItem, num: Option<usize>) -> Vec<Mod> {
    let Some(mods) = &item.mods else { return Vec::new() };
    if mods.per_slot {
        num.and_then(|n| mods.slot_mods.get(n.wrapping_sub(1))).cloned().unwrap_or_default()
    } else {
        mods.slot_mods.first().cloned().unwrap_or_default()
    }
}

/// Whether a mod applies to gems socketed in the item (a `SocketedIn` tag).
fn is_socketed_in(m: &Mod) -> bool {
    m.tags.iter().any(|t| matches!(t, Tag::SocketedIn { .. }))
}

pub(crate) fn item_type(item: &ParsedItem) -> &str {
    item.item_type.as_deref().unwrap_or("")
}

fn base_name(item: &ParsedItem) -> &str {
    item.base_name.as_deref().unwrap_or("")
}

/// A base's sub-type (e.g. "Abyss" for abyss jewels, "Life" for life flasks).
fn sub_type<'c>(ctx: &'c LoadContext<'_>, item: &ParsedItem) -> Option<&'c str> {
    ctx.items.bases.get(base_name(item)).and_then(|b| b.sub_type.as_deref())
}

/// A number from an item data table.
pub(crate) fn data_num(map: &BTreeMap<String, Value>, key: &str) -> f64 {
    map.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Adds to a multiplier.
fn add_multiplier(db: &mut ModDb, name: &str, value: f64) {
    *db.multipliers.entry(Var::new(name)).or_insert(0.0) += value;
}

/// PoB's `ModList:MergeMod` into a plain list: adds a `BASE`/`INC`/`MORE` value to the same mod
/// already there, else appends (unless `skip_non_additive`).
fn merge_into(list: &mut ModList, m: Mod, skip_non_additive: bool) {
    list.merge_mod(m, skip_non_additive);
}

/// The item part of PoB's `calcs.initEnv`.
///
/// `initial_nodes` is PoB's `env.initialNodeModDB`: the allocated nodes' mods with their
/// keystones merged. `view` is the build's tree (for jewel sockets). `extra_funcs` are the
/// `ExtraJewelFunc` mods passives give, found by a first pass (PoB then runs setup again).
pub fn equip_items(
    build: &Build,
    ctx: &LoadContext<'_>,
    initial_nodes: &ModList,
    view: Option<&crate::tree::TreeView<'_>>,
    extra_funcs: Option<&ModList>,
    calc_override: &crate::env::CalcOverride,
    energy_blade: bool,
) -> ItemSetup {
    let mut out = ItemSetup::default();
    let rep = calc_override.rep_slot.as_ref();
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let tree_version = spec.map_or("", |s| s.tree_version.as_str());
    let set = build
        .items
        .item_sets
        .iter()
        .find(|s| s.id == build.items.active_item_set)
        .or_else(|| build.items.item_sets.first());
    let use_second = set.and_then(|s| s.use_second_weapon_set).unwrap_or(false);
    let nodes = ModQuery::new(initial_nodes);
    let extra_ring = nodes.flag(None, &names(&["AdditionalRingSlot"]));
    let sockets = ctx.tree(&ctx.latest_tree).map(|t| tree_sockets(&t)).unwrap_or_default();
    let slots = ordered_slots(&sockets);
    let mut jewel_limits: BTreeMap<String, f64> = BTreeMap::new();

    // First pass: the item in each slot, after the slot rules.
    let mut items: BTreeMap<String, ParsedItem> = BTreeMap::new();
    let mut life_flask_recovery: Option<f64> = None;
    for slot in &slots {
        if let Some(socket) = slot.node {
            // A jewel socket counts when allocated; its item comes from the tree spec.
            let item = match rep {
                Some((name, item)) if *name == slot.name => item.as_ref(),
                _ => spec
                    .and_then(|s| s.jewels.get(&socket))
                    .and_then(|id| build.items.items.get(id)),
            };
            // PoB lists granted skills and explosions before checking the socket.
            if let Some(item) = item {
                granted_and_explode(&mut out, item, &slot.name);
            }
            let Some(view) = view.filter(|v| v.allocated(socket)) else { continue };
            let Some(item) = item else { continue };
            if !socket_jewel(
                build,
                ctx,
                view,
                socket,
                item,
                extra_funcs,
                &mut jewel_limits,
                &mut out,
            ) {
                continue;
            }
            items.insert(slot.name.clone(), item.clone());
            continue;
        }
        let name = slot.name.as_str();
        if matches!(name, "Graft 1" | "Graft 2") && !tree_version.contains("3_27") {
            continue;
        }
        if matches!(name, "Head" | "Body" | "Arm" | "Leg") && !tree_version.contains("3_30") {
            continue;
        }
        if name == "Ring 3" && !extra_ring {
            continue;
        }
        // A calculation's override puts its item in one slot; a two-handed weapon put in the
        // main hand empties the off hand (PoB's check for bows reads a variable that is still
        // nil there, so a bow never does).
        if let Some((rep_name, Some(rep_item))) = rep
            && rep_name.starts_with("Weapon 1")
            && name.starts_with("Weapon 2")
            && matches!(
                item_type(rep_item),
                "Staff" | "Two Handed Sword" | "Two Handed Axe" | "Two Handed Mace"
            )
        {
            continue;
        }
        let item = match rep {
            Some((rep_name, rep_item)) if rep_name == name => rep_item.as_ref(),
            _ => set
                .and_then(|s| s.slots.get(name))
                .filter(|d| d.item_id != 0)
                .and_then(|d| build.items.items.get(&d.item_id)),
        };
        // Skills granted by the item and explosions count even in the other weapon set.
        if let Some(item) = item {
            granted_and_explode(&mut out, item, name);
        }
        if let Some(ws) = slot.weapon_set
            && ws != if use_second { 2 } else { 1 }
        {
            continue;
        }
        // The second weapon set's slots count under the main names.
        let slot_name = if slot.weapon_set == Some(2) && use_second {
            name.replace(" Swap", "")
        } else {
            name.into()
        };
        let Some(item) = item else { continue };
        if item_type(item) == "Flask"
            && sub_type(ctx, item) == Some("Life")
            && let Some(fd) = item.mods.as_ref().and_then(|m| m.flask_data.as_ref())
        {
            // Kept even if the slot is disabled later.
            let total = data_num(fd, "lifeTotal");
            life_flask_recovery = Some(life_flask_recovery.unwrap_or(0.0).max(total));
        }
        items.insert(slot_name, item.clone());
    }
    if let Some(v) = life_flask_recovery {
        out.db.multipliers.insert(Var::new("LifeFlaskRecovery"), v);
    }
    disable_items(build, &slots, initial_nodes, &mut items);
    // Slots whose item can take more anoints (PoB's `itemWarnings.missingAnointWarning`). A
    // swap slot's label is its main slot's name.
    for slot in &slots {
        if let Some(item) = items.get(&slot.name) {
            let missing = missing_anoints(ctx, item);
            if missing > 0 {
                let mut label = slot.name.trim_end_matches(" Swap").to_string();
                if missing > 1 {
                    label = format!("{label} ({missing} missing)");
                }
                out.missing_anoints.push(label);
            }
        }
    }

    // Gloves and boots bonus effects count passives, the config tab's mods and Wickerman items.
    let mut bonus_db = ModDb::new();
    bonus_db.add_list(initial_nodes.mods.iter().cloned());
    bonus_db.add_list(build.config_mods.mods.mods.iter().cloned());
    for item in items.values().filter(|i| item_type(i) == "Viscera") {
        for m in item.mods.iter().flat_map(|m| m.slot_mods.first()).flatten() {
            if matches!(m.name.as_str(), "EffectOfBonusesFromGloves" | "EffectOfBonusesFromBoots") {
                bonus_db.add_mod(m.clone());
            }
        }
    }
    let bonus_mod = |name: &str| {
        let q = ModQuery::new(&bonus_db);
        let n = names(&[name]);
        (1.0 + q.sum(ModType::Inc, None, &n) / 100.0) * q.more(None, &n)
    };
    let gloves_mod = bonus_mod("EffectOfBonusesFromGloves");
    let boots_mod = bonus_mod("EffectOfBonusesFromBoots");

    for slot in &slots {
        let name = slot.name.as_str();
        let Some(item) = items.get(name).cloned() else { continue };
        let ty = item_type(&item).to_string();
        // The number in the slot's name, like Lua's `tonumber(slotName:match("%d+")) or 0`.
        let slot_num = || {
            let digits: String = name
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse().unwrap_or(0)
        };
        let active = set.and_then(|s| s.slots.get(name)).is_some_and(|d| d.active);
        if ty == "Flask" {
            let cond = format!("Have{}", base_name(&item).split_whitespace().collect::<String>());
            out.db.conditions.insert(Var::new(&cond), true);
            let flask = ctx.items.bases.get(base_name(&item)).and_then(|b| b.flask.as_ref());
            out.flasks.push(SlotFlask {
                slot: slot_num(),
                item: item.clone(),
                active,
                life: flask.is_some_and(|f| f.life.is_some()),
                mana: flask.is_some_and(|f| f.mana.is_some()),
            });
            if sub_type(ctx, &item) == Some("Life") {
                let charges = item
                    .mods
                    .as_ref()
                    .and_then(|m| m.flask_data.as_ref())
                    .map_or(0.0, |fd| data_num(fd, "chargesMax"));
                let key = Var::new("LifeFlaskCharges");
                if charges > out.db.multipliers.get(&key).copied().unwrap_or(0.0) {
                    out.db.multipliers.insert(key, charges);
                }
            }
            continue;
        }
        if ty == "Tincture" {
            out.tinctures.push(SlotFlask {
                slot: slot_num(),
                item: item.clone(),
                active,
                life: false,
                mana: false,
            });
            continue;
        }
        let mut scale = 1.0;
        let is_abyss = ty == "Jewel" && sub_type(ctx, &item) == Some("Abyss");
        if is_abyss && let Some(parent) = &slot.parent {
            // The parent item needs enough abyssal sockets.
            match out.items.get(parent) {
                Some(p) if p.abyssal_socket_count as usize >= slot.num.unwrap_or(0) => {
                    scale = p.mods.as_ref().map_or(1.0, |m| m.socketed_jewel_effect_modifier);
                }
                _ => continue,
            }
        }
        // Split Personality: stronger the further its socket is from the class start.
        if let (Some(socket), Some(view)) = (slot.node, view)
            && ty == "Jewel"
            && let Some(inc) = item
                .mods
                .as_ref()
                .and_then(|m| m.jewel_data.as_ref())
                .and_then(|j| j.values.get("jewelIncEffectFromClassStart"))
                .and_then(Value::as_f64)
        {
            let distance = view.spec.spec.distance_to_class_start(&view.graph, socket);
            scale += f64::from(distance) * (inc / 100.0);
        }
        out.items.insert(name.to_string(), item.clone());
        let src = src_list(&item, slot.num);
        if let Some(mods) = &item.mods {
            out.requirements.push(Requirement {
                slot: name.to_string(),
                name: item.name.clone(),
                str_: mods.str_mod,
                dex: mods.dex_mod,
                int: mods.int_mod,
            });
        }
        if is_abyss {
            abyss_counts(&mut out.db, &item, slot);
        }
        let blade = (energy_blade && matches!(name, "Weapon 1" | "Weapon 2"))
            .then(|| energy_blade_item(ctx, &item))
            .flatten();
        if let Some(blade) = blade {
            // The weapon's own mods don't count, only its place, sockets and counts do.
            items.insert(name.to_string(), blade.clone());
            out.items.insert(name.to_string(), blade);
        } else {
            merge_item_mods(
                &mut out,
                &items,
                &item,
                slot,
                src,
                scale,
                gloves_mod,
                boots_mod,
                initial_nodes,
                sub_type(ctx, &item) == Some("Charm"),
            );
        }
        if let Some(class) = &item.class_restriction
            && !class.is_empty()
        {
            let title = item.title.as_deref().unwrap_or("").replace(' ', "");
            out.db.conditions.insert(Var::new(&title), true);
            out.class_restrictions.insert(title, class.clone());
        }
        if !matches!(ty.as_str(), "Jewel" | "Flask" | "Tincture" | "Graft" | "Viscera") {
            // The gems socketed in this slot: enabled gems of the slot's own enabled groups
            // (not the groups PoB adds for granted skills).
            let gems: Vec<&pob_data::raw::RawGem> = build
                .skills
                .sets
                .iter()
                .find(|s| s.id == build.skills.active_skill_set)
                .into_iter()
                .flat_map(|s| &s.groups)
                .filter(|g| g.source.is_none() && g.enabled && g.slot.as_deref() == Some(name))
                .flat_map(|g| &g.gems)
                .filter(|gem| gem.enabled)
                .filter_map(|gem| gem.gem_id.as_deref().and_then(|id| ctx.skills.gems.get(id)))
                .collect();
            if item_counts(&mut out.db, &item, name, &gems) {
                out.socket_limit_warnings.push(name.to_string());
            }
        }
    }
    // The config tab can set the empty socket counts.
    for color in ["Red", "Green", "Blue", "White"] {
        let key = format!("overrideEmpty{color}Sockets");
        if let Some(pob_build::model::ConfigValue::Number(n)) = config_input(build, &key) {
            out.db.multipliers.insert(Var::new(&format!("Empty{color}SocketsInAnySlot")), *n);
        }
    }
    if let Some(item) = &calc_override.toggle_flask {
        toggle_flask(ctx, item, &mut out);
    }
    out
}

/// Switches a flask or tincture on or off for a comparison. One without a slot is added; it has
/// no neighbours and comes before the others, as in PoB.
fn toggle_flask(ctx: &LoadContext<'_>, item: &ParsedItem, out: &mut ItemSetup) {
    let list = if item_type(item) == "Tincture" { &mut out.tinctures } else { &mut out.flasks };
    if let Some(f) = list.iter_mut().find(|f| item.id.is_some() && f.item.id == item.id) {
        f.active = !f.active;
        return;
    }
    let flask = ctx.items.bases.get(base_name(item)).and_then(|b| b.flask.as_ref());
    let added = SlotFlask {
        slot: 0,
        item: item.clone(),
        active: true,
        life: flask.is_some_and(|f| f.life.is_some()),
        mana: flask.is_some_and(|f| f.mana.is_some()),
    };
    // After any other flasks without a slot (there is only ever one), before the slots'.
    list.insert(0, added);
}

/// An item as mod tags see it (`ItemCondition`): a wrapper, because Rust only lets a crate
/// implement another crate's trait for its own types.
#[derive(Debug)]
struct ItemRef(ParsedItem);

impl pob_mods::ItemView for ItemRef {
    fn name(&self) -> &str {
        &self.0.name
    }
    fn rarity(&self) -> &str {
        &self.0.rarity
    }
    fn item_type(&self) -> &str {
        item_type(&self.0)
    }
    fn corrupted(&self) -> bool {
        self.0.corrupted == Some(true)
    }
    fn shaper(&self) -> bool {
        self.0.influences.iter().any(|i| i == "shaper")
    }
    fn elder(&self) -> bool {
        self.0.influences.iter().any(|i| i == "elder")
    }
    fn find_modifier_substring(&self, _substring: &str, _slot: &str) -> bool {
        // TODO: PoB's `Item:FindModifierSubstring` (with its special tag tables).
        false
    }
}

/// A jewel in a tree socket: The Adorned's multipliers, jewel limits, and the jewel's radius
/// functions. Returns `false` when a jewel limit keeps it out.
#[allow(clippy::too_many_arguments)]
fn socket_jewel(
    build: &Build,
    ctx: &LoadContext<'_>,
    view: &crate::tree::TreeView<'_>,
    socket: u32,
    item: &ParsedItem,
    extra_funcs: Option<&ModList>,
    limits: &mut BTreeMap<String, f64>,
    out: &mut ItemSetup,
) -> bool {
    use crate::tree::{RadiusFunc, RadiusJewel};
    let jewel_data = item.mods.as_ref().and_then(|m| m.jewel_data.as_ref());
    let value = |key: &str| jewel_data.and_then(|j| j.values.get(key)).and_then(Value::as_f64);
    if item_type(item) == "Jewel" && item.name.contains("The Adorned, Crimson Jewel") {
        for (key, mult) in [
            ("corruptedMagicJewelIncEffect", "CorruptedMagicJewelEffect"),
            ("corruptedRareJewelIncEffect", "CorruptedRareJewelEffect"),
        ] {
            if let Some(v) = value(key) {
                out.player_multipliers.insert(mult.to_string(), v / 100.0);
            }
        }
    }
    let ignore_limits = matches!(config_input(build, "ignoreJewelLimits"),
        Some(v) if !matches!(v, pob_build::model::ConfigValue::Bool(false)));
    if let Some(limit) = item.limit
        && !ignore_limits
    {
        let key = if sub_type(ctx, item) == Some("Timeless") {
            "Historic".to_string()
        } else {
            item.title.clone().unwrap_or_default()
        };
        let count = limits.entry(key.clone()).or_insert(0.0);
        if *count >= limit {
            out.jewel_limit_warnings.push(key);
            return false;
        }
        *count += 1.0;
    }
    let has_extra = extra_funcs.is_some_and(|l| !l.mods.is_empty());
    if item.jewel_radius_index.is_none() && !has_extra {
        return true;
    }
    let radius_nodes = |index: Option<usize>| {
        index.and_then(|i| view.tree.graph.radius.socket(socket, i)).cloned().unwrap_or_default()
    };
    let mut funcs: Vec<(String, RadiusFunc, Option<usize>)> = jewel_data
        .map(|j| {
            j.funcs
                .iter()
                .filter_map(|f| match f {
                    ListValue::JewelFunc(r) => Some((
                        r.kind.clone(),
                        RadiusFunc::Jewel(r.clone()),
                        item.jewel_radius_index,
                    )),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    if funcs.is_empty() {
        funcs.push(("Self".into(), RadiusFunc::Default, item.jewel_radius_index));
    }
    // Passives' extra functions for this jewel ("Non-Unique jewels cause ..."), with the radius
    // their label names.
    if let Some(list) = extra_funcs {
        let cfg = pob_mods::ModCfg {
            item: Some(std::sync::Arc::new(ItemRef(item.clone()))),
            ..Default::default()
        };
        for v in ModQuery::new(list).list(Some(&cfg), &names(&["ExtraJewelFunc"])) {
            if let pob_mods::ModValue::List(l) = v
                && let ListValue::ExtraJewelFunc(r) = *l
            {
                let index =
                    pob_tree::JEWEL_RADII.iter().position(|d| d.label == r.radius).map(|i| i + 1);
                funcs.push((r.kind.clone(), RadiusFunc::Extra(r), index));
            }
        }
    }
    for (kind, func, index) in funcs {
        let nodes = radius_nodes(index);
        if kind != "Self" {
            out.extra_radius_nodes.extend(nodes.iter().filter(|n| !view.allocated(**n)));
        }
        out.radius_jewels.push(RadiusJewel { socket, nodes, kind, func });
    }
    true
}

/// A config tab input of the active config set.
fn config_input<'b>(build: &'b Build, name: &str) -> Option<&'b pob_build::model::ConfigValue> {
    build.config.sets.get(&build.config.active_config_set).and_then(|s| s.input.get(name))
}

/// Items that disable other slots ("can't use helmets"): every other item along a chain of
/// disablers is switched off.
fn disable_items(
    build: &Build,
    slots: &[Slot],
    initial_nodes: &ModList,
    items: &mut BTreeMap<String, ParsedItem>,
) {
    if matches!(config_input(build, "ignoreItemDisablers"), Some(v) if !matches!(v, pob_build::model::ConfigValue::Bool(false)))
    {
        return;
    }
    // Disabler → disabled slot, and back.
    let mut disablers: BTreeMap<String, String> = BTreeMap::new();
    let mut disabled: BTreeMap<String, String> = BTreeMap::new();
    let disables = |m: &Mod| {
        m.tags.iter().find_map(|t| match t {
            Tag::DisablesItem { slot_name, exclude_item_type } => {
                Some((slot_name.clone(), exclude_item_type.clone()))
            }
            _ => None,
        })
    };
    let excluded = |items: &BTreeMap<String, ParsedItem>, slot: &str, exclude: &Option<String>| {
        exclude.as_ref().is_some_and(|ex| items.get(slot).is_some_and(|i| item_type(i) == ex))
    };
    // The tree first (no anointable node disables an item today).
    let tree_rows = ModQuery::new(initial_nodes).tabulate(
        Some(ModType::NumericFlag),
        Some(&pob_mods::ModCfg { source: Some("Tree".into()), ..Default::default() }),
        &names(&["CanNotUseItem"]),
    );
    for row in tree_rows {
        if let Some((slot, exclude)) = disables(row.m) {
            if excluded(items, &slot, &exclude) {
                continue;
            }
            let source = row.m.source.to_string();
            disablers.insert(source.clone(), slot.clone());
            disabled.insert(slot, source);
        }
    }
    for slot in slots {
        let Some(item) = items.get(&slot.name) else { continue };
        for m in src_list(item, slot.num) {
            if let Some((target, exclude)) = disables(&m) {
                if !excluded(items, &target, &exclude) {
                    disablers.insert(slot.name.clone(), target.clone());
                    disabled.insert(target, slot.name.clone());
                }
            }
        }
    }
    // Along each chain, every other item is disabled, starting from the second.
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut truly_disabled: BTreeSet<String> = BTreeSet::new();
    for start in disablers.keys() {
        if visited.contains(start) {
            continue;
        }
        // Back to the start of the chain.
        let mut slot = start.clone();
        let mut chain: BTreeSet<String> = BTreeSet::from([start.clone()]);
        while let Some(prev) = disabled.get(&slot) {
            slot = prev.clone();
            if !chain.insert(slot.clone()) {
                break;
            }
        }
        loop {
            visited.insert(slot.clone());
            let Some(next) = disablers.get(&slot) else { break };
            slot = next.clone();
            visited.insert(slot.clone());
            truly_disabled.insert(slot.clone());
            match disablers.get(&slot) {
                Some(next) if !visited.contains(next) => slot = next.clone(),
                _ => break,
            }
        }
    }
    for slot in truly_disabled {
        items.remove(&slot);
    }
}

/// Abyss jewel conditions and counts.
fn abyss_counts(db: &mut ModDb, item: &ParsedItem, slot: &Slot) {
    let base = base_name(item).replace(' ', "");
    let cond = format!("Have{base}");
    if db.conditions.get(&Var::new(&cond)).copied() != Some(true) {
        db.conditions.insert(Var::new(&cond), true);
        add_multiplier(db, "AbyssJewelType", 1.0);
    }
    if let Some(parent) = &slot.parent {
        db.conditions.insert(Var::new(&format!("{cond}In{parent}")), true);
        add_multiplier(db, &format!("{base}In{parent}"), 1.0);
    }
    add_multiplier(db, "AbyssJewel", 1.0);
    let rarity = match item.rarity.as_str() {
        "NORMAL" => Some("NormalAbyssJewels"),
        "MAGIC" => Some("MagicAbyssJewels"),
        "RARE" => Some("RareAbyssJewels"),
        "UNIQUE" | "RELIC" => Some("UniqueAbyssJewels"),
        _ => None,
    };
    if let Some(r) = rarity {
        add_multiplier(db, r, 1.0);
    }
    add_multiplier(db, &base, 1.0);
}

/// PoB's item counts: rarity, influences, the item type and ring bases, and sockets.
///
/// Returns whether more gems are socketed than the item has sockets for.
fn item_counts(
    db: &mut ModDb,
    item: &ParsedItem,
    slot: &str,
    gems: &[&pob_data::raw::RawGem],
) -> bool {
    let key = match item.rarity.as_str() {
        "UNIQUE" | "RELIC" => {
            if item.foulborn {
                add_multiplier(db, "FoulbornUniqueItem", 1.0);
            }
            "UniqueItem"
        }
        "RARE" => "RareItem",
        "MAGIC" => "MagicItem",
        _ => "NormalItem",
    };
    add_multiplier(db, key, 1.0);
    db.conditions.insert(Var::new(&format!("{key}In{slot}")), true);
    let has = |prop: &str| match prop {
        "corrupted" => item.corrupted == Some(true),
        _ => item.influences.iter().any(|i| i == prop),
    };
    for (mult, prop) in INFLUENCE_COUNTS {
        if has(prop) {
            add_multiplier(db, mult, 1.0);
        } else {
            add_multiplier(db, &format!("Non{mult}"), 1.0);
        }
    }
    if has("shaper") || has("elder") {
        add_multiplier(db, "ShaperOrElderItem", 1.0);
    }
    // e.g. "Two Handed Sword" → "SwordItem", "Body Armour" → "BodyArmourItem".
    let compact = item_type(item).replace(' ', "");
    let ty = compact.find("Handed").map_or(compact.as_str(), |i| &compact[i + "Handed".len()..]);
    add_multiplier(db, &format!("{ty}Item"), 1.0);
    if item_type(item) == "Ring" {
        add_multiplier(db, &format!("{}Equipped", base_name(item).replace(' ', "")), 1.0);
    }
    // Sockets: gems socketed in the item come from socket groups.
    let socketed_gems = gems.len();
    let mut empty: BTreeMap<&str, f64> =
        BTreeMap::from([("R", 0.0), ("G", 0.0), ("B", 0.0), ("W", 0.0)]);
    let mut gem_sockets = 0usize;
    for (i, socket) in item.sockets.iter().enumerate() {
        if let Some(count) = empty.get_mut(socket.color.as_str()) {
            gem_sockets += 1;
            if i + 1 > socketed_gems {
                *count += 1.0;
            }
        }
    }
    // Only the gems that fit in the item's sockets count.
    let fitting = &gems[..gem_sockets.min(socketed_gems)];
    let tag = |g: &pob_data::raw::RawGem, t: &str| g.tags.get(t).copied().unwrap_or(false);
    let count =
        |f: &dyn Fn(&pob_data::raw::RawGem) -> bool| fitting.iter().filter(|g| f(g)).count() as f64;
    let values = [
        ("SocketedGemsIn", fitting.len() as f64),
        ("SocketedRedGemsIn", count(&|g| tag(g, "strength"))),
        ("SocketedGreenGemsIn", count(&|g| tag(g, "dexterity"))),
        ("SocketedBlueGemsIn", count(&|g| tag(g, "intelligence"))),
        ("SocketedSkillGemsIn", count(&|g| !tag(g, "support"))),
    ];
    for (mult, value) in values {
        db.multipliers.insert(Var::new(&format!("{mult}{slot}")), value);
    }
    let empty_total: f64 = empty.values().sum();
    db.multipliers
        .insert(Var::new(&format!("EmptySocketIn{slot}")), (gem_sockets as f64).min(empty_total));
    for (color, name) in [("R", "Red"), ("G", "Green"), ("B", "Blue"), ("W", "White")] {
        add_multiplier(db, &format!("Empty{name}SocketsInAnySlot"), empty[color]);
    }
    socketed_gems > gem_sockets
}

/// Influence and corruption counts: multiplier → the item property.
const INFLUENCE_COUNTS: [(&str, &str); 7] = [
    ("CorruptedItem", "corrupted"),
    ("ShaperItem", "shaper"),
    ("ElderItem", "elder"),
    ("WarlordItem", "adjudicator"),
    ("HunterItem", "basilisk"),
    ("CrusaderItem", "crusader"),
    ("RedeemerItem", "eyrie"),
];

/// Adds an item's mods to the item mod database, with PoB's special cases.
#[allow(clippy::too_many_arguments)]
fn merge_item_mods(
    out: &mut ItemSetup,
    items: &BTreeMap<String, ParsedItem>,
    item: &ParsedItem,
    slot: &Slot,
    src: Vec<Mod>,
    scale: f64,
    gloves_mod: f64,
    boots_mod: f64,
    initial_nodes: &ModList,
    is_charm: bool,
) {
    let name = slot.name.as_str();
    let ty = item_type(item);
    // The Adorned: corrupted magic or rare jewels in tree sockets get more effect.
    let rarity = {
        let mut chars = item.rarity.chars();
        chars.next().map_or(String::new(), |c| c.to_string() + &chars.as_str().to_lowercase())
    };
    let adorned = out.player_multipliers.get(&format!("Corrupted{rarity}JewelEffect")).copied();
    let adorned = adorned.filter(|_| {
        ty == "Jewel" && item.corrupted == Some(true) && slot.node.is_some() && !is_charm
    });
    let db = &mut out.db;
    let quiver_inc_from_tree = ModQuery::new(initial_nodes).sum(
        ModType::Inc,
        None,
        &names(&["EffectOfBonusesFromQuiver"]),
    );
    let weapon1 = items.get("Weapon 1");
    if ty == "Shield" && necromantic_aegis(initial_nodes) {
        // Necromantic Aegis: the shield's mods go to minions, apart from those for socketed gems.
        let mut aegis = ModList::new();
        for m in src {
            if is_socketed_in(&m) {
                db.scale_add_mod(m, scale, false);
            } else {
                aegis.scale_add_mod(m, scale, false);
            }
        }
        out.aegis_mods = Some(aegis);
        out.aegis_item = Some(item.clone());
    } else if name == "Weapon 1" && item.name == "The Iron Mass, Gladius" {
        // The Iron Mass: everything applies to the player too.
        let mut iron = ModList::new();
        for m in src {
            if !is_socketed_in(&m) {
                iron.scale_add_mod(m.clone(), scale, false);
            }
            db.scale_add_mod(m, scale, false);
        }
        out.iron_mass_mods = Some(iron);
    } else if name == "Weapon 1"
        && item
            .mods
            .as_ref()
            .and_then(|m| m.granted_skills.first())
            .is_some_and(|g| g.skill_id.as_deref() == Some("UniqueAnimateWeapon"))
    {
        // The Dancing Dervish: its mods go to the animated weapon.
        let mut dervish = ModList::new();
        for m in src {
            if is_socketed_in(&m) {
                db.scale_add_mod(m, scale, false);
            } else {
                dervish.scale_add_mod(m, scale, false);
            }
        }
        out.dervish_mods = Some(dervish);
    } else if item.name.contains("Kalandra's Touch") {
        kalandras_touch(db, items, item, slot, src, scale);
    } else if ty == "Quiver"
        && (weapon1.is_some_and(|w| w.name.contains("Widowhail")) || quiver_inc_from_tree > 0.0)
    {
        // PoB writes `1 + (weapon and weaponInc + treeInc or 100) / 100`. The `or 100` (no main
        // hand weapon) can't happen: a quiver only goes in the off hand with a bow.
        let inc = match weapon1 {
            Some(w) => {
                let base = w.mods.as_ref().map(|m| m.base_mods.clone()).unwrap_or_default();
                let mut list = ModList::new();
                list.add_list(base);
                ModQuery::new(&list).sum(ModType::Inc, None, &names(&["EffectOfBonusesFromQuiver"]))
                    + quiver_inc_from_tree
            }
            None => 100.0,
        };
        let widowhail = 1.0 + inc / 100.0;
        out.player_mods.push(
            Mod::new("WidowHailMultiplier", ModType::Base, widowhail).with_source("Widowhail"),
        );
        let mut combined = ModList::new();
        for m in src {
            merge_into(&mut combined, m, false);
        }
        db.scale_add_list(combined.mods, scale * widowhail, false);
    } else if let Some(mult) = adorned {
        let mut combined = ModList::new();
        for m in src {
            merge_into(&mut combined, m, false);
        }
        db.scale_add_list(combined.mods, scale + mult, false);
    } else if (ty == "Gloves" && gloves_mod != 1.0) || (ty == "Boots" && boots_mod != 1.0) {
        // Increased or reduced effect of the gloves' or boots' bonuses.
        let bonus = if ty == "Gloves" { gloves_mod } else { boots_mod } - 1.0;
        let mut combined = ModList::new();
        for m in src {
            merge_into(&mut combined, m, false);
        }
        let mut scaled = ModList::new();
        scaled.scale_add_list(combined.mods.clone(), bonus, false);
        for m in scaled.mods {
            merge_into(&mut combined, m, true);
        }
        db.add_list(combined.mods);
    } else {
        db.scale_add_list(src, scale, false);
    }
}

/// Whether Necromantic Aegis is allocated (PoB checks node 45175 by name).
fn necromantic_aegis(initial_nodes: &ModList) -> bool {
    initial_nodes.mods.iter().any(|m| {
        m.name.as_str() == "Keystone"
            && matches!(&m.value, pob_mods::ModValue::List(l)
                if matches!(l.as_ref(), pob_mods::ListValue::Str(s) if s == "Necromantic Aegis"))
            && m.source.to_string().contains("45175")
    })
}

/// Kalandra's Touch copies the other ring's mods (with its own source) and counts as it.
fn kalandras_touch(
    db: &mut ModDb,
    items: &BTreeMap<String, ParsedItem>,
    item: &ParsedItem,
    slot: &Slot,
    src: Vec<Mod>,
    scale: f64,
) {
    let other_slot = match slot.name.as_str() {
        "Ring 1" => Some("Ring 2"),
        "Ring 2" => Some("Ring 1"),
        _ => None,
    };
    let source = pob_mods::ModSource::parse(&item.mod_source());
    if let Some(other) = other_slot.and_then(|s| items.get(s))
        && !other.name.contains("Kalandra's Touch")
    {
        // PoB reads the other ring's list for this ring's slot number.
        for m in src_list(other, slot.num) {
            if is_socketed_in(&m) {
                continue;
            }
            let mut copy = m.clone();
            copy.set_source(source.clone());
            db.scale_add_mod(copy, scale, false);
        }
        let has = |prop: &str| match prop {
            "corrupted" => other.corrupted == Some(true),
            _ => other.influences.iter().any(|i| i == prop),
        };
        for (mult, prop) in INFLUENCE_COUNTS {
            if has(prop) {
                add_multiplier(db, mult, 1.0);
                add_multiplier(db, &format!("Non{mult}"), -1.0);
            }
        }
        if has("elder") || has("shaper") {
            add_multiplier(db, "ShaperOrElderItem", 1.0);
        }
        add_multiplier(db, &format!("{}Equipped", base_name(other).replace(' ', "")), 1.0);
    }
    // Only granted skill mods work on the ring itself (most likely a game bug).
    for m in src {
        if m.name.as_str() == "ExtraSkill" {
            db.scale_add_mod(m, scale, false);
        }
    }
}

/// The blade Energy Blade turns a weapon into: a plain one- or two-handed sword that keeps the
/// weapon's sockets. `None` for bows and items that aren't weapons, which stay as they are.
fn energy_blade_item(ctx: &LoadContext<'_>, item: &ParsedItem) -> Option<ParsedItem> {
    let data = item.mods.as_ref()?.weapon_data.first()?;
    let ty = data.get("type").and_then(Value::as_str).filter(|t| *t != "Bow")?;
    let (one_hand, _, _) = crate::active_skill::weapon_type_info(ty)?;
    let name = if one_hand { "Energy Blade One Handed" } else { "Energy Blade Two Handed" };
    let mut blade =
        pob_items::parse_item(&format!("Rarity: NORMAL\n{name}"), None, false, &ctx.items);
    blade.build_mod_list(&ctx.items);
    blade.sockets.clone_from(&item.sockets);
    blade.abyssal_socket_count = item.abyssal_socket_count;
    Some(blade)
}

/// A calc `WeaponData` from an item's weapon data table (PoB's `item.weaponData[hand]`).
pub fn weapon_data(map: &BTreeMap<String, Value>) -> WeaponData {
    let mut data = WeaponData {
        ty: map.get("type").and_then(Value::as_str).map(str::to_string),
        counts_as_all_1h: map.get("countsAsAll1H").is_some_and(|v| v.as_bool() != Some(false)),
        ..WeaponData::default()
    };
    for (k, v) in map {
        if let Some(n) = v.as_f64() {
            data.values.insert(k.clone(), n);
        }
    }
    data.name = map.get("name").and_then(Value::as_str).map(str::to_string);
    data.sub_type = map.get("subType").and_then(Value::as_str).map(str::to_string);
    data.counts_as_dual_wielding =
        map.get("countsAsDualWielding").is_some_and(|v| v.as_bool() != Some(false));
    data
}
