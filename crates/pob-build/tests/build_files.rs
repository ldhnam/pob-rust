//! Integration tests for build files.
//!
//! Every build in the hand-made corpus, and every fixture saved by Path of Building itself,
//! must load, survive a save and reload unchanged, and keep the sections we don't model.
//! Share codes must work both ways with PoB's codes.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pob_build::{BuildData, BuildFile, xml};
use pob_data::GameData;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The game data, loaded once and shared by all tests.
///
/// `OnceLock` runs the loader the first time and hands out the same value afterwards, even
/// when tests run on several threads. `&'static` means the reference is valid for the whole
/// program, since the static never goes away.
fn data() -> &'static GameData {
    static DATA: OnceLock<GameData> = OnceLock::new();
    DATA.get_or_init(|| GameData::load(&root().join("data/poe1")).unwrap())
}

/// All `.xml` build files from the corpus and the PoB-saved fixtures, sorted.
fn build_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in ["tests/corpus/hand", "crates/pob-build/tests/fixtures/upstream_saved"] {
        for e in std::fs::read_dir(root().join(dir)).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "xml") {
                files.push(p);
            }
        }
    }
    files.sort();
    assert!(files.len() >= 12);
    files
}

fn load(path: &Path) -> (BuildFile, BuildData) {
    let text = std::fs::read_to_string(path).unwrap();
    BuildFile::parse(&text, data()).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn every_build_loads_and_round_trips() {
    for path in build_files() {
        let (mut file, build) = load(&path);
        let saved = file.to_xml(&build, data());
        let (_, again) = BuildFile::parse(&saved, data()).unwrap();
        assert_eq!(again, build, "{}: save -> reopen changed the build", path.display());

        // Sections we don't model come back unchanged.
        let before = xml::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let after = xml::parse(&saved).unwrap();
        for el in before
            .elements()
            .filter(|e| !["Build", "Tree", "Skills", "Items", "Notes"].contains(&e.name.as_str()))
        {
            assert_eq!(
                after.child(&el.name),
                Some(el),
                "{}: <{}> changed",
                path.display(),
                el.name
            );
        }
        // Every gem resolves to known gem data.
        for g in build.skills.groups.iter().flat_map(|g| &g.gems) {
            assert!(
                data().gems.contains_key(&g.gem_id),
                "{}: unresolved gem {:?}",
                path.display(),
                g
            );
        }
    }
}

/// Config inputs edited in the app are written back: changed in place, removed, or added, in
/// the active config set (or directly under <Config> in old files), keeping other elements.
#[test]
fn config_inputs_are_written_back() {
    use pob_build::model::ConfigValue;
    for name in [
        "crates/pob-build/tests/fixtures/load/08-legacy-layout.xml",
        "crates/pob-calc/tests/fixtures/builds/18-curses-witch.xml",
    ] {
        let path = root().join(name);
        let (mut file, mut build) = load(&path);
        // Remove one input where there is one (build 18's config set has none yet).
        if let Some(first) = build.config.keys().next().cloned() {
            build.config.remove(&first);
        }
        build.config.insert("conditionOnslaught".into(), ConfigValue::Bool(true));
        build.config.insert("enemyLevel".into(), ConfigValue::Number(83.0));
        let saved = file.to_xml(&build, data());
        let (_, again) = BuildFile::parse(&saved, data()).unwrap();
        assert_eq!(again.config, build.config, "{name}");
        // Placeholders and other config children stay.
        let count = |xml: &str, tag: &str| xml.matches(tag).count();
        let before = std::fs::read_to_string(&path).unwrap();
        assert_eq!(count(&saved, "<Placeholder"), count(&before, "<Placeholder"), "{name}");
    }
}

#[test]
fn corpus_contents() {
    let (_, cyclone) = load(&root().join("tests/corpus/hand/02-cyclone-melee.xml"));
    assert_eq!((cyclone.class_name.as_str(), cyclone.level), ("Marauder", 30));
    assert_eq!(cyclone.view_mode, "CALCS", "the tab the build was saved on");
    let gems: Vec<&str> =
        cyclone.skills.groups[0].gems.iter().map(|g| g.name_spec.as_str()).collect();
    assert_eq!(gems, ["Cyclone", "Melee Physical Damage"]);
    assert_eq!(cyclone.items.len(), 1);
    assert_eq!(cyclone.item_set.slots.get("Weapon 1"), Some(&cyclone.items[0].id));

    let (_, witch) = load(&root().join("tests/corpus/hand/06-witch-tree.xml"));
    assert_eq!((witch.tree.class_id, witch.tree.ascend_id), (3, 1));
    assert_eq!(witch.tree.nodes.len(), 30);
    assert_eq!(witch.tree.tree_version, "3_30");
}

#[test]
fn saved_tree_url_matches_saved_nodes() {
    let (_, witch) = load(&root().join("tests/corpus/hand/06-witch-tree.xml"));
    let tree = data().trees.get(&witch.tree.tree_version).unwrap();
    let graph = pob_tree::TreeGraph::from_raw(tree);
    let url = witch.tree.url.as_deref().expect("upstream saves the tree URL");
    let spec = pob_tree::PassiveSpec::decode_url(&graph, url).unwrap();
    let mut nodes = witch.tree.nodes.clone();
    nodes.sort_unstable();
    assert_eq!(spec.alloc.iter().copied().collect::<Vec<_>>(), nodes);
    let tail = url.rsplit('/').next().unwrap();
    assert_eq!(spec.encode_url(&graph), tail, "re-encodes identically");
}

#[test]
fn share_codes() {
    // A code made with standard zlib and URL-safe base64, as PoB makes them.
    let code = std::fs::read_to_string(
        root().join("crates/pob-build/tests/fixtures/06-witch-tree.code.txt"),
    )
    .unwrap();
    let (_, from_code) = BuildFile::from_code(&code, data()).unwrap();
    let (mut file, from_xml) =
        load(&root().join("crates/pob-build/tests/fixtures/upstream_saved/06-witch-tree.xml"));
    assert_eq!(from_code, from_xml);
    // Our codes decode back to the same build.
    let ours = file.to_code(&from_xml, data());
    let (_, back) = BuildFile::from_code(&ours, data()).unwrap();
    assert_eq!(back, from_xml);
}

/// The jewels in the tree's sockets are read, and written back when they change; an unchanged
/// build keeps its `<Sockets>` as they were.
#[test]
fn socketed_jewels_are_written_back() {
    let path = root().join("crates/pob-calc/tests/fixtures/builds/10-jewels-witch.xml");
    let (mut file, mut build) = load(&path);
    assert_eq!(build.tree.jewels.len(), 8);
    assert_eq!(build.tree.jewels[&41263], 2);
    let sockets = |xml: &str| {
        let root = xml::parse(xml).unwrap();
        root.child("Tree").unwrap().child("Spec").unwrap().child("Sockets").cloned().unwrap()
    };
    let saved = file.to_xml(&build, data());
    assert_eq!(sockets(&saved), sockets(&std::fs::read_to_string(&path).unwrap()));

    build.tree.jewels.remove(&41263);
    build.tree.jewels.insert(6230, 5);
    let saved = file.to_xml(&build, data());
    let (_, again) = BuildFile::parse(&saved, data()).unwrap();
    assert_eq!(again.tree.jewels, build.tree.jewels);
    assert_eq!(sockets(&saved).elements().count(), 7);
}

/// PoB numbers cluster jewel passives by the file's `clusterHashFormatVersion`, and takes a file
/// without it for an old one.
#[test]
fn the_cluster_number_version_is_saved() {
    let dir = root().join("crates/pob-calc/tests/fixtures/builds");
    let (mut file, mut build) = load(&dir.join("94-old-cluster-numbers-marauder.xml"));
    assert!(build.tree.old_cluster_numbers);
    // Not converted yet: the file has to stay an old one.
    assert!(!file.to_xml(&build, data()).contains("clusterHashFormatVersion"));
    build.tree.old_cluster_numbers = false;
    assert!(file.to_xml(&build, data()).contains("clusterHashFormatVersion=\"2\""));

    let new = BuildData::default();
    let xml = BuildFile::new_empty().to_xml(&new, data());
    assert!(xml.contains("clusterHashFormatVersion=\"2\""));
}
