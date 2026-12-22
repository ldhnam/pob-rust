//! [`SkillTypes`]: a set of [`SkillType`]s.
//!
//! Path of Building stores these sets as Lua tables keyed by skill type id. Here a set is a
//! small fixed-size bitset, which is `Copy` and cheap to test. This file also adds
//! [`SkillType::from_id`] to the generated enum.

use std::fmt;

use crate::{SKILL_TYPE_COUNT, SkillType};

/// How many `u64` words the bitset needs to hold one bit per skill type.
const WORDS: usize = SKILL_TYPE_COUNT.div_ceil(64);

/// A set of skill types, stored as a fixed-size bitset (bit `id - 1` for each type).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SkillTypes {
    bits: [u64; WORDS],
}

impl SkillTypes {
    /// The empty set.
    pub const EMPTY: SkillTypes = SkillTypes { bits: [0; WORDS] };

    pub const fn new() -> Self {
        Self::EMPTY
    }

    /// The word index and bit mask for `t`.
    const fn slot(t: SkillType) -> (usize, u64) {
        let i = t as usize - 1;
        (i / 64, 1u64 << (i % 64))
    }

    pub fn insert(&mut self, t: SkillType) {
        let (w, m) = Self::slot(t);
        self.bits[w] |= m;
    }

    pub fn remove(&mut self, t: SkillType) {
        let (w, m) = Self::slot(t);
        self.bits[w] &= !m;
    }

    pub const fn contains(&self, t: SkillType) -> bool {
        let (w, m) = Self::slot(t);
        self.bits[w] & m != 0
    }

    pub fn is_empty(&self) -> bool {
        self.bits.iter().all(|&w| w == 0)
    }

    pub fn len(&self) -> usize {
        self.bits.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// The set of the types with these names, as PoB's skill data lists them. Names PoB doesn't
    /// define are left out (a test checks that the data has none).
    pub fn from_names(names: &[String]) -> SkillTypes {
        names.iter().filter_map(|n| SkillType::from_name(n)).collect()
    }

    /// Adds every type in `other`.
    pub fn insert_all(&mut self, other: &SkillTypes) {
        *self = self.union(other);
    }

    /// Union of `self` and `other`.
    pub fn union(&self, other: &SkillTypes) -> SkillTypes {
        let mut bits = self.bits;
        for (b, o) in bits.iter_mut().zip(other.bits) {
            *b |= o;
        }
        SkillTypes { bits }
    }

    /// True if the sets share at least one type.
    pub fn intersects(&self, other: &SkillTypes) -> bool {
        self.bits.iter().zip(other.bits).any(|(a, b)| a & b != 0)
    }

    /// Types in the set, ordered by id.
    ///
    /// `impl Iterator + '_` returns some iterator type without naming it; the `'_` says it
    /// borrows `self`. The `move` closure copies the `self` reference into the iterator.
    pub fn iter(&self) -> impl Iterator<Item = SkillType> + '_ {
        SkillType::ALL.into_iter().filter(move |t| self.contains(*t))
    }
}

impl FromIterator<SkillType> for SkillTypes {
    fn from_iter<I: IntoIterator<Item = SkillType>>(iter: I) -> Self {
        let mut s = SkillTypes::new();
        for t in iter {
            s.insert(t);
        }
        s
    }
}

impl fmt::Debug for SkillTypes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter().map(SkillType::name)).finish()
    }
}

impl SkillType {
    /// The skill type with PoB's numeric id (`Attack` is 1). Returns `None` for 0 or too large.
    pub fn from_id(id: u8) -> Option<SkillType> {
        (id as usize).checked_sub(1).and_then(|i| SkillType::ALL.get(i)).copied()
    }
}
