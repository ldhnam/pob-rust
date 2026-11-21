//! Serde helpers for Lua-shaped JSON.

use std::collections::BTreeMap;

use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

/// Deserializes a map, also accepting `[]`: Lua has no distinct empty map, so an empty table is
/// exported as an empty array. (A visitor, not an untagged enum, so inner errors stay precise.)
pub fn map_or_empty<'de, D, V>(d: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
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
            if access.next_element::<IgnoredAny>()?.is_some() {
                return Err(de::Error::custom("expected a map, got a non-empty array"));
            }
            Ok(BTreeMap::new())
        }
    }

    d.deserialize_any(MapOrEmpty(PhantomData))
}

/// Deserializes a struct, also accepting `[]` (Lua's empty table) as `T::default()`.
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

/// Deserializes a list of ids written as strings or numbers (upstream data mixes both; Lua
/// doesn't distinguish them), as strings.
pub fn id_list<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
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
