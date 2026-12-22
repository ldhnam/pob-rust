//! Loads and checks the local test builds in `tests/corpus/local/builds.txt`:
//! `cargo run -p pob-build --example local_corpus [-- <file>]`.
//!
//! Each line holds a Path of Building build code, optionally labelled (`Witch: eNrt...`); lines
//! starting with `#` are ignored. For every code this:
//! - decodes it and writes the build XML next to the list as `NN-<label>.xml`, so the parity
//!   tool can compute PoB's numbers for it (`cargo run -p parity -- oracle tests/corpus/local`);
//! - loads the tree the way PoB does (`PassiveSpec::from_node_list`) and reports nodes that
//!   didn't load, and allocated nodes whose stat lines the mod parser can't read fully;
//! - prints a summary line, then which classes and ascendancies the list covers.
//!
//! Nothing is fetched from the internet: the codes are copied from build sites by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use pob_build::BuildFile;
use pob_data::GameData;
use pob_tree::{ClassChoice, NodeStats, PassiveSpec, TreeGraph, tree_node_stats};

/// One tree version's graph and node mods, built once and shared by every build that uses it.
struct TreeInfo {
    graph: TreeGraph,
    stats: BTreeMap<u32, NodeStats>,
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let list = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("tests/corpus/local/builds.txt"));
    let text = std::fs::read_to_string(&list)
        .unwrap_or_else(|e| panic!("{}: {e} (see tests/corpus/local/README.md)", list.display()));
    let out_dir = list.parent().expect("the list is in a folder").to_path_buf();
    let data = GameData::load(&root.join("data/poe1")).expect("game data");

    let mut trees: BTreeMap<String, TreeInfo> = BTreeMap::new();
    let mut covered: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let (mut ok, mut failed) = (0, 0);
    let entries = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    for (n, line) in entries.enumerate() {
        let n = n + 1;
        if line.contains("://") {
            println!("{n:>2}  {line}\n      - links aren't fetched; paste the PoB code instead");
            failed += 1;
            continue;
        }
        // A code only uses base64 URL characters, so a ':' separates a label from the code.
        let (label, code) = match line.rsplit_once(':') {
            Some((label, code)) => (label.trim(), code.trim()),
            None => ("", line),
        };
        if code.is_empty() {
            continue;
        }
        let xml = match pob_build::code::decode(code) {
            Ok(xml) => xml,
            Err(e) => {
                println!("{n:>2}  {label}: not a build code ({e})");
                failed += 1;
                continue;
            }
        };
        let build = match BuildFile::parse(&xml, &data) {
            Ok((_, build)) => build,
            Err(e) => {
                println!("{n:>2}  {label}: the build doesn't load ({e})");
                failed += 1;
                continue;
            }
        };
        let name = if label.is_empty() { build.class_name.as_str() } else { label };
        let file = out_dir.join(format!("{n:02}-{}.xml", slug(name)));
        std::fs::write(&file, &xml).unwrap_or_else(|e| panic!("{}: {e}", file.display()));

        let mut notes = Vec::new();
        let version = &build.tree.tree_version;
        // `entry().or_insert_with` builds a tree's graph and node mods only the first time a
        // build uses that version; the `if let` skips versions we have no data for.
        let tree = match data.trees.get(version) {
            Some(raw) => Some(&*trees.entry(version.clone()).or_insert_with(|| TreeInfo {
                graph: TreeGraph::from_raw(raw),
                stats: tree_node_stats(raw),
            })),
            None => {
                notes.push(format!("tree {version} isn't exported"));
                None
            }
        };
        let mut allocated = 0;
        if let Some(tree) = tree {
            let spec = PassiveSpec::from_node_list(
                &tree.graph,
                ClassChoice::Ids { class_id: build.tree.class_id, ascend_id: build.tree.ascend_id },
                build.tree.secondary_ascend_id,
                &build.tree.nodes,
                &build.tree.mastery_effects,
                // This check doesn't read the items, so a passive only a jewel holds counts as dropped.
                BTreeMap::new(),
            );
            match spec {
                Ok(spec) => {
                    allocated = spec.alloc.len();
                    // Loading can also add nodes (the class start), so look for each saved one.
                    let kept =
                        |id: &&u32| spec.alloc.contains(id) || spec.subgraph_nodes.contains(id);
                    let dropped = build.tree.nodes.iter().filter(|id| !kept(id)).count();
                    if dropped > 0 {
                        notes.push(format!("{dropped} saved nodes didn't load"));
                    }
                    if !spec.subgraph_nodes.is_empty() {
                        notes.push(format!("{} cluster jewel nodes", spec.subgraph_nodes.len()));
                    }
                    let unread: Vec<u32> = spec
                        .alloc
                        .iter()
                        .filter(|id| tree.stats.get(id).is_some_and(|s| s.unknown || s.extra))
                        .copied()
                        .collect();
                    if !unread.is_empty() {
                        notes.push(format!(
                            "nodes with stat lines PoB can't fully read either: {unread:?}"
                        ));
                    }
                }
                Err(e) => notes.push(e.to_string()),
            }
        }
        let main_skill = build
            .skills
            .groups
            .get(build.main_socket_group.saturating_sub(1))
            .map(|g| g.display_name())
            .unwrap_or_default();
        println!(
            "{n:>2}  {:<28} lvl {:>3}  tree {:<5} {:>3} nodes  {:>2} items  {}",
            format!("{} ({})", build.class_name, build.ascend_class_name),
            build.level,
            version,
            allocated,
            build.items.len(),
            main_skill
        );
        for note in &notes {
            println!("      - {note}");
        }
        println!("      -> {}", file.strip_prefix(&root).unwrap_or(&file).display());
        covered.entry(build.class_name.clone()).or_default().insert(build.ascend_class_name);
        ok += 1;
    }

    println!("\n{ok} builds loaded, {failed} failed.");
    let Some(raw) = data.trees.values().last() else { return };
    println!("Classes covered (latest tree):");
    for class in &raw.classes {
        let ascendancies: Vec<String> = class
            .ascendancies
            .iter()
            .map(|a| {
                let have = covered.get(&class.name).is_some_and(|s| s.contains(&a.name));
                format!("{}{}", if have { "+" } else { "-" }, a.name)
            })
            .collect();
        let have = if covered.contains_key(&class.name) { "+" } else { "-" };
        println!("  {have}{:<10} {}", class.name, ascendancies.join("  "));
    }
}

/// A file-name friendly version of a label: lower case letters and digits, `-` elsewhere.
fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}
