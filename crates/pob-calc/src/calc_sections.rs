//! The Calcs tab's sections: Path of Building's `Modules/CalcSections.lua` (exported to
//! `calc_sections.json`), which rows a calculated build shows (PoB's `CalcsTab:CheckFlag`), and
//! the text of each cell (`formatCalcStr` in `Modules/CalcFormat.lua`).
//!
//! A cell's format mixes text with placeholders: `{output:Name}` is an output as Lua prints it,
//! `{2:output:Name}` the same rounded to 2 decimals with thousands separators, and
//! `{0:mod:1,2}` the total of the mods the cell's 1st and 2nd lookups find (an increase in
//! percent for `MORE` mods). `MainHand.Name` reads an attack's per-hand output.

use std::collections::BTreeMap;

use pob_mods::{ModCfg, ModQuery, ModSource, ModValue};
use pob_types::{ModName, ModType};
use serde::Deserialize;
use serde_json::Value;

use crate::env::{CalcActor, Env, OutputValue};
use crate::sidebar::{NumberFormat, format_num_sep};

/// When a section, row or cell shows: skill flags the main skill must (or mustn't) have, and an
/// output that must be set and not zero.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub flag: Option<String>,
    pub flag_list: Option<Vec<String>>,
    pub player_flag: Option<String>,
    pub not_flag: Option<String>,
    pub not_flag_list: Option<Vec<String>>,
    pub have_output: Option<String>,
}

/// One mod lookup of a cell: mod names and type, which config and mod store to use.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lookup {
    #[serde(default)]
    pub mod_name: Vec<String>,
    pub mod_type: Option<String>,
    /// The skill's config to use (`skill`, `weapon1`, `dot`, `bleed`, ...).
    pub cfg: Option<String>,
    /// Look in the enemy's mods.
    #[serde(default)]
    pub enemy: bool,
    /// Only mods from this source kind (`Item`, `Tree`).
    pub mod_source: Option<String>,
    /// Who the lookup is for (`player`), for mods that only count on one side ("Flasks applied
    /// to you have ...").
    pub actor: Option<String>,
    pub label: Option<String>,
    pub breakdown: Option<String>,
}

/// One cell: its format, when it shows, and its mod lookups.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    pub format: Option<String>,
    pub breakdown: Option<String>,
    #[serde(flatten)]
    pub shown: Shown,
    #[serde(default)]
    pub entries: Vec<Lookup>,
}

/// One row: a label and cells.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub label: Option<String>,
    /// The label's colour code (default white).
    pub color: Option<String>,
    pub bg_col: Option<String>,
    /// The cells' text size (default 14).
    pub text_size: Option<f32>,
    #[serde(flatten)]
    pub shown: Shown,
    #[serde(default)]
    pub cols: Vec<Cell>,
}

/// A subsection: a titled list of rows, with a summary (`extra`) next to the title.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubSection {
    pub label: String,
    #[serde(default)]
    pub default_collapsed: bool,
    pub extra: Option<String>,
    /// A fixed width for the cells (else they share the section's width).
    pub col_width: Option<f32>,
    pub flag: Option<String>,
    pub not_flag: Option<String>,
    #[serde(default)]
    pub rows: Vec<Row>,
}

/// A section of the Calcs tab: its width in columns, id, group, border colour code, and its
/// subsections. The first subsection's `flag`/`notFlag` apply to the whole section.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalcSection {
    pub width: u32,
    pub id: String,
    pub group: u32,
    pub colour: String,
    #[serde(default)]
    pub subsections: Vec<SubSection>,
}

impl CalcSection {
    /// The section's own condition (PoB's `self.flag = subSection[1].data.flag`).
    pub fn shown(&self) -> Shown {
        let first = self.subsections.first();
        Shown {
            flag: first.and_then(|s| s.flag.clone()),
            not_flag: first.and_then(|s| s.not_flag.clone()),
            ..Shown::default()
        }
    }
}

/// Every section of `calc_sections.json`, in PoB's order.
pub fn calc_sections(tables: &BTreeMap<String, Value>) -> Vec<CalcSection> {
    tables
        .get("calc_sections.json")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// An output by name, or a hand's (`MainHand.Accuracy`).
fn output<'e>(env: &'e Env<'_>, name: &str) -> Option<&'e OutputValue> {
    match name.split_once('.') {
        Some(("MainHand", key)) => env.player.hands[0].get(key),
        Some(("OffHand", key)) => env.player.hands[1].get(key),
        Some(_) => None,
        None => env.player.output.get(name),
    }
}

/// Whether the main skill and the outputs let something show (PoB's `CalcsTab:CheckFlag`).
pub fn check_flag(shown: &Shown, env: &Env<'_>) -> bool {
    let flags = env.main_skill.as_ref().map(|s| s.flags).unwrap_or_default();
    let has = |f: &String| flags.contains_name(f);
    if shown.flag.as_ref().is_some_and(|f| !has(f))
        || shown.flag_list.as_ref().is_some_and(|l| !l.iter().all(has))
        // PoB checks the player's main skill here, which is the main skill for the player.
        || shown.player_flag.as_ref().is_some_and(|f| !has(f))
        || shown.not_flag.as_ref().is_some_and(has)
        || shown.not_flag_list.as_ref().is_some_and(|l| l.iter().any(has))
    {
        return false;
    }
    if let Some(name) = &shown.have_output {
        // An output that is missing, `false` or 0 hides it.
        return match output(env, name) {
            None => false,
            Some(OutputValue::Num(n)) => *n != 0.0,
            Some(OutputValue::Bool(b)) => *b,
            Some(OutputValue::Str(_)) => true,
        };
    }
    true
}

/// PoB's `round(val, dec)`: half up, at `dec` decimals.
fn round(val: f64, dec: u32) -> f64 {
    let scale = 10f64.powi(dec as i32);
    (val * scale + 0.5).floor() / scale
}

/// PoB's `formatCalcVal`: rounded, printed like Lua, with thousands separators.
fn format_calc_val(val: f64, dec: u32) -> String {
    format_num_sep(&pob_modparser::lua_rt::fmt_num(round(val, dec)), &NumberFormat::default())
}

/// A skill config by PoB's name without `Cfg` (`skill`, `weapon1`, `bleed`, ...), if the skill
/// has one.
fn named_cfg(env: &Env<'_>, name: &str) -> Option<ModCfg> {
    let skill = env.main_skill.as_ref()?;
    let hand = |index: usize| {
        let mut cfg = crate::offence::weapon_cfg(skill, index == 0)?;
        crate::offence::add_hand_accuracy(&mut cfg, &env.player.hands[index]);
        Some(cfg)
    };
    match name {
        "skill" => Some(skill.cfg.clone()),
        "weapon1" => hand(0),
        "weapon2" => hand(1),
        other => skill.named_cfgs.get(other).cloned(),
    }
}

/// Runs `f` with what a lookup looks in: the enemy's mods, the skill's (with the player's behind
/// them), or the player's, and the lookup's config and mod names. The actor links let mods read the
/// other side's conditions and stats.
fn with_lookup<R>(
    env: &Env<'_>,
    entry: &Lookup,
    f: impl FnOnce(&ModQuery<'_>, &ModCfg, &[ModName]) -> R,
) -> R {
    let mut cfg = entry.cfg.as_deref().and_then(|c| named_cfg(env, c)).unwrap_or_default();
    if let Some(source) = &entry.mod_source {
        cfg.source = Some(source.clone());
    }
    if entry.actor.is_some() {
        cfg.actor.clone_from(&entry.actor);
    }
    let names = crate::tools::names(&entry.mod_name.iter().map(String::as_str).collect::<Vec<_>>());
    let skill = env.main_skill.as_ref().filter(|_| entry.cfg.is_some());
    let player = CalcActor::of(&env.player, &env.enemy);
    let enemy = CalcActor::enemy_for_env(env);
    let query = if entry.enemy {
        ModQuery::new(&env.enemy.mod_db).with_actor(&enemy)
    } else if let Some(skill) = skill {
        ModQuery::new(&skill.mods).with_parent(&env.player.mod_db).with_actor(&player)
    } else {
        ModQuery::new(&env.player.mod_db).with_actor(&player)
    };
    f(&query, &cfg, &names)
}

/// The mods a lookup finds, as sorted texts of their source, name, type and value; an item's number
/// is left out of the source, so the same item in two builds gives the same texts. `None` when a
/// value is a table: PoB takes two of those for different ones.
pub(crate) fn mod_keys(env: &Env<'_>, entry: &Lookup) -> Option<Vec<String>> {
    let ty = entry.mod_type.as_deref().and_then(ModType::from_name);
    let mut keys = with_lookup(env, entry, |query, cfg, names| {
        let rows = query.tabulate(ty, Some(cfg), names);
        rows.iter()
            .map(|row| {
                let source = match &row.m.source {
                    ModSource::Item { name, .. } => format!("Item:{name}"),
                    other => other.to_string(),
                };
                let value = match &row.value {
                    ModValue::Number(n) => pob_modparser::lua_rt::fmt_num(*n),
                    ModValue::Bool(b) => b.to_string(),
                    ModValue::List(_) => return None,
                };
                Some(format!("{source}|{}|{:?}|{value}", row.m.name.as_str(), row.m.ty))
            })
            .collect::<Option<Vec<String>>>()
    })?;
    keys.sort_unstable();
    Some(keys)
}

/// The total of a cell's mod lookups (`{p:mod:1,2}`), or `None` when the first has no mod type
/// (PoB prints `?`).
fn mod_total(env: &Env<'_>, cell: &Cell, indices: &[usize]) -> Option<f64> {
    let first = cell.entries.get(indices.first()?.checked_sub(1)?)?;
    let ty = first.mod_type.as_deref()?;
    let more = ty == "MORE";
    let mut total = if more { 1.0 } else { 0.0 };
    for i in indices {
        let Some(entry) = i.checked_sub(1).and_then(|i| cell.entries.get(i)) else { break };
        let entry_ty = entry.mod_type.as_deref().unwrap_or("BASE");
        let value = with_lookup(env, entry, |query, cfg, names| match entry_ty {
            "MORE" => query.more(Some(cfg), names),
            "OVERRIDE" => query.override_number(Some(cfg), names).unwrap_or(0.0),
            other => {
                let ty = ModType::from_name(other).unwrap_or(ModType::Base);
                query.sum(ty, Some(cfg), names)
            }
        });
        if more {
            total *= value;
        } else {
            total += value;
        }
    }
    Some(if more { (total - 1.0) * 100.0 } else { total })
}

/// What a section shows for a calculated build.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionView {
    /// The section's condition holds (PoB still hides it when no row shows).
    pub shown: bool,
    pub subsections: Vec<SubSectionView>,
}

/// What a subsection shows: its summary and its shown rows.
#[derive(Debug, Clone, PartialEq)]
pub struct SubSectionView {
    pub extra: Option<String>,
    pub rows: Vec<RowView>,
}

/// A shown row: its index in the subsection, and each cell's text (`None` for a hidden cell).
#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    pub index: usize,
    pub cells: Vec<Option<String>>,
}

/// The texts of every section for a calculated build (the Calcs tab's calculation).
pub fn view(sections: &[CalcSection], env: &Env<'_>) -> Vec<SectionView> {
    sections
        .iter()
        .map(|section| SectionView {
            shown: check_flag(&section.shown(), env),
            subsections: section
                .subsections
                .iter()
                .map(|sub| SubSectionView {
                    extra: sub.extra.as_ref().map(|e| format_calc_str(e, env, None)),
                    rows: sub
                        .rows
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| check_flag(&r.shown, env))
                        .map(|(index, r)| RowView {
                            index,
                            cells: r
                                .cols
                                .iter()
                                .map(|c| match &c.format {
                                    Some(f) if check_flag(&c.shown, env) => {
                                        Some(format_calc_str(f, env, Some(c)))
                                    }
                                    _ => None,
                                })
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect()
}

/// A cell's text, or a subsection's summary (PoB's `formatCalcStr`, for the player).
pub fn format_calc_str(text: &str, env: &Env<'_>, cell: Option<&Cell>) -> String {
    use pob_lua_pattern::{Capture, Replacement, gsub};
    let caps =
        |c: &[Capture<'_>]| -> Vec<String> { c.iter().map(|x| x.to_str().into_owned()).collect() };
    let run = |s: String, pat: &str, f: &mut dyn FnMut(Vec<String>) -> Option<String>| {
        let mut repl = |c: &[Capture<'_>]| f(caps(c)).map(String::into_bytes);
        match gsub(s.as_bytes(), pat.as_bytes(), Replacement::Fn(&mut repl), None) {
            Ok((out, _)) => String::from_utf8_lossy(&out).into_owned(),
            Err(_) => s,
        }
    };
    // `{output:Name}`: the output as Lua prints it; "" when unset. A `false` keeps the text.
    let s = run(text.to_string(), "{output:([%a%.:]+)}", &mut |c| match output(env, &c[0]) {
        None => Some(String::new()),
        Some(OutputValue::Num(n)) => Some(pob_modparser::lua_rt::fmt_num(*n)),
        Some(OutputValue::Str(s)) => Some(s.clone()),
        Some(OutputValue::Bool(_)) => None,
    });
    // `{p:output:Name}`: rounded to `p` decimals, with separators; unset counts as 0.
    let s = run(s, "{(%d+):output:([%a%.:]+)}", &mut |c| {
        let p = c[0].parse().unwrap_or(0);
        let v = match output(env, &c[1]) {
            Some(OutputValue::Num(n)) => *n,
            Some(OutputValue::Str(t)) => t.trim().parse().unwrap_or(0.0),
            _ => 0.0,
        };
        Some(format_calc_val(v, p))
    });
    // `{p:mod:1,2}`: the total of the cell's lookups.
    run(s, "{(%d+):mod:([%d,]+)}", &mut |c| {
        let p = c[0].parse().unwrap_or(0);
        let indices: Vec<usize> = c[1].split(',').filter_map(|n| n.parse().ok()).collect();
        Some(match cell.and_then(|cell| mod_total(env, cell, &indices)) {
            Some(total) => format_calc_val(total, p),
            None => "?".to_string(),
        })
    })
}
