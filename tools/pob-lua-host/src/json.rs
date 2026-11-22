//! Canonical JSON conversion of Lua tables (sorted keys, stable number format).
//!
//! [`table_to_json`] is the entry point. It walks the table recursively, detects cycles and
//! decides per table whether it is a JSON array or an object. The output is stable, so it can be
//! committed as fixtures and diffed.

use std::collections::HashSet;

use anyhow::{Result, bail};
use mlua::{Table, Value};
use serde_json::{Map, Number, Value as Json};

/// Deepest table nesting we convert before giving up with an error.
const MAX_DEPTH: usize = 32;

/// Converts a Lua table to JSON.
///
/// - A table whose keys are exactly `1..=n` (a Lua sequence) becomes a JSON array; an empty table
///   becomes `[]`.
/// - Any other table becomes an object with stringified keys, sorted (serde_json's default map is
///   a BTreeMap), so output is deterministic.
/// - Functions, userdata and threads are skipped. Non-finite numbers become the strings "inf",
///   "-inf" and "nan" so they survive the round-trip.
///
/// PoB's output tables sometimes reference live objects (items, skills, mod lists), which are
/// class instances with a metatable and may be cyclic. Those are not stats, so nested tables with
/// a metatable become `"<object>"` / `"<object:NAME>"`, and any remaining cycle becomes
/// `"<cycle>"`.
pub fn table_to_json(t: &Table) -> Result<Json> {
    let mut seen = HashSet::new();
    let mut path = Vec::new();
    convert_table(t, &mut seen, &mut path)
}

/// Converts one plain table.
///
/// `seen` holds the addresses of the tables on the current path, to spot cycles. `path` holds the
/// keys walked so far, for error messages.
fn convert_table(t: &Table, seen: &mut HashSet<usize>, path: &mut Vec<String>) -> Result<Json> {
    if path.len() > MAX_DEPTH {
        bail!("table nesting deeper than {MAX_DEPTH} at {}", path.join("."));
    }
    let id = t.to_pointer() as usize;
    if !seen.insert(id) {
        return Ok(Json::String("<cycle>".into()));
    }
    // Keys are converted to plain Rust values right away: holding mlua handles for every key of a
    // large table (tens of thousands of affixes) would exhaust the Lua stack.
    let mut entries: Vec<(Key, Json)> = Vec::new();
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair?;
        let Some(key) = Key::from_lua(&k) else { continue };
        drop(k);
        path.push(key.to_string());
        let converted = convert_value(&v, seen, path)?;
        path.pop();
        if let Some(j) = converted {
            entries.push((key, j));
        }
    }
    seen.remove(&id);

    if let Some(array) = as_sequence(&entries) {
        return Ok(Json::Array(array));
    }
    let mut map = Map::new();
    for (k, j) in entries {
        map.insert(k.to_string(), j);
    }
    Ok(Json::Object(map))
}

/// A table key, detached from the Lua state.
enum Key {
    Index(i64),
    Name(String),
}

impl Key {
    /// Detaches a Lua key. Whole-number floats become indexes; other keys become names.
    /// Returns `None` for key types JSON can't express (tables, functions).
    fn from_lua(k: &Value) -> Option<Key> {
        Some(match k {
            Value::String(s) => Key::Name(s.to_string_lossy()),
            Value::Integer(i) => Key::Index(*i),
            Value::Number(n) if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 => {
                Key::Index(*n as i64)
            }
            Value::Number(n) => Key::Name(n.to_string()),
            Value::Boolean(b) => Key::Name(b.to_string()),
            _ => return None,
        })
    }
}

/// Implementing `Display` gives `Key` a `to_string()` method, used for object keys and paths.
impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Key::Index(i) => write!(f, "{i}"),
            Key::Name(s) => f.write_str(s),
        }
    }
}

/// If every key is an integer and together they are exactly `1..=n`, returns the values in order.
fn as_sequence(entries: &[(Key, Json)]) -> Option<Vec<Json>> {
    let n = entries.len();
    let mut slots: Vec<Option<&Json>> = vec![None; n];
    for (k, j) in entries {
        let Key::Index(idx) = k else { return None };
        let idx = *idx;
        if idx < 1 || idx as usize > n || slots[idx as usize - 1].is_some() {
            return None;
        }
        slots[idx as usize - 1] = Some(j);
    }
    // Collecting an iterator of `Option`s into `Option<Vec<_>>` gives `None` if any slot is empty.
    slots.into_iter().map(|s| s.cloned()).collect()
}

/// Converts one value. Returns `Ok(None)` for values JSON can't hold (functions, userdata).
fn convert_value(
    v: &Value,
    seen: &mut HashSet<usize>,
    path: &mut Vec<String>,
) -> Result<Option<Json>> {
    Ok(Some(match v {
        Value::Nil => Json::Null,
        Value::Boolean(b) => Json::Bool(*b),
        Value::Integer(i) => Json::Number((*i).into()),
        Value::Number(n) => number(*n),
        Value::String(s) => Json::String(s.to_string_lossy()),
        Value::Table(t) if t.metatable().is_some() => object_marker(t),
        Value::Table(t) => convert_table(t, seen, path)?,
        _ => return Ok(None),
    }))
}

/// The placeholder for a class instance: `"<object:NAME>"` if it has a `name` field.
fn object_marker(t: &Table) -> Json {
    match t.raw_get::<Value>("name") {
        Ok(Value::String(name)) => Json::String(format!("<object:{}>", name.to_string_lossy())),
        _ => Json::String("<object>".into()),
    }
}

/// Converts a Lua number. Whole numbers below 2^53 become JSON integers, so `3.0` prints as `3`.
fn number(n: f64) -> Json {
    if n.is_nan() {
        Json::String("nan".into())
    } else if n.is_infinite() {
        Json::String(if n > 0.0 { "inf" } else { "-inf" }.into())
    } else if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
        Json::Number(Number::from(n as i64))
    } else {
        Number::from_f64(n).map_or(Json::Null, Json::Number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mlua::Lua;

    fn conv(code: &str) -> Json {
        let lua = Lua::new();
        let t: Table = lua.load(code).eval().unwrap();
        table_to_json(&t).unwrap()
    }

    #[test]
    fn sequences_become_arrays() {
        assert_eq!(conv("return { 'a', 'b', 'c' }"), serde_json::json!(["a", "b", "c"]));
        assert_eq!(conv("return {}"), serde_json::json!([]));
        assert_eq!(conv("return { { 1, 2 }, { x = 1 } }"), serde_json::json!([[1, 2], { "x": 1 }]));
    }

    #[test]
    fn mixed_and_sparse_tables_become_objects() {
        assert_eq!(
            conv("return { 'line', type = 'Suffix' }"),
            serde_json::json!({ "1": "line", "type": "Suffix" })
        );
        assert_eq!(
            conv("return { [1] = 'a', [3] = 'c' }"),
            serde_json::json!({ "1": "a", "3": "c" })
        );
    }

    #[test]
    fn special_numbers_and_objects() {
        assert_eq!(
            conv("return { a = 1/0, b = -1/0, c = 1.5, d = 3 }"),
            serde_json::json!({ "a": "inf", "b": "-inf", "c": 1.5, "d": 3 })
        );
        assert_eq!(
            conv("local o = setmetatable({ name = 'X' }, {}) return { o = o }"),
            serde_json::json!({ "o": "<object:X>" })
        );
    }

    #[test]
    fn cycles_are_marked() {
        assert_eq!(
            conv("local t = {} t.self = t return t"),
            serde_json::json!({ "self": "<cycle>" })
        );
    }
}
