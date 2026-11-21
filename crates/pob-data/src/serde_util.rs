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
}
