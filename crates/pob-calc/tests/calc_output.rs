//! The calc output checked against Path of Building.
//!
//! The fixture `tests/fixtures/calc_output.json.gz` holds PoB's player and enemy output tables,
//! the player's conditions and the main skill after a full calculation (`calcs.buildOutput`) of
//! a new build and of every committed build. Regenerate it with `cargo run -p pob-export --
//! export --only calc_output`.
//!
//! Builds with something the port doesn't calculate yet are skipped (see [`supported`]). For the
//! others, the output tables must match PoB's in full: every output PoB has, with the same value,
//! and no other. Builds skipped for their skills still get their reservation outputs
//! checked ([`RESERVATION_KEYS`]), which PoB works out before buffs.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{Build, LoadContext, load_build};
use pob_calc::env::OutputValue;
use pob_calc::{build_output, init_env, perform};
use serde_json::Value;

/// Numbers equal at 14 significant digits, as PoB's outputs are compared everywhere.
fn same_number(a: f64, b: f64) -> bool {
    // `==` first, so -0 equals 0 (JSON writes Lua's -0 as 0).
    a == b || format!("{a:.13e}") == format!("{b:.13e}")
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Whether the build has nothing the port doesn't calculate yet:
/// - no timeless jewels (which conquer nodes);
/// - no group counted in the full DPS (PoB calculates every such skill);
/// - no skill with links.
fn supported(build: &Build, env: &pob_calc::Env<'_>) -> bool {
    let groups = || build.skills.sets.iter().flat_map(|s| &s.groups);
    let no_full_dps = groups().all(|g| g.include_in_full_dps != Some(true));
    let plain_skills = env
        .active_skills
        .iter()
        .all(|s| s.buffs.iter().all(|b| BUFFS_PORTED.contains(&b.ty.as_str())));
    no_timeless(build) && no_full_dps && plain_skills
}

/// The kinds of skill buffs the port applies so far.
const BUFFS_PORTED: [&str; 9] =
    ["GlobalDB", "Buff", "Guard", "Warcry", "Aura", "Debuff", "AuraDebuff", "Curse", "CurseBuff"];

/// Whether the build's tree has no timeless jewels (which conquer nodes).
fn no_timeless(build: &Build) -> bool {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    spec.is_none_or(|s| {
        s.jewels
            .values()
            .filter_map(|id| build.items.items.get(id))
            .all(|item| !item.base_name.as_deref().is_some_and(|b| b.starts_with("Timeless Jewel")))
    })
}

/// The reservation outputs, which PoB works out before buffs apply: they are checked on builds
/// that are otherwise skipped for their skills (links).
const RESERVATION_KEYS: [&str; 14] = [
    "LifeReserved",
    "LifeReservedPercent",
    "LifeUnreserved",
    "LifeUnreservedPercent",
    "LifeUncancellableReservation",
    "LifeCancellableReservation",
    "LifeReservationEfficiency",
    "ManaReserved",
    "ManaReservedPercent",
    "ManaUnreserved",
    "ManaUnreservedPercent",
    "ManaUncancellableReservation",
    "ManaCancellableReservation",
    "ManaReservationEfficiency",
];

#[test]
fn calc_output_matches_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/calc_output.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);

    let mut checked = 0;
    let mut reservation_checked = 0;
    let mut failures = Vec::new();
    for pob in fixture["builds"].as_array().unwrap() {
        let name = pob["file"].as_str().unwrap();
        let xml = if name == "<new build>" {
            "<PathOfBuilding><Build/></PathOfBuilding>".to_string()
        } else {
            std::fs::read_to_string(root().join(name)).unwrap()
        };
        let build = load_build(&xml, &ctx).unwrap();
        let mut env = init_env(&build, &ctx);
        if !supported(&build, &env) {
            // Only the reservation outputs, for builds whose skills reserve.
            if no_timeless(&build) {
                perform(&mut env, &game.tables);
                for key in RESERVATION_KEYS {
                    let ours = env.player.get(key);
                    let theirs = pob["player"][key].as_f64();
                    let same = match (ours, theirs) {
                        (Some(a), Some(b)) => same_number(a, b),
                        (a, b) => a.is_none() && b.is_none(),
                    };
                    if !same {
                        failures.push(format!("{name}: {key} ours {ours:?} pob {theirs:?}"));
                    }
                }
                reservation_checked += 1;
            }
            continue;
        }
        checked += 1;
        perform(&mut env, &game.tables);
        build_output(&mut env);

        let main = env.main_skill.as_ref().map(|s| s.effects[0].skill_id.as_str());
        if main != pob["mainSkill"].as_str() {
            failures.push(format!("{name}: main skill ours {main:?} pob {}", pob["mainSkill"]));
        }
        for (side, actor) in [("player", &env.player), ("enemy", &env.enemy)] {
            compare_table(&format!("{name}: {side}"), actor, &pob[side], &mut failures);
        }
        let ours: BTreeSet<String> = env
            .player
            .mod_db
            .conditions
            .iter()
            .filter(|(_, v)| **v)
            .map(|(k, _)| k.as_str().to_string())
            .collect();
        let theirs: BTreeSet<String> = pob["conditions"]
            .as_object()
            .unwrap()
            .iter()
            // Lua counts any value but false and nil as true. PoB stores a class-restricted
            // item's condition as the class name (`ForbiddenFlame = "Witch"`).
            .filter(|(_, v)| !matches!(v, Value::Bool(false) | Value::Null))
            .map(|(k, _)| k.clone())
            .collect();
        if ours != theirs {
            let missing: Vec<_> = theirs.difference(&ours).collect();
            let extra: Vec<_> = ours.difference(&theirs).collect();
            failures.push(format!("{name}: conditions missing {missing:?} extra {extra:?}"));
        }
        // TODO: the sidebar's minion section; until then, builds with a minion skip the sidebar.
        if env.minion.is_none() {
            compare_sidebar(name, &env, &game.tables, pob, &mut failures);
        }
        compare_config_shown(name, &env, &game.tables, pob, &mut failures);
        // The Calcs tab shows its own calculation (PoB's `CALCS` mode).
        let calcs_env = pob_calc::calculate_mode(&build, &ctx, pob_calc::CalcMode::Calcs);
        compare_calcs_tab(name, &calcs_env, &game.tables, pob, &mut failures);
    }
    eprintln!(
        "{checked} of {} builds checked in full, {reservation_checked} for reservation only",
        fixture["builds"].as_array().unwrap().len()
    );
    assert!(checked >= 3, "only {checked} builds checked");
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

/// An actor's whole output table against PoB's: every output PoB has must be there, with the
/// same value, and no other.
fn compare_table(what: &str, actor: &pob_calc::Actor, theirs: &Value, failures: &mut Vec<String>) {
    let map = theirs.as_object().unwrap();
    let missing: Vec<&String> =
        map.keys().filter(|k| !actor.output.contains_key(k.as_str())).collect();
    if !missing.is_empty() {
        failures.push(format!("{what} missing {missing:?}"));
    }
    for (field, ours) in &actor.output {
        let theirs = &theirs[field];
        // The exporter writes infinity as "inf" / "-inf".
        let theirs_num = match theirs.as_str() {
            Some("inf") => Some(f64::INFINITY),
            Some("-inf") => Some(f64::NEG_INFINITY),
            _ => theirs.as_f64(),
        };
        let same = match ours {
            OutputValue::Num(a) => theirs_num.is_some_and(|b| same_number(*a, b)),
            OutputValue::Bool(a) => theirs.as_bool() == Some(*a),
            OutputValue::Str(a) => theirs.as_str() == Some(a.as_str()),
        };
        if !same {
            failures.push(format!("{what} {field} ours {ours:?} pob {theirs}"));
        }
    }
}

/// The builds whose minion is calculated in full so far: their player and minion output tables
/// must match PoB's (the main test above still skips them for their other skills).
const MINION_BUILDS: [&str; 7] = [
    "tests/corpus/hand/05-raise-zombie-minion.xml",
    "crates/pob-build/tests/fixtures/upstream_saved/05-raise-zombie-minion.xml",
    "crates/pob-calc/tests/fixtures/builds/30-zombies-auras-witch.xml",
    "crates/pob-calc/tests/fixtures/builds/31-zombies-flasks-witch.xml",
    "crates/pob-calc/tests/fixtures/builds/32-zombies-quicksilver-witch.xml",
    "crates/pob-calc/tests/fixtures/builds/33-skeletons-permanent-witch.xml",
    "crates/pob-calc/tests/fixtures/builds/34-zombies-instability-witch.xml",
];

#[test]
fn minion_output_matches_pob() {
    let file =
        std::fs::File::open(root().join("crates/pob-calc/tests/fixtures/calc_output.json.gz"))
            .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).unwrap();
    let fixture: Value = serde_json::from_str(&text).unwrap();
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut failures = Vec::new();
    for name in MINION_BUILDS {
        let pob = fixture["builds"].as_array().unwrap().iter().find(|b| b["file"] == name);
        let pob = pob.unwrap_or_else(|| panic!("{name} not in the fixture"));
        let xml = std::fs::read_to_string(root().join(name)).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let env = pob_calc::calculate(&build, &ctx);
        compare_table(&format!("{name}: player"), &env.player, &pob["player"], &mut failures);
        match &env.minion {
            Some(m) => {
                compare_table(
                    &format!("{name}: minion"),
                    &m.actor,
                    &pob["minion"]["output"],
                    &mut failures,
                );
                let main = m.main_skill.as_ref().map(|s| s.effects[0].skill_id.as_str());
                if main != pob["minion"]["mainSkill"].as_str() {
                    failures.push(format!("{name}: minion main skill ours {main:?}"));
                }
            }
            None => failures.push(format!("{name}: no minion")),
        }
    }
    let shown: Vec<&String> = failures.iter().take(60).collect();
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")
    );
}

/// The sidebar's rows (height, centring, label and value text with colour codes) and warnings
/// must equal PoB's (`statBox.list` and `warnings.lines`), with PoB's default number format.
fn compare_sidebar(
    name: &str,
    env: &pob_calc::Env<'_>,
    tables: &std::collections::BTreeMap<String, Value>,
    pob: &Value,
    failures: &mut Vec<String>,
) {
    use pob_calc::sidebar::{NumberFormat, sidebar};
    let ours = sidebar(env, tables, &NumberFormat::default());
    let theirs = pob["sidebar"].as_array().unwrap();
    let text = |v: &Value| v.as_str().map(str::to_string);
    for i in 0..ours.lines.len().max(theirs.len()) {
        let o = ours.lines.get(i);
        let t = theirs.get(i);
        let same = match (o, t) {
            (Some(o), Some(t)) => {
                Some(u64::from(o.height)) == t["height"].as_u64()
                    && o.centred == (t["align"].as_str() == Some("CENTER_X"))
                    && o.label == text(&t["label"])
                    && o.value == text(&t["value"])
            }
            _ => false,
        };
        if !same {
            failures.push(format!("{name}: sidebar row {i} ours {o:?} pob {t:?}"));
            break;
        }
    }
    // Left out for now: PoB's lists of skills that cost more than the build has ("You do not
    // have enough Mana to use: ..."), which need every skill calculated, as for full DPS.
    let cost_list = |w: &str| w.starts_with("You do not have enough ") && w.contains(" to use: ");
    let theirs: Vec<String> = pob["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(text)
        .filter(|w| !cost_list(w))
        .collect();
    if ours.warnings != theirs {
        failures.push(format!("{name}: warnings ours {:?} pob {theirs:?}", ours.warnings));
    }
}

/// The Configuration tab's relevant options (by position in PoB's list) must be PoB's
/// (`ConfigVisibility.isRelevantForBuild`).
fn compare_config_shown(
    name: &str,
    env: &pob_calc::Env<'_>,
    tables: &std::collections::BTreeMap<String, Value>,
    pob: &Value,
    failures: &mut Vec<String>,
) {
    use pob_calc::config_view::{config_entries, is_relevant, usage};
    let entries = config_entries(tables);
    let used = usage(env);
    let ours: BTreeSet<u64> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.var.is_some() && is_relevant(e, env, &used, &env.config_input))
        .map(|(i, _)| i as u64 + 1)
        .collect();
    let theirs: BTreeSet<u64> =
        pob["configShown"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    if ours != theirs {
        let var = |i: &u64| entries[*i as usize - 1].var.clone().unwrap_or_default();
        let missing: Vec<String> = theirs.difference(&ours).map(var).collect();
        let extra: Vec<String> = ours.difference(&theirs).map(var).collect();
        failures.push(format!("{name}: config options missing {missing:?} extra {extra:?}"));
    }
}

/// The Calcs tab must show PoB's sections, rows and cell texts (`formatCalcStr` on PoB's Calcs
/// tab calculation), and each subsection's summary.
fn compare_calcs_tab(
    name: &str,
    env: &pob_calc::Env<'_>,
    tables: &std::collections::BTreeMap<String, Value>,
    pob: &Value,
    failures: &mut Vec<String>,
) {
    use pob_calc::calc_sections::{calc_sections, view};
    let sections = calc_sections(tables);
    let views = view(&sections, env);
    let theirs = pob["calcs"].as_array().unwrap();
    assert_eq!(sections.len(), theirs.len(), "section count");
    let mut diffs = Vec::new();
    for ((section, ours_section), t) in sections.iter().zip(&views).zip(theirs) {
        let id = &section.id;
        if ours_section.shown != t["shown"].as_bool().unwrap() {
            diffs.push(format!("{id}: shown ours {}", ours_section.shown));
        }
        for (si, ((sub, ours_sub), ts)) in section
            .subsections
            .iter()
            .zip(&ours_section.subsections)
            .zip(t["subs"].as_array().unwrap())
            .enumerate()
        {
            if ours_sub.extra.as_deref() != ts["extra"].as_str() {
                diffs
                    .push(format!("{id}/{si} extra ours {:?} pob {}", ours_sub.extra, ts["extra"]));
            }
            // The shown rows (numbered from 1, as PoB's fixture has them), with their cells'
            // texts (`false` for a hidden cell).
            let ours: Vec<(u64, Vec<Value>)> = ours_sub
                .rows
                .iter()
                .map(|r| {
                    let cells = r
                        .cells
                        .iter()
                        .map(|c| c.clone().map_or(Value::Bool(false), Value::String))
                        .collect();
                    (r.index as u64 + 1, cells)
                })
                .collect();
            let theirs: Vec<(u64, Vec<Value>)> = ts["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| (r["row"].as_u64().unwrap(), r["cells"].as_array().unwrap().clone()))
                .collect();
            if ours != theirs {
                let label = |k: u64| sub.rows[k as usize - 1].label.clone().unwrap_or_default();
                let o: std::collections::BTreeMap<u64, &Vec<Value>> =
                    ours.iter().map(|(k, c)| (*k, c)).collect();
                let th: std::collections::BTreeMap<u64, &Vec<Value>> =
                    theirs.iter().map(|(k, c)| (*k, c)).collect();
                for k in o.keys().chain(th.keys()).collect::<BTreeSet<_>>() {
                    if o.get(k) != th.get(k) {
                        diffs.push(format!(
                            "{id}/{si} row {k} {:?}: ours {:?} pob {:?}",
                            label(*k),
                            o.get(k),
                            th.get(k)
                        ));
                    }
                }
            }
        }
    }
    if !diffs.is_empty() {
        let n = diffs.len();
        diffs.truncate(15);
        failures.push(format!("{name}: {n} Calcs tab differences:\n  {}", diffs.join("\n  ")));
    }
}

/// Every committed build calculates without failing, including the ones the comparison above
/// skips (timeless jewels, minions, full DPS groups). A panic anywhere in the calculation fails
/// this test.
#[test]
fn every_committed_build_calculates() {
    let dirs = [
        "crates/pob-build/tests/fixtures/load",
        "crates/pob-build/tests/fixtures/upstream_saved",
        "tests/corpus/hand",
        "crates/pob-calc/tests/fixtures/builds",
    ];
    let game = pob_data::GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let mut count = 0;
    for dir in dirs {
        let mut files: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "xml"))
            .collect();
        files.sort();
        for path in files {
            let xml = std::fs::read_to_string(&path).unwrap();
            let build = load_build(&xml, &ctx).unwrap();
            let env = pob_calc::calculate(&build, &ctx);
            assert!(env.player.output.contains_key("Life"), "{}: no Life", path.display());
            count += 1;
        }
    }
    assert!(count >= 30, "only {count} builds calculated");
}
