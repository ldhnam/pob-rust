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

/// Whether a mod comes from the passive tree (a node's mods or the tree's counts).
fn is_tree_mod(name: &str, m: &Mod) -> bool {
    TREE_COUNTS.contains(&name) || m.source.to_string().starts_with("Tree")
}

/// A database's mods grouped by name: the base setup's (`tree` false) or the tree's.
fn mods_by_name(db: &ModDb, tree: bool) -> BTreeMap<String, Vec<Mod>> {
    let mut out: BTreeMap<String, Vec<Mod>> = BTreeMap::new();
    for (name, list) in &db.mods {
        let kept: Vec<Mod> =
            list.iter().filter(|m| is_tree_mod(name.as_str(), m) == tree).cloned().collect();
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

/// Compares one group of mods (`key` is `"mods"` or `"tree"` in the fixture).
fn compare_mods(what: &str, db: &ModDb, pob: &Value, key: &str, failures: &mut Vec<String>) {
    let tree = key == "tree";
    let ours = mods_by_name(db, tree);
    let empty = serde_json::Map::new();
    let theirs = pob[key].as_object().unwrap_or(&empty);
    for name in ours.keys().chain(theirs.keys()).collect::<std::collections::BTreeSet<_>>() {
        let mut mine = ours.get(name.as_str()).cloned().unwrap_or_default();
        let mut pob_mods =
            theirs.get(name.as_str()).map_or(Vec::new(), |v| mods_from_json(v.clone()).unwrap());
        if tree {
            // PoB walks the allocated nodes in hash order.
            mine = sorted(mine);
            pob_mods = sorted(pob_mods);
        }
        if !same_mods(&Some(mine.clone()), &Some(pob_mods.clone())) {
            failures.push(format!("{what} {name}:\n      ours {mine:?}\n      pob  {pob_mods:?}"));
        }
    }
}

/// Whether the port builds this spec's tree mods yet: no socketed jewels, tattoos or cluster
/// jewel nodes.
fn tree_supported(build: &pob_build::model::Build) -> bool {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    spec.is_none_or(|s| {
        s.jewels.is_empty() && s.overrides.is_empty() && s.spec.subgraph_nodes.is_empty()
    })
}

fn compare(what: &str, db: &ModDb, pob: &Value, tree: bool, failures: &mut Vec<String>) {
    compare_mods(what, db, pob, "mods", failures);
    if tree {
        compare_mods(what, db, pob, "tree", failures);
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
        let mut f = Vec::new();
        compare("player", &env.player.mod_db, &pob["player"], tree, &mut f);
        compare("enemy", &env.enemy.mod_db, &pob["enemy"], tree, &mut f);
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
