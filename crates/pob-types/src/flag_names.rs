//! The names of the flags in a flag set, as Path of Building writes them (`modLib.formatFlags`).

use bitflags::Flags;

use crate::{KeywordFlags, ModFlags};

/// The names of all flags whose bits are set in `set`, in alphabetical order. The flags made of
/// several others (`WeaponMask`) are among them when all their bits are set.
fn names<F: Flags + Copy>(set: F) -> Vec<&'static str> {
    // `FLAGS` is the list of the declared flags that the `bitflags!` macro makes.
    let mut out: Vec<&str> =
        F::FLAGS.iter().filter(|f| set.contains(*f.value())).map(|f| f.name()).collect();
    out.sort_unstable();
    out
}

impl ModFlags {
    pub fn names(self) -> Vec<&'static str> {
        names(self)
    }
}

impl KeywordFlags {
    pub fn names(self) -> Vec<&'static str> {
        names(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sorted() {
        assert_eq!((ModFlags::Hit | ModFlags::Attack).names(), ["Attack", "Hit"]);
        assert_eq!(ModFlags::WeaponMask.names().len(), 14);
        assert!(KeywordFlags::empty().names().is_empty());
    }
}
