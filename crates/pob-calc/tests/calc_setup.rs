//! The calculation setup checked against Path of Building.
//!
//! The fixture `tests/fixtures/calc_setup.json.gz` holds the player and enemy mod databases
//! after PoB's `calcs.initEnv` for every committed build file, plus the level multiplier, the
//! mode conditions and the enemy level. The mods come in two groups:
//! - `mods`: the base setup's, without the mods of later stages (sources `Item...`, `Skill...`,
//!   `Jewel...`, `Socket...`, `Gem...`, `Quality`, `Unlinked Item Sockets`);
//! - `tree`: the passive tree's (sources `Tree...`, and the allocation counts). These are
//!   compared for builds whose tree has no socketed jewels, tattoos or cluster jewel nodes.
//!
//! Regenerate it with `cargo run -p pob-export -- export --only calc_setup`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::init_env;
use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use pob_mods::{Mod, ModDb};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The tree's counts, which PoB adds without a source.
const TREE_COUNTS: [&str; 5] = [
    "Multiplier:AllocatedNotable",
    "Multiplier:AllocatedKeystone",
    "Multiplier:AllocatedMastery",
    "Multiplier:AllocatedMasteryType",
    "Multiplier:AllocatedLifeMastery",
];

/// Which group a mod is in: `"tree"` (a node's mods or the tree's counts), `"items"` (an
/// equipped item's) or `"mods"` (the base setup's).
fn group_of(name: &str, m: &Mod) -> &'static str {
    let source = m.source.to_string();
    if TREE_COUNTS.contains(&name) || source.starts_with("Tree") {
        "tree"
    } else if source.starts_with("Item")
        || matches!(source.as_str(), "Widowhail" | "Quality" | "Unlinked Item Sockets")
    {
        "items"
    } else {
        "mods"
    }
}

/// A database's mods in one group, by name.
fn mods_by_name(db: &ModDb, group: &str) -> BTreeMap<String, Vec<Mod>> {
    let mut out: BTreeMap<String, Vec<Mod>> = BTreeMap::new();
    for (name, list) in &db.mods {
        let kept: Vec<Mod> =
            list.iter().filter(|m| group_of(name.as_str(), m) == group).cloned().collect();
        out.insert(name.as_str().to_string(), kept);
    }
    out.retain(|_, l| !l.is_empty());
    out
}

/// A mod list in a fixed order, so lists PoB builds in hash order compare as sets.
fn sorted(mods: Vec<Mod>) -> Vec<Mod> {
    let mut keyed: Vec<(String, Mod)> =
        mods.into_iter().map(|m| (serde_json::to_string(&m).unwrap(), m)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    keyed.into_iter().map(|(_, m)| m).collect()
}

/// Compares one group of mods (`key` is `"mods"`, `"tree"` or `"items"` in the fixture).
fn compare_mods(what: &str, db: &ModDb, pob: &Value, key: &str, failures: &mut Vec<String>) {
    let ours = mods_by_name(db, key);
    let empty = serde_json::Map::new();
    let theirs = pob[key].as_object().unwrap_or(&empty);
    for name in ours.keys().chain(theirs.keys()).collect::<std::collections::BTreeSet<_>>() {
        if name == "JewelFunc" {
            compare_jewel_funcs(what, ours.get(name.as_str()), theirs.get(name.as_str()), failures);
            continue;
        }
        let mut mine = ours.get(name.as_str()).cloned().unwrap_or_default();
        let mut pob_mods =
            theirs.get(name.as_str()).map_or(Vec::new(), |v| mods_from_json(v.clone()).unwrap());
        if key != "mods" {
            // PoB walks the allocated nodes in hash order; compare both groups as sets.
            mine = sorted(mine);
            pob_mods = sorted(pob_mods);
        }
        if !same_mods(&Some(mine.clone()), &Some(pob_mods.clone())) {
            failures.push(format!("{what} {name}:\n      ours {mine:?}\n      pob  {pob_mods:?}"));
        }
    }
}

/// `JewelFunc` mods hold a Lua function in PoB, which the fixture can't keep (only its type is
/// left); ours hold a reference to the parser entry. Both are compared without the function.
fn compare_jewel_funcs(
    what: &str,
    ours: Option<&Vec<Mod>>,
    theirs: Option<&Value>,
    failures: &mut Vec<String>,
) {
    let strip = |mut v: Value| {
        if let Some(value) = v.get_mut("value").and_then(Value::as_object_mut) {
            value.remove("key");
            value.remove("caps");
        }
        serde_json::to_string(&v).unwrap()
    };
    let mut mine: Vec<String> =
        ours.into_iter().flatten().map(|m| strip(serde_json::to_value(m).unwrap())).collect();
    let mut pob: Vec<String> =
        theirs.and_then(Value::as_array).into_iter().flatten().cloned().map(strip).collect();
    mine.sort();
    pob.sort();
    if mine != pob {
        failures.push(format!("{what} JewelFunc:\n      ours {mine:?}\n      pob  {pob:?}"));
    }
}

/// Whether the port builds this spec's tree mods yet: anything but timeless jewels, which
/// conquer nodes.
fn tree_supported(build: &pob_build::model::Build) -> bool {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    spec.is_none_or(|s| {
        s.jewels
            .values()
            .filter_map(|id| build.items.items.get(id))
            .all(|item| !item.base_name.as_deref().is_some_and(|b| b.starts_with("Timeless Jewel")))
    })
}

/// Whether the build has no socket groups (gems socketed in items change item counts).
fn no_groups(build: &pob_build::model::Build) -> bool {
    build.skills.sets.iter().all(|s| s.groups.is_empty())
}

/// Compares every condition (set or not) and multiplier.
fn compare_vars(what: &str, db: &ModDb, pob: &Value, failures: &mut Vec<String>) {
    let empty = serde_json::Map::new();
    let theirs = pob["conditions"].as_object().unwrap_or(&empty);
    let mut names: std::collections::BTreeSet<String> = theirs.keys().cloned().collect();
    names.extend(db.conditions.keys().map(|k| k.as_str().to_string()));
    for name in names {
        let mine = db.conditions.get(&name.as_str().into()).copied().unwrap_or(false);
        let pob_value = theirs.get(&name).and_then(Value::as_bool).unwrap_or(false);
        if mine != pob_value {
            failures.push(format!("{what}: condition {name} ours {mine} pob {pob_value}"));
        }
    }
    let theirs = pob["multipliers"].as_object().unwrap_or(&empty);
    let mut names: std::collections::BTreeSet<String> = theirs.keys().cloned().collect();
    names.extend(db.multipliers.keys().map(|k| k.as_str().to_string()));
    for name in names {
        let mine = db.multipliers.get(&name.as_str().into()).copied();
        let pob_value = theirs.get(&name).and_then(Value::as_f64);
        if mine != pob_value {
            failures.push(format!("{what}: multiplier {name} ours {mine:?} pob {pob_value:?}"));
        }
    }
}

fn compare(what: &str, db: &ModDb, pob: &Value, plain: (bool, bool), failures: &mut Vec<String>) {
    let (tree, groupless) = plain;
    compare_mods(what, db, pob, "mods", failures);
    if tree {
        compare_mods(what, db, pob, "tree", failures);
        compare_mods(what, db, pob, "items", failures);
        if groupless {
            compare_vars(what, db, pob, failures);
        }
    }
    let level = pob["multipliers"]["Level"].as_f64();
    if let Some(l) = level
        && db.multipliers.get(&"Level".into()).copied() != Some(l)
    {
        failures.push(format!(
            "{what}: Level multiplier {:?} vs {l}",
            db.multipliers.get(&"Level".into())
        ));
    }
    for c in ["Buffed", "Combat", "Effective"] {
        if db.conditions.get(&c.into()).copied() != pob["conditions"][c].as_bool() {
            failures.push(format!("{what}: condition {c}"));
        }
    }
}

#[test]
fn calc_setup_matches_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/calc_setup.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let mut tree_checked = 0;
    let builds = fixture["builds"].as_array().unwrap();
    for pob in builds {
        let name = pob["file"].as_str().unwrap();
        let build = load_build(&std::fs::read_to_string(root().join(name)).unwrap(), &ctx).unwrap();
        let env = init_env(&build, &ctx);
        let tree = tree_supported(&build);
        tree_checked += usize::from(tree);
        let plain = (tree, no_groups(&build));
        let mut f = Vec::new();
        compare("player", &env.player.mod_db, &pob["player"], plain, &mut f);
        compare("enemy", &env.enemy.mod_db, &pob["enemy"], plain, &mut f);
        if (env.enemy_level - pob["enemyLevel"].as_f64().unwrap()).abs() > 1e-9 {
            f.push(format!("enemy level {} vs {}", env.enemy_level, pob["enemyLevel"]));
        }
        if !f.is_empty() {
            failures.push(format!("{name}:\n    {}", f.join("\n    ")));
        }
    }
    for f in failures.iter().take(10) {
        eprintln!("{f}");
    }
    eprintln!("{} builds, tree mods checked on {tree_checked}", builds.len());
    assert!(failures.is_empty(), "{} of {} builds differ", failures.len(), builds.len());
}
