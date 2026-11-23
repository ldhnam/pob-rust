//! Serde helpers for JSON that came out of Lua tables.
//!
//! Path of Building stores its data as Lua tables. Lua has no separate "empty map" value, so an
//! empty table is exported as `[]` even where a map is expected. Lua also doesn't care whether an
//! id is a string or a number. These helpers let our strict types accept both shapes. They are
//! used through `#[serde(deserialize_with = "...")]` on individual fields.

use std::collections::BTreeMap;

use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

/// Deserializes a map, and also accepts `[]` as an empty map.
///
/// Lua has no separate empty map, so an empty table is exported as an empty array. A non-empty
/// array is still an error.
///
/// It uses a serde *visitor* (an object whose `visit_*` methods serde calls for each JSON shape)
/// rather than an untagged enum. With an untagged enum, serde would replace an error inside a
/// value with a vague "did not match any variant", while the visitor keeps the precise message.
/// The lifetime `'de` is the lifetime of the input being parsed; serde threads it through so
/// values may borrow from the input.
pub fn map_or_empty<'de, D, V>(d: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
    // `PhantomData<V>` lets the struct mention `V` without storing a value of that type.
    struct MapOrEmpty<V>(PhantomData<V>);

    impl<'de, V: Deserialize<'de>> Visitor<'de> for MapOrEmpty<V> {
        type Value = BTreeMap<String, V>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map or an empty array")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
            let mut map = BTreeMap::new();
            while let Some((k, v)) = access.next_entry::<String, V>()? {
                map.insert(k, v);
            }
            Ok(map)
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
            // Peek at the first element, skipping its value: any element means a non-empty array.
            if access.next_element::<IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("expected a map, got a non-empty array"));
            }
            Ok(BTreeMap::new())
        }
    }

    // `deserialize_any` lets the input decide which `visit_*` method runs (JSON is
    // self-describing, so the parser knows whether it sees a map or an array).
    d.deserialize_any(MapOrEmpty(PhantomData))
}

/// Like [`struct_or_empty`], for an optional field: a present key (even `[]`) gives `Some`, and
/// `null` (how MessagePack stores `None`) gives `None`. Pair it with `#[serde(default)]` so a
/// missing key gives `None` too.
pub fn opt_struct_or_empty<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    // A one-field wrapper lets serde's own `Option` handling decide between `None` and a value,
    // then reads the value with `struct_or_empty`. `bound` tells the derive which trait bounds
    // `T` needs, since the field uses a custom function.
    #[derive(Deserialize)]
    #[serde(bound(deserialize = "T: Deserialize<'de> + Default"))]
    struct Wrap<T>(#[serde(deserialize_with = "struct_or_empty")] T);
    Option::<Wrap<T>>::deserialize(d).map(|o| o.map(|w| w.0))
}

/// Deserializes a struct, and also accepts `[]` (Lua's empty table) as `T::default()`.
///
/// Works like [`map_or_empty`]. For a map, it hands the map back to `T`'s own `Deserialize`
/// impl, so `T`'s field rules (such as `deny_unknown_fields`) still apply.
pub fn struct_or_empty<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    struct StructOrEmpty<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de> + Default> Visitor<'de> for StructOrEmpty<T> {
        type Value = T;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map or an empty array")
        }

        fn visit_map<A: MapAccess<'de>>(self, access: A) -> Result<T, A::Error> {
            T::deserialize(de::value::MapAccessDeserializer::new(access))
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> Result<T, A::Error> {
            if access.next_element::<IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("expected a map, got a non-empty array"));
            }
            Ok(T::default())
        }
    }

    d.deserialize_any(StructOrEmpty(PhantomData))
}

/// Deserializes a list of ids, each written as a string or a number, into strings.
///
/// PoB's data mixes both forms because Lua doesn't care about the difference.
pub fn id_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    // `untagged`: serde tries each variant in order and keeps the first that fits, with no
    // tag field in the JSON saying which one it is.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Text(String),
        Number(u64),
    }
    let ids = Vec::<Id>::deserialize(d)?;
    Ok(ids
        .into_iter()
        .map(|id| match id {
            Id::Text(s) => s,
            Id::Number(n) => n.to_string(),
        })
        .collect())
}

// `#[cfg(test)]` compiles this module only for `cargo test`.
#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct T {
        #[serde(default, deserialize_with = "map_or_empty")]
        m: BTreeMap<String, bool>,
    }

    #[test]
    fn accepts_maps_and_empty_arrays() {
        let t: T = serde_json::from_str(r#"{"m": {"a": true}}"#).unwrap();
        assert_eq!(t.m.len(), 1);
        let t: T = serde_json::from_str(r#"{"m": []}"#).unwrap();
        assert!(t.m.is_empty());
        let t: T = serde_json::from_str(r#"{}"#).unwrap();
        assert!(t.m.is_empty());
        assert!(serde_json::from_str::<T>(r#"{"m": [1]}"#).is_err());
    }

    #[derive(Deserialize)]
    struct Ids {
        #[serde(deserialize_with = "id_list")]
        ids: Vec<String>,
    }

    #[test]
    fn id_lists_accept_strings_and_numbers() {
        let v: Ids = serde_json::from_str(r#"{"ids": ["12", 34]}"#).unwrap();
        assert_eq!(v.ids, ["12", "34"]);
    }

    #[derive(Deserialize, Default, Debug, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct Inner {
        a: Option<u32>,
    }

    #[derive(Deserialize)]
    struct S {
        #[serde(default, deserialize_with = "struct_or_empty")]
        inner: Inner,
    }

    #[test]
    fn struct_accepts_maps_and_empty_arrays() {
        let s: S = serde_json::from_str(r#"{"inner": {"a": 1}}"#).unwrap();
        assert_eq!(s.inner, Inner { a: Some(1) });
        let s: S = serde_json::from_str(r#"{"inner": []}"#).unwrap();
        assert_eq!(s.inner, Inner::default());
        assert!(serde_json::from_str::<S>(r#"{"inner": {"b": 1}}"#).is_err(), "inner errors kept");
    }
}
