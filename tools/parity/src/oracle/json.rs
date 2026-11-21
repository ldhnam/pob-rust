//! Canonical JSON conversion of Lua tables (sorted keys, stable number format).

use std::collections::HashSet;

use anyhow::{Result, bail};
use mlua::{Table, Value};
use serde_json::{Map, Number, Value as Json};

const MAX_DEPTH: usize = 32;

/// Converts a Lua table to JSON. Keys are stringified and sorted (serde_json's default map is a
/// BTreeMap). Functions, userdata and threads are skipped. Non-finite numbers become the strings
/// "inf", "-inf" and "nan" so they survive the round-trip.
///
/// Upstream's output tables sometimes reference live objects (items, skills, mod lists), which are
/// class instances with a metatable and may be cyclic. Those are not stats, so nested tables with a
/// metatable become `"<object>"` / `"<object:NAME>"`, and any remaining cycle becomes `"<cycle>"`.
pub fn table_to_json(t: &Table) -> Result<Json> {
    let mut seen = HashSet::new();
    let mut path = Vec::new();
    convert_table(t, &mut seen, &mut path)
}

fn convert_table(t: &Table, seen: &mut HashSet<usize>, path: &mut Vec<String>) -> Result<Json> {
    if path.len() > MAX_DEPTH {
        bail!("table nesting deeper than {MAX_DEPTH} at {}", path.join("."));
    }
    let id = t.to_pointer() as usize;
    if !seen.insert(id) {
        return Ok(Json::String("<cycle>".into()));
    }
    let mut map = Map::new();
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair?;
        let key = match &k {
            Value::String(s) => s.to_string_lossy(),
            Value::Integer(i) => i.to_string(),
            Value::Number(n) => format_number_key(*n),
            Value::Boolean(b) => b.to_string(),
            _ => continue,
        };
        path.push(key.clone());
        let converted = convert_value(&v, seen, path)?;
        path.pop();
        if let Some(j) = converted {
            map.insert(key, j);
        }
    }
    seen.remove(&id);
    Ok(Json::Object(map))
}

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

fn object_marker(t: &Table) -> Json {
    match t.raw_get::<Value>("name") {
        Ok(Value::String(name)) => Json::String(format!("<object:{}>", name.to_string_lossy())),
        _ => Json::String("<object>".into()),
    }
}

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

fn format_number_key(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
        (n as i64).to_string()
    } else {
        n.to_string()
    }
}
