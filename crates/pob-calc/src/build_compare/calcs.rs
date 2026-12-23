//! The Calcs view: the first cell of each row of the Calcs tab for both builds (PoB's `DrawCalcs`).
//!
//! PoB also compares the text of the breakdowns, which don't exist here. So a row whose value and
//! mods are the same but whose steps differ counts as the same (see docs/upstream-quirks.md, Q106).

use crate::calc_sections::{CalcSection, Cell, check_flag, format_calc_str, mod_keys};
use crate::env::Env;

/// A section with the rows either build shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CalcsSection {
    /// The border's colour code.
    pub colour: String,
    pub subsections: Vec<CalcsSub>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CalcsSub {
    pub label: String,
    /// The summary next to the title, for both builds.
    pub extra: Option<[String; 2]>,
    pub rows: Vec<CalcsRow>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CalcsRow {
    /// The label in its colour, without the colon.
    pub label: String,
    pub values: [String; 2],
    pub background: Option<String>,
    pub text_size: f32,
    /// Both builds show the row, with the same value from the same mods.
    pub same: bool,
}

fn same_mods(cell: &Cell, primary: &Env<'_>, other: &Env<'_>) -> bool {
    cell.entries.iter().filter(|e| !e.mod_name.is_empty()).all(|entry| {
        let keys = mod_keys(primary, entry);
        keys.is_some() && keys == mod_keys(other, entry)
    })
}

/// Every section the primary build shows that has a row.
pub(super) fn calcs_sections<'c>(
    primary: &Env<'c>,
    other: &Env<'c>,
    sections: &[CalcSection],
) -> Vec<CalcsSection> {
    let envs = [primary, other];
    let mut out = Vec::new();
    for section in sections.iter().filter(|s| check_flag(&s.shown(), primary)) {
        let mut subsections = Vec::new();
        for sub in &section.subsections {
            let mut rows = Vec::new();
            for row in &sub.rows {
                let Some(label) = &row.label else { continue };
                let Some(cell) = row.cols.first() else { continue };
                let Some(format) = &cell.format else { continue };
                let shown = envs.map(|env| check_flag(&row.shown, env));
                if shown == [false, false] {
                    continue;
                }
                let values = envs.map(|env| format_calc_str(format, env, Some(cell)));
                let same = shown == [true, true]
                    && values[0] == values[1]
                    && same_mods(cell, primary, other);
                rows.push(CalcsRow {
                    label: format!("{}{label}", row.color.as_deref().unwrap_or("^7")),
                    values,
                    background: row.bg_col.clone(),
                    text_size: row.text_size.unwrap_or(14.0),
                    same,
                });
            }
            let extra = sub.extra.as_ref().map(|e| envs.map(|env| format_calc_str(e, env, None)));
            subsections.push(CalcsSub { label: sub.label.clone(), extra, rows });
        }
        out.push(CalcsSection { colour: section.colour.clone(), subsections });
    }
    out
}

/// What the view shows: with `only`, the rows and summaries that differ, else those with any row.
pub fn only_different(sections: &[CalcsSection], only: bool) -> Vec<CalcsSection> {
    let mut out = sections.to_vec();
    for section in &mut out {
        for sub in &mut section.subsections {
            sub.rows.retain(|row| !(only && row.same));
        }
        section.subsections.retain(|sub| {
            let differs = sub.extra.as_ref().is_some_and(|[a, b]| a != b);
            !sub.rows.is_empty() || (only && differs)
        });
    }
    out.retain(|section| !section.subsections.is_empty());
    out
}
