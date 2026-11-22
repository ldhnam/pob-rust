//! Rust versions of the SimpleGraphic host functions PoB needs in headless mode.
//!
//! SimpleGraphic is the C++ host program that normally runs Path of Building (PoB) and gives its
//! Lua code functions like `Inflate` and `GetTime`. PoB's `_SimpleGraphic.def.lua` defines them as
//! stubs (e.g. `Inflate` returns ""), which breaks build codes and timeless jewel data. [`install`]
//! puts real versions into the Lua globals after the stubs load.

use std::io::{Read, Write};
use std::path::Path;
use std::time::{Instant, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::{GzEncoder, ZlibEncoder};
use mlua::{Lua, MultiValue, Result as LuaResult, Table, Value};

/// Installs the host functions into the Lua globals, replacing PoB's stubs.
///
/// Each `lua.create_function` wraps a Rust closure so Lua can call it. mlua converts the Lua
/// arguments into the closure's parameter types and the returned tuple back into Lua values.
pub fn install(lua: &Lua, verbose: bool) -> LuaResult<()> {
    let g = lua.globals();
    let start = Instant::now();

    // `move` copies `start` into the closure, so the closure owns it and can outlive this function.
    g.set("GetTime", lua.create_function(move |_, ()| Ok(start.elapsed().as_millis() as f64))?)?;

    // Returns `(data, nil)` on success or `(nil, error)` on failure, like the real host function.
    // Data starting with the gzip magic bytes 1f 8b is gzip; anything else is treated as zlib.
    g.set(
        "Inflate",
        lua.create_function(|lua, data: mlua::LuaString| {
            let bytes = data.as_bytes();
            let mut out = Vec::new();
            let res = if bytes.starts_with(&[0x1f, 0x8b]) {
                GzDecoder::new(&bytes[..]).read_to_end(&mut out)
            } else {
                ZlibDecoder::new(&bytes[..]).read_to_end(&mut out)
            };
            match res {
                Ok(_) => Ok((Some(lua.create_string(&out)?), None)),
                Err(e) => Ok((None, Some(e.to_string()))),
            }
        })?,
    )?;

    // Compresses with zlib, or with gzip when the second argument is true.
    g.set(
        "Deflate",
        lua.create_function(|lua, (data, is_gzip): (mlua::LuaString, Option<bool>)| {
            let bytes = data.as_bytes();
            let out = if is_gzip.unwrap_or(false) {
                let mut enc = GzEncoder::new(Vec::new(), Compression::default());
                enc.write_all(&bytes).and_then(|_| enc.finish())
            } else {
                let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
                enc.write_all(&bytes).and_then(|_| enc.finish())
            };
            match out {
                Ok(out) => Ok((Some(lua.create_string(&out)?), None)),
                Err(e) => Ok((None, Some(e.to_string()))),
            }
        })?,
    )?;

    // Backing function for the Lua-side `NewFileSearch` shim (see `STAGE2_SHIMS` in driver.rs).
    g.set(
        "__pob_list_files",
        lua.create_function(|lua, (spec, find_dirs): (String, Option<bool>)| {
            list_files(lua, &spec, find_dirs.unwrap_or(false))
        })?,
    )?;

    // Keep stdout clean for JSON: send PoB's `print` output to stderr when verbose, else drop it.
    let log = lua.create_function(move |_, args: MultiValue| {
        if verbose {
            let parts: Vec<String> = args.iter().map(display_value).collect();
            eprintln!("[upstream] {}", parts.join("\t"));
        }
        Ok(())
    })?;
    g.set("print", log)?;

    Ok(())
}

/// Formats one Lua value the way Lua's `print` would, roughly.
fn display_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.to_string_lossy(),
        Value::Nil => "nil".into(),
        Value::Boolean(b) => b.to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => n.to_string(),
        other => format!("<{}>", other.type_name()),
    }
}

/// Lists files (or directories) matching `spec`, sorted by name.
///
/// `spec` is `dir/pattern`, where the pattern may use `*` and `?` wildcards. Returns a Lua array of
/// `{ name, size, mtime }` tables; a missing directory gives an empty array.
fn list_files(lua: &Lua, spec: &str, find_dirs: bool) -> LuaResult<Table> {
    let result = lua.create_table()?;
    let (dir, pattern) = match spec.rfind(['/', '\\']) {
        Some(i) => (&spec[..i], &spec[i + 1..]),
        None => (".", spec),
    };
    let dir = if dir.is_empty() { "/" } else { dir };
    let Ok(entries) = std::fs::read_dir(Path::new(dir)) else {
        return Ok(result);
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "." || name == ".." || !wildcard_match(pattern, &name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() != find_dirs {
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64());
        found.push((name, meta.len() as f64, mtime));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    for (i, (name, size, mtime)) in found.into_iter().enumerate() {
        let t = lua.create_table()?;
        t.set("name", name)?;
        t.set("size", size)?;
        t.set("mtime", mtime)?;
        result.set(i + 1, t)?;
    }
    Ok(result)
}

/// Case-insensitive `*`/`?` wildcard match (SimpleGraphic uses Windows-style file search).
fn wildcard_match(pattern: &str, name: &str) -> bool {
    // A nested helper that matches recursively: `*` tries every possible length of the rest of
    // `name`, `?` eats exactly one character.
    fn rec(p: &[char], n: &[char]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some(('*', rest)) => (0..=n.len()).any(|i| rec(rest, &n[i..])),
            Some(('?', rest)) => !n.is_empty() && rec(rest, &n[1..]),
            Some((c, rest)) => {
                n.first().is_some_and(|x| x.eq_ignore_ascii_case(c)) && rec(rest, &n[1..])
            }
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    rec(&p, &n)
}

#[cfg(test)]
mod tests {
    use super::wildcard_match;

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.xml", "Build.XML"));
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("Glorious*.zip.part?", "GloriousVanity.zip.part0"));
        assert!(!wildcard_match("*.xml", "build.lua"));
        assert!(wildcard_match("exact.bin", "exact.bin"));
    }
}
