//! The item text parser: [`parse_item`], a port of Path of Building's `Item:ParseRaw`.
//!
//! The work happens in [`Parser`], which holds the item being built plus the loop's local
//! state (PoB keeps that state in local variables of the one big function). The steps:
//! 1. clean up the text and split it into trimmed, non-blank lines;
//! 2. read the header: `Item Class:`, `Rarity:`, the name line, and (for rare and unique
//!    items) move past it so the next line can be the base;
//! 3. walk the lines: section separators, flags like `Corrupted`, spec lines like
//!    `Quality: 20`, the base line, and mod lines (each parsed into mods);
//! 4. finish: requirements, default sockets, affix limits for crafted items, variant
//!    selection, Foulborn mods, the final name and quality.

use std::collections::BTreeSet;

use pob_lua_pattern::Capture;

use crate::item::{
    Affix, AffixInfo, BaseLine, DEFAULT_AFFIX_QUALITY, ItemData, LINE_FLAGS, ModLine, ModMagnitude,
    ParsedItem, RollRange, Socket,
};
use crate::lua::{cap, gmatch_all, gsub_fn, gsub_str, lfind, lfind_pos, lmatch, lmatch1, tonumber};
use crate::range::{Range, apply_range};

/// PoB's colour code names; a `Rarity:` line is accepted when its upper-cased word is one.
const COLOR_CODES: &[&str] = &[
    "NORMAL",
    "MAGIC",
    "RARE",
    "UNIQUE",
    "RELIC",
    "GEM",
    "PROPHECY",
    "CURRENCY",
    "CRAFTED",
    "CUSTOM",
    "SOURCE",
    "UNSUPPORTED",
    "DISABLED",
    "WARNING",
    "TIP",
    "FIRE",
    "COLD",
    "LIGHTNING",
    "CHAOS",
    "POSITIVE",
    "NEGATIVE",
    "HIGHLIGHT",
    "OFFENCE",
    "DEFENCE",
    "SCION",
    "MARAUDER",
    "RANGER",
    "WITCH",
    "DUELIST",
    "TEMPLAR",
    "SHADOW",
    "MAINHAND",
    "MAINHANDBG",
    "OFFHAND",
    "OFFHANDBG",
    "SHAPER",
    "ELDER",
    "FRACTURED",
    "MUTATED",
    "ADJUDICATOR",
    "BASILISK",
    "CRUSADER",
    "EYRIE",
    "CLEANSING",
    "TANGLE",
    "CHILLBG",
    "FREEZEBG",
    "SHOCKBG",
    "SCORCHBG",
    "BRITTLEBG",
    "SAPBG",
    "SCOURGE",
    "CRUCIBLE",
    "SPLITPERSONALITY",
    "VESTIGIAL",
    "INTANGIBILITY",
    "MEMORY",
];

/// Influences: (key, the `<display> Item` line that sets it). The first six are PoB's
/// "default" influences.
const INFLUENCES: &[(&str, &str)] = &[
    ("shaper", "Shaper Item"),
    ("elder", "Elder Item"),
    ("adjudicator", "Warlord Item"),
    ("basilisk", "Hunter Item"),
    ("crusader", "Crusader Item"),
    ("eyrie", "Redeemer Item"),
    ("cleansing", "Searing Exarch Item"),
    ("tangle", "Eater of Worlds Item"),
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
const CATALYST_DESCRIPTORS: &[&str] = &[
    "Attack",
    "Speed",
    "Suffix",
    "Life and Mana",
    "Caster",
    "Attribute",
    "Physical and Chaos",
    "Resistance",
    "Prefix",
    "Defence",
    "Elemental",
    "Critical",
];
/// The mod tags each catalyst improves, by catalyst number.
const CATALYST_TAGS: &[&[&str]] = &[
    &["attack"],
    &["speed"],
    &["suffix"],
    &["life", "mana", "resource"],
    &["caster"],
    &["jewellery_attribute", "attribute"],
    &["physical_damage", "chaos_damage"],
    &["jewellery_resistance", "resistance"],
    &["prefix"],
    &["jewellery_defense", "defences", "armour", "evasion", "energyshield"],
    &["jewellery_elemental", "elemental_damage"],
    &["critical"],
];

/// Jewel radius labels in PoB's order (radius number = position + 1).
const RADIUS_LABELS: &[&str] = &["Small", "Medium", "Large", "Very Large", "Massive"];

/// PoB's `specToNumber`: the leading number of a spec value.
fn spec_to_number(s: &str) -> Option<f64> {
    lmatch1(s, "^([%+%-]?[%d%.]+)").and_then(|n| tonumber(&n))
}

/// PoB's `sanitiseText`: only when the text has a byte of 128-255 or `<`, removes `<...>`
/// markup and replaces dashes, zero-width spaces and umlauts.
pub fn sanitise_text(text: &str) -> String {
    if !text.bytes().any(|b| b >= 128 || b == b'<') {
        return text.to_string();
    }
    let mut s = gsub_str(text, "%b<>", "", None);
    for (from, to) in [
        ("\u{2010}", "-"),
        ("\u{2011}", "-"),
        ("\u{2012}", "-"),
        ("\u{2013}", "-"),
        ("\u{2014}", "-"),
        ("\u{2015}", "-"),
        ("\u{200B}", ""),
        ("\u{2212}", "-"),
        ("\u{e4}", "a"),
        ("\u{f6}", "o"),
    ] {
        s = s.replace(from, to);
    }
    s
}

/// PoB's `escapeGGGString`: removes the game's markup like `<tag>{text}` and `[Link|Text]`.
pub fn escape_ggg_string(text: &str) -> String {
    let s = gsub_str(text, "<[^>]+>{([^}]+)}", "%1", None);
    let s = gsub_str(&s, "%[([^|%]]+)%]", "%1", None);
    gsub_str(&s, "%[[^|]+|([^|]+)%]", "%1", None)
}

/// PoB's `normaliseModLine`: numbers and ranges become `#`, lower case, newlines as spaces.
fn normalise_mod_line(line: &str) -> String {
    let s = gsub_str(line, "%d+%.?%d*", "#", None);
    let s = gsub_str(&s, "%(%-?#%-#%)", "#", None).to_lowercase();
    s.replace('\n', " ")
}

/// One mod line's parse result: the mods (if the parser recognised it) and leftover text.
fn parse_mod(line: &str) -> (Option<Vec<pob_mods::Mod>>, Option<String>) {
    let mut stats = pob_modparser::ParseStats::default();
    match pob_modparser::parse_line(line, &mut stats) {
        Ok(pob_modparser::Parsed { mods, extra }) => (mods, extra),
        Err(_) => (None, None),
    }
}

/// The game mode stages PoB uses to tell implicit from explicit lines in clipboard text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    FindImplicit,
    Implicit,
    FindExplicit,
    Explicit,
    Done,
}

/// Where a crafted mod line's affix goes, while its `{ ... Modifier "Name" }` header is read.
#[derive(Debug, Clone)]
struct PendingAffix {
    mod_id: String,
    prefix: bool,
}

/// The parser's state: the item being built and PoB's local variables.
struct Parser<'d> {
    data: &'d ItemData,
    item: ParsedItem,
    lines: Vec<String>,
    /// The resolved base (PoB's `self.base`).
    base: Option<&'d pob_data::raw::RawItemBase>,
    /// The affix table for this item (PoB's `self.affixes`): a `data.itemMods` table name, or
    /// a rare-like unique's own list.
    affixes: Option<AffixSource>,
    rare_like: Option<&'d crate::item::RareLikeUnique>,
    pending_affixes: Vec<PendingAffix>,
    /// The `Item Class:` line's value from a game copy.
    item_class: Option<String>,
}

/// Which affix table an item uses.
#[derive(Debug, Clone)]
enum AffixSource {
    /// One of PoB's `data.itemMods` tables, by name.
    Table(String),
    /// A rare-like unique's own list.
    RareLike,
}

impl<'d> Parser<'d> {
    /// The item's affix table (PoB's `self.affixes`), by mod id.
    fn affix_map(&self) -> Option<&'d std::collections::HashMap<String, AffixInfo>> {
        match &self.affixes {
            Some(AffixSource::Table(t)) => self.data.item_mods.get(t),
            Some(AffixSource::RareLike) => self.rare_like.map(|r| &r.affixes),
            None => None,
        }
    }

    /// Whether a mod id is in the item's affix table.
    fn has_affix(&self, id: &str) -> bool {
        self.affix_map().is_some_and(|m| m.contains_key(id))
    }

    /// A mod id whose affix name is `name`, if any. PoB takes the first one Lua's `pairs`
    /// gives; here the lowest id, so the result is stable.
    fn affix_by_name(&self, name: &str) -> Option<String> {
        let map = self.affix_map()?;
        map.iter().filter(|(_, a)| a.affix == name).map(|(id, _)| id).min().cloned()
    }

    /// PoB's `GetModSpawnWeight`: how often the mod rolls on this item (0 = never).
    fn spawn_weight(
        &self,
        m: &AffixInfo,
        include: &BTreeSet<&str>,
        exclude: &BTreeSet<&str>,
        base_tags: Option<&BTreeSet<String>>,
    ) -> f64 {
        let Some(base) = self.base else { return 0.0 };
        let it = &self.item;
        let own_tags: BTreeSet<String> =
            base.tags.iter().filter(|(_, on)| **on).map(|(t, _)| t.clone()).collect();
        let tags = base_tags.unwrap_or(&own_tags);
        let has_influence_tag = |key: &str| {
            INFLUENCES.iter().any(|(infl, _)| {
                it.influences.iter().any(|i| i == infl)
                    && base.influence_tags.get(*infl).is_some_and(|t| t == key)
            })
        };
        if it.restrict_tag == Some(true) {
            for key in &m.mod_tags {
                let blocked = match key.as_str() {
                    "caster" => it.no_caster == Some(true),
                    "attack" => it.no_attack == Some(true),
                    _ => false,
                };
                if blocked {
                    return 0.0;
                }
            }
        }
        if it.restrict_damage_type == Some(true) {
            let only = [
                ("fire", it.only_fire_damage),
                ("cold", it.only_cold_damage),
                ("lightning", it.only_lightning_damage),
                ("chaos", it.only_chaos_damage),
                ("physical", it.only_physical_damage),
            ];
            let required = only.iter().any(|(_, on)| *on == Some(true));
            let restricted: BTreeSet<&str> =
                only.iter().filter(|(_, on)| *on != Some(true)).map(|(e, _)| *e).collect();
            if required && m.mod_tags.iter().any(|k| restricted.contains(k.as_str())) {
                return 0.0;
            }
        }
        let applies = |key: &str| {
            (tags.contains(key) || include.contains(key) || has_influence_tag(key))
                && !exclude.contains(key)
        };
        let mut weight = 0.0;
        for (i, key) in m.weight_key.iter().enumerate() {
            if applies(key) {
                let elevated = has_influence_tag(key) && lfind(&m.affix, "Elevated", false);
                weight =
                    if elevated { 1000.0 } else { m.weight_val.get(i).copied().unwrap_or(0.0) };
                break;
            }
        }
        for (i, key) in m.weight_multiplier_key.iter().enumerate() {
            if applies(key) {
                weight = weight * m.weight_multiplier_val.get(i).copied().unwrap_or(0.0) / 100.0;
                break;
            }
        }
        weight
    }

    /// PoB's `CanHaveMod`: whether the mod can roll on this item.
    fn can_have_mod(&self, m: &AffixInfo) -> bool {
        let it = &self.item;
        let mut include: BTreeSet<&str> = BTreeSet::new();
        let title = it.title.as_deref().unwrap_or_default();
        if self.data.caster_crucible_uniques.contains(title) {
            include.insert("caster_unique_weapon");
        }
        if self.data.minion_crucible_uniques.contains(title) {
            include.insert("minion_unique_weapon");
        }
        let none = BTreeSet::new();
        if let Some(bases) = self.rare_like.and_then(|r| r.valid_base_tags.as_ref()) {
            // Some uniques use modifiers from another item type.
            return bases
                .iter()
                .any(|tags| self.spawn_weight(m, &include, &none, Some(tags)) > 0.0);
        }
        if it.can_have_only_support_skills_crucible_tree == Some(true) {
            return m
                .weight_key
                .iter()
                .position(|k| k == "crucible_unique_staff")
                .is_some_and(|i| m.weight_val.get(i).is_some_and(|w| *w != 0.0));
        } else if it.can_have_shield_crucible_tree == Some(true) {
            let inc = BTreeSet::from(["crucible_unique_helmet", "shield"]);
            return self.spawn_weight(m, &inc, &none, None) > 0.0;
        } else if it.can_have_two_handed_sword_crucible_tree == Some(true) {
            let inc = BTreeSet::from(["two_hand_weapon"]);
            let exc = BTreeSet::from(["one_hand_weapon"]);
            return self.spawn_weight(m, &inc, &exc, None) > 0.0;
        }
        self.spawn_weight(m, &include, &none, None) > 0.0
    }

    fn check_line(&self, ml: &ModLine) -> bool {
        self.item.check_line(ml)
    }

    fn line_variant_count(&self, ml: &ModLine) -> u32 {
        self.item.line_variant_count(ml)
    }

    /// PoB's `getCatalystScalar` for a line.
    fn catalyst_scalar(&self, ml: &ModLine) -> f64 {
        if ml.has("unscalable") {
            return 1.0;
        }
        let Some(tags) = self.item.catalyst.and_then(|c| CATALYST_TAGS.get(c.wrapping_sub(1)))
        else {
            return 1.0;
        };
        if ml.mod_tags.is_empty() {
            return 1.0;
        }
        let quality = self.item.catalyst_quality.unwrap_or(20.0);
        let mut lookup: BTreeSet<&str> = ml.mod_tags.iter().map(String::as_str).collect();
        for f in ["prefix", "suffix"] {
            if ml.has(f) {
                lookup.insert(f);
            }
        }
        if tags.iter().any(|t| lookup.contains(t)) { (100.0 + quality) / 100.0 } else { 1.0 }
    }
}

/// Parses item text, like PoB's `new("Item"):Item(raw, rarity, highQuality)`.
///
/// `rarity` is the rarity to assume when the text has no `Rarity:` line (PoB passes `"UNIQUE"`
/// for its unique list and `"RARE"` for its rare templates); `None` means PoB's "wiki" mode.
/// `high_quality` normalises quality a second time, as PoB does for its item lists.
pub fn parse_item(
    raw: &str,
    rarity: Option<&str>,
    high_quality: bool,
    data: &ItemData,
) -> ParsedItem {
    parse_item_onto(ParsedItem::default(), raw, rarity, high_quality, data)
}

/// Like [`parse_item`], but starts from `preset` instead of an empty item. PoB's build loader
/// sets an item's variants from the `<Item>` attributes and then calls `ParseRaw`, which keeps
/// them unless the text has its own `Selected Variant:` lines.
pub fn parse_item_onto(
    preset: ParsedItem,
    raw: &str,
    rarity: Option<&str>,
    high_quality: bool,
    data: &ItemData,
) -> ParsedItem {
    let raw = sanitise_text(raw);
    // What PoB's `ParseRaw` resets before reading; everything else carries over.
    let preset = ParsedItem {
        base_name: None,
        name_prefix: String::new(),
        name_suffix: String::new(),
        quality: None,
        sockets: Vec::new(),
        class_requirement_mod_lines: Vec::new(),
        buff_mod_lines: Vec::new(),
        enchant_mod_lines: Vec::new(),
        scourge_mod_lines: Vec::new(),
        implicit_mod_lines: Vec::new(),
        explicit_mod_lines: Vec::new(),
        crucible_mod_lines: Vec::new(),
        advanced_copy: Default::default(),
        mod_magnitude_mods: Vec::new(),
        variant_list: None,
        version_list: None,
        allow_duplicate_variants: Default::default(),
        variant_groups: Default::default(),
        uses_variant_groups: Default::default(),
        prefixes: Default::default(),
        suffixes: Default::default(),
        requirements: Default::default(),
        base_lines: Vec::new(),
        foulborn: Default::default(),
        vestigial: Default::default(),
        ..preset
    };
    let mut p = Parser {
        data,
        item: ParsedItem {
            raw: raw.clone(),
            name: "?".into(),
            rarity: rarity.unwrap_or("UNIQUE").to_string(),
            ..preset
        },
        lines: Vec::new(),
        base: None,
        affixes: None,
        rare_like: None,
        pending_affixes: Vec::new(),
        item_class: None,
    };
    // Non-blank lines, trimmed (PoB's `raw:gmatch("%s*([^\n]*%S)")`).
    for c in gmatch_all(&raw, "%s*([^\n]*%S)") {
        p.lines.push(escape_ggg_string(&c[0]));
    }
    p.run(rarity.is_some(), high_quality);
    p.item
}

impl Parser<'_> {
    fn run(&mut self, rarity_given: bool, high_quality: bool) {
        let mut game_mode = rarity_given;
        let mut l = 0;
        let mut item_class: Option<String> = None;
        // Header: item class, rarity.
        if let Some(first) = self.lines.first().cloned() {
            if lfind(&first, "^Item Class:", false) {
                item_class = lmatch1(&first, "^Item Class:%s*(.*)");
                l += 1;
            }
            let rarity_word = self.lines.get(l).and_then(|line| lmatch1(line, "^Rarity: (%a+)"));
            if item_class.as_deref() == Some("Viscera") && rarity_word.is_none() {
                self.item.rarity = "NORMAL".into();
                game_mode = true;
            }
            if let Some(word) = rarity_word {
                game_mode = true;
                let upper = word.to_uppercase();
                if COLOR_CODES.contains(&upper.as_str()) {
                    self.item.rarity = upper;
                }
                if self.item.rarity == "UNIQUE" || self.item.rarity == "RELIC" {
                    // PoB's relic hack: a "Foil Unique" line makes it a relic.
                    if let Some(line) = self.lines.iter().find(|l| lfind(l, "Foil Unique", false)) {
                        self.item.rarity = "RELIC".into();
                        self.item.foil_type =
                            Some(lmatch1(line, "%((.-)%)").unwrap_or_else(|| "Rainbow".into()));
                    }
                }
                l += 1;
            }
        }
        // Name line; rare and unique names are followed by the base line.
        if let Some(line) = self.lines.get(l).cloned() {
            let mut line = line;
            if line == "--------" {
                l += 1;
                line = self.lines.get(l).cloned().unwrap_or_default();
            }
            self.item.name = line;
            let unidentified = self.lines.iter().any(|l| l == "Unidentified");
            let normal_or_magic = self.item.rarity == "NORMAL" || self.item.rarity == "MAGIC";
            if !(normal_or_magic || unidentified) {
                l += 1;
            }
        }
        self.item_class = item_class.clone();
        self.walk(l, game_mode, item_class.as_deref());
        self.finish(high_quality);
    }

    /// The main loop over the lines (PoB's `while self.rawLines[l] do`).
    fn walk(&mut self, mut l: usize, game_mode: bool, item_class: Option<&str>) {
        let mut check_section = false;
        let mut has_modifier_headers = false;
        let mut implicit_lines = 0.0;
        let mut imported_level_req: Option<f64> = None;
        let mut flask_buff_lines: Option<BTreeSet<String>> = None;
        let mut stage = Stage::FindImplicit;
        let mut found_explicit = false;
        let mut found_implicit = false;
        let mut line_prefix = String::new();
        let mut line_postfix = String::new();
        let mut defer_radius = false;

        while l < self.lines.len() {
            let mut line = self.lines[l].clone();
            if line == "Veiled Prefix" || line == "Veiled Suffix" {
                self.item.veiled = Some(true);
            }
            let viscera_label = item_class == Some("Viscera")
                && matches!(
                    line.as_str(),
                    "Head"
                        | "Torso"
                        | "Upper Limb"
                        | "Lower Limb"
                        | "Take this to the Wickerman in a town or hideout to attach it."
                );
            if viscera_label {
                // Slot labels and instructions aren't modifiers.
            } else if flask_buff_lines.as_mut().is_some_and(|b| b.remove(&line)) {
                // The base's own flask buff lines.
            } else if line == "--------" {
                line_prefix.clear();
                line_postfix.clear();
                check_section = true;
            } else if line == "Split" {
                self.item.split = Some(true);
            } else if line == "Mirrored" {
                self.item.mirrored = Some(true);
            } else if line == "Corrupted" {
                self.item.corrupted = Some(true);
            } else if line == "Fractured Item" {
                self.item.fractured = Some(true);
            } else if line == "Synthesised Item" {
                self.item.synthesised = Some(true);
            } else if lfind(&line, "Foil Unique", false) {
                self.item.foil_type =
                    Some(lmatch1(&line, "%((.-)%)").unwrap_or_else(|| "Rainbow".into()));
            } else if let Some((key, _)) = INFLUENCES.iter().find(|(_, l)| *l == line) {
                self.set_influence(key);
            } else if line == "Requirements:" {
                // Nothing to read.
            } else if lfind(&line, "^%(%a+", false) || lfind(&line, "^%(%d+%%? of ", false) {
                // Reminder text, possibly over several lines, up to the closing ")".
                while self.lines.get(l).is_some_and(|x| !lfind(x, "%)$", false)) {
                    l += 1;
                }
            } else if self.base.is_some_and(|b| b.flask.is_some())
                && (lfind(&line, "^Lasts .+ Seconds$", false)
                    || lfind(&line, "^Consumes %d+ of %d+ Charges on use$", false)
                    || lfind(&line, "^Currently has %d+ Charges$", false))
            {
                // A game copy's flask state lines.
            } else if lfind(&line, "^{ ", false) {
                // An advanced copy header: `{ Prefix Modifier "Name" (Tier: 1) - Tags }`.
                self.item.advanced_copy = true;
                has_modifier_headers = true;
                line_prefix.clear();
                line_postfix.clear();
                self.item.crafted = Some(true);
                self.read_modifier_header(&line, &mut line_prefix, &mut line_postfix);
            } else {
                line = format!("{line_prefix}{line}{line_postfix}");
                if check_section {
                    if stage == Stage::Implicit {
                        if found_implicit {
                            stage = Stage::Explicit;
                            found_explicit = true;
                        } else {
                            stage = Stage::FindExplicit;
                        }
                    } else if stage == Stage::Explicit {
                        stage = Stage::Done;
                    } else if stage == Stage::FindImplicit
                        && self.item.item_level.is_some()
                        && !lfind(&line, " %(implicit%)", false)
                        && !lfind(&line, " %(enchant%)", false)
                        && !lfind(&line, "Talisman Tier", true)
                    {
                        stage = Stage::Explicit;
                        found_explicit = true;
                    }
                    check_section = false;
                }
                // Spec lines: `Name: value` or `Requires X value`.
                let mut spec =
                    lmatch(&line, "^([%a %(%)]+:?): (.+)$").map(|c| (c[0].clone(), c[1].clone()));
                if let Some((name, _)) = spec.as_mut().filter(|(n, _)| n == "Class:") {
                    *name = "Requires Class".into();
                }
                if spec.is_none() {
                    spec = lmatch(&line, "^(Requires %a+) (.+)$")
                        .map(|c| (c[0].clone(), c[1].clone()));
                }
                if let Some((name, val)) = &spec {
                    let next = self.read_spec(
                        name,
                        val,
                        l,
                        &mut implicit_lines,
                        &mut stage,
                        &mut found_explicit,
                        &mut imported_level_req,
                        &mut defer_radius,
                    );
                    l = next;
                }
                if line == "Prefixes:" {
                    found_explicit = true;
                    stage = Stage::Explicit;
                }
                if spec.is_none() || found_explicit || found_implicit {
                    let skip = self.mod_line(
                        &line,
                        &mut l,
                        game_mode,
                        implicit_lines,
                        &mut stage,
                        &mut found_explicit,
                        &mut found_implicit,
                        &mut flask_buff_lines,
                    );
                    let _ = skip;
                }
            }
            l += 1;
        }
        self.after_walk(has_modifier_headers, imported_level_req);
        self.item.defer_radius = defer_radius;
    }

    fn set_influence(&mut self, key: &str) {
        if !self.item.influences.iter().any(|k| k == key) {
            self.item.influences.push(key.to_string());
            let order = |k: &String| INFLUENCES.iter().position(|(x, _)| x == k);
            self.item.influences.sort_by_key(order);
        }
    }

    /// An advanced copy header: finds the affix it names and sets the prefix/postfix tags the
    /// next lines get.
    fn read_modifier_header(&mut self, line: &str, prefix: &mut String, postfix: &mut String) {
        let (full, tags) = if let Some(c) = lmatch(line, "^{ (.-) %- (.-)  %- (%d*).*}$") {
            (c[0].clone(), Some(c[1].clone()))
        } else if let Some(c) = lmatch(line, "^{ (.-) %- (.-) }$") {
            (c[0].clone(), Some(c[1].clone()))
        } else {
            (lmatch1(line, "^{ (.-) }$").unwrap_or_default(), None)
        };
        let mod_name = lmatch1(&full, "^.*Modifier \"(.*)\"");
        if let Some(name) = mod_name.filter(|n| !n.is_empty())
            && self.affixes.is_some()
        {
            self.pending_affixes = self.find_affixes_named(&name);
            if self.pending_affixes.is_empty() {
                // A veiled, temple or other custom mod: keep it as a custom line.
                *prefix = "{custom}".into();
            }
        } else if lfind(&full, "(.*)Enhancement.*", false) {
            *postfix = " (enchant)".into();
        }
        let flags_part = lmatch1(&full.replace("Foulborn", "Mutated"), "(.*)Modifier.*");
        if let Some(part) = flags_part {
            for c in gmatch_all(&part, "%a+") {
                let flag = c[0].to_lowercase();
                if LINE_FLAGS.contains(&flag.as_str()) {
                    prefix.push_str(&format!("{{{flag}}}"));
                }
            }
        }
        if lfind(&full, "^Allocated Crucible Passive Skill", false) {
            prefix.push_str("{crucible}");
        }
        if let Some(tags) = tags.filter(|t| !t.is_empty()) {
            let tags = gsub_str(&tags.to_lowercase(), "%s+", "", None);
            prefix.push_str(&format!("{{tags:{tags}}}"));
        }
    }

    /// The affixes an advanced copy header names (PoB's `pendingAffixList`). Affixes the item
    /// can't roll naturally (e.g. conqueror mods) are used only if nothing else matches.
    fn find_affixes_named(&self, name: &str) -> Vec<PendingAffix> {
        let ignore_type = self.rare_like.is_some_and(|r| r.ignore_mod_type);
        let (mut found, mut backup) = (Vec::new(), Vec::new());
        let Some(map) = self.affix_map() else { return found };
        let mut ids: Vec<(&String, &AffixInfo)> =
            map.iter().filter(|(_, a)| a.affix == name).collect();
        // PoB walks the table with `pairs`; sorting by id keeps the result stable.
        ids.sort_by(|a, b| a.0.cmp(b.0));
        for (id, a) in ids {
            let ty = a.affix_type.as_deref();
            let target = if self.can_have_mod(a) { &mut found } else { &mut backup };
            if ty == Some("Prefix") || ignore_type {
                target.push(PendingAffix { mod_id: id.clone(), prefix: true });
            } else if ty == Some("Suffix") {
                target.push(PendingAffix { mod_id: id.clone(), prefix: false });
            }
        }
        if found.is_empty() { backup } else { found }
    }

    /// One spec line (`Name: value`). Returns the line index to continue from (a few specs
    /// skip the next line).
    #[allow(clippy::too_many_arguments)]
    fn read_spec(
        &mut self,
        name: &str,
        val: &str,
        l: usize,
        implicit_lines: &mut f64,
        stage: &mut Stage,
        found_explicit: &mut bool,
        imported_level_req: &mut Option<f64>,
        defer_radius: &mut bool,
    ) -> usize {
        let it = &mut self.item;
        let num = || spec_to_number(val);
        match name {
            "Unique ID" => it.unique_id = Some(val.to_string()),
            "Item Level" => it.item_level = num(),
            "Memory Strands" => it.memory_strands = num(),
            "Requires Class" => it.class_restriction = Some(val.to_string()),
            _ if lfind(name, "Quality %([%a%s]+ Modifiers%)", false) => {
                it.catalyst_quality = lmatch1(val, "(%d+)%%").and_then(|q| spec_to_number(&q));
                let descriptor = lmatch1(name, "Quality %(([%a%s]+) Modifiers%)");
                for (i, d) in CATALYST_DESCRIPTORS.iter().enumerate() {
                    if descriptor.as_deref() == Some(*d) {
                        it.catalyst = Some(i + 1);
                    }
                }
            }
            "Quality" => it.quality = num(),
            "Sockets" => {
                let mut group = 0;
                for c in val.chars() {
                    if "RGBWA".contains(c) {
                        it.sockets.push(Socket { color: c.to_string(), group });
                    } else if c == ' ' {
                        group += 1;
                    }
                }
            }
            "Radius" if it.item_type.as_deref() == Some("Jewel") => {
                let label = lmatch1(val, "^[%a ]+");
                it.jewel_radius_label = label.clone();
                if label.as_deref() == Some("Variable") {
                    // Read from the jewel's mods later (PoB's BuildModList).
                    *defer_radius = true;
                } else if let Some(i) =
                    RADIUS_LABELS.iter().position(|x| Some(*x) == label.as_deref())
                {
                    it.jewel_radius_index = Some(i + 1);
                }
            }
            "Limited to" if it.item_type.as_deref() == Some("Jewel") => it.limit = num(),
            "Version" => {
                it.version_list.get_or_insert_with(Vec::new).push(val.to_string());
                it.uses_variant_groups = true;
            }
            "Variant" => {
                // Old saves write `{tag}Name`; keep just the name.
                let entry = match lmatch(val, "{([%w_]+)}(.+)") {
                    Some(c) => c[1].clone(),
                    None => val.to_string(),
                };
                it.variant_list.get_or_insert_with(Vec::new).push(entry);
            }
            "Talisman Tier" => it.talisman_tier = num(),
            "Armour" | "Evasion Rating" | "Evasion" | "Energy Shield" | "Ward" => {
                // Defence values from a game copy. PoB also fixes Two-Toned Boots' base here.
                let key = match name {
                    "Evasion Rating" => "Evasion",
                    "Energy Shield" => "EnergyShield",
                    other => other,
                };
                let data = it.armour_data.get_or_insert_with(Default::default);
                if let Some(n) = num() {
                    data.insert(key.to_string(), n);
                }
                if name == "Evasion Rating"
                    && it.base_name.as_deref() == Some("Two-Toned Boots (Armour/Energy Shield)")
                {
                    let b = "Two-Toned Boots (Armour/Evasion)";
                    it.base_name = Some(b.into());
                    self.base = self.data.bases.get(b);
                } else if name == "Energy Shield"
                    && it.base_name.as_deref() == Some("Two-Toned Boots (Armour/Evasion)")
                {
                    let b = "Two-Toned Boots (Evasion/Energy Shield)";
                    it.base_name = Some(b.into());
                    self.base = self.data.bases.get(b);
                }
            }
            _ if lfind(name, "BasePercentile", false) => {
                let data = it.armour_data.get_or_insert_with(Default::default);
                data.insert(name.to_string(), num().unwrap_or(0.0));
            }
            "Requires Level" | "LevelReq" => it.requirements.level = num(),
            // Requirements copied from the game can't always be trusted.
            "Level" => *imported_level_req = num(),
            "Has Alt Variant" => it.has_alt_variant = Some(true),
            "Has Alt Variant Two" => it.has_alt_variant2 = Some(true),
            "Has Alt Variant Three" => it.has_alt_variant3 = Some(true),
            "Has Alt Variant Four" => it.has_alt_variant4 = Some(true),
            "Has Alt Variant Five" => it.has_alt_variant5 = Some(true),
            "Selected Version" => {
                it.selected_version = num();
                it.uses_variant_groups = true;
            }
            "Selected Variant Group" => {
                if let Some(c) = lmatch(val, "^(%d+)%s*=%s*(%d+)$") {
                    let (g, v) = (tonumber(&c[0]), tonumber(&c[1]));
                    if let (Some(g), Some(v)) = (g, v) {
                        it.variant_group_selections.insert(g as usize, v as usize);
                        it.uses_variant_groups = true;
                    }
                }
            }
            "Selected Variant" => it.variant = num(),
            "Selected Alt Variant" => it.variant_alt = num(),
            "Selected Alt Variant Two" => it.variant_alt2 = num(),
            "Selected Alt Variant Three" => it.variant_alt3 = num(),
            "Selected Alt Variant Four" => it.variant_alt4 = num(),
            "Selected Alt Variant Five" => it.variant_alt5 = num(),
            "Allow Duplicate Variants" => it.allow_duplicate_variants = val == "true",
            // An old Watcher's Eye format: skip this line and the next.
            "Has Variants" | "Selected Variants" => return l + 1,
            "League" => it.league = Some(val.to_string()),
            "Crafted" => it.crafted = Some(true),
            "Scourge" => it.scourge = Some(true),
            "Crucible" => it.crucible = Some(true),
            "Implicit" => it.implicit = Some(true),
            "Prefix" | "Suffix" => {
                let fractured = lfind(val, "^{fractured}", false);
                let v = gsub_str(val, "^{fractured}", "", None);
                let (range_text, affix) = match lmatch(&v, "{range:([^}]+)}(.+)") {
                    Some(c) => (Some(c[0].clone()), Some(c[1].clone())),
                    None => (None, None),
                };
                let mut range = match range_text {
                    Some(r) if r.contains(',') => Some(RollRange::Each(
                        r.split(',').filter(|x| !x.is_empty()).filter_map(tonumber).collect(),
                    )),
                    Some(r) => tonumber(&r).map(RollRange::One),
                    None => None,
                };
                let mod_id = affix.unwrap_or(v);
                if range.is_none() && mod_id != "None" {
                    range = Some(RollRange::One(DEFAULT_AFFIX_QUALITY));
                }
                let list = if name == "Prefix" { &mut it.prefixes } else { &mut it.suffixes };
                list.list.push(Affix { mod_id, range, fractured });
            }
            "Implicits" => {
                *implicit_lines = num().unwrap_or(0.0);
                *stage = Stage::Explicit;
            }
            "Unreleased" => it.unreleased = Some(val == "true"),
            "Upgrade" => it.upgrade_paths.get_or_insert_with(Vec::new).push(val.to_string()),
            "Source" => it.source = Some(val.to_string()),
            "Cluster Jewel Skill" => {
                let cj = it.base_name.as_deref().and_then(|b| self.data.cluster_jewels.get(b));
                if cj.is_some_and(|c| c.skills.contains(val)) {
                    it.cluster_jewel_skill = Some(val.to_string());
                }
            }
            "Cluster Jewel Node Count" => {
                if let Some(c) =
                    it.base_name.as_deref().and_then(|b| self.data.cluster_jewels.get(b))
                {
                    let n = num().unwrap_or(c.max_nodes);
                    it.cluster_jewel_node_count = Some(n.max(c.min_nodes).min(c.max_nodes));
                }
            }
            "Catalyst" => {
                if let Some(i) = CATALYSTS.iter().position(|c| *c == val) {
                    it.catalyst = Some(i + 1);
                }
            }
            "CatalystQuality" => it.catalyst_quality = num(),
            "Intangibility" => it.intangibility = num(),
            "Note" => it.note = Some(val.to_string()),
            "Str" | "Strength" => it.requirements.str = num().unwrap_or(0.0),
            "Dex" | "Dexterity" => it.requirements.dex = num().unwrap_or(0.0),
            "Int" | "Intelligence" => it.requirements.int = num().unwrap_or(0.0),
            "Critical Strike Range"
            | "Attacks per Second"
            | "Weapon Range"
            | "Critical Strike Chance"
            | "Physical Damage"
            | "Elemental Damage"
            | "Chaos Damage"
            | "Chance to Block"
            | "Block chance" => it.hidden_specs = Some(true),
            // Anything else is an explicit with a colon in it ("Fortress Covenant", ...),
            // unless it's part of a custom name.
            _ => {
                if !(lfind(&it.name, name, false) && lfind(&it.name, val, false)) {
                    *found_explicit = true;
                    *stage = Stage::Explicit;
                }
            }
        }
        l
    }
}

impl Parser<'_> {
    /// A line that isn't a spec: a base line or a mod line (PoB's `if not specName or
    /// foundExplicit or foundImplicit` block). May consume the next line when two lines only
    /// parse together.
    #[allow(clippy::too_many_arguments)]
    fn mod_line(
        &mut self,
        line: &str,
        l: &mut usize,
        game_mode: bool,
        implicit_lines: f64,
        stage: &mut Stage,
        found_explicit: &mut bool,
        found_implicit: &mut bool,
        flask_buff_lines: &mut Option<BTreeSet<String>>,
    ) -> bool {
        let mut ml = ModLine::default();
        // Line tags like `{variant:1,2}`, `{tags:life}`, `{range:0.5}`, `{crafted}`.
        let mut uses_groups = false;
        let mut advanced = false;
        let mut line = gsub_fn(line, "{(%a*):?([^}]*)}", None, |c: &[Capture<'_>]| {
            let (k, val) = (cap(&c[0]), cap(&c[1]));
            let ids = |v: &str| -> BTreeSet<usize> {
                gmatch_all(v, "%d+")
                    .iter()
                    .filter_map(|c| tonumber(&c[0]))
                    .map(|n| n as usize)
                    .collect()
            };
            match k.as_str() {
                "variant" => ml.variant_list = Some(ids(&val)),
                "version" => {
                    ml.version_list = Some(ids(&val));
                    uses_groups = true;
                }
                "group" => {
                    ml.variant_group_list =
                        Some(ids(&val).into_iter().filter(|g| *g > 0).collect());
                    uses_groups = true;
                }
                "tags" => {
                    for t in gmatch_all(&val, "[%a_]+") {
                        ml.mod_tags.push(t[0].clone());
                    }
                }
                "modGroup" => ml.mod_group = Some(val),
                "range" => {
                    advanced = true;
                    ml.range = tonumber(&val).map(RollRange::One);
                }
                "corruptedRange" => ml.corrupted_range = tonumber(&val),
                _ if LINE_FLAGS.contains(&k.as_str()) => ml.set(&k),
                _ => {}
            }
            Some(String::new())
        });
        if uses_groups {
            self.item.uses_variant_groups = true;
        }
        if advanced {
            self.item.advanced_copy = true;
        }
        if let (Some(groups), Some(variants)) = (&ml.variant_group_list, &ml.variant_list) {
            for &g in groups {
                let group = self.item.variant_groups.entry(g).or_default();
                for &v in variants {
                    if self.item.variant_list.as_ref().is_some_and(|l| v >= 1 && v <= l.len()) {
                        let versions = group.entry(v).or_default();
                        match &ml.version_list {
                            Some(vl) => {
                                let n = self.item.version_list.as_ref().map_or(0, Vec::len);
                                versions.extend(vl.iter().filter(|x| **x >= 1 && **x <= n));
                            }
                            None => {
                                versions.insert(0);
                            }
                        }
                    }
                }
            }
        }
        // Flags written as ` (implicit)`; any lower-case word in parentheses is removed.
        line = gsub_fn(&line, " %((%l+)%)", None, |c| {
            let k = cap(&c[0]);
            if LINE_FLAGS.contains(&k.as_str()) {
                ml.set(&k);
            }
            Some(String::new())
        });
        if ml.has("enchant") {
            ml.set("crafted");
            ml.set("implicit");
        }
        if ml.has("vestigial") {
            self.item.vestigial = true;
        }
        if lfind(&line, "%((%-?%d+%.?%d*)%-(%-?%d+%.?%d*)%)", false) {
            self.item.advanced_copy = true;
        }

        if let Some(base_name) = self.base_name_for(&line) {
            self.base_line(&base_name, &ml, flask_buff_lines);
            return true;
        }

        if ml.has("implicit") {
            *found_implicit = true;
            *stage = Stage::Implicit;
        }
        let mut catalyst_scalar = 1.0;
        if lfind(&line, " %- Unscalable Value$", false) {
            line = gsub_str(&line, " %- Unscalable Value$", "", None);
            ml.set("unscalable");
        } else {
            catalyst_scalar = self.catalyst_scalar(&ml);
        }
        // Advanced copy writes fixed values as `current(base)`.
        line = gsub_str(&line, "(%-?%d+%.?%d*)%((%-?%d+%.?%d*)%)", "%1", None);
        if !self.pending_affixes.is_empty() {
            line = self.take_pending_affix(&line, &mut ml);
        } else {
            line = read_rolls(&line, &mut ml);
        }
        let scal = &self.data.scalability;
        let ranged = |text: &str| {
            apply_range(text, &Range::All(1.0), Some(catalyst_scalar), ml.corrupted_range, scal)
                .unwrap_or_else(|_| text.to_string())
        };
        let mut ranged_line = ranged(&line);
        let (mut mods, mut extra) = parse_mod(&ranged_line);
        // A line the parser can't read fully may continue on the next line (only lines of the
        // same mod group).
        let next = self.lines.get(*l + 1).cloned();
        let next_group = next.as_deref().and_then(|n| lmatch1(n, "{modGroup:([^}]+)}"));
        if (mods.is_none() || extra.is_some())
            && let Some(next) = next.as_deref()
            && ml.mod_group == next_group
        {
            let next_line = gsub_str(&gsub_str(next, "%b{}", "", None), " ?%(%l+%)", "", None);
            ranged_line = ranged(&format!("{line} {next_line}"));
            (mods, extra) = parse_mod(&ranged_line);
            if mods.is_some() && extra.is_none() {
                line = format!("{line}\n{next_line}");
                *l += 1;
            }
            // Otherwise PoB parses the joined line again and keeps that result.
        }
        let line_lower = if ml.has("disabled") { String::new() } else { line.to_lowercase() };
        self.special_line(&line_lower);
        self.mod_magnitude(&ml, &line, &ranged_line, catalyst_scalar);

        let it = &self.item;
        let enchant_and_implicit =
            (it.enchant_mod_lines.len() + it.implicit_mod_lines.len()) as f64;
        let with_scourge = enchant_and_implicit + it.scourge_mod_lines.len() as f64;
        enum Target {
            Enchant,
            Scourge,
            ClassReq,
            Implicit,
            Crucible,
            Explicit,
        }
        let target =
            if ml.has("enchant") || (ml.has("crafted") && enchant_and_implicit < implicit_lines) {
                Target::Enchant
            } else if ml.has("scourge") {
                Target::Scourge
            } else if lfind(&line, "Requires Class", false) {
                Target::ClassReq
            } else if ml.has("implicit") || (!ml.has("crafted") && with_scourge < implicit_lines) {
                Target::Implicit
            } else if ml.has("crucible") {
                Target::Crucible
            } else {
                Target::Explicit
            };
        ml.line = line.clone();
        let mut keep = false;
        if let Some(list) = mods {
            ml.mods = list;
            ml.parsed = true;
            ml.extra = extra;
            ml.value_scalar = Some(catalyst_scalar);
            if ml.range.is_none() {
                ml.range = Some(RollRange::One(DEFAULT_AFFIX_QUALITY));
            }
            keep = true;
            if game_mode {
                match *stage {
                    Stage::FindImplicit => *stage = Stage::Implicit,
                    Stage::FindExplicit => {
                        *found_explicit = true;
                        *stage = Stage::Explicit;
                    }
                    Stage::Explicit => *found_explicit = true,
                    _ => {}
                }
            } else {
                *found_explicit = true;
            }
        } else if game_mode {
            let base_word = self.base.is_some_and(|b| {
                line == b.item_type
                    || b.sub_type.as_deref().is_some_and(|s| line == format!("{s} {}", b.item_type))
            });
            let unknown_line = *stage == Stage::FindImplicit
                && !self.data.bases.contains_key(&line)
                && self.item.name != line
                && !lfind(&line, "Two%-Toned", false)
                && !base_word;
            if matches!(*stage, Stage::Implicit | Stage::Explicit) || unknown_line {
                ml.parsed = true;
                ml.extra = Some(line.clone());
                ml.range = Some(RollRange::One(DEFAULT_AFFIX_QUALITY));
                keep = true;
            } else if *stage == Stage::FindExplicit {
                *stage = Stage::Done;
            }
        } else if *found_explicit || *stage == Stage::Explicit {
            ml.parsed = true;
            ml.extra = Some(line.clone());
            keep = true;
        }
        if keep {
            let it = &mut self.item;
            let list = match target {
                Target::Enchant => &mut it.enchant_mod_lines,
                Target::Scourge => &mut it.scourge_mod_lines,
                Target::ClassReq => &mut it.class_requirement_mod_lines,
                Target::Implicit => &mut it.implicit_mod_lines,
                Target::Crucible => &mut it.crucible_mod_lines,
                Target::Explicit => &mut it.explicit_mod_lines,
            };
            list.push(ml);
        }
        false
    }

    /// The base this line names, if it's a base line. For normal and magic items without a base
    /// yet, the base is found inside the name (magic names add affixes around it).
    fn base_name_for(&mut self, line: &str) -> Option<String> {
        let mut base_name = None;
        let it = &mut self.item;
        if self.base.is_none() && (it.rarity == "NORMAL" || it.rarity == "MAGIC") {
            // Energy Blades take their base from the item class.
            if lfind(&it.name, "Energy Blade", false)
                && let Some(class) = &self.item_class
            {
                it.name = if lfind(class, "One Hand", false) {
                    "Energy Blade One Handed".into()
                } else {
                    "Energy Blade Two Handed".into()
                };
            }
            if self.data.bases.contains_key(&it.name) {
                base_name = Some(it.name.clone());
            } else {
                // The longest base name inside the name. PoB keeps the first longest one Lua's
                // `pairs` gives; here the first in name order, so ties are stable.
                let mut best: Option<(&String, usize, usize)> = None;
                for b in self.data.bases.keys() {
                    if let Some((s, e)) = lfind_pos(&it.name, b, true)
                        && best.is_none_or(|(_, bs, be)| e - s > be - bs)
                    {
                        best = Some((b, s, e));
                    }
                }
                if let Some((b, s, e)) = best {
                    it.name_prefix = it.name[..s - 1].to_string();
                    it.name_suffix = it.name[e..].to_string();
                    base_name = Some(b.clone());
                }
            }
            if base_name.is_none()
                && let Some((s, e)) = lfind_pos(&it.name, "Two-Toned Boots", true)
            {
                base_name = Some("Two-Toned Boots".into());
                it.name_prefix = it.name[..s - 1].to_string();
                it.name_suffix = it.name[e..].to_string();
            }
            it.name = gsub_str(&it.name, " %(.+%)", "", None);
        }
        let mut name = base_name.unwrap_or_else(|| {
            let s = gsub_str(line, "^Superior ", "", None);
            let s = gsub_str(&s, "^Synthesised ", "", None);
            gsub_str(&s, "^Vestigial ", "", None)
        });
        if name == "Two-Toned Boots" {
            name = "Two-Toned Boots (Armour/Energy Shield)".into();
        }
        self.data.bases.contains_key(&name).then_some(name)
    }

    /// A base line: records it, and makes it the item's base when its variant applies.
    fn base_line(
        &mut self,
        base_name: &str,
        ml: &ModLine,
        flask_buff_lines: &mut Option<BTreeSet<String>>,
    ) {
        let data = self.data;
        let base = &data.bases[base_name];
        let entry = BaseLine {
            variant_list: ml.variant_list.clone(),
            version_list: ml.version_list.clone(),
            variant_group_list: ml.variant_group_list.clone(),
        };
        match self.item.base_lines.iter_mut().find(|(n, _)| n == base_name) {
            Some((_, old)) => *old = entry,
            None => self.item.base_lines.push((base_name.to_string(), entry)),
        }
        if self.item.uses_variant_groups && self.item.selected_version.is_none() {
            if let Some(n) = self.item.version_list.as_ref().map(Vec::len) {
                self.item.selected_version = Some(n as f64);
            }
        }
        let matches = if self.item.uses_variant_groups {
            self.check_line(ml)
        } else {
            self.item.variant.is_none()
                || ml.variant_list.is_none()
                || ml
                    .variant_list
                    .as_ref()
                    .is_some_and(|vs| self.item.variant.is_some_and(|v| vs.contains(&(v as usize))))
        };
        if !matches {
            return;
        }
        let it = &mut self.item;
        it.base_name = Some(base_name.to_string());
        if !(it.rarity == "NORMAL" || it.rarity == "MAGIC") {
            it.title = Some(it.name.clone());
        }
        self.base = Some(base);
        it.item_type = Some(base.item_type.clone());
        self.affixes = Some(AffixSource::Table(affix_table(base).to_string()));
        if let Some(title) = it.title.clone() {
            self.rare_like = data.rare_like_uniques.get(&title.to_lowercase());
            if let Some(r) = self.rare_like {
                self.affixes = Some(match &r.affix_table {
                    Some(t) => AffixSource::Table(t.clone()),
                    None => AffixSource::RareLike,
                });
            }
        }
        // Flasks and viscera (the Wickerman's body parts) can't be corrupted.
        it.corruptible = Some(base.item_type != "Flask" && base.item_type != "Viscera");
        it.is_cluster_jewel = data.cluster_jewels.contains_key(base_name);
        it.can_be_influenced = Some(!base.influence_tags.is_empty());
        let req = &base.req;
        it.requirements.str = req.str.map_or(0.0, f64::from);
        it.requirements.dex = req.dex.map_or(0.0, f64::from);
        it.requirements.int = req.int.map_or(0.0, f64::from);
        let (s, d, i) = (it.requirements.str, it.requirements.dex, it.requirements.int);
        let max = s.max(d).max(i);
        it.default_socket_color = Some(
            if max == d {
                "G"
            } else if max == i {
                "B"
            } else {
                "R"
            }
            .to_string(),
        );
        if let Some(buff) =
            base.flask.as_ref().map(|f| &f.buff).filter(|_| flask_buff_lines.is_none())
        {
            let mut set = BTreeSet::new();
            for line in buff {
                set.insert(line.clone());
                let (mods, extra) = parse_mod(line);
                it.buff_mod_lines.push(ModLine {
                    line: line.clone(),
                    extra,
                    mods: mods.unwrap_or_default(),
                    parsed: true,
                    ..ModLine::default()
                });
            }
            *flask_buff_lines = Some(set);
        }
    }

    /// The single affix an advanced copy line belongs to: records it as a prefix or suffix with
    /// its roll, and returns the line with the `value(min-max)` rolls replaced by the values.
    fn take_pending_affix(&mut self, line: &str, ml: &mut ModLine) -> String {
        let mut line = line.to_string();
        if self.pending_affixes.len() > 1 {
            // Several affixes share the name (conqueror and essence mods): pick the one whose
            // text matches this line.
            let range_line = gsub_str(&line, "%-?%d+%.?%d*%(", "(", None);
            let stripped = gsub_str(&range_line, "%-?%d+%.?%d*", "#", None);
            let mut exact = None;
            let mut fallback = None;
            for p in &self.pending_affixes {
                let lines = self.affix_lines(&p.mod_id);
                for mline in &lines {
                    if line == *mline || range_line == *mline {
                        exact = Some(p.clone());
                        break;
                    }
                    if fallback.is_none() && stripped == gsub_str(mline, "%-?%d+%.?%d*", "#", None)
                    {
                        fallback = Some(p.clone());
                    }
                }
                if exact.is_some() {
                    break;
                }
            }
            let chosen = exact.or(fallback).unwrap_or_else(|| self.pending_affixes[0].clone());
            self.pending_affixes = vec![chosen];
        }
        let pending = self.pending_affixes[0].clone();
        ml.order = self.affix_stat_order(&pending.mod_id);
        let mut best_delta = -1.0;
        let mut best_range = -1.0;
        let mut rolls = Vec::new();
        let pat = "(%-?%d+%.?%d*)%((%-?%d+%.?%d*%-%-?%d+%.?%d*)%)";
        let found: Vec<(String, String)> =
            gmatch_all(&line, pat).into_iter().map(|c| (c[0].clone(), c[1].clone())).collect();
        for (value, range) in found {
            let Some(mm) = lmatch(&range, "(%-?%d+%.?%d*)%-(%-?%d+%.?%d*)") else { continue };
            let (mut min, mut max) =
                (tonumber(&mm[0]).unwrap_or(0.0), tonumber(&mm[1]).unwrap_or(0.0));
            if min > max {
                std::mem::swap(&mut min, &mut max);
            }
            let v = tonumber(&value).unwrap_or(0.0);
            let delta = max - min;
            rolls.push(if delta > 0.0 { round_dec((v - min) / delta, 6) } else { 0.5 });
            let escaped = gsub_str(&range, "%-", "%%-", None);
            line = gsub_str(&line, &format!("{value}%({escaped}%)"), &value, None);
            if delta > best_delta {
                best_range = round_dec((v - min) / delta, 3);
                best_delta = delta;
            }
        }
        let range = if rolls.len() > 1 {
            RollRange::Each(rolls)
        } else if best_delta > 0.0 {
            RollRange::One(best_range)
        } else {
            RollRange::One(0.5)
        };
        let affix =
            Affix { mod_id: pending.mod_id, range: Some(range), fractured: ml.has("fractured") };
        if pending.prefix {
            self.item.prefixes.list.push(affix);
        } else {
            self.item.suffixes.list.push(affix);
        }
        self.pending_affixes.clear();
        line
    }

    fn affix_lines(&self, id: &str) -> Vec<String> {
        self.affix_map().and_then(|m| m.get(id)).map(|a| a.lines.clone()).unwrap_or_default()
    }

    fn affix_stat_order(&self, id: &str) -> Option<f64> {
        self.affix_map().and_then(|m| m.get(id)).and_then(|a| a.stat_order.first().copied())
    }

    /// Lines that mark item properties rather than (only) mods.
    fn special_line(&mut self, lower: &str) {
        let it = &mut self.item;
        let count = |pat: &str| lmatch1(lower, pat).and_then(|n| tonumber(&n)).unwrap_or(0.0);
        if lower == "implicit modifiers cannot be changed" {
            it.implicits_cannot_be_changed = Some(true);
        } else if lfind(lower, " prefix modifiers? allowed", false) {
            let n = count("%+(%d+) prefix modifiers? allowed")
                - count("%-(%d+) prefix modifiers? allowed");
            it.prefixes.limit = Some(it.prefixes.limit.unwrap_or(0.0) + n);
        } else if lfind(lower, " suffix modifiers? allowed", false) {
            let n = count("%+(%d+) suffix modifiers? allowed")
                - count("%-(%d+) suffix modifiers? allowed");
            it.suffixes.limit = Some(it.suffixes.limit.unwrap_or(0.0) + n);
        } else if lfind(lower, "can be anointed", true) {
            it.can_be_anointed = Some(true);
        } else if lower == "can have a second enchantment modifier"
            || lower == "can have 1 additional enchantment modifiers"
        {
            it.can_have_two_enchants = Some(true);
        } else if lower == "can have 2 additional enchantment modifiers" {
            it.can_have_two_enchants = Some(true);
            it.can_have_three_enchants = Some(true);
        } else if lower == "can have 3 additional enchantment modifiers" {
            it.can_have_two_enchants = Some(true);
            it.can_have_three_enchants = Some(true);
            it.can_have_four_enchants = Some(true);
        } else if lower == "has elder, shaper and all conqueror influences" {
            it.has_elder_shaper_and_all_conqueror_influences = Some(true);
            for (key, _) in &INFLUENCES[..6] {
                self.set_influence(key);
            }
        } else if lfind(lower, "if the eater of worlds is dominant", false) {
            it.can_have_eldritch_influence = Some(true);
        } else if lower == "has a crucible passive skill tree with only support passive skills" {
            it.can_have_only_support_skills_crucible_tree = Some(true);
        } else if lower == "has a crucible passive skill tree" {
            it.can_have_shield_crucible_tree = Some(true);
        } else if lower == "has a two handed sword crucible passive skill tree" {
            it.can_have_two_handed_sword_crucible_tree = Some(true);
        } else if lower == "cannot roll caster modifiers" {
            it.restrict_tag = Some(true);
            it.no_caster = Some(true);
        } else if lower == "cannot roll attack modifiers" {
            it.restrict_tag = Some(true);
            it.no_attack = Some(true);
        } else if let Some(field) = match lower {
            "cannot roll modifiers of non-cold damage types" => Some(&mut it.only_cold_damage),
            "cannot roll modifiers of non-fire damage types" => Some(&mut it.only_fire_damage),
            "cannot roll modifiers of non-lightning damage types" => {
                Some(&mut it.only_lightning_damage)
            }
            "cannot roll modifiers of non-chaos damage types" => Some(&mut it.only_chaos_damage),
            "cannot roll modifiers of non-physical damage types" => {
                Some(&mut it.only_physical_damage)
            }
            _ => None,
        } {
            *field = Some(true);
            it.restrict_damage_type = Some(true);
        }
    }

    /// "N% increased <tags> modifier magnitudes" and similar lines (PoB's mod magnitude
    /// patterns): records the effect, applied to matching lines after the loop.
    fn mod_magnitude(&mut self, ml: &ModLine, line: &str, ranged_line: &str, catalyst: f64) {
        const PATTERNS: &[&str] = &[
            "(%d+)%% ([ir][ne][cd][ru][ec][ae][sd]e?d?) ?([%a%s]*) modifier magnitudes",
            "(%d+)%% ([ir][ne][cd][ru][ec][ae][sd]e?d?) effect of ([sp][ur][fe]fix)es",
            "([%a%s]*) modifier magnitudes are doubled",
        ];
        if ml.has("disabled") {
            return;
        }
        for pat in PATTERNS {
            if !lfind(&ranged_line.to_lowercase(), pat, false) {
                continue;
            }
            let range = ml.range.clone().unwrap_or(RollRange::One(DEFAULT_AFFIX_QUALITY));
            let rl = apply_range(
                line,
                &range.to_range(),
                Some(catalyst),
                ml.corrupted_range,
                &self.data.scalability,
            )
            .unwrap_or_else(|_| line.to_string());
            let Some(caps) = lmatch(&rl.to_lowercase(), pat) else { continue };
            let (amount, inc_dec, tags, multiplier) = if caps.len() == 1 {
                // "... are doubled": the only capture is the tags.
                ("100".to_string(), "increased".to_string(), caps[0].clone(), Some(2.0))
            } else {
                (caps[0].clone(), caps[1].clone(), caps[2].clone(), None)
            };
            if inc_dec != "increased" && inc_dec != "reduced" {
                continue;
            }
            let amount = tonumber(&amount).unwrap_or(0.0);
            let quality = if inc_dec == "increased" { amount } else { -amount };
            if tags == "explicit physical and chaos damage" {
                self.item.mod_magnitude_mods.push(ModMagnitude {
                    tags: vec!["damage".into()],
                    any_tags: Some(vec!["physical".into(), "chaos".into()]),
                    quality,
                    multiplier: None,
                    mod_type: Some("explicit".into()),
                });
            } else {
                let mut mod_tags = Vec::new();
                let mut mod_type = None;
                for word in format!("{tags} ").split_whitespace() {
                    let word = word.to_lowercase();
                    let word = match word.as_str() {
                        "defence" => "defences".to_string(),
                        "enchantment" => "enchant".to_string(),
                        _ => word,
                    };
                    if matches!(word.as_str(), "implicit" | "explicit" | "enchant") {
                        mod_type = Some(word);
                    } else {
                        mod_tags.push(word);
                    }
                }
                self.item.mod_magnitude_mods.push(ModMagnitude {
                    tags: mod_tags,
                    any_tags: None,
                    quality,
                    multiplier,
                    mod_type,
                });
            }
            break;
        }
    }
}

impl ParsedItem {
    /// PoB's `NormaliseQuality`, which it also runs on an item made from pasted text or added
    /// to the build: weapons, armour, flasks and tinctures without a quality get 0, and those
    /// under 20 that could still be crafted get 20. Call it before `build_mod_list`.
    pub fn normalise_quality(&mut self, data: &ItemData) {
        if let Some(base) = self.base_name.as_deref().and_then(|b| data.bases.get(b)) {
            normalise_quality(self, base);
        }
    }
}

/// The `data.itemMods` table with the affixes this base can roll (PoB's `self.affixes`).
pub(crate) fn affix_table(base: &pob_data::raw::RawItemBase) -> &'static str {
    match (base.item_type.as_str(), base.sub_type.as_deref()) {
        ("Jewel", Some("Abyss")) => "JewelAbyss",
        ("Jewel", Some("Cluster")) => "JewelCluster",
        ("Jewel", Some("Charm")) => "JewelCharm",
        ("Jewel", _) => "Jewel",
        ("Flask", _) => "Flask",
        ("Tincture", _) => "Tincture",
        ("Graft", _) => "Graft",
        _ => "Item",
    }
}

/// PoB's `sortCraftedModLines`: fractured lines first, crafted and custom ones last, the rest
/// in stat order. The sort is stable: lines that tie keep their order.
pub(crate) fn sort_crafted_lines(lines: &mut [ModLine]) {
    let group = |m: &ModLine| {
        if m.has("crafted") || m.has("custom") {
            3
        } else if m.has("fractured") {
            1
        } else {
            2
        }
    };
    lines.sort_by(|a, b| {
        let (ga, gb) = (group(a), group(b));
        if ga != gb {
            return ga.cmp(&gb);
        }
        if ga < 3 && a.order != b.order {
            let (oa, ob) = (a.order.unwrap_or(f64::INFINITY), b.order.unwrap_or(f64::INFINITY));
            return oa.total_cmp(&ob);
        }
        std::cmp::Ordering::Equal
    });
}

/// [`ParsedItem::normalise_quality`] for an item with this base.
fn normalise_quality(it: &mut ParsedItem, b: &pob_data::raw::RawItemBase) {
    if b.armour.is_none() && b.weapon.is_none() && b.flask.is_none() && b.tincture.is_none() {
        return;
    }
    match it.quality {
        None => it.quality = Some(0.0),
        Some(q)
            if it.unique_id.is_none()
                && it.corrupted != Some(true)
                && it.split != Some(true)
                && it.mirrored != Some(true)
                && q < 20.0 =>
        {
            it.quality = Some(20.0);
        }
        _ => {}
    }
}

/// PoB's `round(val, dec)`.
fn round_dec(v: f64, dec: i32) -> f64 {
    let p = 10f64.powi(dec);
    (v * p + 0.5).floor() / p
}

/// The rolls written as `value(min-max)` in a line that isn't a crafted affix: keeps the
/// range in the text (`(min-max)`) and records where the roll sits, or keeps just the values
/// when the numbers rolled independently or out of range.
fn read_rolls(line: &str, ml: &mut ModLine) -> String {
    // Advanced copy only gives the endpoints of enum ranges like "(Ice-Fire)": drop those.
    let line = gsub_fn(line, "(%s*)(%b())", None, |c| {
        let (space, range) = (cap(&c[0]), cap(&c[1]));
        if range.contains('-') && !lfind(&range, "%d", false) {
            return Some(String::new());
        }
        Some(format!("{space}{range}"))
    });
    let advanced_line = line.clone();
    let mut line = line;
    let mut best_delta = -1.0;
    let mut best_range = -1.0;
    let mut first: Option<f64> = None;
    let mut independent = false;
    let pat = "(%-?%d+%.?%d*)%((%-?%d+%.?%d*%-%-?%d+%.?%d*)%)";
    let found: Vec<(String, String)> =
        gmatch_all(&advanced_line, pat).into_iter().map(|c| (c[0].clone(), c[1].clone())).collect();
    for (value, range) in found {
        let Some(mm) = lmatch(&range, "(%-?%d+%.?%d*)%-(%-?%d+%.?%d*)") else { continue };
        let (mut min_s, mut max_s) = (mm[0].clone(), mm[1].clone());
        if tonumber(&min_s).unwrap_or(0.0) > tonumber(&max_s).unwrap_or(0.0) {
            std::mem::swap(&mut min_s, &mut max_s);
        }
        let (min, max) = (tonumber(&min_s).unwrap_or(0.0), tonumber(&max_s).unwrap_or(0.0));
        let v = tonumber(&value).unwrap_or(0.0);
        let delta = max - min;
        let roll = if delta > 0.0 { round_dec((v - min) / delta, 6) } else { 0.5 };
        if first.is_some_and(|f| f != roll) {
            independent = true;
        }
        first.get_or_insert(roll);
        if delta > best_delta {
            best_range = roll;
            best_delta = delta;
        }
        let escaped = gsub_str(&range, "%-", "%%-", None);
        let pattern = format!("{value}%({escaped}%)");
        let replacement = if !(0.0..=1.0).contains(&best_range) {
            value.clone()
        } else {
            let sign = if v < 0.0 { "+" } else { "" };
            format!("{sign}({min_s}-{max_s})")
        };
        // The replacement goes through Lua's `%` escaping rules, like PoB's gsub string.
        line = gsub_str(&line, &pattern, &replacement.replace('%', "%%"), None);
    }
    if independent {
        return gsub_str(
            &advanced_line,
            "(%-?%d+%.?%d*)%(%-?%d+%.?%d*%-%-?%d+%.?%d*%)",
            "%1",
            None,
        );
    }
    if (0.0..=1.0).contains(&best_range) {
        ml.range = Some(RollRange::One(best_range));
        ml.range_from_value = Some(true);
    }
    line
}

impl Parser<'_> {
    /// After the loop (PoB's code between the loop and the affix limits).
    fn after_walk(&mut self, has_modifier_headers: bool, imported_level_req: Option<f64>) {
        if has_modifier_headers && (self.item.rarity == "UNIQUE" || self.item.rarity == "RELIC") {
            self.order_unique_lines();
        }
        if let Some(base) = self.base {
            let it = &mut self.item;
            if !it.sockets.is_empty() {
                // In-game totals include socketed gems' requirements; use the base's instead.
                it.requirements.str = base.req.str.map_or(0.0, f64::from);
                it.requirements.dex = base.req.dex.map_or(0.0, f64::from);
                it.requirements.int = base.req.int.map_or(0.0, f64::from);
            }
            if it.requirements.level.is_none() {
                it.requirements.level = match imported_level_req {
                    Some(lvl) if it.sockets.is_empty() => Some(lvl),
                    _ => base.req.level.map(f64::from),
                };
            }
        }
        let kulemak =
            self.item.title.as_deref().map(str::to_lowercase).as_deref() == Some("cane of kulemak");
        if kulemak
            && (self.item.rarity == "UNIQUE" || self.item.rarity == "RELIC")
            && self.item.advanced_copy
        {
            for ml in &mut self.item.explicit_mod_lines {
                if !lfind(&ml.line, "magnitude", false) {
                    ml.set("unveiled");
                }
            }
        }
        if (self.item.advanced_copy || self.item.crafted == Some(true))
            && !self.item.mod_magnitude_mods.is_empty()
        {
            self.apply_mod_magnitudes();
        }
        if has_modifier_headers && self.item.explicit_mod_lines.len() > 1 {
            sort_crafted_lines(&mut self.item.explicit_mod_lines);
        }
    }

    /// Advanced copy uniques: each explicit line's stat order, from the unique mod table.
    fn order_unique_lines(&mut self) {
        let mut exact: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        let mut normalised: std::collections::HashMap<String, f64> =
            std::collections::HashMap::new();
        for a in self.data.item_mods.get("ItemExclusive").into_iter().flat_map(|m| m.values()) {
            for (i, line) in a.lines.iter().enumerate() {
                let Some(&order) = a.stat_order.get(i) else { continue };
                let e =
                    exact.entry(line.to_lowercase().replace('\n', " ")).or_insert(f64::INFINITY);
                *e = e.min(order);
                let n = normalised.entry(normalise_mod_line(line)).or_insert(f64::INFINITY);
                *n = n.min(order);
            }
        }
        for ml in &mut self.item.explicit_mod_lines {
            let e = ml.line.to_lowercase().replace('\n', " ");
            ml.order =
                exact.get(&e).or_else(|| normalised.get(&normalise_mod_line(&ml.line))).copied();
        }
    }

    /// Applies the recorded mod magnitude effects to the lines they match.
    fn apply_mod_magnitudes(&mut self) {
        let mags = self.item.mod_magnitude_mods.clone();
        for mag in &mags {
            let lists: Vec<&str> = match mag.mod_type.as_deref() {
                Some(t) => vec![t],
                None => vec!["implicit", "explicit", "enchant"],
            };
            for list in lists {
                let n = self.list_mut(list).map_or(0, |l| l.len());
                for i in 0..n {
                    let ml = self.list_mut(list).expect("exists")[i].clone();
                    if ml.variant_list.is_some() && self.line_variant_count(&ml) == 0 {
                        continue;
                    }
                    let mut grants_skill = ml.mods.iter().any(|m| m.name.as_str() == "ExtraSkill");
                    if ml.extra.is_some() && !grants_skill {
                        let lower = ml.line.to_lowercase();
                        grants_skill = lfind(&lower, "^grants level %d+ ", false)
                            || lfind(&lower, "^grants %D+$", false);
                    }
                    let mut lookup: BTreeSet<&str> =
                        ml.mod_tags.iter().map(String::as_str).collect();
                    for f in ["unveiled", "prefix", "suffix"] {
                        if ml.has(f) {
                            lookup.insert(f);
                        }
                    }
                    let mut matched = mag.tags.iter().all(|t| lookup.contains(t.as_str()));
                    if let Some(any) = &mag.any_tags
                        && !(lookup.contains(any[0].as_str()) || lookup.contains(any[1].as_str()))
                    {
                        matched = false;
                    }
                    let mut ml = ml;
                    if matched && !ml.has("unscalable") && !grants_skill {
                        let vs = ml.value_scalar.unwrap_or(1.0);
                        ml.value_scalar = Some(match mag.multiplier {
                            Some(m) => vs * m,
                            None => vs + mag.quality / 100.0,
                        });
                    }
                    if let Some(vs) = ml.value_scalar.filter(|v| *v != 1.0) {
                        let range = ml.range.clone().unwrap_or(RollRange::One(1.0));
                        let rl = apply_range(
                            &ml.line,
                            &range.to_range(),
                            Some(vs),
                            Some(1.0),
                            &self.data.scalability,
                        )
                        .unwrap_or_else(|_| ml.line.clone());
                        let (mods, extra) = parse_mod(&rl);
                        if let Some(mods) = mods {
                            ml.display_value_scalar = Some(1.0);
                            ml.mods = mods;
                            ml.extra = extra;
                        }
                    }
                    self.list_mut(list).expect("exists")[i] = ml;
                }
            }
        }
    }

    fn list_mut(&mut self, name: &str) -> Option<&mut Vec<ModLine>> {
        let it = &mut self.item;
        match name {
            "implicit" => Some(&mut it.implicit_mod_lines),
            "explicit" => Some(&mut it.explicit_mod_lines),
            "enchant" => Some(&mut it.enchant_mod_lines),
            "scourge" => Some(&mut it.scourge_mod_lines),
            "crucible" => Some(&mut it.crucible_mod_lines),
            _ => None,
        }
    }

    /// The end of `ParseRaw`: affix limits, default sockets, variants, Foulborn mods, the full
    /// name, quality and base enchants.
    fn finish(&mut self, high_quality: bool) {
        self.affix_limits();
        if let Some(limit) = self.base.and_then(|b| b.socket_limit)
            && self.item.sockets.is_empty()
        {
            let color = self.item.default_socket_color.clone().unwrap_or_default();
            for _ in 0..limit {
                self.item.sockets.push(Socket { color: color.clone(), group: 0 });
            }
        }
        self.item.abyssal_socket_count = 0;
        if self.item.uses_variant_groups {
            self.normalise_variant_selections();
        } else if let Some(n) = self.item.variant_list.as_ref().map(|l| l.len() as f64) {
            let it = &mut self.item;
            it.variant = Some(it.variant.unwrap_or(n).min(n));
            let alts = [
                (it.has_alt_variant, &mut it.variant_alt),
                (it.has_alt_variant2, &mut it.variant_alt2),
                (it.has_alt_variant3, &mut it.variant_alt3),
                (it.has_alt_variant4, &mut it.variant_alt4),
                (it.has_alt_variant5, &mut it.variant_alt5),
            ];
            for (on, v) in alts {
                if on == Some(true) {
                    *v = Some(v.unwrap_or(n).min(n));
                }
            }
        }
        self.foulborn_lines();
        let it = &mut self.item;
        it.foulborn = it.explicit_mod_lines.iter().any(|m| m.has("mutated"));
        if let Some(title) = it.title.clone() {
            let has_prefix = lfind(&title.to_lowercase(), "^foulborn ", false);
            if it.foulborn && !has_prefix {
                it.title = Some(format!("Foulborn {title}"));
            } else if !it.foulborn && has_prefix {
                it.title = Some(gsub_str(&title, "[Ff]oulborn ", "", None));
            }
        }
        if let (Some(base), Some(title)) = (&it.base_name, &it.title) {
            it.name = format!("{title}, {}", gsub_str(base, " %(.+%)", "", None));
        }
        if it.quality.is_none() {
            self.normalise_quality();
            if high_quality {
                self.normalise_quality();
            }
        }
        self.base_enchants();
        if self.base.and_then(|b| b.sub_type.as_deref()) == Some("Blightcore") {
            let it = &mut self.item;
            it.can_be_anointed = Some(true);
            it.can_have_two_enchants = Some(true);
            it.can_have_three_enchants = Some(true);
            it.can_have_four_enchants = Some(true);
        }
        self.item.is_unique = self.item.rarity == "UNIQUE" || self.item.rarity == "RELIC";
    }

    /// Affix limits for crafted items, and filling empty affix slots with `None`.
    fn affix_limits(&mut self) {
        self.item.affix_limit = 0.0;
        if self.item.crafted != Some(true) {
            return;
        }
        let rarity = self.item.rarity.clone();
        if self.affixes.is_none() {
            self.item.crafted = Some(false);
        } else if rarity == "MAGIC" {
            let it = &mut self.item;
            if it.prefixes.limit.is_some() || it.suffixes.limit.is_some() {
                let p = (it.prefixes.limit.unwrap_or(0.0) + 1.0).clamp(0.0, 2.0);
                let s = (it.suffixes.limit.unwrap_or(0.0) + 1.0).clamp(0.0, 2.0);
                it.prefixes.limit = Some(p);
                it.suffixes.limit = Some(s);
                it.affix_limit = p + s;
            } else {
                it.affix_limit = 2.0;
            }
        } else if rarity == "RARE" {
            let base = self.base;
            let it = &mut self.item;
            let ty = it.item_type.as_deref();
            let abyss_corrupted = base.and_then(|b| b.sub_type.as_deref()) == Some("Abyss")
                && it.corrupted == Some(true);
            let four = (ty == Some("Jewel") && !abyss_corrupted) || ty == Some("Graft");
            it.affix_limit = if four { 4.0 } else { 6.0 };
            if it.prefixes.limit.is_some() || it.suffixes.limit.is_some() {
                let half = it.affix_limit / 2.0;
                let p = (it.prefixes.limit.unwrap_or(0.0) + half).min(it.affix_limit).max(0.0);
                let s = (it.suffixes.limit.unwrap_or(0.0) + half).min(it.affix_limit).max(0.0);
                it.prefixes.limit = Some(p);
                it.suffixes.limit = Some(s);
                it.affix_limit = p + s;
            }
        } else if let Some(r) = self.rare_like {
            let it = &mut self.item;
            it.prefixes.limit = Some(r.prefix_limit);
            it.suffixes.limit = Some(r.suffix_limit);
            it.affix_limit = r.prefix_limit + r.suffix_limit;
        } else {
            self.item.crafted = Some(false);
        }
        if self.item.crafted != Some(true) {
            return;
        }
        for prefix in [true, false] {
            let list = if prefix { &self.item.prefixes } else { &self.item.suffixes };
            let count = list.limit.unwrap_or(self.item.affix_limit / 2.0);
            let mut entries = list.list.clone();
            let mut i = 0usize;
            while (i as f64) < count {
                if i >= entries.len() {
                    entries.push(Affix { mod_id: "None".into(), range: None, fractured: false });
                } else if entries[i].mod_id != "None" && !self.has_affix(&entries[i].mod_id) {
                    // An affix written by name instead of id.
                    let id = self.affix_by_name(&entries[i].mod_id);
                    entries[i].mod_id = match id {
                        Some(id) => id,
                        None => "None".into(),
                    };
                }
                i += 1;
            }
            let list = if prefix { &mut self.item.prefixes } else { &mut self.item.suffixes };
            list.list = entries;
        }
    }

    /// PoB's `NormaliseVariantSelections` for items with variant groups.
    fn normalise_variant_selections(&mut self) {
        let it = &mut self.item;
        it.selected_version = match it.version_list.as_ref().map(Vec::len).filter(|n| *n > 0) {
            Some(n) => Some(it.selected_version.unwrap_or(n as f64).min(n as f64).max(1.0)),
            None => None,
        };
        let groups: Vec<usize> = it.variant_groups.keys().copied().collect();
        it.variant_group_selections.retain(|g, _| groups.contains(g));
        let mut used = BTreeSet::new();
        let mut needs = Vec::new();
        for &g in &groups {
            if self.group_options(g).is_empty() {
                continue;
            }
            let sel = self.item.variant_group_selections.get(&g).copied();
            match sel {
                Some(s) if self.option_eligible(g, s) && !used.contains(&s) => {
                    used.insert(s);
                }
                _ => needs.push(g),
            }
        }
        for g in needs {
            let pick = self.group_options(g).into_iter().find(|v| !used.contains(v));
            match pick {
                Some(v) => {
                    self.item.variant_group_selections.insert(g, v);
                    used.insert(v);
                }
                None => {
                    self.item.variant_group_selections.remove(&g);
                }
            }
        }
    }

    fn option_eligible(&self, group: usize, variant: usize) -> bool {
        let versions = self.item.variant_groups.get(&group).and_then(|g| g.get(&variant));
        versions.is_some_and(|vs| {
            vs.contains(&0)
                || self.item.selected_version.is_some_and(|s| vs.contains(&(s as usize)))
        })
    }

    fn group_options(&self, group: usize) -> Vec<usize> {
        let n = self.item.variant_list.as_ref().map_or(0, Vec::len);
        (1..=n).filter(|&v| self.option_eligible(group, v)).collect()
    }

    /// Foulborn uniques: marks the lines of mods that have a Foulborn version (and lines that
    /// already are one).
    fn foulborn_lines(&mut self) {
        let Some(title) = self.item.title.clone() else { return };
        if self.item.rarity != "UNIQUE" || lfind(&title.to_lowercase(), "might of the meek", true) {
            return;
        }
        let key = gsub_str(&title, "^[Ff]oulborn ", "", None);
        let Some(map) = self.data.foulborn_map.get(&key) else { return };
        let map = map.clone();
        for (orig, foul) in &map {
            self.check_foulborn_mod(orig, foul, false);
            self.check_foulborn_mod(foul, orig, true);
        }
    }

    fn check_foulborn_mod(&mut self, mod_id: &str, new_id: &str, mutated: bool) {
        let table = if mutated { "Foulborn" } else { "ItemExclusive" };
        let Some(lines) =
            self.data.item_mods.get(table).and_then(|m| m.get(mod_id)).map(|a| a.lines.clone())
        else {
            return;
        };
        // Some mods are one line in PoB's data but several lines on the item (or the reverse),
        // so both are tried.
        let matching =
            self.matching_lines(&[lines.join(" ")]).or_else(|| self.matching_lines(&lines));
        if let Some(indices) = matching {
            for i in indices {
                let ml = &mut self.item.explicit_mod_lines[i];
                ml.mod_id = Some(mod_id.to_string());
                ml.new_mod_id = Some(new_id.to_string());
                if mutated {
                    ml.set("mutated");
                }
            }
        }
    }

    /// The explicit lines that match `lines` one to one (by text with numbers as `#`), if all
    /// of them match.
    fn matching_lines(&self, lines: &[String]) -> Option<Vec<usize>> {
        let mut used = BTreeSet::new();
        let mut found = Vec::new();
        for line in lines {
            let stat = normalise_mod_line(line);
            for (i, ml) in self.item.explicit_mod_lines.iter().enumerate() {
                if !used.contains(&i) && normalise_mod_line(&ml.line) == stat && self.check_line(ml)
                {
                    used.insert(i);
                    found.push(i);
                    break;
                }
            }
        }
        (found.len() == lines.len()).then_some(found)
    }

    /// [`ParsedItem::normalise_quality`] for the item being read.
    fn normalise_quality(&mut self) {
        if let Some(base) = self.base {
            normalise_quality(&mut self.item, base);
        }
    }

    /// A base's built-in enchant, for items saved before the base had it.
    fn base_enchants(&mut self) {
        let Some(base) = self.base else { return };
        let Some(enchant) = base.enchant.as_ref() else { return };
        if !self.item.enchant_mod_lines.is_empty() {
            return;
        }
        let active: BTreeSet<String> = self
            .item
            .implicit_mod_lines
            .iter()
            .filter(|m| self.check_line(m))
            .map(|m| m.line.clone())
            .collect();
        for (index, line) in enchant.split('\n').filter(|l| !l.is_empty()).enumerate() {
            if active.contains(line) {
                continue;
            }
            let (mods, extra) = parse_mod(line);
            let mut ml = ModLine {
                line: line.to_string(),
                extra,
                mods: mods.unwrap_or_default(),
                parsed: true,
                added_from_base: Some(true),
                mod_tags: base.enchant_mod_types.get(index).cloned().unwrap_or_default(),
                ..ModLine::default()
            };
            ml.set("crafted");
            ml.set("implicit");
            ml.set("enchant");
            self.item.enchant_mod_lines.push(ml);
        }
    }
}

/// Parses item text and builds its mod lists, like PoB's `new("Item"):Item(raw, ...)`, which
/// runs `ParseRaw` and then `BuildModList` (see [`ParsedItem::build_mod_list`]).
pub fn load_item(
    raw: &str,
    rarity: Option<&str>,
    high_quality: bool,
    data: &ItemData,
) -> ParsedItem {
    let mut item = parse_item(raw, rarity, high_quality, data);
    item.build_mod_list(data);
    item
}

/// The longest item text accepted from outside (clipboard, build files): 512 KB. PoB's largest
/// unique (Pearl of Tsoatha) is about 78 KB.
pub const MAX_ITEM_TEXT_BYTES: usize = 512 * 1024;
/// The most lines accepted in one item text (the largest unique has about 1,300).
pub const MAX_ITEM_LINES: usize = 8192;

/// Item text that is too big to parse safely.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ItemTextError {
    #[error("item text is too long ({0} bytes; the limit is {MAX_ITEM_TEXT_BYTES})")]
    TooLong(usize),
    #[error("item text has too many lines ({0}; the limit is {MAX_ITEM_LINES})")]
    TooManyLines(usize),
}

/// Rejects item text over the size limits ([`MAX_ITEM_TEXT_BYTES`], [`MAX_ITEM_LINES`]).
pub fn check_item_text(raw: &str) -> Result<(), ItemTextError> {
    if raw.len() > MAX_ITEM_TEXT_BYTES {
        return Err(ItemTextError::TooLong(raw.len()));
    }
    let lines = raw.bytes().filter(|b| *b == b'\n').count() + 1;
    if lines > MAX_ITEM_LINES {
        return Err(ItemTextError::TooManyLines(lines));
    }
    Ok(())
}

/// [`parse_item`] for untrusted text: checks the size limits first.
pub fn parse_item_checked(
    raw: &str,
    rarity: Option<&str>,
    high_quality: bool,
    data: &ItemData,
) -> Result<ParsedItem, ItemTextError> {
    check_item_text(raw)?;
    Ok(parse_item(raw, rarity, high_quality, data))
}

/// [`load_item`] for untrusted text: checks the size limits first.
pub fn load_item_checked(
    raw: &str,
    rarity: Option<&str>,
    high_quality: bool,
    data: &ItemData,
) -> Result<ParsedItem, ItemTextError> {
    check_item_text(raw)?;
    Ok(load_item(raw, rarity, high_quality, data))
}
