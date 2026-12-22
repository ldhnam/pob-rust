//! The popups that change an item, sorted by a stat, and the stat changes in their tooltips,
//! checked against Path of Building.
//!
//! The fixture `tests/fixtures/item_choices.json.gz` holds what PoB's popups list on some calc
//! test builds, each row's value of the stat (the affix lists only have their order), and some
//! rows' tooltips. Regenerate it with `cargo run -p pob-export -- export --only item_choices`.

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::compare::compare_notable;
use pob_calc::item_choice::{choice_powers, compare_choice};
use pob_calc::item_sort::{Progress, power_order};
use pob_calc::output::MiscCalculator;
use pob_calc::power::power_stats;
use pob_calc::sidebar::NumberFormat;
use pob_items::choice::Choice;
use pob_items::cluster::added_notable;
use pob_items::corrupt::CorruptSource;
use pob_items::enchant::{anoint_notables, search_notables};
use pob_items::implicit::{ImplicitMod, ImplicitSource};
use pob_items::{ItemData, ParsedItem};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn same(a: f64, b: f64) -> bool {
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

/// One of a popup's lists: the item its choices are tried on, and each row's text, choice to
/// sort by, and choice for the tooltip.
struct List {
    item: ParsedItem,
    rows: Vec<(String, Choice, Choice)>,
}

/// The lists of a case's popup, in their usual order.
fn lists(case: &Value, item: &ParsedItem, ctx: &LoadContext<'_>, version: &str) -> Vec<List> {
    let data = &ctx.items;
    let source = case["source"].as_str().unwrap_or_default();
    let one = |rows| vec![List { item: item.clone(), rows }];
    let explicit = |m| Choice::Explicit(m);
    match case["kind"].as_str().unwrap() {
        "added" => {
            let sources = item.added_sources(data);
            let source = sources.iter().find(|s| s.name == source).unwrap();
            let row = |m: &pob_items::added::AddedMod| {
                (m.label.clone(), explicit(m.into()), explicit(m.into()))
            };
            one(source.mods.iter().map(row).collect())
        }
        "enchant" => {
            let sources = item.enchantments(data).unwrap().sources(case["skill"].as_str());
            let (_, texts) = sources.into_iter().find(|(name, _)| *name == source).unwrap();
            let choice = |t: &String| Choice::Enchant(0, t.clone());
            one(texts.iter().map(|t| (t.clone(), choice(t), choice(t))).collect())
        }
        "corrupt" => {
            let source =
                if source == "Scourge" { CorruptSource::Scourge } else { CorruptSource::Corrupted };
            let slots: &[usize] = if source == CorruptSource::Scourge { &[0, 2] } else { &[0] };
            let list = |slot: &usize| {
                let mods = item.corrupt_choices(data, source, *slot).into_iter();
                let rows = mods.map(|m| {
                    let sort = source.choice(m.into());
                    (m.lines.join("/"), sort, Choice::Implicit(m.into()))
                });
                List { item: item.clone(), rows: rows.collect() }
            };
            slots.iter().map(list).collect()
        }
        "implicit" => {
            let source = implicit_source(case, item, data);
            let mods = source.groups.iter().flat_map(|g| &g.mods).zip(source.choices());
            let row = |(m, sort): (&ImplicitMod, Choice)| {
                (m.label.clone(), sort, source.kind.tip(m.text.clone()))
            };
            one(mods.map(row).collect())
        }
        "crucible" => {
            let tree = ctx.tree(version);
            let choices = item.crucible_choices(data, tree.as_ref().map(|t| &t.raw));
            let row = |(label, place): &(String, usize)| {
                let info = &data.crucible[*place].info;
                (label.clone(), explicit(info.into()), explicit(info.into()))
            };
            one(choices.nodes[0].iter().map(row).collect())
        }
        "anoint" => {
            let notables = anoint_notables(&ctx.tree(version).unwrap().raw);
            let found = search_notables(&notables, source, 0).into_iter();
            let choice = |name: &str| Choice::Anoint(0, Some(name.to_string()));
            one(found
                .map(|i| &notables[i])
                .map(|n| (n.name.clone(), choice(&n.name), choice(&n.name)))
                .collect())
        }
        "affix" | "notable" => {
            let pool = item.affix_pool(data).unwrap();
            let slots = item.affix_slots().into_iter();
            let list = |slot| {
                let mut bare = item.clone();
                if item.affix(slot).is_some() {
                    bare.set_affix(data, slot, None);
                }
                let groups = item.affix_choices(data, slot);
                let rows = groups.iter().map(|g| {
                    let choice = || explicit((&pool[g.middle()]).into());
                    (g.label.clone(), choice(), choice())
                });
                List { item: bare, rows: rows.collect() }
            };
            slots.map(list).collect()
        }
        kind => panic!("{kind}"),
    }
}

/// Whether two implicits are the same but for their numbers and whose presence they need. PoB leaves
/// groups of those in any order (Q82).
fn same_mod(a: &str, b: &str) -> bool {
    let plain = |s: &str| -> String {
        let text = s.rsplit_once("Presence, ").map_or(s, |(_, rest)| rest);
        text.chars().filter(|c| !c.is_ascii_digit() && *c != '.').collect()
    };
    plain(a) == plain(b)
}

/// The source of an "Add Implicit..." case.
fn implicit_source(case: &Value, item: &ParsedItem, data: &ItemData) -> ImplicitSource {
    let mut sources = item.implicit_sources(data).into_iter();
    sources.find(|s| Some(s.kind.name()) == case["source"].as_str()).unwrap()
}

#[test]
fn item_choices_match_pob() {
    let path = root().join("crates/pob-calc/tests/fixtures/item_choices.json.gz");
    let mut text = String::new();
    let file = std::fs::File::open(&path).unwrap();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let nf = NumberFormat::default();

    let stats = power_stats().iter().filter(|s| s.stat.is_some()).map(|s| s.label);
    let offered: Vec<&str> = std::iter::once("Default").chain(stats).collect();
    let theirs = fixture["stats"].as_array().unwrap().iter().filter_map(Value::as_str);
    assert_eq!(offered, theirs.collect::<Vec<_>>());

    let mut failures: Vec<String> = Vec::new();
    let (mut rows_checked, mut tips_checked) = (0, 0);
    // The cases of one build follow each other, so its calculator is made once.
    let cases = fixture["cases"].as_array().unwrap();
    for group in cases.chunk_by(|a, b| a["file"] == b["file"]) {
        let file = group[0]["file"].as_str().unwrap();
        let xml = std::fs::read_to_string(root().join(file)).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let version = &build.tree.specs[build.tree.active_spec - 1].tree_version;
        let calc = MiscCalculator::new(&build, &ctx);
        for case in group {
            let raw = case["raw"].as_str().unwrap();
            let mut item = pob_items::load_item(raw, None, false, &ctx.items);
            item.id = case["id"].as_u64().map(|id| id as u32);
            let kind = case["kind"].as_str().unwrap();
            let stat = case["stat"].as_str();
            let what =
                format!("{} {} {kind} by {stat:?}", file.rsplit('/').next().unwrap(), item.name);
            let ours = lists(case, &item, &ctx, version);
            let theirs = case["lists"].as_array().unwrap();
            assert_eq!(ours.len(), theirs.len(), "{what}: lists");
            for (n, (List { item: base, rows }, pob)) in ours.into_iter().zip(theirs).enumerate() {
                let what = format!("{what}, list {n}");
                let labels = pob["rows"].as_array().unwrap();
                let labels: Vec<&str> = labels.iter().filter_map(|r| r["label"].as_str()).collect();
                assert_eq!(rows.len(), labels.len(), "{what}: rows");
                // Crucible mods can't be sorted; PoB's are in the order of their text.
                let mut order: Vec<usize> = (0..rows.len()).collect();
                if let Some(stat) = stat {
                    let stat = power_stats().iter().find(|s| s.stat == Some(stat)).unwrap();
                    let choices: Vec<&Choice> = rows.iter().map(|r| &r.1).collect();
                    let progress = Progress::default();
                    let powers = choice_powers(&build, &ctx, &base, &choices, stat, &progress);
                    order.sort_by(|a, b| power_order(powers[*a], powers[*b]));
                    // Implicits stay together in groups.
                    if kind == "implicit" {
                        let source = implicit_source(case, &item, &ctx.items);
                        order = source.sorted(&order).concat();
                    }
                    let powers: Vec<_> = order.iter().map(|i| powers[*i]).collect();
                    for (i, row) in pob["rows"].as_array().unwrap().iter().enumerate() {
                        rows_checked += 1;
                        let ours = &rows[order[i]].0;
                        let theirs = row["power"].as_f64();
                        // Q80 to Q83: PoB's sort leaves affixes and vestigial implicits with the same
                        // value, and corruptions and eldritch implicits that tie before it, in no
                        // order of note.
                        let place = order.iter().position(|o| rows[*o].0 == labels[i]);
                        let tie = (matches!(kind, "affix" | "corrupt")
                            || (kind == "implicit"
                                && (same_mod(ours, labels[i]) || case["source"] == "Vestigial")))
                            && place.is_some_and(|p| powers[p] == powers[i]);
                        let equal = theirs.is_none_or(|t| powers[i].is_some_and(|p| same(p, t)));
                        if (ours != labels[i] && !tie) || !equal {
                            failures.push(format!(
                                "{what}, row {i}: ours {ours} {:?}, PoB {} {theirs:?}",
                                powers[i], labels[i]
                            ));
                        }
                    }
                }
                for tip in pob["tips"].as_array().unwrap() {
                    tips_checked += 1;
                    let row = tip["row"].as_u64().unwrap() as usize - 1;
                    // The affix and crucible lists start with "None".
                    let first =
                        usize::from(matches!(kind, "affix" | "notable" | "crucible" | "corrupt"));
                    let label = labels[row - first];
                    let choice = &rows.iter().find(|r| r.0 == label).unwrap().2;
                    let lines = match added_notable(label) {
                        Some(notable) if kind == "notable" => compare_notable(&calc, notable, &nf),
                        _ => compare_choice(&calc, &item, choice, &nf),
                    };
                    let lines: Vec<&str> = lines
                        .iter()
                        .flat_map(|l| l.split('\n'))
                        .skip_while(|l| l.is_empty())
                        .collect();
                    let theirs = tip["lines"].as_array().unwrap();
                    let theirs: Vec<&str> = theirs.iter().filter_map(Value::as_str).collect();
                    if lines != theirs {
                        failures
                            .push(format!("{what}, tip of {label}:\n{lines:#?}\nPoB {theirs:#?}"));
                    }
                }
            }
        }
    }
    println!("{rows_checked} rows and {tips_checked} tooltips, {} failures", failures.len());
    assert!(rows_checked > 500 && tips_checked > 50, "{rows_checked} {tips_checked}");
    assert!(failures.is_empty(), "{}", failures[..failures.len().min(12)].join("\n"));
}
