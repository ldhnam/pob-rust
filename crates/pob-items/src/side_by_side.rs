//! An item next to another build's item, as Path of Building's (PoB's) Compare tab shows it: the
//! item's stats and mod lines, with marks on the lines the other item hasn't or has with another
//! value.
//!
//! Two lines are the same mod when they are the same text once each number is a `#`
//! (`+80 to maximum Life` and `+95 to maximum Life`). Ports `DrawItemExpanded` in `CompareTab.lua`
//! and parts of `TradeHelpers.lua`. The texts keep PoB's colour codes.

use std::collections::HashMap;

use pob_data::raw::RawItemBase;
use serde_json::Value;

use crate::item::{ItemData, ModLine, ParsedItem};
use crate::lua::{gsub_str, lfind, lmatch, tonumber};
use crate::modlist::DataMap;
use crate::range::{Range, apply_range};

const POSITIVE: &str = "^x33FF77";
const NEGATIVE: &str = "^xDD0022";
const MAGIC: &str = "^x8888FF";
const UNSUPPORTED: &str = "^xF05050";
const LABEL: &str = "^x7F7F7F";

/// PoB's colour code for a rarity (`colorCodes[item.rarity]`).
pub fn rarity_code(rarity: &str) -> &'static str {
    match rarity {
        "MAGIC" => MAGIC,
        "RARE" => "^xFFFF77",
        "UNIQUE" => "^xAF6025",
        "RELIC" => "^x60C060",
        _ => "^xC8C8C8",
    }
}

/// The colours of special mod lines, in the order PoB looks at them.
const LINE_COLOURS: [(&str, &str); 7] = [
    ("fractured", "^xA29160"),
    ("crafted", "^xB8DAF1"),
    ("mutated", "^xCD2285"),
    ("scourge", "^xFF6E25"),
    ("custom", "^x5CF0BB"),
    ("crucible", "^xFFA500"),
    ("vestigial", "^xCBA5F1"),
];

/// A mod line at its roll with its colour, or `None` for a line PoB hides because its value is 0
/// (PoB's `itemLib.formatModLine`).
pub fn shown_line(line: &ModLine, data: &ItemData) -> Option<String> {
    let range = line.range.as_ref().map(|r| r.to_range());
    let range = range.or_else(|| line.corrupted_range.map(|_| Range::All(0.5)));
    let rolled = range.and_then(|r| {
        let (scalar, base) = (line.value_scalar, line.corrupted_range);
        apply_range(&line.line, &r, scalar, base, &data.scalability).ok()
    });
    let text = rolled.unwrap_or_else(|| line.line.clone());
    let has = |pattern: &str| lfind(&text, pattern, false);
    if has("^%+?0%%? ")
        || (has(" %+?0%%? ") && !has("0 to [1-9]"))
        || has(" 0%-0 ")
        || has(" 0 to 0 ")
    {
        return None;
    }
    if line.has("disabled") {
        return Some(format!("{LABEL}{text}"));
    }
    if line.extra.is_some() {
        return Some(format!("{UNSUPPORTED}{text} ^8(Not supported in PoB yet)"));
    }
    let special = LINE_COLOURS.iter().find(|(flag, _)| line.has(flag));
    Some(format!("{}{text}", special.map_or(MAGIC, |(_, colour)| colour)))
}

/// A mod line with each number replaced by `#`.
fn template(line: &str) -> String {
    gsub_str(line, "%-?[%d]+%.?[%d]*", "#", None)
}

/// The number of a mod line to compare: the first one, or the middle of "# to #".
fn value(line: &str) -> Option<f64> {
    if let Some(found) = lmatch(line, "(%-?%d+%.?%d*) to (%-?%d+%.?%d*)")
        && let [low, high] = found.as_slice()
    {
        return Some((tonumber(low)? + tonumber(high)?) / 2.0);
    }
    tonumber(lmatch(line, "%-?[%d]+%.?[%d]*")?.first()?)
}

/// An item's mod lines in the order PoB shows them, one list after another.
fn mod_lists(item: &ParsedItem) -> [&[ModLine]; 5] {
    [
        &item.enchant_mod_lines,
        &item.scourge_mod_lines,
        &item.implicit_mod_lines,
        &item.explicit_mod_lines,
        &item.crucible_mod_lines,
    ]
}

/// Each shown line of an item by its template: its text and number.
type ModMap<'a> = HashMap<String, (&'a str, Option<f64>)>;

fn mod_map<'a>(item: Option<&'a ParsedItem>, data: &ItemData) -> ModMap<'a> {
    let mut map = HashMap::new();
    let Some(item) = item else { return map };
    for line in mod_lists(item).into_iter().flatten() {
        if item.check_line(line) && shown_line(line, data).is_some() {
            map.insert(template(&line.line), (line.line.as_str(), value(&line.line)));
        }
    }
    map
}

/// `+ ` before a line only this item has, `> ` or `< ` before one with a higher or lower number
/// than the other item's.
fn marked(line: &ModLine, shown: String, other: &ModMap<'_>) -> String {
    let Some((text, their_value)) = other.get(&template(&line.line)) else {
        return format!("{POSITIVE}+ {shown}");
    };
    if *text == line.line {
        return shown;
    }
    match (value(&line.line), their_value) {
        (Some(ours), Some(theirs)) if ours > *theirs => format!("{POSITIVE}> {shown}"),
        (Some(ours), Some(theirs)) if ours < *theirs => format!("{NEGATIVE}< {shown}"),
        _ => shown,
    }
}

fn number(map: &DataMap, key: &str) -> Option<f64> {
    map.get(key).and_then(Value::as_f64)
}

/// The weapon, armour or flask stats of an item, or its quality.
fn stats(item: &ParsedItem, base: &RawItemBase) -> Vec<String> {
    let line = |label: &str, value: String| format!("{LABEL}{label}: {MAGIC}{value}");
    let mut out = Vec::new();
    let mods = item.mods.as_ref();
    if base.weapon.is_some() {
        let Some(weapon) = mods.and_then(|m| m.weapon_data.first()) else { return out };
        for (key, label) in [
            ("PhysicalDPS", "Phys DPS"),
            ("ElementalDPS", "Ele DPS"),
            ("ChaosDPS", "Chaos DPS"),
            ("TotalDPS", "Total DPS"),
        ] {
            out.extend(number(weapon, key).map(|v| line(label, format!("{v:.1}"))));
        }
        out.push(line("Crit", format!("{:.2}%", number(weapon, "CritChance").unwrap_or(0.0))));
        out.push(line("APS", format!("{:.2}", number(weapon, "AttackRate").unwrap_or(0.0))));
    } else if base.armour.is_some() {
        let Some(armour) = mods.and_then(|m| m.armour_data.as_ref()) else { return out };
        for (key, label, end) in [
            ("Armour", "Armour", ""),
            ("Evasion", "Evasion", ""),
            ("EnergyShield", "ES", ""),
            ("Ward", "Ward", ""),
            ("BlockChance", "Block", "%"),
        ] {
            let value = number(armour, key).filter(|v| *v > 0.0);
            out.extend(value.map(|v| line(label, format!("{}{end}", v.trunc()))));
        }
    } else if base.flask.is_some() {
        let Some(flask) = mods.and_then(|m| m.flask_data.as_ref()) else { return out };
        let duration = number(flask, "duration");
        let mut recovers = false;
        for (key, label) in [("lifeTotal", "Life"), ("manaTotal", "Mana")] {
            if let Some(total) = number(flask, key) {
                recovers = true;
                let seconds = duration.unwrap_or(0.0);
                out.push(line(label, format!("{} {LABEL}({seconds:.1}s)", total.trunc())));
            }
        }
        if !recovers {
            out.extend(duration.map(|d| line("Duration", format!("{d:.2}s"))));
        }
        if let (Some(used), Some(max)) = (number(flask, "chargesUsed"), number(flask, "chargesMax"))
        {
            out.push(line("Charges", format!("{}/{}", used.trunc(), max.trunc())));
        }
        out.extend(item.buff_mod_lines.iter().map(|l| {
            let colour = if l.extra.is_some() { UNSUPPORTED } else { MAGIC };
            format!("{colour}{}", l.line)
        }));
    } else if let Some(quality) = item.quality.filter(|q| *q > 0.0) {
        out.push(line("Quality", format!("+{}%", quality.trunc())));
    }
    out
}

/// What the Compare tab shows of an item: groups of lines, with a small gap after each. The first
/// is its name. The mod lines are marked against the item in the other build's slot (`other`).
pub fn card(item: &ParsedItem, other: Option<&ParsedItem>, data: &ItemData) -> Vec<Vec<String>> {
    let mut out = vec![vec![format!("{}{}", rarity_code(&item.rarity), item.name)]];
    if let Some(base) = item.base_name.as_deref().and_then(|b| data.bases.get(b)) {
        out.push(stats(item, base));
    }
    let map = mod_map(other, data);
    for list in mod_lists(item) {
        let lines = list.iter().filter(|line| item.check_line(line));
        out.push(
            lines
                .filter_map(|line| Some(marked(line, shown_line(line, data)?, &map)))
                .collect::<Vec<_>>(),
        );
    }
    let states =
        [(item.corrupted, "Corrupted"), (item.split, "Split"), (item.mirrored, "Mirrored")];
    out.push(
        states
            .iter()
            .filter(|(on, _)| *on == Some(true))
            .map(|(_, name)| format!("{NEGATIVE}{name}"))
            .collect(),
    );
    out.retain(|lines| !lines.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_with_other_numbers_are_the_same_mod() {
        assert_eq!(template("+80 to maximum Life"), "+# to maximum Life");
        assert_eq!(template("-1.5% to Cold Resistance"), "#% to Cold Resistance");
        assert_eq!(value("Adds 10 to 20 Fire Damage"), Some(15.0));
        assert_eq!(value("30% increased Attack Speed"), Some(30.0));
        assert_eq!(value("Vaal Pact"), None);
    }

    #[test]
    fn marks_what_the_other_item_has_differently() {
        let line = |text: &str| ModLine { line: text.into(), ..ModLine::default() };
        let other =
            HashMap::from([(template("+80 to maximum Life"), ("+80 to maximum Life", Some(80.0)))]);
        let mark = |text: &str| marked(&line(text), text.to_string(), &other);
        assert_eq!(mark("+80 to maximum Life"), "+80 to maximum Life");
        assert_eq!(mark("+95 to maximum Life"), "^x33FF77> +95 to maximum Life");
        assert_eq!(mark("+15 to maximum Life"), "^xDD0022< +15 to maximum Life");
        assert_eq!(mark("+15 to Strength"), "^x33FF77+ +15 to Strength");
    }
}
