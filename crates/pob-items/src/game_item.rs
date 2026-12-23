//! Items as the game's website and API describe them (JSON), turned into items of ours:
//! [`ParsedItem::from_game_json`], a port of the item part of Path of Building's
//! `ImportTab:ImportItem`.
//!
//! Like PoB, it fills in an item from the JSON, writes that as item text and reads the text
//! again, so an imported item is the same as one pasted from the game. What is in the item's
//! sockets (gems, abyss jewels) is the build's business: see `pob-build`'s `character` module.
//!
//! The JSON comes from the network, so nothing here trusts its shape: missing or odd fields are
//! skipped, and an item too large for [`check_item_text`] is refused.

use serde_json::Value;

use crate::item::{ItemData, ModLine, ParsedItem, Socket};
use crate::parse::{check_item_text, parse_mod, sanitise_text};

/// Influence keys and what the game calls each.
const INFLUENCES: &[(&str, &str)] = &[
    ("shaper", "shaper"),
    ("elder", "elder"),
    ("adjudicator", "warlord"),
    ("basilisk", "hunter"),
    ("crusader", "crusader"),
    ("eyrie", "redeemer"),
];

/// The mods each catalyst improves, as the game names them after "Quality", in catalyst order.
/// (Item text has other names for some of them.)
const CATALYST_MODIFIERS: &[&str] = &[
    "Attack",
    "Speed",
    "Suffix",
    "Life and Mana",
    "Caster",
    "Attribute",
    "Physical and Chaos Damage",
    "Resistance",
    "Prefix",
    "Defense",
    "Elemental Damage",
    "Critical",
];

/// One-handed weapon types, as an Energy Blade's properties name them.
const ONE_HANDED: &[&str] = &[
    "Claw",
    "Dagger",
    "Wand",
    "One Handed Axe",
    "One Handed Mace",
    "One Handed Sword",
    "Sceptre",
    "Thrusting One Handed Sword",
];

/// Foil colours, by the game's number (from 1).
const FOILS: &[&str] = &[
    "Amethyst",
    "Verdant",
    "Ruby",
    "Cobalt",
    "Sunset",
    "Aureate",
    "Celestial Quartz",
    "Celestial Ruby",
    "Celestial Emerald",
    "Celestial Aureate",
    "Celestial Pearl",
    "Celestial Amethyst",
];

const BOOTS_ES: &str = "Two-Toned Boots (Armour/Energy Shield)";
const BOOTS_EVASION: &str = "Two-Toned Boots (Armour/Evasion)";
const BOOTS_EVASION_ES: &str = "Two-Toned Boots (Evasion/Energy Shield)";

/// PoB's rarity for the game's `frameType`.
fn rarity(frame_type: Option<u64>) -> Option<&'static str> {
    Some(match frame_type? {
        0 | 15 => "NORMAL",
        1 => "MAGIC",
        2 => "RARE",
        3 => "UNIQUE",
        9 | 10 => "RELIC",
        _ => return None,
    })
}

/// Whether Lua would take the value as true: anything but `null` and `false`.
fn truthy(v: &Value) -> bool {
    !matches!(v, Value::Null | Value::Bool(false))
}

/// The first run of digits in a text (`"+20%"` gives 20).
fn first_number(text: &str) -> Option<f64> {
    let digits = text.split(|c: char| !c.is_ascii_digit()).find(|part| !part.is_empty())?;
    digits.parse().ok()
}

/// The entries of a JSON list; none if it isn't one.
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The text of a property's first value (`values` is a list of `[text, colour]` pairs).
fn first_value(property: &Value) -> Option<&str> {
    property["values"][0][0].as_str()
}

/// Adds the mod lines of one of the JSON's lists. An entry is a text, or (since game version
/// 3.29) an object with the text and flags like `crafted`. `flags` lists which of those to
/// read; `always` is the flag every line of this list gets.
fn add_lines(to: &mut Vec<ModLine>, from: &Value, always: Option<&str>, flags: &[&str]) {
    for entry in list(from) {
        let Some(text) = entry["description"].as_str().or(entry.as_str()) else { continue };
        for line in text.split('\n').filter(|l| !l.is_empty()) {
            let mut mod_line = ModLine { line: line.to_string(), ..ModLine::default() };
            for flag in flags.iter().filter(|f| truthy(&entry["flags"][**f])).chain(&always) {
                mod_line.set(flag);
            }
            to.push(mod_line);
        }
    }
}

impl ParsedItem {
    /// An item from the game's JSON (the API's `Item` type), with its mods worked out. `None`
    /// for things that aren't items PoB knows, such as an unknown base.
    pub fn from_game_json(json: &Value, data: &ItemData) -> Option<ParsedItem> {
        let mut item = ParsedItem {
            rarity: rarity(json["frameType"].as_u64())?.to_string(),
            ..ParsedItem::default()
        };
        let name = sanitise_text(json["name"].as_str().unwrap_or_default());
        let type_line = sanitise_text(json["typeLine"].as_str()?);
        let mut energy_blade = false;
        if name.is_empty() {
            // Normal and magic items: the base is somewhere in the name.
            let mut name = type_line;
            if name.contains("Energy Blade") {
                energy_blade = true;
                let one_handed = list(&json["properties"])
                    .iter()
                    .any(|p| p["name"].as_str().is_some_and(|n| ONE_HANDED.contains(&n)));
                let hands = if one_handed { "One" } else { "Two" };
                name = format!("Energy Blade {hands} Handed");
                item.rarity = "NORMAL".into();
            }
            // PoB takes the first base in a hash table whose name fits; the longest is the right
            // one, and reading the text back finds it either way.
            let base = data.bases.keys().filter(|b| name.contains(*b)).max_by_key(|b| b.len());
            let (found, base) = match base {
                Some(base) => (base.as_str(), base.as_str()),
                None => ("Two-Toned Boots", BOOTS_ES),
            };
            let at = name.find(found)?;
            item.name_prefix = name[..at].to_string();
            item.name_suffix = name[at + found.len()..].to_string();
            item.base_name = Some(base.to_string());
            item.name = name;
        } else {
            let base = type_line.replace("Synthesised ", "");
            let base = base.strip_prefix("Vestigial ").unwrap_or(&base);
            item.name = format!("{name}, {base}");
            item.title = Some(name);
            item.base_name =
                Some(if base == "Two-Toned Boots" { BOOTS_ES } else { base }.to_string());
        }
        let base = data.bases.get(item.base_name.as_deref()?)?;
        item.item_type = Some(base.item_type.clone());

        item.unique_id = json["id"].as_str().map(String::from);
        for (key, name) in INFLUENCES {
            if truthy(&json["influences"][*name]) {
                item.influences.push((*key).into());
            }
        }
        for (key, field) in [("cleansing", "searing"), ("tangle", "tangled")] {
            if truthy(&json[field]) {
                item.influences.push(key.into());
            }
        }
        item.item_level = json["ilvl"].as_f64().filter(|level| *level > 0.0);
        if base.weapon.is_some()
            || base.armour.is_some()
            || base.flask.is_some()
            || base.tincture.is_some()
        {
            item.quality = Some(0.0);
        }
        for property in list(&json["properties"]) {
            item.read_property(property);
        }

        let set = |field: &str| truthy(&json[field]).then_some(true);
        item.split = set("split");
        item.mirrored = set("duplicated").or(set("mirrored"));
        item.corrupted = set("corrupted");
        item.fractured = set("fractured");
        item.synthesised = set("synthesised");
        for socket in list(&json["sockets"]) {
            item.sockets.push(Socket {
                color: socket["sColour"].as_str().unwrap_or_default().to_string(),
                group: socket["group"].as_u64().unwrap_or(0) as u32,
            });
        }
        // Socketed gems can raise the requirements shown, so only an empty item's are its own.
        if list(&json["socketedItems"]).is_empty() {
            for requirement in list(&json["requirements"]) {
                let Some(value) = first_value(requirement) else { continue };
                match requirement["name"].as_str() {
                    Some("Level") => item.requirements.level = value.parse().ok(),
                    Some("Class:") => item.class_restriction = Some(value.to_string()),
                    _ => {}
                }
            }
        }

        let crafted = Some("crafted");
        add_lines(&mut item.enchant_mod_lines, &json["enchantMods"], crafted, &[]);
        add_lines(&mut item.scourge_mod_lines, &json["scourgeMods"], Some("scourge"), &[]);
        let explicit = &mut item.explicit_mod_lines;
        if energy_blade {
            // PoB reads its mods from its own data. It says one abyssal socket, however many there
            // are (see docs/upstream-quirks.md, Q92).
            if item.sockets.iter().any(|s| s.color == "A") {
                let line = "Has 1 Abyssal Sockets".to_string();
                explicit.push(ModLine { line, ..ModLine::default() });
            }
        } else {
            add_lines(&mut item.implicit_mod_lines, &json["implicitMods"], None, &["vestigial"]);
            add_lines(explicit, &json["fracturedMods"], Some("fractured"), &[]);
            let flags = ["fractured", "crafted", "mutated", "vestigial"];
            add_lines(explicit, &json["explicitMods"], None, &flags);
        }
        add_lines(&mut item.crucible_mod_lines, &json["crucibleMods"], Some("crucible"), &[]);
        add_lines(explicit, &json["craftedMods"], crafted, &[]);
        add_lines(explicit, &json["mutatedMods"], Some("mutated"), &[]);
        // Flavour text can hold a mod ("This item can be anointed by Cassia"), in braces after
        // its markup.
        for text in list(&json["flavourText"]).iter().filter_map(Value::as_str) {
            for line in text.split('\n').filter(|l| !l.is_empty()) {
                let line = match (line.find('{'), line.find('}')) {
                    (Some(start), Some(end)) if start < end => &line[start + 1..end],
                    _ => line,
                };
                if parse_mod(line).0.is_some() {
                    explicit.push(ModLine { line: line.to_string(), ..ModLine::default() });
                }
            }
        }
        if truthy(&json["foilVariation"]) || truthy(&json["isRelic"]) {
            let number = json["foilVariation"].as_u64().unwrap_or(0) as usize;
            let foil = number.checked_sub(1).and_then(|i| FOILS.get(i));
            item.foil_type = Some(foil.copied().unwrap_or("Rainbow").to_string());
        }

        check_item_text(&item.build_raw()).ok()?;
        item.rebuild(data);
        item.base_name.as_ref().filter(|b| data.bases.contains_key(*b))?;
        Some(item)
    }

    /// One of the JSON's `properties`: quality, jewel radius, defences and the like.
    fn read_property(&mut self, property: &Value) {
        let (Some(name), Some(value)) = (property["name"].as_str(), first_value(property)) else {
            return;
        };
        let base = self.base_name.as_deref();
        match name {
            "Quality" => self.quality = first_number(value),
            "Radius" => self.jewel_radius_label = Some(value.to_string()),
            "Limited to" => self.limit = value.parse().ok(),
            "Memory Strands" => self.memory_strands = value.parse().ok(),
            // Two-Toned Boots come in three kinds with one name: their defences tell which.
            "Evasion Rating" if base == Some(BOOTS_ES) => {
                self.base_name = Some(BOOTS_EVASION.into());
            }
            "Energy Shield" if base == Some(BOOTS_EVASION) => {
                self.base_name = Some(BOOTS_EVASION_ES.into());
            }
            _ if name.contains("Quality (") => {
                let kind = name
                    .split_once("Quality (")
                    .and_then(|(_, rest)| rest.strip_suffix(" Modifiers)"));
                self.catalyst = kind
                    .and_then(|k| CATALYST_MODIFIERS.iter().position(|m| *m == k))
                    .map(|i| i + 1);
                self.catalyst_quality = first_number(value);
            }
            _ if name.contains("Intangibility") => self.intangibility = first_number(value),
            _ => {}
        }
        if let "Energy Shield" | "Ward" | "Armour" | "Evasion Rating" = name {
            let key = name.replace(" Rating", "").replace(' ', "");
            let total: f64 = list(&property["values"])
                .iter()
                .filter_map(|v| v[0].as_str()?.parse::<f64>().ok())
                .sum();
            *self.armour_data.get_or_insert_default().entry(key).or_insert(0.0) += total;
        }
    }
}
