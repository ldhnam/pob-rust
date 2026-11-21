//! Data exports: each dataset loads upstream's raw Lua data file(s) in the booted VM, converts the
//! result to JSON, checks it against upstream's in-memory `data` tables, and writes
//! `data/poe1/<name>.json`.
//!
//! We export the *raw* files (what upstream commits), not upstream's post-processed runtime state:
//! `Data.lua` mutates loaded tables (links gems to skills, adds generated gems, installs
//! metatables). That post-processing is reimplemented in `pob-data`.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};
use serde_json::Value as Json;

/// Output directory for exported data, relative to the workspace root.
pub const DATA_DIR: &str = "data/poe1";

/// One exportable dataset.
pub struct Dataset {
    /// Output name: written to `data/poe1/<name>.json`.
    pub name: &'static str,
    /// Loads the raw data and verifies it against upstream; returns the JSON to write.
    pub export: fn(&UpstreamVm) -> Result<Json>,
}

/// All datasets, in export order.
pub const DATASETS: &[Dataset] = &[Dataset { name: "gems", export: export_gems }];

/// Writes `value` as pretty JSON (keys sorted, trailing newline) to `data/poe1/<name>.json`, or in
/// check mode verifies the file already has exactly that content.
pub fn write_or_check(name: &str, value: &Json, check: bool) -> Result<PathBuf> {
    let path = pob_upstream::workspace_root().join(DATA_DIR).join(format!("{name}.json"));
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    if check {
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        if current != text {
            bail!("{} is out of date; run `cargo run -p pob-export -- export`", path.display());
        }
    } else {
        std::fs::create_dir_all(path.parent().expect("has parent"))?;
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(path)
}

/// `Data/Gems.lua`: gem items keyed by gem id (metadata path).
fn export_gems(vm: &UpstreamVm) -> Result<Json> {
    let raw: Table = vm.eval("load Data/Gems", r#"return LoadModule("Data/Gems")"#)?;
    let gems = json::table_to_json(&raw)?;
    let exported = gems.as_object().context("Gems.lua did not return a table of gems")?;

    // Upstream's runtime data.gems = the raw gems + Vaal "AltX"/"AltY" variants generated in
    // Data.lua's setupGem loop. Every raw gem must be there, and nothing else may be added.
    let runtime: Table = vm.eval("data.gems", "return data.gems")?;
    let mut generated = 0;
    for pair in runtime.pairs::<String, Table>() {
        let (id, _) = pair?;
        if exported.contains_key(&id) {
            continue;
        }
        if id.ends_with("AltX") || id.ends_with("AltY") {
            generated += 1;
        } else {
            bail!(
                "upstream data.gems has `{id}`, which is neither in Gems.lua nor a generated Alt gem"
            );
        }
    }
    let runtime_len = runtime.pairs::<String, Table>().count();
    if runtime_len != exported.len() + generated {
        bail!(
            "gem count mismatch: Gems.lua has {}, upstream data.gems has {runtime_len} ({generated} generated)",
            exported.len()
        );
    }
    eprintln!(
        "  gems: {} (upstream adds {generated} generated Vaal variants at load)",
        exported.len()
    );
    Ok(gems)
}
