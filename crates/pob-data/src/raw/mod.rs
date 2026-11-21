//! Raw data types: one-to-one with the exported JSON files (and upstream's Lua data files).

mod gems;

#[cfg(feature = "fs")]
pub use gems::load_gems;
pub use gems::{RawGem, parse_gems};
