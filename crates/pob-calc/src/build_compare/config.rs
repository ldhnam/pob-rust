//! The Config view: the options of both builds, those with different values first (PoB's
//! `LayoutConfigView`).

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;

use crate::config_view::{ConfigEntry, is_relevant, show_all_excluded, usage};
use crate::env::Env;

/// Sections PoB leaves out of the comparison.
const LEFT_OUT: [&str; 2] = ["Custom Modifiers", "Map Modifiers and Player Debuffs"];

/// A section with its options.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigSection {
    pub name: String,
    /// The column it prefers.
    pub col: Option<u32>,
    pub rows: Vec<ConfigRow>,
}

/// An option, by its place in `config_view::config_entries`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigRow {
    pub entry: usize,
    pub differs: bool,
}

/// Whether each option matters to one of the builds.
pub(super) fn relevant<'c>(
    primary: &Env<'c>,
    other: &Env<'c>,
    entries: &[ConfigEntry],
) -> Vec<bool> {
    let sides = [primary, other].map(|env| (env, usage(env)));
    let matters = |entry: &ConfigEntry| {
        sides.iter().any(|(env, used)| is_relevant(entry, env, used, &env.config_input))
    };
    entries.iter().map(matters).collect()
}

/// A value to compare: an option that isn't set is the same as one that is off or 0.
pub(super) fn normal(entry: &ConfigEntry, value: Option<&ConfigValue>) -> Option<ConfigValue> {
    value.cloned().or(match entry.kind.as_str() {
        "check" => Some(ConfigValue::Bool(false)),
        "count" | "integer" | "float" => Some(ConfigValue::Number(0.0)),
        _ => None,
    })
}

/// The sections to show for the inputs of both builds. `relevant` comes from the comparison;
/// `show_all` adds options that matter to neither; `search` keeps those with it in their label.
pub fn config_rows(
    entries: &[ConfigEntry],
    inputs: [&BTreeMap<String, ConfigValue>; 2],
    relevant: &[bool],
    show_all: bool,
    search: &str,
) -> Vec<ConfigSection> {
    let search = search.to_lowercase();
    let mut out: Vec<ConfigSection> = Vec::new();
    let mut left_out = true;
    for (index, entry) in entries.iter().enumerate() {
        if let Some(name) = &entry.section {
            left_out = LEFT_OUT.contains(&name.as_str());
            if !left_out {
                let (name, col) = (name.clone(), entry.col);
                out.push(ConfigSection { name, col, rows: Vec::new() });
            }
            continue;
        }
        let (Some(var), Some(section)) = (&entry.var, out.last_mut().filter(|_| !left_out)) else {
            continue;
        };
        let known = ["check", "count", "integer", "countAllowZero", "float", "list"];
        let label = entry.label.as_deref().unwrap_or_default().to_lowercase();
        let found = search.trim().is_empty() || label.contains(&search);
        if !known.contains(&entry.kind.as_str()) || !found {
            continue;
        }
        let [a, b] = inputs.map(|input| normal(entry, input.get(var)));
        let differs = a != b;
        let matters = relevant.get(index) == Some(&true);
        if differs || matters || (show_all && !show_all_excluded(entry)) {
            section.rows.push(ConfigRow { entry: index, differs });
        }
    }
    for section in &mut out {
        // Stable: options keep their order among the different and among the same ones.
        section.rows.sort_by_key(|row| !row.differs);
    }
    out.retain(|section| !section.rows.is_empty());
    out
}
