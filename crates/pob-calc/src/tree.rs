//! The passive tree in the calculation: a port of PoB's `calcs.buildModListForNode` and
//! `calcs.buildModListForNodeList` (`CalcSetup.lua`), the tree part of `calcs.initEnv`, and
//! `modLib.mergeKeystones` (`ModTools.lua`).
//!
//! Each allocated node gives its mods (a keystone gives a `Keystone` list mod, whose mods are
//! merged later, in `perform`; a mastery gives its selected effect's). Not ported yet, marked
//! with a TODO where it belongs: radius jewels and the unallocated nodes they reach, tattoos and
//! timeless jewels (which replace a node's stats), cluster jewel nodes, and skills or explosions
//! granted by nodes.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::{Spec, TreeData};
use pob_mods::{ListValue, Mod, ModList, ModQuery, ModStorage, ModValue};
use pob_tree::NodeKind;
use pob_tree::stats::process_stats;
use pob_types::ModType;

use crate::tools::names;

/// What the tree adds to a calculation.
#[derive(Debug, Clone, Default)]
pub struct TreeMods {
    /// The allocated nodes' mods.
    pub mods: Vec<Mod>,
    /// Allocated notables, keystones and masteries, and masteries per mastery type.
    pub notables: u32,
    pub keystones: u32,
    pub masteries: u32,
    pub mastery_types: BTreeMap<String, u32>,
}

/// The tree's keystones by name (PoB's `tree.keystoneMap`: each name as written and in lower
/// case) with their mods.
pub fn keystone_map(tree: &TreeData) -> BTreeMap<String, Vec<Mod>> {
    let mut map = BTreeMap::new();
    for (id, stats) in tree.node_stats() {
        if stats.keystone.is_none() {
            continue;
        }
        let Some(name) = tree.raw.nodes.get(&id.to_string()).and_then(|n| n.name.clone()) else {
            continue;
        };
        map.insert(name.to_lowercase(), stats.mods.clone());
        map.insert(name, stats.mods.clone());
    }
    map
}

/// Whether a flag is set in a node's own mod list (PoB's `modList:Flag(nil, name)`).
fn list_flag(list: &ModList, name: &str) -> bool {
    ModQuery::new(list).flag(None, &names(&[name]))
}

/// PoB's `calcs.buildModListForNode` for an allocated node.
pub fn node_mod_list(tree: &TreeData, spec: &Spec, id: u32) -> Vec<Mod> {
    let Some(node) = tree.graph.nodes.get(&id) else { return Vec::new() };
    let stats = tree.node_stats().get(&id);
    let mods = match node.kind {
        NodeKind::Keystone => stats.and_then(|s| s.keystone.clone()).into_iter().collect(),
        // A mastery takes its selected effect's lines, parsed as the node itself.
        NodeKind::Mastery => spec
            .spec
            .mastery_effects
            .get(&id)
            .and_then(|effect| tree.graph.mastery_effects.get(effect))
            .map(|lines| process_stats(id, lines, None).mods)
            .unwrap_or_default(),
        _ => stats.map(|s| s.mods.clone()).unwrap_or_default(),
    };
    let mut list = ModList::new();
    list.add_list(mods);
    // TODO: the first pass of radius jewels (`rad.type == "Other"`) changes the list here.
    let has = |list: &ModList, name: &str| list.mods.iter().any(|m| m.name.as_str() == name);
    // The node is allocated, so both "no effect" mods count.
    if (has(&list, "PassiveSkillHasNoEffect") && list_flag(&list, "PassiveSkillHasNoEffect"))
        || (has(&list, "AllocatedPassiveSkillHasNoEffect")
            && list_flag(&list, "AllocatedPassiveSkillHasNoEffect"))
    {
        list.mods.clear();
    }
    if has(&list, "PassiveSkillEffect") {
        let q = ModQuery::new(&list);
        let name = names(&["PassiveSkillEffect"]);
        let scale = (1.0 + q.sum(ModType::Inc, None, &name) / 100.0) * q.more(None, &name);
        if scale != 1.0 {
            let mut scaled = ModList::new();
            for m in list.mods.clone() {
                scaled.scale_add_mod(m, scale, false);
            }
            list = scaled;
        }
    }
    // TODO: the second pass of radius jewels (threshold and "self" jewels).
    // A node whose effect is replaced (e.g. by a timeless jewel) takes its `NodeModifier` mods.
    if has(&list, "PassiveSkillHasOtherEffect") && list_flag(&list, "PassiveSkillHasOtherEffect") {
        let replaced: Vec<Mod> = ModQuery::new(&list)
            .list(None, &names(&["NodeModifier"]))
            .into_iter()
            .filter_map(|v| match v {
                ModValue::List(l) => match *l {
                    ListValue::Mod(payload) => Some(*payload.inner),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        if !replaced.is_empty() {
            list = ModList::new();
            list.add_list(replaced);
        }
    }
    // TODO: skills (`ExtraSkill`) and explosions (`CanExplode`) granted by nodes.
    list.mods
}

/// The tree part of PoB's `calcs.initEnv`: the allocated nodes' mods and counts.
///
/// PoB walks the allocated nodes with `pairs` (in no fixed order); this walks them by id.
pub fn tree_mods(tree: &TreeData, spec: &Spec) -> TreeMods {
    let counts = spec.spec.counts(&tree.graph);
    let mut out = TreeMods {
        notables: counts.notables,
        keystones: counts.keystones,
        masteries: counts.masteries,
        mastery_types: counts.mastery_types,
        ..TreeMods::default()
    };
    // TODO: cluster jewel nodes (`subgraph_nodes`) and the nodes radius jewels reach.
    let allocated: BTreeSet<u32> = spec.spec.alloc.iter().copied().collect();
    for id in allocated {
        out.mods.extend(node_mod_list(tree, spec, id));
    }
    out
}

/// PoB's `env.initialNodeModDB`: the allocated nodes' mods with their keystones merged. Setup
/// checks some tree mods on it before the items (the third ring slot, item disablers).
pub fn initial_node_mods(tree: &TreeMods, keystones: &BTreeMap<String, Vec<Mod>>) -> ModList {
    let mut db = pob_mods::ModDb::new();
    db.add_list(tree.mods.iter().cloned());
    let mut added = BTreeSet::new();
    merge_keystones(&mut db, keystones, &mut added);
    let mut list = ModList::new();
    list.add_list(tree.mods.iter().cloned());
    // The keystones' mods, after the nodes' (as PoB appends them).
    let keystone_mods: Vec<Mod> =
        added.iter().filter_map(|k| keystones.get(k)).flatten().cloned().collect();
    list.add_list(keystone_mods);
    list
}

/// PoB's `modLib.mergeKeystones`: adds the mods of every keystone named by a `Keystone` list
/// mod, once each. A keystone from something other than the tree (an item, say) gets that
/// thing's source.
pub fn merge_keystones(
    db: &mut pob_mods::ModDb,
    keystones: &BTreeMap<String, Vec<Mod>>,
    added: &mut BTreeSet<String>,
) {
    let rows: Vec<(String, pob_mods::ModSource)> = ModQuery::new(&*db)
        .tabulate(Some(ModType::List), None, &names(&["Keystone"]))
        .into_iter()
        .filter_map(|row| match row.value {
            ModValue::List(l) => match *l {
                ListValue::Str(name) => Some((name, row.m.source.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    for (name, source) in rows {
        if added.contains(&name) {
            continue;
        }
        let Some(mods) = keystones.get(&name) else { continue };
        added.insert(name);
        let source_text = source.to_string();
        let from_elsewhere =
            source != pob_mods::ModSource::Unset && !source_text.to_lowercase().contains("tree");
        for m in mods {
            let mut m = m.clone();
            if from_elsewhere {
                m.set_source(source.clone());
            }
            db.add_mod(m);
        }
    }
}
