//! Writing an item back as text: [`ParsedItem::build_raw`], a port of Path of Building's
//! `Item:BuildRaw`.
//!
//! The output is PoB's own item format (what it saves in build files): `Rarity:`, name and
//! base, spec lines like `Quality: 20`, `Implicits: N`, then every mod line with its tags
//! (`{variant:1}`, `{range:0.5}`, `{crafted}`, ...), then flags like `Corrupted`.

use crate::item::{BaseLine, ModLine, ParsedItem};
use crate::lua::{gsub_str, lfind};

/// Influence display names, in PoB's order (their `<name> Item` line).
const INFLUENCE_NAMES: &[(&str, &str)] = &[
    ("shaper", "Shaper"),
    ("elder", "Elder"),
    ("adjudicator", "Warlord"),
    ("basilisk", "Hunter"),
    ("crusader", "Crusader"),
    ("eyrie", "Redeemer"),
    ("cleansing", "Searing Exarch"),
    ("tangle", "Eater of Worlds"),
];

const CATALYSTS: &[&str] = &[
    "Abrasive",
    "Accelerating",
    "Dextral",
    "Fertile",
    "Imbued",
    "Intrinsic",
    "Noxious",
    "Prismatic",
    "Sinistral",
    "Tempering",
    "Turbulent",
    "Unstable",
];

/// Lua's number to text (`%.14g`).
fn n(v: f64) -> String {
    pob_modparser::lua_rt::fmt_num(v)
}

/// PoB's `round(val, dec)`.
pub(crate) fn round(v: f64, dec: i32) -> f64 {
    let p = 10f64.powi(dec);
    (v * p + 0.5).floor() / p
}

/// Comma-separated ids in order (PoB's `makeIdSpec`).
fn id_spec(ids: &std::collections::BTreeSet<usize>) -> String {
    ids.iter().map(usize::to_string).collect::<Vec<_>>().join(",")
}

/// The fields of a line that `writeModLine` reads. Base lines only have the text and variant
/// lists, so both kinds of line convert into this.
struct LineView<'a> {
    line: &'a str,
    ml: Option<&'a ModLine>,
    variant_list: &'a Option<std::collections::BTreeSet<usize>>,
    version_list: &'a Option<std::collections::BTreeSet<usize>>,
    variant_group_list: &'a Option<std::collections::BTreeSet<usize>>,
}

impl<'a> LineView<'a> {
    fn of(ml: &'a ModLine) -> LineView<'a> {
        LineView {
            line: &ml.line,
            ml: Some(ml),
            variant_list: &ml.variant_list,
            version_list: &ml.version_list,
            variant_group_list: &ml.variant_group_list,
        }
    }

    fn base(name: &'a str, b: &'a BaseLine) -> LineView<'a> {
        LineView {
            line: name,
            ml: None,
            variant_list: &b.variant_list,
            version_list: &b.version_list,
            variant_group_list: &b.variant_group_list,
        }
    }

    fn has(&self, flag: &str) -> bool {
        self.ml.is_some_and(|m| m.has(flag))
    }
}

/// PoB's `writeModLine`: a line with its tags in front.
fn write_mod_line(v: &LineView<'_>) -> String {
    let mut line = v.line.to_string();
    // Puts `prefix` in front of every line of a multi-line mod.
    let prepend_all = |line: &str, prefix: &str| {
        format!("{prefix}{}", line.replace('\n', &format!("\n{prefix}")))
    };
    if let Some(ml) = v.ml {
        if let Some(r) = &ml.range
            && lfind(&line, "%(%-?[%d%.]+%-%-?[%d%.]+%)", false)
        {
            // PoB rounds a single range; a per-roll list never reaches here for mod lines.
            if let crate::item::RollRange::One(r) = r {
                line = format!("{{range:{}}}{line}", n(round(*r, 6)));
            }
        }
        if let Some(c) = ml.corrupted_range {
            line = format!("{{corruptedRange:{}}}{line}", n(round(c, 2)));
        }
    }
    for flag in ["disabled", "crafted", "enchant", "custom", "scourge", "crucible", "mutated"] {
        if v.has(flag) {
            line = format!("{{{flag}}}{line}");
        }
    }
    if let Some(group) = v.ml.and_then(|m| m.mod_group.as_ref()) {
        line = prepend_all(&line, &format!("{{modGroup:{group}}}"));
    }
    for flag in
        ["fractured", "prefix", "suffix", "exarch", "eater", "synthesis", "unscalable", "vestigial"]
    {
        if v.has(flag) {
            line = format!("{{{flag}}}{line}");
        }
    }
    let tags = v.ml.map(|m| m.mod_tags.as_slice()).unwrap_or_default();
    let new_selection = v.version_list.is_some() || v.variant_group_list.is_some();
    if new_selection && !tags.is_empty() {
        line = format!("{{tags:{}}}{line}", tags.join(","));
    }
    if let Some(groups) = v.variant_group_list {
        line = prepend_all(&line, &format!("{{group:{}}}", id_spec(groups)));
    }
    if let Some(variants) = v.variant_list {
        line = prepend_all(&line, &format!("{{variant:{}}}", id_spec(variants)));
    }
    if let Some(versions) = v.version_list {
        line = prepend_all(&line, &format!("{{version:{}}}", id_spec(versions)));
    }
    if !new_selection && !tags.is_empty() {
        line = format!("{{tags:{}}}{line}", tags.join(","));
    }
    line
}

impl ParsedItem {
    /// The item as PoB's item text (PoB's `BuildRaw`). See the module docs.
    pub fn build_raw(&self) -> String {
        let mut out: Vec<String> = vec![format!("Rarity: {}", self.rarity)];
        let base_name = self.base_name.clone().unwrap_or_default();
        match &self.title {
            Some(title) => {
                out.push(title.clone());
                out.push(base_name.clone());
            }
            None => out.push(format!("{}{base_name}{}", self.name_prefix, self.name_suffix)),
        }
        if let Some(ad) = &self.armour_data {
            for ty in ["Armour", "Evasion", "EnergyShield", "Ward"] {
                if let Some(v) = ad.get(ty).filter(|v| **v > 0.0) {
                    out.push(format!(
                        "{}: {}",
                        gsub_str(ty, "EnergyShield", "Energy Shield", None),
                        n(*v)
                    ));
                    if let Some(p) = ad.get(&format!("{ty}BasePercentile")) {
                        out.push(format!("{ty}BasePercentile: {}", n(*p)));
                    }
                }
            }
        }
        if let Some(i) = self.intangibility {
            out.push(format!("Intangibility: {}%", i.trunc() as i64));
        }
        if let Some(id) = &self.unique_id {
            out.push(format!("Unique ID: {id}"));
        }
        if let Some(league) = &self.league {
            out.push(format!("League: {league}"));
        }
        if self.unreleased == Some(true) {
            out.push("Unreleased: true".into());
        }
        for (key, name) in INFLUENCE_NAMES {
            if self.influences.iter().any(|i| i == key) {
                out.push(format!("{name} Item"));
            }
        }
        if self.crafted == Some(true) {
            out.push("Crafted: true".into());
            for (label, list) in [("Prefix", &self.prefixes), ("Suffix", &self.suffixes)] {
                for a in &list.list {
                    let range = match &a.range {
                        Some(crate::item::RollRange::One(r)) => {
                            format!("{{range:{}}}", n(round(*r, 3)))
                        }
                        Some(crate::item::RollRange::Each(rs)) => {
                            let rs: Vec<String> = rs.iter().map(|r| n(*r)).collect();
                            format!("{{range:{}}}", rs.join(","))
                        }
                        None => String::new(),
                    };
                    let fractured = if a.fractured { "{fractured}" } else { "" };
                    out.push(format!("{label}: {fractured}{range}{}", a.mod_id));
                }
            }
        }
        if let Some(c) = self.catalyst.filter(|c| *c > 0) {
            out.push(format!("Catalyst: {}", CATALYSTS.get(c - 1).copied().unwrap_or_default()));
        }
        if let Some(q) = self.catalyst_quality {
            out.push(format!("CatalystQuality: {}", n(q)));
        }
        if self.is_cluster_jewel {
            if let Some(skill) = &self.cluster_jewel_skill {
                out.push(format!("Cluster Jewel Skill: {skill}"));
            }
            if let Some(count) = self.cluster_jewel_node_count {
                out.push(format!("Cluster Jewel Node Count: {}", n(count)));
            }
        }
        if let Some(t) = self.talisman_tier {
            out.push(format!("Talisman Tier: {}", n(t)));
        }
        if let Some(l) = self.item_level {
            out.push(format!("Item Level: {}", n(l)));
        }
        if let Some(m) = self.memory_strands {
            out.push(format!("Memory Strands: {}", n(m)));
        }
        if let Some(versions) = &self.version_list {
            for v in versions {
                out.push(format!("Version: {v}"));
            }
            if let Some(s) = self.selected_version {
                out.push(format!("Selected Version: {}", n(s)));
            }
        }
        if let Some(variants) = &self.variant_list {
            for v in variants {
                out.push(format!("Variant: {v}"));
            }
            if self.uses_variant_groups {
                for g in self.variant_groups.keys() {
                    if let Some(v) = self.variant_group_selections.get(g) {
                        out.push(format!("Selected Variant Group: {g}={v}"));
                    }
                }
            } else {
                out.push(format!("Selected Variant: {}", self.variant.map(n).unwrap_or_default()));
            }
            for (name, b) in &self.base_lines {
                if b.variant_list.is_some()
                    || b.version_list.is_some()
                    || b.variant_group_list.is_some()
                {
                    out.push(write_mod_line(&LineView::base(name, b)));
                }
            }
            if !self.uses_variant_groups {
                let alts = [
                    (self.has_alt_variant, self.variant_alt, ""),
                    (self.has_alt_variant2, self.variant_alt2, " Two"),
                    (self.has_alt_variant3, self.variant_alt3, " Three"),
                    (self.has_alt_variant4, self.variant_alt4, " Four"),
                    (self.has_alt_variant5, self.variant_alt5, " Five"),
                ];
                for (on, v, word) in alts {
                    if on == Some(true) {
                        out.push(format!("Has Alt Variant{word}: true"));
                        out.push(format!(
                            "Selected Alt Variant{word}: {}",
                            v.map(n).unwrap_or_default()
                        ));
                    }
                }
            }
            if self.allow_duplicate_variants {
                out.push("Allow Duplicate Variants: true".into());
            }
        } else {
            for (name, b) in &self.base_lines {
                if b.version_list.is_some() || b.variant_group_list.is_some() {
                    out.push(write_mod_line(&LineView::base(name, b)));
                }
            }
        }
        if let Some(q) = self.quality {
            out.push(format!("Quality: {}", n(q)));
        }
        if !self.sockets.is_empty() {
            let mut line = String::from("Sockets: ");
            for (i, s) in self.sockets.iter().enumerate() {
                line.push_str(&s.color);
                if let Some(next) = self.sockets.get(i + 1) {
                    line.push(if s.group == next.group { '-' } else { ' ' });
                }
            }
            out.push(line);
        }
        if let Some(l) = self.requirements.level {
            out.push(format!("LevelReq: {}", n(l)));
        }
        if let Some(r) = &self.jewel_radius_label {
            out.push(format!("Radius: {r}"));
        }
        if let Some(l) = self.limit {
            out.push(format!("Limited to: {}", n(l)));
        }
        if let Some(c) = &self.class_restriction {
            out.push(format!("Requires Class {c}"));
        }
        let implicits = self.enchant_mod_lines.len()
            + self.implicit_mod_lines.len()
            + self.scourge_mod_lines.len();
        out.push(format!("Implicits: {implicits}"));
        for list in [
            &self.enchant_mod_lines,
            &self.scourge_mod_lines,
            &self.class_requirement_mod_lines,
            &self.implicit_mod_lines,
            &self.explicit_mod_lines,
            &self.crucible_mod_lines,
        ] {
            for ml in list {
                out.push(write_mod_line(&LineView::of(ml)));
            }
        }
        if self.split == Some(true) {
            out.push("Split".into());
        }
        if self.mirrored == Some(true) {
            out.push("Mirrored".into());
        }
        if self.fractured == Some(true) {
            out.push("Fractured Item".into());
        }
        if self.corrupted == Some(true) || self.scourge == Some(true) {
            out.push("Corrupted".into());
        }
        if let Some(f) = &self.foil_type {
            out.push(format!("Foil Unique ({f})"));
        }
        out.join("\n")
    }
}
