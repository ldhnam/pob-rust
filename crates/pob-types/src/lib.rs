//! Small shared types used by every other crate in the workspace.
//!
//! A *mod* (modifier) is one effect, like "+10 to Strength". This crate holds the pieces that
//! describe mods and skills: flag sets ([`ModFlags`], [`KeywordFlags`]), skill types
//! ([`SkillType`], [`SkillTypes`]), skill flags ([`SkillFlag`], [`SkillFlags`]), skill data
//! keys ([`SkillDataKey`]), the [`ModType`] enum, ids like [`ActorId`], and interned string keys
//! ([`ModName`], [`StatKey`], [`Var`]). The flags, skill types and skill data keys are generated
//! from Path of Building's Lua code and data (see [`generated`]), so don't edit them by hand.

// Not used by code: it keeps the dependencies' features the same in every build.
#[cfg(not(target_arch = "wasm32"))]
use shared_features as _;

mod flag_names;
pub mod generated;
mod ids;
mod intern;
mod mod_type;
// Only compiled when the crate is built with the `serde` feature turned on.
#[cfg(feature = "serde")]
mod serde_impls;
mod skill_flags;
mod skill_types;

pub use generated::flags::{KeywordFlags, ModFlags, SKILL_TYPE_COUNT, SkillType};
pub use generated::skill_names::{SKILL_DATA_KEY_COUNT, SKILL_FLAG_COUNT, SkillDataKey, SkillFlag};
pub use ids::{ActorId, ItemId, NodeId};
pub use intern::{ModName, StatKey, Var};
pub use mod_type::ModType;
pub use skill_flags::SkillFlags;
pub use skill_types::SkillTypes;

// `#[cfg(test)]` compiles this module only for `cargo test`.
#[cfg(test)]
mod tests {
    use super::*;

    // Spot checks against the flag values in PoB v2.69.0. If PoB renumbers them, the
    // regenerated code changes and these tests flag it for review.
    #[test]
    fn mod_flags_match_upstream() {
        assert_eq!(ModFlags::Attack.bits(), 0x0000_0001);
        assert_eq!(ModFlags::Spell.bits(), 0x0000_0002);
        assert_eq!(ModFlags::Melee.bits(), 0x0000_0100);
        assert_eq!(ModFlags::SourceMask, ModFlags::Area | ModFlags::Projectile);
        assert_eq!(ModFlags::WeaponMask.bits(), 0x2fff_0000);
        assert_eq!(ModFlags::from_name("MeleeHit"), Some(ModFlags::MeleeHit));
    }

    #[test]
    fn keyword_flags_match_upstream() {
        assert_eq!(KeywordFlags::Aura.bits(), 0x0000_0001);
        assert_eq!(KeywordFlags::Hit.bits(), 0x0004_0000);
        assert_eq!(KeywordFlags::MatchAll.bits(), 0x4000_0000);
    }

    #[test]
    fn skill_types_match_upstream() {
        assert_eq!(SkillType::Attack as u8, 1);
        assert_eq!(SkillType::Spell as u8, 2);
        assert_eq!(SkillType::AND as u8, 74);
        assert_eq!(SKILL_TYPE_COUNT, 135);
        assert_eq!(SkillType::from_name("Projectile"), Some(SkillType::Projectile));
        assert_eq!(SkillType::Projectile.name(), "Projectile");
        for (i, t) in SkillType::ALL.iter().enumerate() {
            assert_eq!(*t as usize, i + 1, "ALL must be ordered by id");
        }
    }

    #[test]
    fn interning_returns_the_same_key_for_the_same_string() {
        let a = ModName::new("Life");
        let b = ModName::from("Life");
        assert_eq!(a, b);
        assert_eq!(a.as_str(), "Life");
        assert_eq!(a, "Life");
        assert_ne!(a, ModName::new("Mana"));
        assert_eq!(ModName::get("Life"), Some(a));
        assert_eq!(format!("{a}"), "Life");
        assert_eq!(format!("{a:?}"), "ModName(\"Life\")");
    }

    #[test]
    fn get_does_not_intern() {
        // (Counts can't be compared: other tests intern keys in parallel.)
        let s = "pob-types test: never interned";
        assert_eq!(StatKey::get(s), None);
        assert_eq!(StatKey::get(s), None);
    }

    #[test]
    fn key_types_have_separate_dense_tables() {
        let name = ModName::new("pob-types test: shared string");
        let var = Var::new("pob-types test: shared string");
        assert_eq!(name.as_str(), var.as_str());
        // Keys index dense tables: every index is below the count.
        assert!(name.index() < ModName::count());
        assert!(var.index() < Var::count());
        let stat = StatKey::new("pob-types test: dense");
        let names: Vec<&str> = (0..StatKey::count()).map(|_| "").collect();
        assert!(stat.index() < names.len());
    }

    #[test]
    fn composed_keys_intern_like_any_other() {
        // PoB builds keys at runtime by joining strings, e.g. "Multiplier:" + var.
        let var = Var::new("DamageDoubled");
        let composed = ModName::new(&format!("Multiplier:{var}"));
        assert_eq!(composed, ModName::new("Multiplier:DamageDoubled"));
        assert_eq!(StatKey::new(&format!("{}MinBase", "Fire")).as_str(), "FireMinBase");
    }

    #[test]
    fn interning_is_thread_safe() {
        fn assert_send_sync_copy<T: Send + Sync + Copy>() {}
        assert_send_sync_copy::<ModName>();
        assert_send_sync_copy::<StatKey>();
        assert_send_sync_copy::<Var>();
        let handles: Vec<_> = (0..8)
            .map(|t| {
                std::thread::spawn(move || {
                    (0..200)
                        .map(|i| ModName::new(&format!("pob-types thread test {}", (i + t) % 50)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let results: Vec<Vec<ModName>> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        // Every thread got the same key for the same string.
        for i in 0..50 {
            let expected = ModName::get(&format!("pob-types thread test {i}")).unwrap();
            for keys in &results {
                assert!(
                    keys.iter()
                        .filter(|k| k.as_str().ends_with(&format!(" {i}")))
                        .all(|k| *k == expected)
                );
            }
        }
    }

    #[test]
    fn mod_types_match_upstream_strings() {
        for t in ModType::ALL {
            assert_eq!(ModType::from_name(t.name()), Some(t));
        }
        assert_eq!(ModType::from_name("BASE"), Some(ModType::Base));
        assert_eq!(ModType::from_name("CHANCE"), Some(ModType::Chance));
        // "Flag" and "FLAG" are different types in PoB (Lua compares strings exactly).
        assert_eq!(ModType::from_name("Flag"), Some(ModType::NumericFlag));
        assert_eq!(ModType::from_name("FLAG"), Some(ModType::Flag));
        assert_eq!(ModType::from_name("base"), None);
        assert_eq!(ModType::from_name(""), None);
        assert_eq!(ModType::Override.to_string(), "OVERRIDE");
    }

    #[test]
    fn skill_type_ids() {
        assert_eq!(SkillType::from_id(1), Some(SkillType::Attack));
        assert_eq!(
            SkillType::from_id(SKILL_TYPE_COUNT as u8),
            Some(SkillType::ALL[SKILL_TYPE_COUNT - 1])
        );
        assert_eq!(SkillType::from_id(0), None);
        assert_eq!(SkillType::from_id(SKILL_TYPE_COUNT as u8 + 1), None);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn serde_matches_upstream_encodings() {
        let name: ModName = serde_json::from_str("\"Life\"").unwrap();
        assert_eq!(name, ModName::new("Life"));
        assert_eq!(serde_json::to_string(&name).unwrap(), "\"Life\"");
        let ty: ModType = serde_json::from_str("\"Flag\"").unwrap();
        assert_eq!(ty, ModType::NumericFlag);
        assert!(serde_json::from_str::<ModType>("\"flag\"").is_err());
        let st: SkillType = serde_json::from_str("2").unwrap();
        assert_eq!(st, SkillType::Spell);
        assert!(serde_json::from_str::<SkillType>("0").is_err());
        let flags: ModFlags = serde_json::from_str("257").unwrap();
        assert_eq!(flags, ModFlags::Attack | ModFlags::Melee);
        assert_eq!(serde_json::to_string(&flags).unwrap(), "257");
    }

    #[test]
    fn actor_names() {
        for a in [ActorId::Player, ActorId::Minion, ActorId::Enemy] {
            assert_eq!(ActorId::from_name(a.name()), Some(a));
        }
        // "parent" is relative to the current actor; the calc resolves it.
        assert_eq!(ActorId::from_name("parent"), None);
    }

    #[test]
    fn skill_type_set() {
        let last = SkillType::ALL[SKILL_TYPE_COUNT - 1];
        let mut s: SkillTypes = [SkillType::Attack, last].into_iter().collect();
        assert!(s.contains(SkillType::Attack) && s.contains(last));
        assert!(!s.contains(SkillType::Spell));
        assert_eq!(s.len(), 2);
        s.remove(SkillType::Attack);
        assert_eq!(s.iter().collect::<Vec<_>>(), vec![last]);
        let spell: SkillTypes = [SkillType::Spell].into_iter().collect();
        assert!(!s.intersects(&spell));
        assert!(s.union(&spell).intersects(&spell));
        assert!(SkillTypes::EMPTY.is_empty());
    }
}
