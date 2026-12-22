//! `Data/ModCache.lua`: PoB's cache of parsed mod lines, `line -> { mods, leftover }`.
//!
//! Exported as the ModParser conformance fixture: every line must parse to exactly these mods.

use anyhow::{Context, Result, bail};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};
use serde_json::Value as Json;

use crate::datasets::{ExportedFiles, count_function_markers};
use crate::normalize;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    // Entries are `{ modList or nil, extra or nil }`; name the two slots so nil holes survive.
    let raw: Table = vm.eval(
        "load Data/ModCache",
        r#"local out = {}
        for line, entry in pairs(LoadModule("Data/ModCache")) do
            out[line] = { mods = entry[1], extra = entry[2] }
        end
        return __pobexport_strip(out)"#,
    )?;
    let mut cache = json::table_to_json(&raw)?;
    normalize::normalize_mods(&mut cache)?;
    let entries = cache.as_object_mut().context("ModCache is not a table")?;
    // `{ nil, nil }` entries (no mods, no leftover) become `[]` like any empty Lua table; write
    // them as `{}` so every entry has the same object shape.
    for entry in entries.values_mut() {
        if entry.as_array().is_some_and(Vec::is_empty) {
            *entry = Json::Object(Default::default());
        }
    }
    let n = entries.len();
    if count_function_markers(&cache) > 0 {
        bail!("ModCache contains Lua functions");
    }

    // Every file entry must be in PoB's runtime cache (which can hold more: lines parsed
    // during startup that weren't in the file).
    let missing: usize = vm.eval(
        "compare parseModCache",
        r#"local missing = 0
        for line in pairs(LoadModule("Data/ModCache")) do
            if modLib.parseModCache[line] == nil then missing = missing + 1 end
        end
        return missing"#,
    )?;
    if missing > 0 {
        bail!(
            "{missing} ModCache.lua lines are missing from upstream's runtime modLib.parseModCache"
        );
    }
    let parsed =
        cache.as_object().map_or(0, |m| m.values().filter(|e| e.get("mods").is_some()).count());
    eprintln!(
        "  modcache: {n} lines ({parsed} with mods), all present in upstream's runtime cache"
    );
    Ok(vec![(MODCACHE_FIXTURE.into(), cache)])
}

/// Where the ModParser conformance fixture goes (relative to the workspace root, not `data/`).
const MODCACHE_FIXTURE: &str = "crates/pob-modparser/tests/fixtures/modcache.json";
