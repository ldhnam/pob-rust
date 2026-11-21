//! JSON shaping helpers: turn Lua's mixed tables into explicit, typed-friendly JSON, and write
//! JSON in a compact-but-diffable layout.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value as Json};

/// Lua code (run once per VM) defining `__pobexport_strip(t)`: a deep copy of `t` where every
/// function is replaced by a marker string naming its upstream source location, e.g.
/// `"<function Data/Skills/act_dex.lua:1234-1250>"`. Functions are calc logic that must be ported
/// by hand; the marker keeps them visible instead of silently dropping them.
pub const STRIP_FUNCTIONS_LUA: &str = r#"
function __pobexport_strip(t, seen)
    seen = seen or {}
    if seen[t] then return seen[t] end
    local r = {}
    seen[t] = r
    for k, v in pairs(t) do
        local tv = type(v)
        if tv == "function" then
            local info = debug.getinfo(v, "S")
            r[k] = string.format("<function %s:%d-%d>", info.short_src, info.linedefined, info.lastlinedefined)
        elseif tv == "table" then
            r[k] = __pobexport_strip(v, seen)
        else
            r[k] = v
        end
    end
    return r
end
"#;

/// Moves the positional part of a Lua mixed table (`{ "a", "b", x = 1 }`, exported as an object
/// with keys `"1"`, `"2"`, `"x"` or as a plain array) into an array field named `field`.
/// Holes become `null`. Values without a positional part are returned unchanged.
pub fn positional_to_field(v: Json, field: &str) -> Result<Json> {
    match v {
        Json::Array(items) => {
            let mut m = Map::new();
            m.insert(field.to_string(), Json::Array(items));
            Ok(Json::Object(m))
        }
        Json::Object(mut obj) => {
            let mut positional: BTreeMap<usize, Json> = BTreeMap::new();
            let int_keys: Vec<String> =
                obj.keys().filter(|k| k.parse::<usize>().is_ok()).cloned().collect();
            for k in int_keys {
                let idx: usize = k.parse().expect("filtered");
                if idx == 0 {
                    bail!("positional index 0 in mixed table");
                }
                positional.insert(idx, obj.remove(&k).expect("present"));
            }
            if !positional.is_empty() {
                if obj.contains_key(field) {
                    bail!("mixed table already has a `{field}` field");
                }
                let max = *positional.keys().next_back().expect("non-empty");
                let mut items = vec![Json::Null; max];
                for (i, val) in positional {
                    items[i - 1] = val;
                }
                obj.insert(field.to_string(), Json::Array(items));
            }
            Ok(Json::Object(obj))
        }
        other => Ok(other),
    }
}

/// Recursively finds mod tables (objects with `name`, `flags` and `keywordFlags`, which upstream's
/// `mod()` constructors always set; `type` can be missing in buggy upstream mods) and moves their
/// positional tags into a `tags` array.
pub fn normalize_mods(v: &mut Json) -> Result<()> {
    match v {
        Json::Array(items) => {
            for item in items {
                normalize_mods(item)?;
            }
        }
        Json::Object(obj) => {
            for child in obj.values_mut() {
                normalize_mods(child)?;
            }
            let is_mod = obj.contains_key("name")
                && obj.contains_key("flags")
                && obj.contains_key("keywordFlags");
            if is_mod {
                let taken = std::mem::take(v);
                *v = positional_to_field(taken, "tags")?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Converts a Lua set keyed by id (`{ [5] = true, [9] = true }`, exported as an object with
/// numeric string keys, or as an array when the ids happen to be `1..n`) into sorted names.
pub fn id_set_to_names(v: &Json, names: &BTreeMap<u64, String>) -> Result<Json> {
    let mut ids: Vec<u64> = Vec::new();
    match v {
        Json::Object(obj) => {
            for (k, val) in obj {
                if val != &Json::Bool(true) {
                    bail!("id set entry `{k}` is not `true`");
                }
                ids.push(k.parse().with_context(|| format!("id set key `{k}` is not a number"))?);
            }
        }
        Json::Array(items) => {
            for (i, val) in items.iter().enumerate() {
                if val != &Json::Bool(true) {
                    bail!("id set entry {} is not `true`", i + 1);
                }
                ids.push(i as u64 + 1);
            }
        }
        _ => bail!("expected an id set, got {v}"),
    }
    ids.sort_unstable();
    ids.iter().map(|id| lookup(names, *id)).collect::<Result<_>>().map(Json::Array)
}

/// Converts a Lua list of ids (`{ 3, 74, 1 }`) into names, keeping order.
pub fn id_list_to_names(v: &Json, names: &BTreeMap<u64, String>) -> Result<Json> {
    let items = v.as_array().with_context(|| format!("expected an id list, got {v}"))?;
    items
        .iter()
        .map(|x| lookup(names, x.as_u64().with_context(|| format!("id `{x}` is not a number"))?))
        .collect::<Result<_>>()
        .map(Json::Array)
}

fn lookup(names: &BTreeMap<u64, String>, id: u64) -> Result<Json> {
    names.get(&id).map(|n| Json::String(n.clone())).with_context(|| format!("unknown id {id}"))
}

/// Serializes JSON with keys sorted, 2-space indentation, and any array/object whose compact form
/// fits within `INLINE_WIDTH` characters kept on one line. This keeps big numeric tables (skill
/// levels, affix weights) small while diffs stay line-oriented.
pub fn to_diffable_string(v: &Json) -> String {
    let mut out = String::new();
    write_value(&mut out, v, 0);
    out.push('\n');
    out
}

const INLINE_WIDTH: usize = 120;

fn write_value(out: &mut String, v: &Json, indent: usize) {
    let compact = serde_json::to_string(v).expect("JSON values always serialize");
    if compact.len() + indent <= INLINE_WIDTH || !matches!(v, Json::Array(_) | Json::Object(_)) {
        out.push_str(&compact);
        return;
    }
    let pad = " ".repeat(indent + 2);
    match v {
        Json::Array(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&pad);
                write_value(out, item, indent + 2);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push(']');
        }
        Json::Object(obj) => {
            out.push_str("{\n");
            for (i, (k, item)) in obj.iter().enumerate() {
                out.push_str(&pad);
                out.push_str(&serde_json::to_string(k).expect("string key"));
                out.push_str(": ");
                write_value(out, item, indent + 2);
                out.push_str(if i + 1 < obj.len() { ",\n" } else { "\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push('}');
        }
        _ => unreachable!("scalars are written inline"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn positional_parts_move_to_field() {
        assert_eq!(
            positional_to_field(json!({"1": "a", "3": "c", "x": 1}), "lines").unwrap(),
            json!({"lines": ["a", null, "c"], "x": 1})
        );
        assert_eq!(positional_to_field(json!(["a"]), "lines").unwrap(), json!({"lines": ["a"]}));
        assert_eq!(positional_to_field(json!({"x": 1}), "lines").unwrap(), json!({"x": 1}));
    }

    #[test]
    fn mods_get_tags() {
        let mut v = json!({"list": [{"name": "Damage", "type": "MORE", "flags": 0, "keywordFlags": 0,
            "1": {"type": "Condition", "var": "X"}}]});
        normalize_mods(&mut v).unwrap();
        assert_eq!(v["list"][0]["tags"], json!([{"type": "Condition", "var": "X"}]));
    }

    #[test]
    fn id_sets_and_lists() {
        let names: BTreeMap<u64, String> =
            [(1, "Attack".to_string()), (2, "Spell".to_string()), (74, "AND".to_string())].into();
        assert_eq!(
            id_set_to_names(&json!({"2": true, "1": true}), &names).unwrap(),
            json!(["Attack", "Spell"])
        );
        assert_eq!(
            id_set_to_names(&json!([true, true]), &names).unwrap(),
            json!(["Attack", "Spell"])
        );
        assert_eq!(
            id_list_to_names(&json!([2, 1, 74]), &names).unwrap(),
            json!(["Spell", "Attack", "AND"])
        );
    }

    #[test]
    fn diffable_layout_inlines_small_values() {
        let v = json!({"b": [1, 2], "a": {"x": "y"}});
        assert_eq!(to_diffable_string(&v), "{\"a\":{\"x\":\"y\"},\"b\":[1,2]}\n");
    }
}
