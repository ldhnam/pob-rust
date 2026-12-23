//! The Compare tab against Path of Building: each view's rows for pairs of committed builds.
//!
//! The fixture `tests/fixtures/compare_tab.json.gz` holds the texts PoB draws
//! (`cargo run -p pob-export -- export --only compare_tab`).

use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_calc::build_compare::{
    CalcsSection, Comparison, ItemRow, Side, StatRow, compare, config_rows, only_different, prepare,
};
use pob_calc::calc_sections::calc_sections;
use pob_calc::config_view::config_entries;
use pob_calc::{CalcMode, calculate, calculate_mode};
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/compare_tab.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The stat list with each row's height in the list: a row takes 17 pixels, a gap 6.
fn stats(ours: &Comparison) -> Value {
    let mut y = 0;
    let mut rows = Vec::new();
    for row in &ours.stats {
        match row {
            StatRow::Gap => y += 6,
            StatRow::Stat { label, values: [primary, compare], difference } => {
                let mut row =
                    json!({ "y": y, "label": label, "primary": primary, "compare": compare });
                if let Some(difference) = difference {
                    row["difference"] = json!(difference);
                }
                rows.push(row);
                y += 17;
            }
        }
    }
    json!(rows)
}

/// The socket groups: the title, then 18 pixels a gem, and 8 between pairs.
fn groups(ours: &Comparison) -> Value {
    let mut y = 4;
    let mut rows = Vec::new();
    for pair in &ours.groups {
        // Both titles are drawn before the gems.
        let sides = || {
            pair.sides
                .iter()
                .zip(["primary", "compare"])
                .filter_map(|(g, s)| Some((g.as_ref()?, s)))
        };
        for (group, side) in sides() {
            rows.push(json!({ "side": side, "y": y, "text": group.title }));
        }
        let mut end = y;
        for (group, side) in sides() {
            for (i, text) in group.gems.iter().enumerate() {
                rows.push(json!({ "side": side, "y": y + 18 * (i + 1), "text": text }));
            }
            end = end.max(y + 18 * (group.gems.len() + 1));
        }
        y = end + 8;
    }
    json!(rows)
}

const UNALLOCATED: &str = "^xFF9922  (tree missing allocated node)";

/// The slots, with the title PoB draws before the jewels.
fn items(rows: &[ItemRow], expanded: bool) -> Value {
    let mut out = Vec::new();
    for row in rows {
        if row.node.is_some() && !out.iter().any(|r: &Value| r["label"] == "^7-- Jewels --") {
            out.push(json!({ "label": "^7-- Jewels --", "texts": [], "compare": [] }));
        }
        let [primary, other] = &row.items;
        let warning = |item: &Option<pob_calc::build_compare::SlotItem>| {
            if item.as_ref().is_some_and(|i| i.unallocated) { UNALLOCATED } else { "" }
        };
        let mut shown = if expanded {
            let card = |item: &Option<pob_calc::build_compare::SlotItem>| match item {
                Some(item) => item.card.concat(),
                None => vec!["^8(empty)".to_string()],
            };
            let mut texts = vec![row.difference.clone()];
            texts.extend(card(primary));
            json!({
                "label": format!("^7{}:{}", row.label, warning(primary)),
                "texts": texts,
                "compare": card(other),
            })
        } else {
            let name = |item: &Option<pob_calc::build_compare::SlotItem>| match item {
                Some(shown) => format!("{}{}", shown.name, warning(item)),
                None => "^7(empty)".into(),
            };
            json!({
                "label": format!("^7{}:", row.label),
                "texts": [name(primary), row.difference, name(other)],
                "compare": [],
            })
        };
        if row.missing && other.is_some() {
            shown["missing"] = json!(true);
        }
        out.push(shown);
    }
    json!(out)
}

fn calcs(sections: &[CalcsSection]) -> Value {
    let subs = sections.iter().flat_map(|s| &s.subsections).map(|sub| {
        let row = |r: &pob_calc::build_compare::CalcsRow| {
            json!([
                format!("{}^7:", r.label),
                format!("^7{}", r.values[0]),
                format!("^7{}", r.values[1])
            ])
        };
        let mut out = json!({
            "label": format!("^7{}:", sub.label),
            "rows": sub.rows.iter().map(row).collect::<Vec<_>>(),
        });
        if let Some([primary, other]) = &sub.extra {
            out["extra"] = json!(format!("^x33FF77{primary}  ^8|  ^xFF9922{other}"));
        }
        out
    });
    json!(subs.collect::<Vec<_>>())
}

/// Adds the first rows that differ to `failures`. An empty list is an empty Lua table, which is
/// written as an object.
fn check(what: &str, ours: &Value, pob: &Value, failures: &mut Vec<String>) {
    fn lists(value: &Value) -> Value {
        match value {
            Value::Object(map) if map.is_empty() => json!([]),
            Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), lists(v))).collect(),
            Value::Array(list) => list.iter().map(lists).collect(),
            Value::Number(n) => json!(n.as_f64()),
            other => other.clone(),
        }
    }
    let (ours, pob) = (lists(ours), lists(pob));
    if ours == pob {
        return;
    }
    let (a, b) = (ours.as_array().unwrap(), pob.as_array().unwrap());
    let wrong = (0..a.len().max(b.len())).filter(|i| a.get(*i) != b.get(*i));
    let rows =
        wrong.take(3).map(|i| format!("\n  {i} ours {:?}\n    pob  {:?}", a.get(i), b.get(i)));
    failures.push(format!("{what}: {} rows, PoB {}{}", a.len(), b.len(), rows.collect::<String>()));
}

#[test]
fn views_match_pob() {
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let sections = calc_sections(&game.tables);
    let entries = config_entries(&game.tables);
    let fixture = fixture();
    let mut failures = Vec::new();
    for pair in fixture["pairs"].as_array().unwrap() {
        let load = |side: &str| {
            let file = pair[side].as_str().unwrap();
            load_build(&std::fs::read_to_string(root().join(file)).unwrap(), &ctx).unwrap()
        };
        let (primary, mut other) = (load("primary"), load("compare"));
        prepare(&mut other);
        let mains = [calculate(&primary, &ctx), calculate(&other, &ctx)];
        let calcs_envs = [&primary, &other].map(|b| calculate_mode(b, &ctx, CalcMode::Calcs));
        let sides = [
            Side { build: &primary, main: &mains[0], calcs: &calcs_envs[0] },
            Side { build: &other, main: &mains[1], calcs: &calcs_envs[1] },
        ];
        let ours = compare(&sides[0], &sides[1], &ctx, &sections, &entries);

        let name = |side: &str| pair[side].as_str().unwrap().rsplit('/').next().unwrap();
        let mut view = |view: &str, rows: Value| {
            let what = format!("{} | {} {view}", name("primary"), name("compare"));
            check(&what, &rows, &pair[view], &mut failures);
        };
        view("summary", stats(&ours));
        view("skills", groups(&ours));
        view("items", items(&ours.items, false));
        view("itemLines", items(&ours.items, true));
        view("calcs", calcs(&only_different(&ours.calcs, false)));
        view("calcsDifferent", calcs(&only_different(&ours.calcs, true)));
        for (key, all, search) in
            [("config", false, ""), ("configAll", true, ""), ("configSearch", true, "Enemy")]
        {
            let inputs = [&mains[0].config_input, &mains[1].config_input];
            let shown = config_rows(&entries, inputs, &ours.config_relevant, all, search);
            let section = |s: &pob_calc::build_compare::ConfigSection| {
                let rows: Vec<Value> = (s.rows.iter())
                    .map(|r| json!({ "var": entries[r.entry].var, "differs": r.differs }))
                    .collect();
                let differences = s.rows.iter().filter(|r| r.differs).count();
                json!({ "name": s.name, "differences": differences, "rows": rows })
            };
            view(key, json!(shown.iter().map(section).collect::<Vec<_>>()));
        }
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}
