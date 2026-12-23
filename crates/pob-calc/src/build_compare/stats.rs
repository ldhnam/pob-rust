//! The Summary view's stats: the sidebar's, for both builds, with the difference (PoB's
//! `DrawStatList`). Values keep their trailing zeros here, unlike in the sidebar.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::compare::comparison_flags;
use crate::env::{Env, OutputValue};
use crate::sidebar::colors::{NEGATIVE, POSITIVE};
use crate::sidebar::{
    Ctx, DisplayStat, NumberFormat, c_format, display_stats, dot_dps_cap, format_num_sep,
    match_flags, minion_display_stats,
};

/// The colour of the second build's values (PoB's `SPLITPERSONALITY`).
const OTHER: &str = "^xFFD62A";

/// A row of the stat list.
#[derive(Debug, Clone, PartialEq)]
pub enum StatRow {
    /// A small gap between groups of stats.
    Gap,
    Stat {
        label: String,
        values: [String; 2],
        /// The change from the primary build to the other one; `None` when they are the same.
        difference: Option<String>,
    },
}

/// A stat's number: 0 when it isn't set, as PoB takes it.
fn number(stat: &DisplayStat, name: &str, ctx: &Ctx<'_>) -> f64 {
    let value = match (stat.child, name) {
        (Some(child), "MainHand") => ctx.actor.hands[0].get(child),
        (Some(child), "OffHand") => ctx.actor.hands[1].get(child),
        _ => ctx.actor.output.get(name),
    };
    if let Some(OutputValue::Num(n)) = value { *n } else { 0.0 }
}

/// The rows of two builds. A build whose main skill has a minion shows the minion's stats, and then
/// the minions' list of stats is used for both.
pub(super) fn stat_rows<'c>(
    primary: &Env<'c>,
    other: &Env<'c>,
    tables: &BTreeMap<String, Value>,
) -> Vec<StatRow> {
    let dot_cap = dot_dps_cap(tables);
    let minions = primary.minion.is_some() || other.minion.is_some();
    let sides = [primary, other].map(|env| {
        let (actor, skill) = match &env.minion {
            Some(minion) => (&minion.actor, &minion.main_skill),
            None => (&env.player, &env.main_skill),
        };
        let flags = skill.as_ref().map(|s| s.flags).unwrap_or_default();
        (Ctx { actor, requirement_sources: &env.requirement_sources, dot_cap }, flags)
    });
    let nf = NumberFormat::default();
    let list = if minions { minion_display_stats() } else { display_stats() };
    let mut rows = Vec::new();
    for stat in &list {
        let Some(name) = stat.stat else {
            rows.push(StatRow::Gap);
            continue;
        };
        let used = |flags| match_flags(stat.flag, stat.not_flag, flags);
        if stat.hide || !sides.iter().any(|(_, flags)| used(*flags)) {
            continue;
        }
        let values = sides.each_ref().map(|(ctx, _)| number(stat, name, ctx));
        let holds = |i: usize| stat.cond.is_none_or(|cond| cond(values[i], &sides[i].0));
        if values == [0.0, 0.0] || !(holds(0) || holds(1)) {
            continue;
        }
        let times = if stat.pc || stat.modv { 100.0 } else { 1.0 };
        let text = |fmt: &str, value: f64| format_num_sep(&c_format(fmt, value * times), &nf);
        let change = values[1] - values[0];
        let difference = (change.abs() > 0.001).then(|| {
            let lower_is_better = comparison_flags(name, minions).1;
            let colour = if (change < 0.0) == lower_is_better { POSITIVE } else { NEGATIVE };
            let mut line = format!("{colour}{}", text(&format!("+{}", stat.fmt), change));
            if values[0] != 0.0 {
                let percent = values[1] / values[0] * 100.0 - 100.0;
                line.push_str(&format!(" ({})", c_format("+.1f%%", percent)));
            }
            line
        });
        rows.push(StatRow::Stat {
            label: format!("{}{}", stat.color.unwrap_or("^7"), stat.label),
            values: [
                format!("^7{}", text(stat.fmt, values[0])),
                format!("{OTHER}{}", text(stat.fmt, values[1])),
            ],
            difference,
        });
    }
    rows
}
