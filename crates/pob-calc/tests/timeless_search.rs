//! "Find Timeless Jewel" checked against Path of Building.
//!
//! The fixture `tests/fixtures/timeless_search.json.gz` holds what PoB's own popup offers and
//! finds for every jewel type: its lists, 71 searches (their number of results, their sums, the
//! best totals and a sample of the rows), the best result's item and tooltip, and the fallback
//! weights it generates. Regenerate it with
//! `cargo run -p pob-export -- export --only timeless_search`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{Build, LoadContext, load_build};
use pob_calc::item_sort::Progress;
use pob_calc::power::power_stats;
use pob_calc::timeless_search::{
    DEVOTION, JEWELS, Settings, ascendancy_outcomes, fallback_weights, granted_passives,
    protectable, search, sockets, wanted_passives, weight_labels,
};
use pob_data::GameData;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/timeless_search.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// A list; Lua's empty table is exported as an empty object.
fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// PoB adds weights up in no fixed order, so the last digits differ.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn build(ctx: &LoadContext<'_>, file: &str) -> Build {
    load_build(&std::fs::read_to_string(root().join(file)).unwrap(), ctx).unwrap()
}

fn report(wrong: &[String]) {
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(12)].join("\n")
    );
}

#[test]
fn lists_match_pob() {
    let game = GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let fixture = fixture();
    let mut wrong = Vec::new();
    // PoB's slider for the second weight stays at 0 once a passive with one stat was chosen.
    let mut second = 1;
    for (i, theirs) in list(&fixture["lists"]).enumerate() {
        let ty = i as u8 + 1;
        let kind = &JEWELS[i];
        assert_eq!(kind.label, text(&theirs["type"]));
        assert_eq!(kind.conquerors, list(&theirs["conquerors"]).map(text).collect::<Vec<_>>());
        let ours = wanted_passives(&game.timeless, ty);
        // PoB leaves passives with the same label in no fixed order.
        let mut a: Vec<(String, String, Vec<String>)> =
            ours.iter().map(|w| (w.label.clone(), w.id.clone(), w.lines.clone())).collect();
        let lines = |v: &Value| list(v).map(|l| text(l).to_string()).collect::<Vec<_>>();
        let row = |m: &Value| {
            (text(&m["label"]).into(), text(&m["id"]).into(), lines(&m["descriptions"]))
        };
        let mut b: Vec<(String, String, Vec<String>)> =
            list(&theirs["mods"]).skip(1).map(row).collect();
        let order =
            |l: &[(String, String, Vec<String>)]| l.iter().map(|w| w.0.clone()).collect::<Vec<_>>();
        if order(&a) != order(&b) {
            wrong.push(format!("type {ty}: another order"));
        }
        a.sort();
        b.sort();
        if let Some((a, b)) = a.iter().zip(&b).find(|(a, b)| a != b) {
            wrong.push(format!("type {ty}\n  ours {a:?}\n  PoB  {b:?}"));
        }
        // What choosing a passive writes: a second weight only with a second stat.
        let picked: Vec<String> = list(&theirs["picked"])
            .map(|id| {
                let (count, ..) = weight_labels(&game.timeless, ty, text(id));
                (text(id), count)
            })
            .map(|(id, count)| {
                if count <= 1 {
                    second = 0;
                }
                format!("{id}, 1, {second}, 0")
            })
            .collect();
        if picked.join("\n") != text(&theirs["pickedText"]) {
            wrong.push(format!(
                "type {ty} picked\n  ours {picked:?}\n  PoB  {}",
                theirs["pickedText"]
            ));
        }
        if ty == 11 {
            let ours: Vec<(String, String)> =
                ascendancy_outcomes(&game.timeless).into_iter().map(|w| (w.id, w.label)).collect();
            let theirs: Vec<(String, String)> = list(&theirs["ascendancy"])
                .skip(1)
                .map(|w| (text(&w["id"]).into(), text(&w["label"]).into()))
                .collect();
            assert_eq!(ours, theirs);
        }
    }
    for (file, theirs) in fixture["sockets"].as_object().unwrap() {
        let ours: Vec<(u64, String, String)> = sockets(&build(&ctx, file), &ctx)
            .into_iter()
            .map(|s| (s.id.into(), s.label, s.keystone))
            .collect();
        let theirs: Vec<(u64, String, String)> = list(theirs)
            .skip(1)
            .map(|s| {
                (s["id"].as_u64().unwrap(), text(&s["label"]).into(), text(&s["keystone"]).into())
            })
            .collect();
        if ours != theirs {
            wrong.push(format!("{file} sockets\n  ours {ours:?}\n  PoB  {theirs:?}"));
        }
    }
    report(&wrong);
}

#[test]
fn searches_match_pob() {
    let game = GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let fixture = fixture();
    let mut builds = BTreeMap::new();
    let (mut wrong, mut rows) = (Vec::new(), 0);
    for (n, case) in list(&fixture["searches"]).enumerate() {
        let ty = case["type"].as_u64().unwrap() as u8;
        if !game.timeless_tables.has(&game.timeless, ty) {
            continue; // PoB's big tables aren't here.
        }
        let file = text(&case["build"]).to_string();
        let (build, granted) = &*builds.entry(file.clone()).or_insert_with(|| {
            let b = build(&ctx, &file);
            let granted = granted_passives(&b, &ctx);
            (b, granted)
        });
        let number = |key: &str| case[key].as_u64().unwrap_or(0) as u32;
        let settings = Settings {
            jewel: ty,
            socket: case["socket"].as_i64().and_then(|s| u32::try_from(s).ok()),
            filter: case["filter"].as_bool().unwrap_or(false),
            distance: number("distance"),
            list: text(&case["list"]).into(),
            fallback: text(&case["fallback"]).into(),
            minimum: case["minimum"].as_f64(),
            protected: list(&case["protected"]).map(|p| text(p).to_string()).collect(),
        };
        let at = format!("search {n}, type {ty}");
        if ty == 4 || ty == 11 {
            let offered: Vec<&str> = list(&case["offered"]).map(text).collect();
            let ours = protectable(build, &ctx, granted, ty, settings.socket);
            if settings.filter && ours != offered {
                wrong.push(format!("{at} protects\n  ours {ours:?}\n  PoB  {offered:?}"));
            }
        }
        let theirs = case["count"].as_u64().unwrap() as usize;
        let Some(ours) = search(build, &ctx, granted, &settings) else {
            if theirs > 0 {
                wrong.push(format!("{at}: not searched"));
            }
            continue;
        };
        let desired: Vec<_> = ours
            .desired
            .iter()
            .map(|d| (d.id.as_str(), d.name.as_str(), d.weight, d.weight2))
            .collect();
        let their_desired: Vec<_> = list(&case["desired"])
            .map(|d| {
                let w = |k: &str| d[k].as_f64().unwrap();
                (text(&d["id"]), text(&d["name"]), w("weight"), w("weight2"))
            })
            .collect();
        if desired != their_desired {
            wrong.push(format!("{at} wanted\n  ours {desired:?}\n  PoB  {their_desired:?}"));
        }
        // PoB scores the first seed that keeps the protected passives differently, depending on
        // the order it goes through them (see docs/upstream-quirks.md, Q91): a stray result.
        if theirs == 1 && settings.list == "templar_notable_devotion, 1" {
            assert!(ours.hits.is_empty());
            continue;
        }
        let sum: f64 = ours.hits.iter().map(|h| h.total).sum();
        if ours.hits.len() != theirs || !close(sum, case["sum"].as_f64().unwrap()) {
            wrong.push(format!(
                "{at}: {} results, sum {sum}; PoB {theirs}, {}",
                ours.hits.len(),
                case["sum"]
            ));
            continue;
        }
        for (hit, total) in ours.hits.iter().zip(list(&case["totals"])) {
            if !close(hit.total, total.as_f64().unwrap()) {
                wrong.push(format!("{at}: best {} instead of {total}", hit.total));
            }
        }
        let name = |id: &u32| {
            ctx.tree("3_30").unwrap().graph.nodes.get(id).map(|n| n.name.clone()).unwrap()
        };
        for row in list(&case["results"]) {
            rows += 1;
            let seed = row["seed"].as_u64().unwrap() as u32;
            let socket = row["socket"].as_u64().map(|s| s as u32);
            let hit = ours
                .hits
                .iter()
                .find(|h| h.seed == seed && socket.is_none_or(|s| ours.sockets[h.socket].id == s));
            let Some(hit) = hit else {
                wrong.push(format!("{at}: no seed {seed}"));
                continue;
            };
            let label = ours.label(hit);
            if label != text(&row["label"]) || !close(hit.total, row["total"].as_f64().unwrap()) {
                wrong.push(format!(
                    "{at}\n  ours {label:?} {}\n  PoB  {} {}",
                    hit.total, row["label"], row["total"]
                ));
            }
            let nodes: BTreeMap<String, Vec<String>> = hit
                .found
                .iter()
                .map(|f| {
                    let mut names: Vec<String> = f.nodes.iter().map(name).collect();
                    names.sort();
                    (ours.desired[f.desired].id.clone(), names)
                })
                .collect();
            let theirs: BTreeMap<String, Vec<String>> = row["nodes"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, v)| (id.clone(), list(v).map(|n| text(n).to_string()).collect()))
                .collect();
            if nodes != theirs {
                wrong.push(format!("{at} seed {seed}\n  ours {nodes:?}\n  PoB  {theirs:?}"));
            }
        }
        let first = &case["first"];
        if let Some(seed) = first["seed"].as_u64() {
            let hit = ours
                .hits
                .iter()
                .find(|h| h.seed == seed as u32 && close(h.total, ours.hits[0].total));
            let Some(hit) = hit else {
                wrong.push(format!("{at}: {seed} isn't among the best"));
                continue;
            };
            // Sockets can tie too.
            if ours.all_sockets
                && ours.hits.iter().filter(|h| h.seed == hit.seed && h.total == hit.total).count()
                    > 1
            {
                continue;
            }
            let devotion: Vec<usize> =
                list(&case["devotion"]).map(|d| d.as_u64().unwrap() as usize).collect();
            let devotion = <[usize; 2]>::try_from(devotion).unwrap_or([1, 1]);
            assert!(devotion.iter().all(|d| *d <= DEVOTION.len()));
            let item = ours.item_text(hit, number("conqueror").max(1) as usize, devotion);
            // The total's last digits, as above.
            let same_total =
                |s: &str| s.replacen(&pob_modparser::lua_rt::fmt_num(hit.total), "#", 1);
            let their_total = pob_modparser::lua_rt::fmt_num(case["totals"][0].as_f64().unwrap());
            if same_total(&item) != text(&first["item"]).replacen(&their_total, "#", 1) {
                wrong.push(format!("{at} item\n  ours {item:?}\n  PoB  {}", first["item"]));
            }
            // Read as an item, it's the jewel it says.
            let parsed = pob_items::load_item_checked(&item, None, false, &ctx.items).unwrap();
            let jewel = pob_build::model::timeless_jewel(1, &parsed).unwrap();
            assert_eq!(jewel.by.id, hit.seed);
            assert_eq!(pob_tree::timeless::jewel_type(&jewel.by.conqueror.kind), Some(ty));
            let allocate = matches!((ty, n % 5), (1..=10, 0) if n < 50)
                || (ty == 11 && n == case_of_zorath(&fixture));
            // The passives of one entry are in no fixed order in PoB, nor are the entries.
            let sorted = |lines: Vec<String>| {
                let mut lines: Vec<Vec<String>> = lines
                    .iter()
                    .map(|l| {
                        let mut parts: Vec<String> =
                            l.split('\n').map(|p| p.replace("^8", "").trim().to_string()).collect();
                        parts.sort();
                        parts
                    })
                    .collect();
                lines.sort();
                lines
            };
            let mut tooltip = ours.tooltip(build, &ctx, hit, allocate);
            let mut theirs: Vec<String> =
                list(&first["tooltip"]).map(|l| text(l).to_string()).collect();
            let combined = (tooltip.pop().unwrap(), theirs.pop().unwrap());
            if !combined.0.starts_with("^7Combined Node Weight: ")
                || !combined.1.starts_with("^7Combined Node Weight: ")
                || sorted(tooltip.clone()) != sorted(theirs.clone())
            {
                wrong.push(format!("{at} tooltip\n  ours {tooltip:?}\n  PoB  {theirs:?}"));
            }
        }
    }
    assert!(rows > 100);
    report(&wrong);
}

/// The first search from Zorath's allocated socket, which also puts the jewel in it.
fn case_of_zorath(fixture: &Value) -> usize {
    let zorath = |c: &Value| c["type"] == 11 && c["socket"] == 60735;
    list(&fixture["searches"]).position(zorath).unwrap()
}

#[test]
fn fallback_weights_match_pob() {
    let game = GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let fixture = fixture();
    let mut wrong = Vec::new();
    let mut builds = BTreeMap::new();
    for case in list(&fixture["fallback"]) {
        let file = text(&case["build"]);
        let build = &*builds.entry(file).or_insert_with(|| build(&ctx, file));
        let ty = case["type"].as_u64().unwrap() as u8;
        let label = text(&case["stat"]);
        let stat = power_stats().iter().find(|s| s.label == label).unwrap();
        let ours = fallback_weights(build, &ctx, ty, stat, &Progress::default());
        let split = |t: &str| {
            let mut rows: Vec<String> = t.lines().map(str::to_string).collect();
            rows.sort();
            rows
        };
        let (a, b) = (split(&ours), split(text(&case["text"])));
        if a != b {
            let missing: Vec<_> = b.iter().filter(|r| !a.contains(r)).collect();
            let extra: Vec<_> = a.iter().filter(|r| !b.contains(r)).collect();
            wrong
                .push(format!("type {ty} {label}\n  only ours {extra:?}\n  only PoB  {missing:?}"));
        }
    }
    report(&wrong);
}

/// Generating PoB's weights a second time makes some of them 100 times as large (see
/// docs/upstream-quirks.md, Q90); ours stay the same.
#[test]
fn generated_again_is_the_same() {
    let fixture = fixture();
    let again = &fixture["again"];
    let first = list(&fixture["fallback"]).find(|c| c["type"] == again["type"]).unwrap();
    let weights = |v: &Value| -> BTreeMap<String, f64> {
        let row = |l: &str| {
            let parts: Vec<&str> = l.split(", ").collect();
            (parts[0].to_string(), parts[1].parse().unwrap())
        };
        text(&v["text"]).lines().map(row).collect()
    };
    let (first, again) = (weights(first), weights(again));
    let larger = first.iter().filter(|(id, w)| again[*id] > *w * 90.0).count();
    let same = first.iter().filter(|(id, w)| again[*id] == **w).count();
    assert!(larger > 0 && same + larger == first.len(), "{first:?}\n{again:?}");
}
