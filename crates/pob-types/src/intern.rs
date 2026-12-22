//! Interned string keys: [`ModName`], [`StatKey`] and [`Var`].
//!
//! Path of Building looks everything up by string: mod names, output stats like `"TotalDPS"`,
//! conditions like `"LowLife"`. *Interning* stores each string once in a table and hands out
//! a small `u32` id instead. The ids are `Copy`, compare and hash as plain integers, and can
//! index dense vectors (`Output` is a `Vec<f64>` indexed by [`StatKey`]).
//!
//! Each key type has its own table, so ids are dense per type. The tables are global and
//! thread-safe (the calc runs on rayon worker threads), and also work on wasm.
//!
//! Interned strings are never freed. The set of names comes from the parser tables and calc
//! code (a few thousand), so this is fine. **Don't intern unbounded user input** (raw item
//! text, file names). PoB also builds keys at runtime by joining strings (`"Multiplier:"` plus
//! a variable name); those are interned on first use like any other key.

use std::cell::RefCell;
use std::sync::{OnceLock, RwLock};

// A `HashMap` with a quicker hash than the standard one, which guards against keys chosen to
// collide. These keys are PoB's names.
use rustc_hash::FxHashMap as HashMap;

/// One key type's table: id → string, and string → id.
///
/// The strings are `&'static str`: each one is leaked (never freed), so it lives for the
/// whole program and can be handed out without copying.
#[derive(Default)]
#[doc(hidden)]
pub struct Interner {
    ids: HashMap<&'static str, u32>,
    names: Vec<&'static str>,
}

/// One thread's copy of the entries it has used.
///
/// Even a read lock makes threads wait for each other, because taking it writes to memory they
/// share. An entry never changes once made, so each thread remembers the ones it has seen and
/// asks the shared table only the first time.
#[derive(Default)]
struct LocalCopy {
    ids: HashMap<&'static str, u32>,
    names: Vec<&'static str>,
}

/// `RefCell` lets us change the copy through a shared reference; each thread has its own.
type Local = std::thread::LocalKey<RefCell<LocalCopy>>;

impl Interner {
    fn intern(table: &RwLock<Interner>, local: &'static Local, s: &str) -> u32 {
        if let Some(id) = Self::lookup(table, local, s) {
            return id;
        }
        // A lock is "poisoned" when a thread panicked while holding it. Nothing in here can
        // panic, so the table is still consistent and we take it anyway with `into_inner`.
        let mut t = table.write().unwrap_or_else(|e| e.into_inner());
        if let Some(&id) = t.ids.get(s) {
            return id; // another thread interned it between our read and write locks
        }
        let id = u32::try_from(t.names.len()).expect("fewer than 2^32 interned keys");
        // `Box::leak` gives up ownership of the heap string so we get a `&'static str`.
        let name: &'static str = Box::leak(s.to_owned().into_boxed_str());
        t.ids.insert(name, id);
        t.names.push(name);
        id
    }

    fn lookup(table: &RwLock<Interner>, local: &'static Local, s: &str) -> Option<u32> {
        local.with_borrow_mut(|l| {
            if let Some(&id) = l.ids.get(s) {
                return Some(id);
            }
            let t = table.read().unwrap_or_else(|e| e.into_inner());
            // The table's own `&'static str` is the key to keep, not the caller's `s`.
            let (&name, &id) = t.ids.get_key_value(s)?;
            l.ids.insert(name, id);
            Some(id)
        })
    }

    fn name(table: &RwLock<Interner>, local: &'static Local, id: u32) -> &'static str {
        local.with_borrow_mut(|l| {
            if let Some(&name) = l.names.get(id as usize) {
                return name;
            }
            // Ids are handed out in order, so catching up is copying the end of the list.
            let t = table.read().unwrap_or_else(|e| e.into_inner());
            l.names.extend_from_slice(&t.names[l.names.len()..]);
            l.names[id as usize]
        })
    }

    fn len(table: &RwLock<Interner>) -> usize {
        table.read().unwrap_or_else(|e| e.into_inner()).names.len()
    }
}

/// Defines one interned key type: a `u32` newtype with its own global table.
///
/// A `macro_rules!` macro is used so the three key types share the same code but stay
/// separate types (a `ModName` can't be passed where a `StatKey` is expected).
macro_rules! interned_key {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        ///
        /// Ordering compares ids (interning order), not the strings.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u32);

        impl $name {
            // `OnceLock` creates the table on first use. Because `static TABLE` sits inside a
            // function that the macro expands once per type, each type gets its own table.
            fn table() -> &'static RwLock<Interner> {
                static TABLE: OnceLock<RwLock<Interner>> = OnceLock::new();
                TABLE.get_or_init(Default::default)
            }

            // Likewise one per type, and per thread.
            fn local() -> &'static Local {
                thread_local! {
                    static LOCAL: RefCell<LocalCopy> = RefCell::default();
                }
                &LOCAL
            }

            /// Interns `s`, returning its key (the same key every time for the same string).
            pub fn new(s: &str) -> Self {
                Self(Interner::intern(Self::table(), Self::local(), s))
            }

            /// The key for `s` if it has been interned, without interning it.
            pub fn get(s: &str) -> Option<Self> {
                Interner::lookup(Self::table(), Self::local(), s).map(Self)
            }

            /// The interned string.
            pub fn as_str(self) -> &'static str {
                Interner::name(Self::table(), Self::local(), self.0)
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
    /// A mod name, e.g. `"Life"` or `"Multiplier:DamageDoubled"`.
    ///
    /// Any name is allowed: the mod parser's output defines the set.
    ModName
}

interned_key! {
    /// The name of a computed output stat, e.g. `"TotalDPS"`.
    StatKey
}

interned_key! {
    /// The name of a condition or multiplier variable, e.g. `"LowLife"` or `"PowerCharge"`.
    ///
    /// Mod tags refer to these through their `var` fields.
    Var
}
