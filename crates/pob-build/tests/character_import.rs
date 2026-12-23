//! Character imports checked against Path of Building.
//!
//! The fixture `tests/fixtures/character_import.json.gz` holds characters as the game's API gives
//! them (made-up ones, and the sample of PoB's own tests), and what a build holds after PoB
//! imported each. Regenerate it with
//! `cargo run --release -p pob-export -- export --only character_import`.

mod common;

use common::{diff, fixture, loosen, norm, root};
use pob_build::character::{ItemImportOptions, TreeImportOptions};
use pob_build::model::{LoadContext, load_build};
use serde_json::{Value, json};

#[test]
fn characters_import_like_pob() {
    let fixture = fixture("character_import");
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    let (mut steps, mut listed_twice, mut stale_choices) = (0, 0, 0);
    for case in fixture["cases"].as_array().unwrap() {
        let mut build = load_build(case["xml"].as_str().unwrap(), &ctx).unwrap();
        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            steps += 1;
            let who = step["character"].as_str().unwrap();
            let on = |option: &str| step[option] == json!(true);
            let options = ItemImportOptions {
                clear_items: on("clearItems"),
                clear_skills: on("clearSkills"),
                ignore_weapon_swap: on("ignoreWeaponSwap"),
            };
            let character = &fixture["characters"][who];
            if on("tree") {
                let delete_jewels = on("deleteJewels");
                let options = TreeImportOptions { delete_jewels, extra_points: 0 };
                build.import_passive_tree(character, options, &ctx).unwrap();
            } else {
                build.import_items_and_skills(character, options, &ctx).unwrap();
            }
            // PoB lists the Animated Guardian's new item set twice (docs/upstream-quirks.md, Q95).
            listed_twice += step["setsListedTwice"].as_u64().unwrap();

            let ours = norm(&build.to_json());
            let mut pob = norm(&step["state"]);
            loosen(&mut pob);
            pob.as_object_mut().unwrap().remove("configMods");
            // In a file without a config section, PoB's import doesn't change the quest choices
            // to "None" (docs/upstream-quirks.md, Q99).
            if on("tree") && !case["xml"].as_str().unwrap().contains("<Config") {
                for (option, old) in [("bandit", "Oak"), ("pantheonMajorGod", "Solaris")] {
                    let theirs = &mut pob["config"]["sets"][0]["input"][option];
                    if theirs == old {
                        *theirs = json!("None");
                        stale_choices += 1;
                    }
                }
            }
            let mut differences = Vec::new();
            diff("", &ours, &pob, &mut differences);
            if !differences.is_empty() {
                let name = case["name"].as_str().unwrap();
                failures.push(format!(
                    "{name}, {}. {who}:\n    {}",
                    i + 1,
                    differences.join("\n    ")
                ));
            }
        }
    }
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {steps} imports differ", failures.len());
    assert_eq!(listed_twice, 2, "PoB no longer lists the guardian's set twice?");
    assert_eq!(stale_choices, 2, "PoB now changes choices in files without a config section?");
}

/// PoB's oddities in importing a tree are still in the fixture, so copying them is still right.
#[test]
fn tree_import_oddities() {
    let fixture = fixture("character_import");
    let state = |case: &str, step: usize| {
        let cases = fixture["cases"].as_array().unwrap();
        &cases.iter().find(|c| c["name"] == case).unwrap()["steps"][step]["state"]
    };
    // The allocated passives of the tree itself, and those of cluster jewels.
    let passives = |state: &Value| -> (Vec<u64>, Vec<u64>) {
        let spec = state["tree"]["activeSpec"].as_u64().unwrap() as usize - 1;
        let nodes = state["tree"]["specs"][spec]["nodes"].as_array().unwrap().iter();
        nodes.map(|n| n.as_u64().unwrap()).partition(|id| *id < 65536)
    };
    // Q96: act 5 gets the endgame's penalty. The characters are in acts 1, 4, 5, 7 and the endgame.
    let penalties = [0, 1, 2, 3, 4].map(|i| {
        let state = state("new build, acts", i);
        state["config"]["sets"][0]["input"]["resistancePenalty"].as_i64().unwrap()
    });
    assert_eq!(penalties, [0, 0, -60, -30, -60]);
    // Q97: passives of cluster jewels that the character gave back stay allocated.
    let before = passives(state("new build, respecced", 0)).1;
    assert!(!before.is_empty());
    for step in [1, 2] {
        assert_eq!(passives(state("new build, respecced", step)).1, before);
    }
    // Q98: passives that only a jewel holds are lost when the build had another tree version.
    let all = passives(state("new build, trees", 0)).0;
    let fewer = passives(state("old tree, jewels kept", 0)).0;
    assert!(fewer.len() < all.len());
}

/// A tree we can't show is an error that leaves the build as it was; the rest is skipped.
#[test]
fn odd_trees_are_harmless() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let xml = "<PathOfBuilding><Build level=\"7\"/></PathOfBuilding>";
    let options = TreeImportOptions { delete_jewels: true, extra_points: 0 };
    // The last is an ascendancy of an event, whose tree the newest version doesn't have.
    for class in [json!(null), json!(7), json!("Nobody"), json!("Daughter of Oshabi")] {
        let mut build = load_build(xml, &ctx).unwrap();
        let before = build.to_json();
        let character = json!({ "class": class, "level": 50 });
        build.import_passive_tree(&character, options, &ctx).unwrap_err();
        assert_eq!(build.to_json(), before, "{class}");
    }
    let odd = [
        json!(null),
        json!({ "hashes": [-1, 1.5, "7", null, 1e30, 4294967295u32], "hashes_ex": 5 }),
        json!({ "mastery_effects": { "x": 1, "4492": "y", "53188": 1e12 }, "skill_overrides": [] }),
        json!({ "skill_overrides": { "37999": {}, "26270": { "name": "Nobody" }, "1": 2 } }),
        json!({ "alternate_ascendancy": 999, "bandit_choice": 5, "pantheon_major": [] }),
        json!({ "jewel_data": { "1": null, "2": { "subgraph": { "groups": [], "nodes": 3 } } } }),
        json!({ "jewel_data": { "1": { "subgraph": { "groups": { "a": { "proxy": "x" } } } } } }),
    ];
    let jewels = json!([null, { "inventoryId": "PassiveJewels", "x": 9999 },
        { "inventoryId": "PassiveJewels", "x": 0, "frameType": 2, "name": "A", "typeLine": "Iron Ring" }]);
    for passives in odd {
        let mut build = load_build(xml, &ctx).unwrap();
        let character =
            json!({ "class": "Witch", "level": -4, "jewels": jewels, "passives": passives });
        build.import_passive_tree(&character, options, &ctx).unwrap();
        assert!((1..=100).contains(&build.level), "{character}");
        assert!(build.tree.specs[0].jewels.is_empty(), "a ring is no jewel");
    }
}

/// Public profiles don't say which bandit was helped, so the build's choices stay.
#[test]
fn missing_quest_choices_stay() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let xml = "<PathOfBuilding><Build bandit=\"Oak\" pantheonMajorGod=\"Solaris\"/>\
        <Config><Input name=\"bandit\" string=\"Oak\"/>\
        <Input name=\"pantheonMajorGod\" string=\"Solaris\"/></Config></PathOfBuilding>";
    let mut build = load_build(xml, &ctx).unwrap();
    let mut passives = json!({ "hashes": [], "pantheon_major": "Arakaali" });
    build.keep_quest_choices(&mut passives);
    assert_eq!(passives["bandit_choice"], "Oak");
    let character = json!({ "class": "Witch", "level": 50, "passives": passives });
    build.import_passive_tree(&character, TreeImportOptions::default(), &ctx).unwrap();
    let input = &build.to_json()["config"]["sets"][0]["input"];
    assert_eq!((&input["bandit"], &input["pantheonMajorGod"]), (&json!("Oak"), &json!("Arakaali")));
}

/// Whatever the network sends, an import ends without a panic.
#[test]
fn odd_characters_are_harmless() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let item =
        json!({ "frameType": 2, "name": "A", "typeLine": "Iron Ring", "inventoryId": "Ring" });
    let with = |field: &str, value: Value| {
        let mut item = item.clone();
        item[field] = value;
        json!({ "level": 1e9, "equipment": [item, null, 3] })
    };
    let odd = [
        json!(null),
        json!([]),
        json!({ "equipment": "x", "guardian": [{}], "wickerman": { "a": 1 }, "level": "9" }),
        with("properties", json!([null, {}, { "name": "Quality", "values": [[]] }])),
        with(
            "properties",
            json!([{ "name": "Quality", "values": [["99999999999999999999%", 0]] }]),
        ),
        with("sockets", json!([{ "group": -1 }, { "sColour": 5 }])),
        with(
            "socketedItems",
            json!([{ "typeLine": "Fireball", "socket": 9 }, { "abyssJewel": true }]),
        ),
        with("flavourText", json!(["}{", "{é}", "é{"])),
        with("explicitMods", json!([{}, { "description": 5 }, "{", "\n\n", "é".repeat(100_000)])),
        with("inventoryId", json!("Flask")),
        with("name", json!("<<>>{}")),
    ];
    for character in odd {
        let xml = "<PathOfBuilding><Build/></PathOfBuilding>";
        let mut build = load_build(xml, &ctx).unwrap();
        build.import_items_and_skills(&character, ItemImportOptions::default(), &ctx).unwrap();
        assert!((1..=100).contains(&build.level), "{character}");
    }
}
