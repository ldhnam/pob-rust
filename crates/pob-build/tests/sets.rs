//! Making, copying, renaming, deleting, moving and choosing trees and sets, against Path of
//! Building.
//!
//! The fixture `tests/fixtures/sets.json.gz` holds the build PoB saves after each step
//! (`cargo run -p pob-export -- export --only sets`). Our build file goes through the same steps;
//! both are then loaded and saved by us, which leaves only real differences.

#[allow(dead_code)] // This test needs only some of the shared helpers.
mod common;

use common::{fixture, root};
use pob_build::BuildFile;
use pob_build::model::{LoadContext, load_build};
use pob_build::save::{save_build, to_pob_xml};
use pob_build::sets::{SetChange, SetKind};
use pob_build::xml::{Element, Node, compose_pob};
use serde_json::Value;

fn change(step: &Value) -> (SetKind, SetChange) {
    let kind = match step["kind"].as_str().unwrap() {
        "tree" => SetKind::Tree,
        "skills" => SetKind::Skills,
        "items" => SetKind::Items,
        _ => SetKind::Config,
    };
    let index = |key: &str| step[key].as_f64().unwrap() as usize;
    let title = |key: &str| step[key].as_str().unwrap().to_string();
    let change = match step["op"].as_str().unwrap() {
        "select" => SetChange::Select(index("a")),
        "new" => SetChange::New { title: title("a") },
        "copy" => SetChange::Copy { index: index("a"), title: title("b") },
        "rename" => SetChange::Rename { index: index("a"), title: title("b") },
        "delete" => SetChange::Delete(index("a")),
        _ => SetChange::Move { from: index("a"), to: index("b") },
    };
    (kind, change)
}

/// Numbers the sets from 1 in their order. PoB's number for a new or copied set depends on how Lua
/// counts a table with gaps (see docs/upstream-quirks.md, Q100).
fn number_sets(section: &mut Element, active: &str) {
    let old = section.attr(active).unwrap().to_string();
    let mut number = 0;
    for child in &mut section.children {
        let Node::Element(set) = child else { continue };
        number += 1;
        if set.attr("id") == Some(&old) {
            set.set_attr("active", "yes");
        }
        set.set_attr("id", number.to_string());
    }
    section.set_attr(active, "");
}

#[test]
fn sets_change_like_pob() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    // The sections with sets; the others don't change. The items' texts are left out, as PoB
    // writes some a bit differently after it loads them again.
    let saved = |xml: &str| {
        // Twice, as PoB loads some things it wrote as something else (the texts "nil").
        let once = to_pob_xml(&load_build(xml, &ctx).unwrap(), &ctx);
        let mut doc = save_build(&load_build(&once, &ctx).unwrap(), &ctx);
        doc.child_mut("Items").unwrap().take_children("Item");
        for (section, active) in [
            ("Skills", "activeSkillSet"),
            ("Items", "activeItemSet"),
            ("Config", "activeConfigSet"),
        ] {
            number_sets(doc.child_mut(section).unwrap(), active);
        }
        // PoB works out the active set's placeholders (the enemy's stats), and saves one of them
        // so that it is loaded as an input. Our calculation makes them when it needs them.
        for set in &mut doc.child_mut("Config").unwrap().children {
            let Node::Element(set) = set else { continue };
            set.take_children("Placeholder");
            let damage_type = |c: &Node| matches!(c, Node::Element(e) if e.attr("name") == Some("enemyDamageType"));
            set.children.retain(|c| !damage_type(c));
        }
        let sections = ["Tree", "Skills", "Items", "Config"].map(|name| doc.child(name).cloned());
        doc.children = sections.into_iter().flatten().map(Node::Element).collect();
        compose_pob(&doc)
    };
    let mut failures = Vec::new();
    let mut steps = 0;
    for pob in fixture("sets")["builds"].as_array().unwrap() {
        let name = pob["file"].as_str().unwrap();
        let text = std::fs::read_to_string(root().join(name)).unwrap();
        // One old file has a ring in its helmet slot. PoB empties the slot when it loads the build;
        // we leave it to the calculation, which ignores such an item.
        let text = text.replace(r#"<Slot name="Helmet" itemId="1" active="true"/>"#, "");
        let (mut file, build) = BuildFile::parse(&text, &game).unwrap();
        file.to_xml(&build, &game);
        for (i, step) in pob["steps"].as_array().unwrap().iter().enumerate() {
            steps += 1;
            let (kind, change) = change(step);
            if file.change_sets(kind, &change, &game) {
                // As the app does: the active set is read, and written when the build is saved.
                let build = file.read(&game).unwrap();
                file.to_xml(&build, &game);
            }
            let ours = saved(&file.xml());
            let theirs = saved(step["xml"].as_str().unwrap());
            let line = ours.lines().zip(theirs.lines()).position(|(a, b)| a != b);
            if ours != theirs {
                let line = line.unwrap_or(ours.lines().count().min(theirs.lines().count()));
                failures.push(format!(
                    "{name}, step {i} ({kind:?} {change:?}), line {}:\n  ours {:?}\n  pob  {:?}",
                    line + 1,
                    ours.lines().nth(line),
                    theirs.lines().nth(line)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{} of {steps}:\n{}", failures.len(), failures.join("\n"));
    assert!(steps > 0);
}
