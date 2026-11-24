//! Untrusted item text: size limits, and a stable random-input test that parsing, building mod
//! lists and writing back never panic (the fuzz target in `fuzz/` explores further).

use std::path::PathBuf;

use pob_items::{ItemData, ItemTextError, MAX_ITEM_LINES, MAX_ITEM_TEXT_BYTES, load_item_checked};

mod common;
use common::par_filter_map;

fn data() -> (ItemData, Vec<String>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
    let game = pob_data::GameData::load(&root).unwrap();
    let uniques = game.uniques.values().flatten().cloned().collect();
    (ItemData::from_game_data(&game), uniques)
}

#[test]
fn oversized_text_is_rejected() {
    let (data, _) = data();
    let long = "a".repeat(MAX_ITEM_TEXT_BYTES + 1);
    assert_eq!(
        load_item_checked(&long, Some("RARE"), false, &data).unwrap_err(),
        ItemTextError::TooLong(MAX_ITEM_TEXT_BYTES + 1)
    );
    let many = "x\n".repeat(MAX_ITEM_LINES);
    assert!(matches!(
        load_item_checked(&many, Some("RARE"), false, &data),
        Err(ItemTextError::TooManyLines(_))
    ));
    // The largest real unique fits easily.
    assert!(load_item_checked("Rarity: Normal\nIron Ring", None, false, &data).is_ok());
}

/// A small deterministic random generator (xorshift), so every run tests the same inputs.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Fragments that exercise the parser's special cases.
const FRAGMENTS: &[&str] = &[
    "Rarity: Rare",
    "Rarity: Magic",
    "Rarity: Unique",
    "Rarity: Gem",
    "Item Class: Viscera",
    "--------",
    "Corrupted",
    "Mirrored",
    "Split",
    "Shaper Item",
    "Foil Unique (Verdant)",
    "Sockets: R-G-B-W-A R",
    "Sockets: ",
    "Variant: One",
    "Selected Variant: 99999999",
    "Has Alt Variant: true",
    "Selected Alt Variant: 0",
    "Version: Old",
    "Selected Version: 7",
    "Selected Variant Group: 1=2",
    "{variant:1,2,999}+10 to Strength",
    "{group:1}{variant:1}x",
    "{version:3}{tags:life}+(10-20) to maximum Life",
    "{range:5}(1-2)% increased Damage",
    "{range:-3}Adds (1-2) to (3-4) Fire Damage",
    "{corruptedRange:9}+(5-10) to Dexterity",
    "Implicits: 99999",
    "Implicits: -1",
    "Prefix: {range:0.5,0.9}IncreasedLife1",
    "Suffix: {fractured}None",
    "Crafted: true",
    "Catalyst: Prismatic",
    "CatalystQuality: 900",
    "Quality: 1e308",
    "Quality (Attack Modifiers): +20%",
    "Radius: Variable",
    "Radius: Large",
    "Limited to: 3",
    "Requires Level 999",
    "LevelReq: 1e9",
    "Requires Class Witch",
    "Cluster Jewel Node Count: 999",
    "Cluster Jewel Skill: nope",
    "Item Level: 86",
    "{ Prefix Modifier \"Hale\" (Tier: 1) - Life }",
    "{ Unique Modifier }",
    "{ }",
    "+10(5-15) to Strength",
    "25(10-40)% increased Armour",
    "(Fire-Ice) Damage",
    "+1000000000 to Socket Count",
    "Has 1000000000 Abyssal Sockets",
    "Has no Sockets",
    "Cannot roll Caster Modifiers",
    "+2 Prefix Modifiers allowed",
    "100% increased Explicit Modifier magnitudes",
    "Two-Toned Boots",
    "Superior Iron Ring",
    "Energy Blade",
    "Unidentified",
    "(reminder text",
    "Grants Level 20 Summon Raging Spirit",
    "\u{2013}5 to \u{e4}rmour <b>bold</b>",
    "",
];

fn mutate(rng: &mut Rng, base: &str) -> String {
    let mut lines: Vec<String> = base.lines().map(str::to_string).collect();
    for _ in 0..1 + rng.below(6) {
        if lines.is_empty() {
            lines.push(String::new());
        }
        let i = rng.below(lines.len());
        match rng.below(7) {
            0 => {
                lines.remove(i);
            }
            1 => lines.insert(i, FRAGMENTS[rng.below(FRAGMENTS.len())].to_string()),
            2 => {
                let dup = lines[i].clone();
                lines.insert(i, dup);
            }
            3 => {
                let j = rng.below(lines.len());
                lines.swap(i, j);
            }
            4 => {
                // Cut a line at a random character.
                let chars: Vec<char> = lines[i].chars().collect();
                let cut = rng.below(chars.len() + 1);
                lines[i] = chars[..cut].iter().collect();
            }
            5 => lines[i].push_str(&format!("{}", rng.next() as i64)),
            _ => lines[i] = format!("{{{}}}{}", FRAGMENTS[rng.below(FRAGMENTS.len())], lines[i]),
        }
    }
    lines.join("\n")
}

#[test]
fn random_item_text_never_panics() {
    let (data, uniques) = data();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let rarities = [None, Some("RARE"), Some("UNIQUE"), Some("MAGIC"), Some("NORMAL")];
    // The inputs come from one random sequence, so they are made first (in order, so they stay
    // the same on every run) and then checked in parallel.
    let cases: Vec<(usize, String, Option<&str>)> = (0..1000)
        .map(|case| {
            let text = if case % 3 == 0 {
                // Fragments only.
                (0..1 + rng.below(12))
                    .map(|_| FRAGMENTS[rng.below(FRAGMENTS.len())])
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                let base = &uniques[rng.below(uniques.len())];
                mutate(&mut rng, &format!("Rarity: UNIQUE\n{base}"))
            };
            (case, text, rarities[rng.below(rarities.len())])
        })
        .collect();
    par_filter_map(&cases, |(case, text, rarity)| {
        let item = load_item_checked(text, *rarity, case % 2 == 0, &data).expect("within limits");
        // Writing back, and parsing what was written, must not panic either.
        let again = item.build_raw();
        let _ = load_item_checked(&again, None, false, &data);
        None::<()>
    });
}

/// Inputs the fuzzer found where a line holds many numbers. PoB tries every subset of them to
/// find the scalable line (2^n tries), which took up to 50 seconds before the try budget.
#[test]
fn many_numbers_in_a_line_parse_quickly() {
    let (data, _) = data();
    let inputs = [
        "@0\n(\n0\x008\x008\x00\x00\n(\n0\x008\x008\x00\x007\x00 7\x00 8H 88H 884\x008\x00\x007\x00 7\x00 8H  8H84\x007\x00 7 8H87",
        "@0\n(\n0\x008\x008\x00\x00\x00\x1b 8\x008\x008\x00\x000\x000\x008\x008\x00\x00\x00\x1b 8\x008\x008\x00\x000\x00\x1b 8H\x1b 8H \n\n+1\n(\n\n4",
        "@0\n(\n0\x008\x008\x00\x00\n(\n0\x008\x008\x00\x007\x00 7\x00 8H 88H 884\x008\x00\x007\x00 7\x00 8H  8H84\x00 8H87",
    ];
    let start = std::time::Instant::now();
    // The fuzz target tried three rarities; the slow search doesn't depend on rarity, so one
    // is enough here.
    for text in inputs {
        if let Ok(item) = load_item_checked(text, None, true, &data) {
            let _ = load_item_checked(&item.build_raw(), None, false, &data);
        }
    }
    // Generous for debug builds; each input took 10–50 s in release builds before the fix.
    assert!(start.elapsed().as_secs() < 20, "took {:?}", start.elapsed());
}
