//! Shared primitive types: mod/keyword flags, skill types, ids, interned keys.
//!
//! The flag and skill type definitions are generated from upstream's `src/Data/Global.lua`
//! (see [`generated`]); don't edit them by hand.

pub mod generated;
mod skill_types;

pub use generated::flags::{KeywordFlags, ModFlags, SKILL_TYPE_COUNT, SkillType};
pub use skill_types::SkillTypes;

#[cfg(test)]
mod tests {
    use super::*;

    // Spot checks against upstream src/Data/Global.lua (v2.68.1). If upstream renumbers these,
    // the regenerated code changes and these tests flag it for review.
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
