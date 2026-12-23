//! The party tab against Path of Building: what a build exports to its party ("Export Support"),
//! and what the tab holds, shows and changes after a member's build is imported.
//!
//! The fixture `tests/fixtures/party.json.gz` holds PoB's texts for every committed build and the
//! stats after each step of a chain of imports (`cargo run -p pob-export -- export --only party`).
//! The builds in `tests/fixtures/party/` are members made for it: one with auras, curses, warcries and
//! links, one with mines and auras that affect enemies, and one with minions.

use std::io::Read;
use std::path::PathBuf;

use pob_build::BuildFile;
use pob_build::model::{LoadContext, load_build};
use pob_build::party::{PartyBlock, PartyTexts};
use pob_calc::env::OutputValue;
use pob_calc::party::labels;
use pob_calc::party_export::exported_buffs;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/party.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Whether every timeless jewel table the last calculation needed was there (the big ones aren't in
/// this repo).
fn had_tables(game: &pob_data::GameData) -> bool {
    game.timeless_tables.take_wanted().is_empty()
}

/// Two texts are the same when their lines are, with numbers equal at 13 significant digits: PoB
/// writes 14, whose last one can differ after the many steps to it.
fn same_text(a: &str, b: &str) -> bool {
    let number = |s: &str| s.parse::<f64>().ok().map(|n| format!("{n:.12e}"));
    let same = |a: &str, b: &str| a == b || (number(a).is_some() && number(a) == number(b));
    let parts = |s: &'_ str| -> Vec<String> {
        s.split_inclusive(['|', '\n', '=', '/', ',']).map(|p| p.to_string()).collect()
    };
    let (a, b) = (parts(a), parts(b));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(a, b)| {
            let end = ['|', '\n', '=', '/', ','];
            same(a.trim_end_matches(end), b.trim_end_matches(end))
        })
}

/// Sorts each run of mod lines (they have a `|`), as the fixture's are: PoB lists a buff's mods in the
/// order of a Lua table, which changes from run to run.
fn sort_mods(text: &str) -> String {
    let mut lines: Vec<&str> = text.split('\n').collect();
    for run in lines.chunk_by_mut(|a, b| a.contains('|') && b.contains('|')) {
        run.sort_unstable();
    }
    lines.join("\n")
}

/// The first lines that differ, for the failure message.
fn first_difference(ours: &str, pob: &str) -> String {
    let (a, b): (Vec<_>, Vec<_>) = (ours.lines().collect(), pob.lines().collect());
    let at = (0..a.len().max(b.len()))
        .find(|i| !same_text(a.get(*i).unwrap_or(&"<none>"), b.get(*i).unwrap_or(&"<none>")))
        .unwrap_or(0);
    format!("line {at}:\n    ours {:?}\n    pob  {:?}", a.get(at), b.get(at))
}

#[test]
fn exports_match_pob() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let fixture = fixture();
    let (mut failures, mut skipped) = (Vec::new(), 0);
    let exports = fixture["exports"].as_array().unwrap();
    for pob in exports {
        let file = pob["file"].as_str().unwrap();
        let build = load_build(&std::fs::read_to_string(root().join(file)).unwrap(), &ctx).unwrap();
        let ours = exported_buffs(&build, &ctx);
        if !had_tables(&game) {
            skipped += 1;
            continue;
        }
        for block in PartyBlock::ALL {
            let theirs = pob["texts"][block.name()].as_str().unwrap();
            let ours = sort_mods(&ours[block]);
            if !same_text(&ours, theirs) {
                let difference = first_difference(&ours, theirs);
                failures.push(format!("{file} {}: {difference}", block.name()));
            }
        }
    }
    assert!(skipped <= 6, "{skipped} of {} builds skipped", exports.len());
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

/// A label's lines, sorted as the fixture's are.
fn sorted_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    lines.sort_unstable();
    lines
}

#[test]
fn imports_change_the_build_like_pob() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let fixture = fixture();
    let mut failures = Vec::new();
    let mut open: Option<(String, BuildFile, pob_build::BuildData)> = None;
    for step in fixture["imports"].as_array().unwrap() {
        let file = step["file"].as_str().unwrap();
        if open.as_ref().is_none_or(|(name, ..)| name != file) {
            let xml = std::fs::read_to_string(root().join(file)).unwrap();
            let (document, data) = BuildFile::parse(&xml, &game).unwrap();
            open = Some((file.to_string(), document, data));
        }
        let (_, document, data) = open.as_mut().unwrap();
        let destination = step["destination"].as_str().unwrap();
        data.party.destination = PartyBlock::ALL.into_iter().find(|b| b.label() == destination);
        data.party.append = step["append"].as_bool().unwrap();
        let what = format!("{file} {destination} {} {}", step["append"], step["member"]);
        match step["member"].as_str() {
            Some(member) => {
                let any = data.party.import(fixture["members"][member].as_str().unwrap()).unwrap();
                assert_eq!(any, member != "plain", "{what}");
            }
            None => data.party.clear(),
        }
        let xml = document.to_xml(data, &game);

        // The section as PoB saves it: the same texts and settings.
        let original = std::fs::read_to_string(root().join(file)).unwrap();
        let end = format!("{}</PathOfBuilding>", step["party"].as_str().unwrap());
        // A build saved by PoB already has an empty section.
        let without: String = original
            .split_inclusive('\n')
            .filter(|line| !line.trim_start().starts_with("<Party "))
            .collect();
        let with_party = without.replace("</PathOfBuilding>", &end);
        let theirs = BuildFile::parse(&with_party, &game).unwrap().1.party;
        assert_eq!(data.party, theirs, "{what}");
        assert_eq!(BuildFile::parse(&xml, &game).unwrap().1.party, theirs, "{what}: saved");

        let ours = labels(&data.party.texts, &ctx.skills);
        for (name, label) in [
            ("Aura", &ours.auras),
            ("Curse", &ours.curses),
            ("Warcry Skills", &ours.warcries),
            ("Link Skills", &ours.links),
            ("EnemyMods", &ours.enemy_mods),
        ] {
            // An empty list is an empty Lua table, which is written as an object.
            let theirs: Vec<&str> = step["labels"][name]
                .as_array()
                .map_or(Vec::new(), |lines| lines.iter().filter_map(Value::as_str).collect());
            if sorted_lines(label) != theirs {
                failures.push(format!("{what} {name}: ours {label:?} pob {theirs:?}"));
            }
        }

        // Not `xml`: a build without a tree gets one only in the app.
        let build = load_build(&with_party, &ctx).unwrap();
        let env = pob_calc::calculate(&build, &ctx);
        let minion = env.minion.as_ref().map(|m| &m.actor);
        for (side, actor) in
            [("player", Some(&env.player)), ("enemy", Some(&env.enemy)), ("minion", minion)]
        {
            let Some(actor) = actor else { continue };
            for (stat, pob) in step[side].as_object().unwrap() {
                let pob = match pob.as_str() {
                    Some("inf") => Some(f64::INFINITY),
                    Some("-inf") => Some(f64::NEG_INFINITY),
                    _ => pob.as_f64().or(pob.as_bool().map(|b| f64::from(u8::from(b)))),
                };
                let ours = match actor.output.get(stat) {
                    Some(OutputValue::Num(n)) => Some(*n),
                    Some(OutputValue::Bool(b)) => Some(f64::from(u8::from(*b))),
                    _ => None,
                };
                let digits = |v: Option<f64>| v.map(|v| format!("{:.12e}", v + 0.0));
                if digits(ours) != digits(pob) {
                    failures.push(format!("{what} {side} {stat}: ours {ours:?} pob {pob:?}"));
                }
            }
        }
    }
    let shown: Vec<String> = failures.iter().take(40).cloned().collect();
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), shown.join("\n"));
}

/// The exported texts go into the file next to the imported ones, and only when asked for.
#[test]
fn exported_texts_are_saved_and_dropped() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let mut file = BuildFile::new_empty();
    let data = file.read(&game).unwrap();
    file.to_xml(&data, &game);
    let mut texts = PartyTexts::default();
    texts[PartyBlock::Auras] = "Hatred\n100\n---".into();
    file.set_exported_buffs(Some(&texts));
    let mut member = pob_build::party::PartyTab::default();
    assert!(member.import(&file.xml()).unwrap());
    assert_eq!(member.texts, texts);
    file.set_exported_buffs(None);
    assert!(!file.xml().contains("ExportedBuffs"));
}
