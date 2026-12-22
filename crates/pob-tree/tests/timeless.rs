//! Passives conquered by timeless jewels, checked against Path of Building.
//!
//! The fixture `tests/fixtures/timeless.json.gz` has several seeds of every timeless jewel,
//! each in a socket of a new build, with every conquered passive's name, stat lines and mods.
//! Regenerate it with `cargo run -p pob-export -- export --only timeless_nodes`.
//!
//! The tables of Glorious Vanity and the abyss jewels aren't in this repo, so their cases only
//! run where PoB's checkout is (`cargo xtask fetch-upstream`).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use pob_data::GameData;
use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use pob_mods::Mod;
use pob_tree::stats::{process_stats_named, tree_node_stats};
use pob_tree::timeless::{NodeState, PassiveLook, TimelessJewel, conquer};
use pob_tree::{PassiveSpec, TreeGraph};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Value {
    let file = std::fs::File::open(root().join("tests/fixtures/timeless.json.gz")).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Whether our mods are PoB's; `any_order` when PoB adds them in no fixed order.
fn same(ours: &[Mod], theirs: Value, any_order: bool) -> bool {
    let mut ours = ours.to_vec();
    let mut theirs = if theirs.is_array() { mods_from_json(theirs).unwrap() } else { Vec::new() };
    if any_order {
        let key = |m: &Mod| format!("{} {:?} {:?} {:?}", m.name, m.value, m.flags, m.tags);
        ours.sort_by_key(key);
        theirs.sort_by_key(key);
    }
    same_mods(&Some(ours), &Some(theirs))
}

#[test]
fn conquered_passives_match_pob() {
    let data = GameData::load(&root().join("../../data/poe1")).unwrap();
    let raw = &data.trees["3_30"];
    let graph = TreeGraph::from_raw(raw);
    let stats = tree_node_stats(raw);
    let has_checkout =
        Path::new(&root().join("../../upstream/PathOfBuilding/src/Data/TimelessJewelData"))
            .exists();

    let (mut nodes, mut wrong, mut skipped) = (0, Vec::new(), 0);
    let fixture = fixture();
    for case in fixture["cases"].as_array().unwrap() {
        let ty = case["type"].as_u64().unwrap() as u8;
        if !data.timeless_tables.has(&data.timeless, ty) {
            assert!(!has_checkout && !(2..=6).contains(&ty), "no table for jewel type {ty}");
            skipped += 1;
            continue;
        }
        let mut spec = PassiveSpec::new(&graph, case["class"].as_u64().unwrap() as u8);
        spec.alloc =
            case["alloc"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();
        let jewel = TimelessJewel {
            socket: case["socket"].as_u64().unwrap() as u32,
            radius: case["radius"].as_u64().map(|r| r as usize),
            by: serde_json::from_value(
                serde_json::json!({ "id": case["seed"], "conqueror": case["conqueror"] }),
            )
            .unwrap(),
        };
        let tattoos = &case["tattoos"];
        let base = |id: u32| -> NodeState {
            if let Some(name) = tattoos.get(id.to_string()).and_then(Value::as_str) {
                let tattoo = &data.tables["tattoo_passives.json"][name];
                let lines: Vec<String> = serde_json::from_value(tattoo["sd"].clone()).unwrap();
                let text = |key: &str| tattoo[key].as_str().map(str::to_string);
                let icon = text("icon").unwrap();
                let look = PassiveLook {
                    icon,
                    effect: text("activeEffectImage"),
                    ..PassiveLook::default()
                };
                return NodeState {
                    name: name.to_string(),
                    stats: process_stats_named(tattoo["id"].as_str().unwrap(), &lines, None),
                    is_tattoo: true,
                    look: Some(look),
                    ..NodeState::default()
                };
            }
            NodeState {
                name: graph.nodes[&id].name.clone(),
                stats: stats.get(&id).cloned().unwrap_or_default(),
                ..NodeState::default()
            }
        };
        let ours: BTreeMap<u32, NodeState> =
            conquer(&data.timeless, &data.timeless_tables, &graph, &spec, &[jewel], &base);
        let expected = case["nodes"].as_object().unwrap();
        let label = format!("type {ty} seed {}", case["seed"]);
        let ids: Vec<String> = ours.keys().map(u32::to_string).collect();
        for id in ids.iter().filter(|id| !expected.contains_key(*id)) {
            wrong.push(format!("{label}: {id} conquered, but not in PoB"));
        }
        for (id, theirs) in expected {
            nodes += 1;
            let Some(node) = ours.get(&id.parse::<u32>().unwrap()) else {
                wrong.push(format!("{label}: {id} not conquered"));
                continue;
            };
            // The pictures. PoB keeps the effect of a tattoo that the jewel replaced, but draws it
            // for tattoos only.
            let look = node.look.as_ref();
            let icon = look.map(|l| &l.icon).or(raw.nodes[id].icon.as_ref());
            let effect = look.and_then(|l| l.effect.as_deref());
            if icon.map(String::as_str) != theirs["icon"].as_str()
                || (node.is_tattoo && effect != theirs["effect"].as_str())
                || node.abyss != theirs["abyss"].as_bool().unwrap()
            {
                wrong.push(format!(
                    "{label}: {id} looks like {look:?}, {}\n  PoB  {theirs}",
                    node.abyss
                ));
            }
            let mut lines = node.stats.lines.clone();
            let mut their_lines: Vec<String> = match &theirs["sd"] {
                Value::Array(a) => a.iter().map(|l| l.as_str().unwrap().to_string()).collect(),
                _ => Vec::new(),
            };
            // PoB rolls these passives' two stats from either one at random (see
            // docs/upstream-quirks.md, Q74), so the fixture has no numbers for them. We take the
            // first stat's roll for both.
            if theirs.get("random").is_some() {
                let numbers: Vec<String> = lines
                    .iter()
                    .map(|l| l.chars().filter(char::is_ascii_digit).collect())
                    .collect();
                let text: Vec<String> =
                    lines.iter().zip(&numbers).map(|(l, n)| l.replace(n.as_str(), "#")).collect();
                if text != their_lines || numbers[0] != numbers[1] {
                    wrong.push(format!("{label}: {id}\n  ours {lines:?}\n  PoB  {theirs}"));
                }
                continue;
            }
            // These notables' stats are added in hash order.
            let sort = node.name.ends_with(" of the Vaal");
            if sort {
                lines.sort();
                their_lines.sort();
            }
            let keystone: Value = theirs.get("keystone").cloned().into_iter().collect();
            // The tooltip: the name, an empty line, the stats and the reminder text.
            let mut tooltip = node.stats.tooltip_lines();
            let mut their_tooltip: Vec<String> =
                serde_json::from_value(theirs["tooltip"].clone()).unwrap();
            assert!(their_tooltip.remove(0).ends_with(&node.name), "{label}: {id} {theirs}");
            if !tooltip.is_empty() {
                assert_eq!(their_tooltip.remove(0), "");
            }
            let reminder = if look.is_none() { &raw.nodes[id].reminder_text } else { &Vec::new() };
            tooltip.extend(reminder.iter().map(|line| format!("^xA0A080{line}")));
            // A new keystone keeps the old one's flavour text (see docs/upstream-quirks.md, Q85).
            let flavour = &raw.nodes[id].flavour_text;
            tooltip.extend(flavour.iter().map(|line| format!("^xAF6025{line}")));
            if sort {
                tooltip.sort();
                their_tooltip.sort();
            }
            if tooltip != their_tooltip {
                wrong.push(format!("{label}: {id}\n  ours {tooltip:?}\n  PoB  {their_tooltip:?}"));
            }
            if node.name != theirs["name"].as_str().unwrap()
                || node.is_tattoo != theirs["tattoo"].as_bool().unwrap()
                || lines != their_lines
                || !same(&node.stats.mods, theirs["mods"].clone(), sort)
                || !same(node.stats.keystone.as_slice(), keystone, false)
            {
                wrong.push(format!("{label}: {id}\n  ours {node:?}\n  PoB  {theirs}"));
            }
        }
    }
    println!("{nodes} passives, {skipped} cases skipped (no table)");
    assert!(nodes > 500);
    assert!(
        wrong.is_empty(),
        "{} of {nodes} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(8)].join("\n")
    );
}

/// Reading all seeds in one go gives the same as reading them one at a time.
#[test]
fn all_seeds_read_alike() {
    let data = GameData::load(&root().join("../../data/poe1")).unwrap();
    let (game, tables) = (&data.timeless, &data.timeless_tables);
    // A notable and a small passive near the Duelist's start, and a socket.
    let (notable, small, socket) = (game.node_index[7].0, game.node_index[460].0, 54127);
    for ty in 1..=11 {
        if !tables.has(game, ty) {
            continue; // PoB's big tables aren't here.
        }
        let mut seeds = 0;
        // Finding one seed starts from the first, so only some are compared.
        let mut some = |seed: u32| {
            seeds += 1;
            seed.is_multiple_of(980).then_some(f64::from(seed))
        };
        if ty < 7 {
            for node in [notable, small] {
                tables.read_all(game, ty, node, |seed, all| {
                    if let Some(s) = some(seed) {
                        assert_eq!(all, tables.read(game, ty, s, node), "type {ty} seed {seed}");
                    }
                });
            }
        } else {
            let path = std::collections::BTreeSet::from([notable, small, socket]);
            let zorath = (ty == 11).then_some(&path);
            tables.read_abyss_all(game, ty, socket, zorath.map(|p| (p, "None")), |seed, all| {
                if let Some(s) = some(seed) {
                    let mut one = tables.read_abyss(game, ty, s, socket, zorath);
                    // This one has the passives of every ascendancy.
                    one.retain(|id, _| ty != 11 || path.contains(id));
                    assert_eq!(*all, one, "type {ty} seed {seed}");
                }
            });
        }
        let (min, max) = game.seeds[&ty];
        assert!(seeds > max - min, "type {ty}: {seeds} seeds");
    }
}
