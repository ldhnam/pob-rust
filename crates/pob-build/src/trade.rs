//! "Buy Similar": a search on Path of Exile's trade site for items like a given one, as Path of
//! Building (PoB) makes it (`CompareBuySimilar.lua` and the lookups of `TradeHelpers.lua`).
//!
//! The trade site knows a mod by a number, not by its text. The number is a hash of the mod's
//! stats, so a mod line is first matched against the game's stat texts ("{0}% increased Attack
//! Speed") to learn its stats. [`TradeStats`] does that. A [`BuySearch`] holds what the window
//! shows for one item: the user ticks rows and types limits, and [`BuySearch::url`] is the link.
//! Nothing here uses the network.

use std::collections::{HashMap, HashSet};

use pob_data::GameData;
use pob_data::raw::{RawLimitBound, RawStatDescriptor, RawStatVariant};
use pob_items::range::apply_range;
use pob_items::side_by_side::{rarity_code, shown_line};
use pob_items::{ItemData, ModLine, ParsedItem, sanitise_text};
use pob_lua_pattern::str::{find, gsub, match_};
use pob_modparser::lua_rt::fmt_num;
use pob_mods::{ListValue, ModValue};
use serde_json::{Map, Value as Json, json};

/// How the seller sells, as the window lists it, and the site's word for it.
pub const LISTED: [(&str, &str); 4] = [
    ("Instant Buyout", "securable"),
    ("Instant Buyout & In Person", "available"),
    ("In Person (Online)", "online"),
    ("Any", "any"),
];

/// The game's platforms and the site's words for them.
pub const REALMS: [(&str, &str); 3] = [("PC", "pc"), ("PS4", "sony"), ("Xbox", "xbox")];

/// The start value of the game's stat hashes, and of the hash over them the trade site uses.
const STAT_SEED: u32 = 0xC58F_1A7B;
const TRADE_SEED: u32 = 0x0231_2233;

/// MurmurHash2, the hash function the game uses for stat names.
fn murmur_hash2(key: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x5BD1_E995;
    // `wrapping_mul` drops what doesn't fit in 32 bits, as the hash wants.
    let mix = |k: u32| k.wrapping_mul(M);
    let mut h = seed ^ key.len() as u32;
    for chunk in key.chunks(4) {
        let mut bytes = [0; 4];
        bytes[..chunk.len()].copy_from_slice(chunk);
        let k = u32::from_le_bytes(bytes);
        if chunk.len() == 4 {
            let k = mix(k);
            h = mix(h) ^ mix(k ^ (k >> 24));
        } else {
            h = mix(h ^ k);
        }
    }
    h = mix(h ^ (h >> 13));
    h ^ (h >> 15)
}

/// The trade site's number for a group of stats.
fn hash_stats<'a>(stats: impl IntoIterator<Item = &'a str>) -> u32 {
    let bytes: Vec<u8> = stats
        .into_iter()
        .flat_map(|stat| murmur_hash2(stat.as_bytes(), STAT_SEED).to_le_bytes())
        .collect();
    murmur_hash2(&bytes, TRADE_SEED)
}

/// `string.gsub` with a pattern that is known to be valid.
fn replace(text: &str, pattern: &str, with: &str) -> String {
    gsub(text, pattern, with).map_or_else(|_| text.to_string(), |(out, _)| out)
}

/// `string.match`: the captures, or the whole match when the pattern has none.
fn captures(text: &str, pattern: &str) -> Option<Vec<String>> {
    match_(text, pattern).ok().flatten()
}

/// One text a group of stats can have, ready to compare with mod lines.
#[derive(Debug)]
struct Form {
    /// In lower case, with its placeholders.
    text: String,
    /// The same as a Lua pattern that captures the numbers.
    pattern: String,
    /// The stat (from 1) each placeholder shows, from left to right.
    places: Vec<usize>,
    /// The text shows the stat with the other sign ("reduced").
    negated: bool,
    /// The lowest value of each stat this text is for.
    lowest: Vec<Option<f64>>,
}

impl Form {
    fn new(raw: &RawStatVariant) -> Form {
        let mut places = Vec::new();
        for (i, group) in placeholders(&raw.text).into_iter().enumerate() {
            let named = captures(group, "{(%d+):?.*}").and_then(|c| c[0].parse::<usize>().ok());
            places.push(named.unwrap_or(i) + 1);
        }
        // PoB reads this word as a mod line of its own.
        let text = raw.text.replace("\nPassage", "").to_ascii_lowercase();
        let pattern = text.replace("-{", "{").replace("+{", "{");
        let pattern = replace(&pattern, "([%(%)%.%%%+%-%*%?%[%]%^%$])", "%%%1");
        // The site takes the middle of "# to #", so that is one number. The other ones may have
        // a sign.
        let range = "(%%d+%%.?%%d* to %%d+%%.?%%d*)";
        let pattern = replace(&pattern, "{.-} to {.-}", range);
        let pattern = replace(&pattern, "{.-}", "%%+?(%%-?%%d+%%.?%%d*)");
        Form {
            text,
            pattern: format!("^{pattern}$"),
            places,
            negated: raw.special.iter().any(|s| negates(&s.k, &s.v)),
            lowest: raw.limit.iter().map(|[low, _]| bound(low)).collect(),
        }
    }

    /// The value of a stat that the text doesn't show, because it is only used at one value
    /// (100% chance).
    fn implied(&self, canonical: Option<usize>) -> Option<f64> {
        *self.lowest.get(canonical.unwrap_or(1).checked_sub(1)?)?
    }
}

fn bound(bound: &RawLimitBound) -> Option<f64> {
    match bound {
        RawLimitBound::Number(n) => Some(*n),
        RawLimitBound::Symbol(_) => None,
    }
}

/// Whether a text's transform turns the first stat's sign around.
fn negates(name: &str, stat: &Json) -> bool {
    matches!(name, "negate" | "negate_and_double") && stat.as_f64() == Some(1.0)
}

/// The `{...}` parts of a stat text.
fn placeholders(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{')
        && let Some(end) = rest[start..].find('}')
    {
        out.push(&rest[start..=start + end]);
        rest = &rest[start + end + 1..];
    }
    out
}

/// A group of stats that share a text, and what the trade site makes of it.
#[derive(Debug)]
struct Described {
    stats: Vec<String>,
    forms: Vec<Form>,
    /// The stat (from 1) the site searches by; without one, the first number of the line.
    canonical: Option<usize>,
    /// The text the site uses shows its stat with the other sign.
    canonical_negated: bool,
}

impl Described {
    fn new(raw: &RawStatDescriptor) -> Described {
        let (mut canonical, mut canonical_negated) = (None, false);
        for (i, form) in raw.variants.iter().enumerate() {
            let mut negated = false;
            for special in &form.special {
                negated |= negates(&special.k, &special.v);
                if special.k == "canonical_stat" {
                    canonical = special.v.as_f64().map(|v| v as usize);
                }
                // The site uses the first text unless one is marked.
                if i == 0 || special.k == "canonical_line" {
                    canonical_negated = negated;
                }
            }
        }
        let forms = raw.variants.iter().map(Form::new).collect();
        Described { stats: raw.stats.clone(), forms, canonical, canonical_negated }
    }

    fn hash(&self, extra: Option<&str>) -> u32 {
        hash_stats(self.stats.iter().map(String::as_str).chain(extra))
    }
}

/// What the trade site calls a mod line.
#[derive(Debug, Default, Clone, PartialEq)]
struct Found {
    /// Hashes of the stats it can be. Several when the text fits more than one group.
    hashes: Vec<u32>,
    value: Option<f64>,
    /// The site has the value with the other sign.
    invert: bool,
    prefix: &'static str,
}

impl Found {
    fn add(&mut self, hash: u32) {
        if !self.hashes.contains(&hash) {
            self.hashes.push(hash);
        }
    }
}

/// The lookups from mod lines to the trade site's stats. Making it takes a moment, so keep it.
#[derive(Debug)]
pub struct TradeStats {
    /// The ids the site knows (`explicit.stat_3299347043`).
    ids: HashSet<String>,
    /// Mods the site has as a choice from a list, by kind and text in lower case: the id and the
    /// chosen value.
    options: HashMap<(String, String), (String, Json)>,
    described: Vec<Described>,
    /// Titles of the unique items: the site gives an error for a name it doesn't know.
    titles: Vec<String>,
}

/// How the lines of the timeless jewels start; the seed and the conqueror's name follow.
const TIMELESS: [&str; 8] = [
    "bathed in the blood of (%d+) sacrificed in the name of (.+)",
    "carved to glorify (%d+) new faithful converted by high templar (.+)",
    "commanded leadership over (%d+) warriors under (.+)",
    "commissioned (%d+) coins to commemorate (.+)",
    "denoted service of (%d+) dekhara in the akhara of (.+)",
    "remembrancing (%d+) songworthy deeds by the line of (.+)",
    "subjugating (%d+) souls in the thrall of (.+)",
    "binding (%d+) souls to phylacteries to sustain (.+)",
];

/// Lines that give their mod to the passives in a jewel's radius: the site adds this stat.
const RADIUS_LINES: [(&str, &str); 2] = [
    (
        "notable passive skills in radius also grant ",
        "local_jewel_mod_stats_added_to_notable_passives",
    ),
    ("small passive skills in radius also grant ", "local_jewel_mod_stats_added_to_small_passives"),
];

/// The first number of a mod line, or the middle of "# to #".
fn line_value(line: &str) -> Option<f64> {
    if let Some(found) = captures(line, "(%-?%d+%.?%d*) to (%-?%d+%.?%d*)")
        && let [low, high] = found.as_slice()
    {
        return Some((low.parse::<f64>().ok()? + high.parse::<f64>().ok()?) / 2.0);
    }
    captures(line, "%-?[%d]+%.?[%d]*")?.first()?.parse().ok()
}

impl TradeStats {
    pub fn new(data: &GameData) -> TradeStats {
        let table = data.tables.get("trade_stats.json");
        let list = |key: &str| table.and_then(|t| t[key].as_array()).into_iter().flatten();
        let text = |v: &Json| v.as_str().unwrap_or_default().to_string();
        let descriptions = data.stat_descriptions.get("stat_descriptions");
        // The first line, or the second when the text starts with its rarity.
        let title = |raw: &String| {
            let mut lines = raw.lines().map(str::trim).filter(|l| !l.is_empty());
            lines.find(|l| !l.starts_with("Rarity:")).map(sanitise_text)
        };
        TradeStats {
            ids: list("ids").map(text).collect(),
            options: list("options")
                .map(|o| ((text(&o[0]), text(&o[1])), (text(&o[2]), o[3].clone())))
                .collect(),
            described: descriptions
                .map(|d| d.descriptions.iter().map(Described::new).collect())
                .unwrap_or_default(),
            titles: data.uniques.values().flatten().filter_map(title).collect(),
        }
    }

    /// The id and value of a line the site has as a choice from a list, or a timeless jewel's.
    fn find_option(&self, line: &str, kind: &str) -> Option<(String, Json)> {
        let line = line.replace('\n', " ").to_ascii_lowercase();
        for pattern in TIMELESS {
            if let Some(found) = captures(&line, pattern) {
                // The game gave this conqueror another name; the site's id stayed.
                let who = if found[1] == "mazcotl" { "ahuana" } else { &found[1] };
                let seed = number(found[0].parse().ok()?);
                return Some((format!("explicit.pseudo_timeless_jewel_{who}"), seed));
            }
        }
        // A cluster jewel's enchantment over two lines.
        let line = replace(&line, ".added small passive skills grant: ", " ");
        self.options.get(&(kind.to_string(), line)).cloned()
    }

    /// The stats of a mod line.
    fn find_stats(&self, line: &str, data: &GameData) -> Found {
        let mut found = Found { prefix: "effect_", ..Found::default() };
        let parsed = pob_modparser::parse_line(line, &mut pob_modparser::ParseStats::default());
        if let Ok(parsed) = parsed
            && parsed.extra.is_none()
        {
            for granted in parsed.mods.iter().flatten().filter(|m| m.name == "ExtraSkill") {
                let ModValue::List(value) = &granted.value else { continue };
                let ListValue::Skill(grant) = &**value else { continue };
                if let Some(id) = grant.skill_id.as_ref().filter(|id| data.skills.contains_key(*id))
                {
                    found.add(murmur_hash2(id.as_bytes(), STAT_SEED));
                    found.value = grant.level.map(f64::from);
                }
            }
            if !found.hashes.is_empty() {
                return found;
            }
        }
        found.prefix = "stat_";
        let mut line = line.to_ascii_lowercase();
        let mut extra = None;
        for (start, stat) in RADIUS_LINES {
            if let Some(rest) = line.strip_prefix(start) {
                line = rest.to_string();
                extra = Some(stat);
                break;
            }
        }
        for described in &self.described {
            described.look_at(&line, extra, &mut found);
        }
        found
    }

    /// A unique item's name as the site has it.
    fn title(&self, name: &str) -> Option<&str> {
        let name = replace(name, "^Foulborn%s+", "");
        let name = name.trim_end();
        // A timeless jewel's name can end with its number.
        let name = captures(name, "^(.-)%s+%d+$").map_or(name.to_string(), |c| c[0].clone());
        let name = name.to_ascii_lowercase();
        // PoB takes any title that is a part of the name, so it can search for "Quill Rain" with
        // "Replica Quill Rain". The longest is the right one (see docs/upstream-quirks.md, Q114).
        let fits = self.titles.iter().filter(|t| name.contains(&t.to_ascii_lowercase()));
        fits.max_by_key(|t| t.len()).map(String::as_str)
    }
}

impl Described {
    /// Adds this group of stats to `found` when one of its texts is the line.
    fn look_at(&self, line: &str, extra: Option<&str>, found: &mut Found) {
        for form in &self.forms {
            if line == form.text {
                found.add(self.hash(extra));
                found.invert = false;
                found.value = form.implied(self.canonical);
                return;
            }
            let Some(numbers) = captures(line, &form.pattern) else { continue };
            let invert = form.negated != self.canonical_negated;
            let mut canonical_shown = false;
            for (i, number) in numbers.iter().enumerate() {
                let number = number.parse().ok().or_else(|| line_value(number));
                let wanted = match self.canonical {
                    None => number.is_some(),
                    some => form.places.get(i).copied() == some,
                };
                if wanted {
                    found.add(self.hash(extra));
                    (found.invert, found.value) = (invert, number);
                    canonical_shown = true;
                    break;
                }
            }
            if self.canonical.is_some()
                && !canonical_shown
                && let Some(value) = form.implied(self.canonical)
            {
                found.add(self.hash(extra));
                (found.invert, found.value) = (invert, Some(value));
            }
        }
    }
}

/// A JSON number, without ".0" for a whole one.
fn number(value: f64) -> Json {
    if value.fract() == 0.0 && value.abs() < 1e15 { json!(value as i64) } else { json!(value) }
}

/// The lowest and highest value to search for, as typed. Empty or no number: no limit.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Limits {
    pub min: String,
    pub max: String,
}

impl Limits {
    fn min_from(value: f64) -> Limits {
        Limits { min: fmt_num(value), max: String::new() }
    }

    fn numbers(&self) -> (Option<f64>, Option<f64>) {
        let read = |text: &str| text.trim().parse::<f64>().ok().filter(|n| n.is_finite());
        (read(&self.min), read(&self.max))
    }

    /// `{"min": 1, "max": 2}` with what was typed, or `None` for no limit at all.
    fn filter(&self, invert: bool) -> Option<Json> {
        let (mut min, mut max) = self.numbers();
        if invert {
            (min, max) = (max.map(|n| -n), min.map(|n| -n));
        }
        let mut out = Map::new();
        out.extend(min.map(|n| ("min".to_string(), number(n))));
        out.extend(max.map(|n| ("max".to_string(), number(n))));
        (!out.is_empty()).then_some(Json::Object(out))
    }
}

/// A row for one of the item's defences.
#[derive(Debug, Clone, PartialEq)]
pub struct DefenceRow {
    pub label: &'static str,
    pub on: bool,
    pub limits: Limits,
    key: &'static str,
}

/// A row for one of the item's mods.
#[derive(Debug, Clone, PartialEq)]
pub struct ModRow {
    /// `enchant`, `implicit`, `explicit` or `scourge`.
    pub kind: &'static str,
    pub on: bool,
    pub limits: Limits,
    /// Its text, with PoB's colour codes. Several lines when mods of the same stat are summed up.
    pub lines: Vec<String>,
    /// The site's ids for it: none when the site can't search for it, several when it isn't
    /// clear which one it is.
    pub ids: Vec<String>,
    pub value: Option<f64>,
    invert: bool,
    /// The value is a choice from a list on the site.
    option: Option<Json>,
}

impl ModRow {
    /// Whether the site can search for it.
    pub fn can_search(&self) -> bool {
        !self.ids.is_empty()
    }

    /// Whether it has a number to give limits for.
    pub fn has_limits(&self) -> bool {
        self.option.is_none() && self.value.is_some()
    }

    /// The lines as the window shows them: shortened, and grey when it can't be searched for.
    pub fn labels(&self) -> Vec<String> {
        const CODE: usize = "^x8888FF".len();
        let label = |line: &String| {
            let mut text = line.replace(" Passive Skills in Radius also grant", ":");
            if !self.can_search() {
                let plain = replace(&text, "%^x%x%x%x%x%x%x", "");
                text = format!("^8{}", replace(&plain, "%^%x", ""));
            }
            if text.len() > CODE + 62 {
                // A letter can take several bytes; this keeps us from cutting one in two.
                let end = (0..=CODE + 54).rev().find(|i| text.is_char_boundary(*i));
                text.truncate(end.unwrap_or(0));
                text.push_str("...");
            }
            text
        };
        self.lines.iter().map(label).collect()
    }

    fn filter(&self, id: &str) -> Json {
        let value = match &self.option {
            Some(seed) if id.contains("timeless") => Some(json!({ "min": seed, "max": seed })),
            Some(option) => Some(json!({ "option": option })),
            None if self.value.is_some() => self.limits.filter(self.invert),
            None => None,
        };
        match value {
            Some(value) => json!({ "id": id, "value": value }),
            None => json!({ "id": id }),
        }
    }
}

/// A search for items like one item: the rows of PoB's "Buy Similar" window.
#[derive(Debug, Clone, PartialEq)]
pub struct BuySearch {
    /// The item is searched for by its name.
    pub unique: bool,
    /// The coloured name of a unique item, or "Category: Ring".
    pub heading: String,
    pub base: Option<String>,
    /// Search for this base only.
    pub use_base: bool,
    pub item_level: Limits,
    pub defences: Vec<DefenceRow>,
    pub mods: Vec<ModRow>,
    title: Option<String>,
    foulborn: bool,
    category: Option<&'static str>,
}

/// An item's defences: PoB's name, the label, and the site's word.
const DEFENCES: [(&str, &str, &str); 4] = [
    ("Armour", "Armour", "ar"),
    ("Evasion", "Evasion", "ev"),
    ("EnergyShield", "Energy Shield", "es"),
    ("Ward", "Ward", "ward"),
];

impl BuySearch {
    /// The search window for `item`, which is in `slot` (PoB's name for it).
    pub fn new(
        item: &ParsedItem,
        slot: &str,
        items: &ItemData,
        stats: &TradeStats,
        data: &GameData,
    ) -> BuySearch {
        let unique = matches!(item.rarity.as_str(), "UNIQUE" | "RELIC");
        let base = item.base_name.as_ref().and_then(|b| items.bases.get(b));
        let kind = base.map(|b| b.item_type.as_str()).or(item.item_type.as_deref());
        let heading = if unique {
            format!("{}{}", rarity_code(&item.rarity), item.name)
        } else {
            format!("^7Category: {}", base.and(kind).unwrap_or("Item"))
        };
        let armour = item.mods.as_ref().and_then(|m| m.armour_data.as_ref());
        let armour = armour.filter(|_| !unique && base.is_some_and(|b| b.armour.is_some()));
        let defence = |(name, label, key): (&str, &'static str, &'static str)| {
            let value = armour?.get(name)?.as_f64().filter(|v| *v > 0.0)?;
            let limits = Limits::min_from(value.floor());
            Some(DefenceRow { label, key, on: false, limits })
        };
        let title = item.title.as_deref().unwrap_or(&item.name);
        BuySearch {
            unique,
            heading,
            base: item.base_name.clone(),
            use_base: false,
            item_level: Limits::default(),
            defences: DEFENCES.into_iter().filter_map(defence).collect(),
            mods: mod_rows(item, items, stats, data),
            title: stats.title(title).filter(|_| unique).map(String::from),
            foulborn: item.foulborn,
            category: trade_category(slot, item.item_type.as_deref().or(kind)),
        }
    }

    /// The search in the trade site's JSON. `listed` is one of [`LISTED`]'s words.
    pub fn query(&self, listed: &str) -> Json {
        let mut query = json!({ "status": { "option": listed } });
        // Each group of filters has its own `filters`.
        let mut filters = Map::new();
        if self.unique {
            if let Some(title) = &self.title {
                query["name"] = json!(title);
            }
            if let Some(base) = &self.base {
                query["type"] = json!(base);
            }
            if self.foulborn {
                let only = json!({ "filters": { "foulborn_item": { "option": "true" } } });
                filters.insert("misc_filters".into(), only);
            }
        } else {
            if let Some(category) = self.category {
                let only = json!({ "filters": { "category": { "option": category } } });
                filters.insert("type_filters".into(), only);
            }
            if let Some(base) = self.base.as_ref().filter(|_| self.use_base) {
                query["type"] = json!(base);
            }
            if let Some(level) = self.item_level.filter(false) {
                filters.insert("misc_filters".into(), json!({ "filters": { "ilvl": level } }));
            }
            let defences: Map<String, Json> = self
                .defences
                .iter()
                .filter(|d| d.on)
                .filter_map(|d| Some((d.key.to_string(), d.limits.filter(false)?)))
                .collect();
            if !defences.is_empty() {
                filters.insert("armour_filters".into(), json!({ "filters": defences }));
            }
        }
        if !filters.is_empty() {
            query["filters"] = Json::Object(filters);
        }
        let (mut all, mut groups) = (Vec::new(), Vec::new());
        for row in self.mods.iter().filter(|m| m.on) {
            let mut found: Vec<Json> = row.ids.iter().map(|id| row.filter(id)).collect();
            match found.len() {
                0 => {}
                1 => all.append(&mut found),
                // One of them is enough.
                _ => {
                    groups.push(json!({ "type": "count", "value": { "min": 1 }, "filters": found }))
                }
            }
        }
        groups.insert(0, json!({ "type": "and", "filters": all }));
        query["stats"] = Json::Array(groups);
        query
    }

    /// The link that opens the search on the trade site. `realm` is one of [`REALMS`]' words.
    pub fn url(&self, realm: &str, league: &str, listed: &str) -> String {
        let mut url = String::from("https://www.pathofexile.com/trade/search");
        if realm != "pc" {
            url.push('/');
            url.push_str(realm);
        }
        url.push('/');
        for byte in league.bytes() {
            match byte {
                b'-' | b'.' | b'_' | b'~' => url.push(byte as char),
                _ if byte.is_ascii_alphanumeric() => url.push(byte as char),
                _ => url.push_str(&format!("%{byte:02X}")),
            }
        }
        url.push('/');
        url.push_str(&crate::code::encode_gzip(&self.query(listed).to_string()));
        url
    }
}

/// The rows for an item's mods. Mods of the same kind and stat become one row with their sum.
fn mod_rows(
    item: &ParsedItem,
    items: &ItemData,
    stats: &TradeStats,
    data: &GameData,
) -> Vec<ModRow> {
    let lists: [(&'static str, &[ModLine]); 4] = [
        ("enchant", &item.enchant_mod_lines),
        ("implicit", &item.implicit_mod_lines),
        ("explicit", &item.explicit_mod_lines),
        ("scourge", &item.scourge_mod_lines),
    ];
    let mut rows: Vec<ModRow> = Vec::new();
    for (kind, list) in lists {
        for line in list.iter().filter(|line| item.check_line(line)) {
            // Without the note on what PoB doesn't support: it only confuses here.
            let line = ModLine { extra: None, ..line.clone() };
            let Some(shown) = shown_line(&line, items) else { continue };
            let row = mod_row(kind, &line, shown, items, stats, data);
            let same = rows.iter_mut().find(|r| {
                row.option.is_none() && row.can_search() && r.kind == kind && r.ids == row.ids
            });
            match same {
                Some(first) => {
                    if let Some(value) = row.value {
                        let value = if row.invert == first.invert { value } else { -value };
                        first.value = Some(first.value.unwrap_or(0.0) + value);
                    }
                    first.lines.extend(row.lines);
                }
                None => rows.push(row),
            }
        }
    }
    for row in &mut rows {
        if let Some(value) = row.value.filter(|v| *v != 0.0 && row.option.is_none()) {
            row.limits = Limits::min_from(value);
        }
    }
    rows
}

fn mod_row(
    kind: &'static str,
    line: &ModLine,
    shown: String,
    items: &ItemData,
    stats: &TradeStats,
    data: &GameData,
) -> ModRow {
    // The line at its roll. A corruption's change of the values isn't in it: PoB forgets it here
    // (see docs/upstream-quirks.md, Q115).
    let rolled = line.range.as_ref().and_then(|range| {
        apply_range(&line.line, &range.to_range(), line.value_scalar, None, &items.scalability).ok()
    });
    let text = rolled.as_deref().unwrap_or(&line.line);
    let mut row = ModRow {
        kind,
        on: false,
        limits: Limits::default(),
        lines: vec![shown],
        ids: Vec::new(),
        value: None,
        invert: false,
        option: None,
    };
    if let Some((id, option)) = stats.find_option(text, kind) {
        row.ids.push(id);
        row.value = option.as_f64();
        row.option = Some(option);
        return row;
    }
    let found = stats.find_stats(text, data);
    let id = |hash: &u32| format!("{kind}.{}{hash}", found.prefix);
    row.ids = found.hashes.iter().map(id).filter(|id| stats.ids.contains(id)).collect();
    row.value = found.value;
    row.invert = found.invert;
    row
}

/// The trade site's word for the kind of item in a slot.
fn trade_category(slot: &str, kind: Option<&str>) -> Option<&'static str> {
    if find(slot, "^Weapon %d").ok().flatten().is_some() {
        return Some(match kind {
            None => "weapon.one",
            Some("Shield") => "armour.shield",
            Some("Quiver") => "armour.quiver",
            Some("Bow") => "weapon.bow",
            Some("Staff") => "weapon.staff",
            Some("Two Handed Sword") => "weapon.twosword",
            Some("Two Handed Axe") => "weapon.twoaxe",
            Some("Two Handed Mace") => "weapon.twomace",
            Some("Fishing Rod") => "weapon.rod",
            Some("One Handed Sword") => "weapon.onesword",
            Some("One Handed Axe") => "weapon.oneaxe",
            Some("One Handed Mace") => "weapon.onemace",
            Some("Sceptre") => "weapon.sceptre",
            Some("Wand") => "weapon.wand",
            Some("Dagger") => "weapon.dagger",
            Some("Claw") => "weapon.claw",
            Some(other) if other.contains("Two Handed") => "weapon.twomelee",
            Some(other) if other.contains("One Handed") => "weapon.one",
            Some(_) => "weapon",
        });
    }
    match slot {
        "Body Armour" => Some("armour.chest"),
        "Helmet" => Some("armour.helmet"),
        "Gloves" => Some("armour.gloves"),
        "Boots" => Some("armour.boots"),
        "Amulet" => Some("accessory.amulet"),
        "Ring 1" | "Ring 2" | "Ring 3" => Some("accessory.ring"),
        "Belt" => Some("accessory.belt"),
        _ if slot.contains("Abyssal") => Some("jewel.abyss"),
        _ if slot.contains("Jewel") => Some("jewel"),
        _ if slot.contains("Flask") => Some("flask"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_the_trade_sites() {
        // The site's ids for "+# to maximum Life" and "+# to Strength".
        assert_eq!(hash_stats(["base_maximum_life"]), 3_299_347_043);
        assert_eq!(hash_stats(["additional_strength"]), 4_080_418_644);
    }

    #[test]
    fn limits_turn_around_with_the_sign() {
        let limits = |min: &str, max: &str| Limits { min: min.into(), max: max.into() };
        assert_eq!(limits("", "").filter(false), None);
        assert_eq!(limits("10", "").filter(false), Some(json!({ "min": 10 })));
        assert_eq!(limits("10", "20.5").filter(true), Some(json!({ "min": -20.5, "max": -10 })));
        assert_eq!(limits(".", "x").filter(false), None);
    }

    #[test]
    fn the_link_names_realm_and_league() {
        let search = BuySearch {
            unique: false,
            heading: String::new(),
            base: None,
            use_base: false,
            item_level: Limits::default(),
            defences: Vec::new(),
            mods: Vec::new(),
            title: None,
            foulborn: false,
            category: Some("accessory.ring"),
        };
        let url = search.url("pc", "Hardcore Ruthless", "any");
        assert!(url.starts_with("https://www.pathofexile.com/trade/search/Hardcore%20Ruthless/"));
        let url = search.url("sony", "Standard", "any");
        assert!(url.starts_with("https://www.pathofexile.com/trade/search/sony/Standard/"));
        assert!(!url.contains('+'), "safe in a link");
    }
}
