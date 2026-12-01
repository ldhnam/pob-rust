//! The mod parser: turns a line of mod text from an item, the passive tree or a skill (e.g.
//! "10% increased Fire Damage") into [`pob_mods::Mod`]s. A *mod* (modifier) is one effect.
//!
//! It is a port of Path of Building's (PoB's) Lua module `ModParser`. [`generated::tables`]
//! holds that module's pattern tables, exported by `pob-export codegen`, and [`parse_line`] runs
//! the pipeline: it scans the tables for the best match (`scan`) and builds mods from the parts.
//! Many table entries are Lua functions; they were transpiled to Rust
//! (`generated::functions`) and run on the small Lua-like runtime in [`lua_rt`]. If one of
//! them fails, the line returns [`Unported`].

// `#[doc(hidden)]`: public so tests and examples can use it, but left out of the docs.
#[doc(hidden)]
pub mod conformance;
pub mod dsl;
pub mod generated;
pub mod helpers;
mod lua;
pub mod lua_rt;
mod parse;
mod scan;
mod tables;

// Re-exports, so callers can write `pob_modparser::parse_line` instead of the module path.
pub use lua::tonumber;
pub use parse::{
    JewelFunc, JewelNode, ParseStats, Parsed, Unported, extra_jewel_func, jewel_func, parse_line,
    parse_mod, parse_mod_ordered,
};
pub use tables::{mods_from_json, normalize_lua_mods};

#[cfg(test)]
mod tests {
    use super::generated::tables;

    #[test]
    fn table_sizes_match_upstream() {
        for t in tables::ALL {
            assert_eq!(t.data.len() + t.functions.len(), t.upstream_count, "{}", t.name);
            assert!(
                t.data.windows(2).all(|w| w[0].0 < w[1].0),
                "{} data is sorted and unique",
                t.name
            );
        }
        assert_eq!(tables::ALL.len(), 22);
        assert_eq!(tables::FORM_LIST.upstream_count, 85);
        assert_eq!(tables::SPECIAL_MOD_LIST.upstream_count, 3182);
        assert_eq!(tables::JEWEL_FUNC_LIST.data.len(), 0, "jewel funcs are all functions (T3.7)");
    }

    #[test]
    fn values_are_json() {
        for t in tables::ALL {
            for (k, v) in t.data {
                serde_json::from_str::<serde_json::Value>(v)
                    .unwrap_or_else(|e| panic!("{}[{k:?}]: {e}", t.name));
            }
        }
        for a in [tables::NEARBY_REWRITES, tables::DAMAGE_TYPE_LIST] {
            assert!(serde_json::from_str::<serde_json::Value>(a).unwrap().is_array());
        }
    }

    #[test]
    fn spot_checks() {
        let get = |t: &tables::Table, k: &str| {
            t.data
                .iter()
                .find(|(p, _)| *p == k)
                .map(|(_, v)| serde_json::from_str::<serde_json::Value>(v).unwrap())
        };
        assert_eq!(get(&tables::FORM_LIST, "^(%d+)%% increased"), Some(serde_json::json!("INC")));
        assert_eq!(get(&tables::MOD_NAME_LIST, "strength"), Some(serde_json::json!("Str")));
        assert_eq!(
            get(&tables::MOD_NAME_LIST, "strength and dexterity"),
            Some(serde_json::json!(["Str", "Dex", "StrDex"]))
        );
        // Keystones are added as `^name$`; a later loop over gems adds skill-specific entries.
        // Spot-check one of each.
        assert!(
            get(&tables::SPECIAL_MOD_LIST, "^fireball fires an additional projectile").is_some()
        );
        assert!(get(&tables::SPECIAL_MOD_LIST, "^resolute technique$").is_some());
    }

    #[test]
    fn every_pattern_compiles() {
        // Our Lua pattern matcher must accept every pattern in PoB's tables (searched the way
        // `scan` does).
        let mut bad = Vec::new();
        for t in tables::ALL {
            let patterns = t.data.iter().map(|(p, _)| *p).chain(t.functions.iter().copied());
            for p in patterns {
                if let Err(e) = pob_lua_pattern::find(b"", p.as_bytes(), 1, false) {
                    bad.push(format!("{}[{p:?}]: {e}", t.name));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }
}
