//! Item text parsing checked against Path of Building's `Item:ParseRaw`.
//!
//! The fixture `tests/fixtures/items_parse.json.gz` holds every unique and rare template
//! parsed by PoB: the fields `ParseRaw` sets and every mod line, plus each unique variant's
//! selected base. Regenerate it with `cargo run -p pob-export -- export --only items_parse`.

use std::io::Read;
use std::path::PathBuf;

use pob_items::{ItemData, ParsedItem, parse_item};
use pob_modparser::conformance::same_mods;
use pob_modparser::mods_from_json;
use serde_json::Value;

mod common;
use common::par_filter_map;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture() -> Value {
    load_gz("items_parse.json.gz")
}

fn load_gz(name: &str) -> Value {
    let file = std::fs::File::open(root().join("tests/fixtures").join(name)).unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn item_data() -> ItemData {
    let data = pob_data::GameData::load(&root().join("../../data/poe1")).unwrap();
    ItemData::from_game_data(&data)
}

/// Makes both sides comparable: numbers at 14 significant digits (as PoB stores them), and an
/// empty Lua table equal to an empty list or map.
fn norm(v: &Value) -> Value {
    match v {
        Value::Number(n) => Value::String(pob_modparser::lua_rt::fmt_num(n.as_f64().unwrap())),
        Value::Array(a) if a.is_empty() => Value::Array(Vec::new()),
        Value::Object(o) if o.is_empty() => Value::Array(Vec::new()),
        Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), norm(v))).collect()),
        other => other.clone(),
    }
}

const LINE_LISTS: &[&str] = &[
    "enchantModLines",
    "scourgeModLines",
    "implicitModLines",
    "explicitModLines",
    "crucibleModLines",
    "classRequirementModLines",
    "buffModLines",
];

/// The differences between our item and PoB's, one string each.
fn diff(ours: &ParsedItem, pob: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mine = serde_json::to_value(ours).unwrap();
    let (mine, theirs) = (mine.as_object().unwrap(), pob.as_object().unwrap());
    let skip = |k: &str| {
        matches!(k, "raw" | "rarityArg" | "highQuality" | "buildRaw") || LINE_LISTS.contains(&k)
    };
    let keys: std::collections::BTreeSet<&String> =
        mine.keys().chain(theirs.keys()).filter(|k| !skip(k)).collect();
    for k in keys {
        let (a, b) = (mine.get(k).map(norm), theirs.get(k).map(norm));
        if a != b {
            out.push(format!("{k}: ours {a:?}, pob {b:?}"));
        }
    }
    for list in LINE_LISTS {
        let ours_lines = &mine[*list];
        let pob_lines = theirs[*list].as_array().cloned().unwrap_or_default();
        let ours_vec = ours_lines.as_array().cloned().unwrap_or_default();
        if ours_vec.len() != pob_lines.len() {
            let texts = |v: &[Value]| v.iter().map(|l| l["line"].clone()).collect::<Vec<_>>();
            out.push(format!(
                "{list}: {} lines vs {}: ours {:?} pob {:?}",
                ours_vec.len(),
                pob_lines.len(),
                texts(&ours_vec),
                texts(&pob_lines)
            ));
            continue;
        }
        let parsed = match *list {
            "enchantModLines" => &ours.enchant_mod_lines,
            "scourgeModLines" => &ours.scourge_mod_lines,
            "implicitModLines" => &ours.implicit_mod_lines,
            "explicitModLines" => &ours.explicit_mod_lines,
            "crucibleModLines" => &ours.crucible_mod_lines,
            "classRequirementModLines" => &ours.class_requirement_mod_lines,
            _ => &ours.buff_mod_lines,
        };
        for (i, (a, b)) in ours_vec.iter().zip(&pob_lines).enumerate() {
            let mut b = b.clone();
            let pob_mods = b.as_object_mut().unwrap().remove("modList").unwrap_or(Value::Null);
            if norm(a) != norm(&b) {
                out.push(format!("{list}[{i}]: ours {a}, pob {b}"));
            }
            match mods_from_json(pob_mods.clone()) {
                Ok(pob_mods) => {
                    if !same_mods(&Some(parsed[i].mods.clone()), &Some(pob_mods.clone())) {
                        out.push(format!(
                            "{list}[{i}] mods ({:?}): ours {:?}, pob {:?}",
                            parsed[i].line, parsed[i].mods, pob_mods
                        ));
                    }
                }
                // Mods holding a Lua function (radius jewel `JewelFunc`s) don't round-trip
                // through JSON: compare their names, types and jewel function type.
                Err(_) => {
                    let sig = |name: &str, ty: &Value, kind: &Value| format!("{name}/{ty}/{kind}");
                    let theirs: Vec<String> = pob_mods
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|m| {
                            sig(m["name"].as_str().unwrap_or(""), &m["type"], &m["value"]["type"])
                        })
                        .collect();
                    let mine: Vec<String> = parsed[i]
                        .mods
                        .iter()
                        .map(|m| {
                            let j = serde_json::to_value(m).unwrap();
                            sig(m.name.as_str(), &j["type"], &j["value"]["type"])
                        })
                        .collect();
                    if mine != theirs {
                        out.push(format!(
                            "{list}[{i}] mods ({:?}): ours {mine:?}, pob {theirs:?}",
                            parsed[i].line
                        ));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn items_parse_like_pob() {
    check_items(&fixture(), &item_data());
}

/// Game clipboard and advanced copy texts: every item text PoB's own item specs parse.
#[test]
fn game_copy_items_parse_like_pob() {
    let fixture = load_gz("items_game.json.gz");
    assert!(fixture["items"].as_array().unwrap().len() > 300);
    check_items(&fixture, &item_data());
}

fn check_items(fixture: &Value, data: &ItemData) {
    let items = fixture["items"].as_array().unwrap();
    let check = |pob: &Value| {
        let raw = pob["raw"].as_str().unwrap();
        let rarity = pob["rarityArg"].as_str();
        let high_quality = pob["highQuality"].as_bool().unwrap_or(true);
        let ours = parse_item(raw, rarity, high_quality, data);
        let mut d = diff(&ours, pob);
        if let Some(problem) = build_raw_diff(&ours, pob["buildRaw"].as_str().unwrap()) {
            d.push(problem);
        }
        (!d.is_empty()).then(|| format!("{}:\n    {}", pob["name"], d.join("\n    ")))
    };
    let failures = par_filter_map(items, check);
    for f in failures.iter().take(40) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} items differ", failures.len(), items.len());
}

/// Compares `build_raw` with PoB's `BuildRaw`. PoB writes base lines in Lua's table order,
/// so those lines may come in any order (see docs/upstream-quirks.md, Q20). When PoB's own
/// `BuildRaw` raised an error (an item whose base PoB didn't find), there's nothing to compare.
fn build_raw_diff(ours: &ParsedItem, pob: &str) -> Option<String> {
    if pob.starts_with("error: ") {
        return None;
    }
    let mine = ours.build_raw();
    if mine == pob {
        return None;
    }
    let is_base = |line: &str| {
        let text = line.rsplit('}').next().unwrap_or(line);
        ours.base_lines.iter().any(|(name, _)| name == text)
    };
    let split = |text: &str| {
        let (mut rest, mut bases) = (Vec::new(), Vec::new());
        for l in text.split('\n') {
            if is_base(l) { bases.push(l.to_string()) } else { rest.push(l.to_string()) }
        }
        bases.sort();
        (rest, bases)
    };
    if split(&mine) == split(pob) {
        return None;
    }
    Some(format!("buildRaw:\n      ours {mine:?}\n      pob  {pob:?}"))
}

#[test]
fn every_variant_selects_pobs_base() {
    let fixture = fixture();
    let data = item_data();
    let items = fixture["items"].as_array().unwrap();
    let cases = fixture["variants"].as_array().unwrap();
    // Items with many variants (some have hundreds, each re-parsing a long text) are checked at
    // up to 8 evenly spaced variants, always including the first and last.
    let mut per_item: std::collections::BTreeMap<u64, Vec<&Value>> = Default::default();
    for case in cases {
        per_item.entry(case["item"].as_u64().unwrap()).or_default().push(case);
    }
    let sampled: Vec<&Value> = per_item
        .values()
        .flat_map(|cs| {
            let n = cs.len();
            let picks: std::collections::BTreeSet<usize> =
                if n <= 8 { (0..n).collect() } else { (0..8).map(|k| k * (n - 1) / 7).collect() };
            picks.into_iter().map(|i| cs[i]).collect::<Vec<_>>()
        })
        .collect();
    let failures = par_filter_map(&sampled, |case| {
        let case = *case;
        let item = &items[case["item"].as_u64().unwrap() as usize - 1];
        let raw = item["raw"].as_str().unwrap();
        let selected = case["selected"].as_u64().unwrap();
        // Insert "Selected Variant: N" after the last "Variant:" line, as PoB saves it.
        let lines: Vec<&str> = raw.split('\n').collect();
        let last = lines.iter().rposition(|l| l.starts_with("Variant:")).unwrap_or(0);
        let mut text = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            text.push(l.to_string());
            if i == last {
                text.push(format!("Selected Variant: {selected}"));
            }
        }
        let ours = parse_item(&text.join("\n"), item["rarityArg"].as_str(), true, &data);
        let got = (ours.variant, ours.base_name.clone(), ours.name.clone(), ours.item_type.clone());
        let want = (
            case["variant"].as_f64(),
            case["baseName"].as_str().map(str::to_string),
            case["name"].as_str().unwrap().to_string(),
            case["type"].as_str().map(str::to_string),
        );
        (got != want)
            .then(|| format!("{} variant {selected}: ours {got:?}, pob {want:?}", item["name"]))
    });
    for f in failures.iter().take(10) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} variant cases differ", failures.len(), sampled.len());
    assert!(sampled.len() > 2000, "too few variant cases checked: {}", sampled.len());
}
