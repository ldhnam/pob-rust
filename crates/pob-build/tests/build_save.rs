//! Saving checked against Path of Building, byte for byte.
//!
//! The fixture `tests/fixtures/build_save.json.gz` holds the XML PoB writes when it saves each
//! committed build file right after loading it (with calculations switched off, so no stats
//! are saved). Regenerate it with `cargo run -p pob-export -- export --only build_save`.
//!
//! Left out on both sides until they are ported: the sections we keep as they were
//! (`<Calcs>`, `<Import>`, `<Party>`, `<TreeView>`), config placeholders (PoB's config tab
//! computes them) and config inputs (PoB adds some from option presets and leaves out values
//! equal to an option's default). Inputs we write that PoB doesn't are printed as warnings.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{KEPT_SECTIONS, LoadContext, load_build};
use pob_build::save::save_build;
use pob_build::xml::{self, Node};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// PoB's saved text without the left-out parts.
fn filter_pob(text: &str) -> String {
    let mut out = Vec::new();
    let mut skipping: Option<String> = None;
    for line in text.lines() {
        if let Some(end) = &skipping {
            if line == end {
                skipping = None;
            }
            continue;
        }
        let kept = KEPT_SECTIONS.iter().find(|s| line.starts_with(&format!("\t<{s}")));
        if let Some(s) = kept {
            if !line.ends_with("/>") {
                skipping = Some(format!("\t</{s}>"));
            }
            continue;
        }
        let t = line.trim_start();
        if t.starts_with("<Placeholder ") || t.starts_with("<Input ") {
            continue;
        }
        out.push(line);
    }
    out.join("\n") + "\n"
}

#[test]
fn builds_save_like_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-build/tests/fixtures/build_save.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let builds = fixture["builds"].as_array().unwrap();
    for pob in builds {
        let name = pob["file"].as_str().unwrap();
        let build = load_build(&std::fs::read_to_string(root().join(name)).unwrap(), &ctx).unwrap();
        let mut doc = save_build(&build, &ctx);
        doc.children
            .retain(|c| !matches!(c, Node::Element(e) if KEPT_SECTIONS.contains(&e.name.as_str())));
        let composed = xml::compose_pob(&doc);
        let pob_text = pob["xml"].as_str().unwrap();
        for line in composed.lines().filter(|l| l.trim_start().starts_with("<Input ")) {
            // Inputs equal to an option's default are left out by PoB; option defaults come
            // with the config options task, which makes this a hard failure.
            if !pob_text.contains(line) {
                eprintln!("{name}: PoB doesn't save {} (option default?)", line.trim());
            }
        }
        let ours = filter_pob(&composed);
        let theirs = filter_pob(pob_text);
        if ours != theirs {
            let diff: Vec<String> = ours
                .lines()
                .zip(theirs.lines())
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .take(8)
                .map(|(i, (a, b))| format!("line {}:\n      ours {a}\n      pob  {b}", i + 1))
                .collect();
            failures.push(format!(
                "{name} ({} vs {} lines):\n    {}",
                ours.lines().count(),
                theirs.lines().count(),
                diff.join("\n    ")
            ));
        }
    }
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} builds differ", failures.len(), builds.len());
}
