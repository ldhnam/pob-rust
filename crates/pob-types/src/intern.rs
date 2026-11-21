//! Interned string keys: [`ModName`], [`StatKey`] and [`Var`].
//!
//! Upstream keys everything by string (`mod.name`, `output["TotalDPS"]`, `conditions["LowLife"]`).
//! We intern each string once and pass a `u32` id around, so keys are `Copy`, compare and hash
//! as integers, and can index dense vectors (`Output` is a `Vec<f64>` indexed by [`StatKey`]).
//!
//! Each key type has its own table, so ids are dense per type. Tables are global and
//! thread-safe (the calc runs on rayon workers), and work on wasm too.
//!
//! Interned strings are never freed. The set of names is bounded by the parser tables and calc
//! code (a few thousand), so this is fine; **don't intern unbounded user input** (raw item text,
//! file names). Upstream builds composed keys at runtime (`"Multiplier:"..var`,
//! `damageType.."MinBase"`); those are interned on first use like any other key.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// One key type's table: id → string, and string → id.
#[derive(Default)]
#[doc(hidden)]
pub struct Interner {
    ids: HashMap<&'static str, u32>,
    names: Vec<&'static str>,
}

impl Interner {
    fn intern(table: &RwLock<Interner>, s: &str) -> u32 {
        if let Some(id) = Self::lookup(table, s) {
            return id;
        }
        // Nothing in here can panic, so a poisoned lock still holds a consistent table.
        let mut t = table.write().unwrap_or_else(|e| e.into_inner());
        if let Some(&id) = t.ids.get(s) {
            return id; // interned by another thread meanwhile
        }
        let id = u32::try_from(t.names.len()).expect("fewer than 2^32 interned keys");
        let name: &'static str = Box::leak(s.to_owned().into_boxed_str());
        t.ids.insert(name, id);
        t.names.push(name);
        id
    }

    fn lookup(table: &RwLock<Interner>, s: &str) -> Option<u32> {
        table.read().unwrap_or_else(|e| e.into_inner()).ids.get(s).copied()
    }

    fn name(table: &RwLock<Interner>, id: u32) -> &'static str {
        table.read().unwrap_or_else(|e| e.into_inner()).names[id as usize]
    }

    fn len(table: &RwLock<Interner>) -> usize {
        table.read().unwrap_or_else(|e| e.into_inner()).names.len()
    }
}

macro_rules! interned_key {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        ///
        /// Ordering compares ids (interning order), not the strings.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u32);

        impl $name {
            fn table() -> &'static RwLock<Interner> {
                static TABLE: OnceLock<RwLock<Interner>> = OnceLock::new();
                TABLE.get_or_init(Default::default)
            }

            /// Interns `s`, returning its key (the same key every time for the same string).
            pub fn new(s: &str) -> Self {
                Self(Interner::intern(Self::table(), s))
            }

            /// The key for `s` if it has been interned, without interning it.
            pub fn get(s: &str) -> Option<Self> {
                Interner::lookup(Self::table(), s).map(Self)
            }

            /// The interned string.
            pub fn as_str(self) -> &'static str {
                Interner::name(Self::table(), self.0)
            }

            /// Dense index of this key (0, 1, 2, ... in interning order).
            pub fn index(self) -> usize {
                self.0 as usize
            }

            /// Number of keys of this type interned so far (the length a dense table needs).
            pub fn count() -> usize {
                Interner::len(Self::table())
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}({:?})", stringify!($name), self.as_str())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                Self::new(s)
            }
        }

        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.as_str() == other
            }
        }

        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                self.as_str() == *other
            }
        }
    };
}

interned_key! {
    /// A mod name (upstream `mod.name`, e.g. `"Life"`, `"Multiplier:DamageDoubled"`). Any name is
    /// allowed: the parser's output defines the set.
    ModName
}

interned_key! {
    /// An output stat key (upstream `output["TotalDPS"]`).
    StatKey
}

interned_key! {
    /// A condition or multiplier variable (upstream `modDB.conditions["LowLife"]`,
    /// `modDB.multipliers["PowerCharge"]`, tag `var` fields).
    Var
}
