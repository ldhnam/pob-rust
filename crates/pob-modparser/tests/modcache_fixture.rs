//! Checks the ModCache fixture itself: Path of Building's (PoB's) cache of parsed mod text,
//! exported to `tests/fixtures/modcache.json` by
//! `cargo run -p pob-export -- export --only modcache`.
//!
//! Every line must parse to exactly these mods and leftover text; `tests/conformance.rs` checks
//! that. This file only checks that the fixture is complete and well-formed. It reads mods as
//! `RawMod` (the untyped export format), so it doesn't depend on the parser.

use std::collections::BTreeMap;

use pob_data::raw::RawMod;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheEntry {
    /// Parsed mods; absent when PoB couldn't parse the line.
    mods: Option<Vec<RawMod>>,
    /// Text left over after parsing (absent when the whole line was consumed).
    extra: Option<String>,
}

#[test]
fn modcache_fixture_is_complete() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/modcache.json");
    let text = std::fs::read_to_string(path).unwrap();
    let cache: BTreeMap<String, CacheEntry> = serde_json::from_str(&text).unwrap();
    assert_eq!(cache.len(), 23277, "lines in upstream v2.68.1 Data/ModCache.lua");
    assert_eq!(cache.values().filter(|e| e.mods.is_some()).count(), 20383);

    let strength = &cache["+10 to Strength"];
    let mods = strength.mods.as_ref().unwrap();
    assert_eq!(mods[0].name, "Str");
    assert_eq!(mods[0].mod_type.as_deref(), Some("BASE"));
    assert_eq!(mods[0].value, Some(serde_json::json!(10)));
    assert_eq!(strength.extra, None, "fully parsed: nothing left over");

    // A line PoB can't parse: no mods, and the whole line (plus a trailing space) left over.
    let unparsed = &cache["(10-15)% increased Energy Shield Recharge Rate"];
    assert!(unparsed.mods.is_none());
    assert_eq!(unparsed.extra.as_deref(), Some("(10-15)% increased Energy Shield Recharge Rate "));
}
