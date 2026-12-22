//! [`SkillFlags`]: a set of [`SkillFlag`]s.
//!
//! Path of Building keeps a skill's flags as a Lua table keyed by name
//! (`activeSkill.skillFlags.hit = true`). Here the set is one bit per flag in a `u128`, so it's
//! `Copy` and cheap to test, and a misspelt flag doesn't compile.

use std::fmt;

use crate::{SKILL_FLAG_COUNT, SkillFlag};

// Checked while compiling: every flag needs its own bit.
const _: () = assert!(SKILL_FLAG_COUNT <= u128::BITS as usize);

/// A set of skill flags.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SkillFlags {
    bits: u128,
}

impl SkillFlags {
    /// The empty set.
    pub const EMPTY: SkillFlags = SkillFlags { bits: 0 };

    const fn bit(flag: SkillFlag) -> u128 {
        1 << flag as u8
    }

    pub const fn contains(&self, flag: SkillFlag) -> bool {
        self.bits & Self::bit(flag) != 0
    }

    pub fn insert(&mut self, flag: SkillFlag) {
        self.bits |= Self::bit(flag);
    }

    pub fn remove(&mut self, flag: SkillFlag) {
        self.bits &= !Self::bit(flag);
    }

    /// Adds or removes a flag (PoB's `skillFlags[flag] = on`).
    pub fn set(&mut self, flag: SkillFlag, on: bool) {
        if on {
            self.insert(flag);
        } else {
            self.remove(flag);
        }
    }

    /// Whether the set has the flag with PoB's name `name`, for names that come from data (the
    /// Calcs tab's sections, the config options). `false` for a name that isn't a flag.
    pub fn contains_name(&self, name: &str) -> bool {
        SkillFlag::from_name(name).is_some_and(|f| self.contains(f))
    }

    pub fn is_empty(&self) -> bool {
        self.bits == 0
    }

    /// The flags in the set, ordered by PoB's name.
    pub fn iter(&self) -> impl Iterator<Item = SkillFlag> + '_ {
        SkillFlag::ALL.into_iter().filter(|f| self.contains(*f))
    }
}

impl Extend<SkillFlag> for SkillFlags {
    fn extend<I: IntoIterator<Item = SkillFlag>>(&mut self, iter: I) {
        for flag in iter {
            self.insert(flag);
        }
    }
}

impl FromIterator<SkillFlag> for SkillFlags {
    fn from_iter<I: IntoIterator<Item = SkillFlag>>(iter: I) -> Self {
        let mut flags = SkillFlags::EMPTY;
        flags.extend(iter);
        flags
    }
}

impl fmt::Debug for SkillFlags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter().map(SkillFlag::name)).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_operations() {
        let last = SkillFlag::ALL[SKILL_FLAG_COUNT - 1];
        let mut flags = SkillFlags::from_iter([SkillFlag::Hit, last]);
        assert!(flags.contains(SkillFlag::Hit) && flags.contains(last));
        assert!(flags.contains_name("hit") && !flags.contains_name("Hit"));
        flags.set(SkillFlag::Hit, false);
        assert_eq!(flags.iter().collect::<Vec<_>>(), [last]);
        flags.remove(last);
        assert!(flags.is_empty());
    }

    #[test]
    fn names_round_trip() {
        for flag in SkillFlag::ALL {
            assert_eq!(SkillFlag::from_name(flag.name()), Some(flag));
        }
    }
}
