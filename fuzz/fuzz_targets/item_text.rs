//! Fuzz target: item text from the clipboard or a build file (`pob_items::load_item_checked`),
//! then writing it back. Parsing untrusted item text must never panic or hang.
//!
//! Run from `fuzz/`: `cargo +nightly fuzz run item_text`. The game data is loaded once from
//! `data/poe1`.

#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use pob_items::{ItemData, load_item_checked};

/// The item data, loaded on the first input. `OnceLock` makes it shared and built only once.
fn data() -> &'static ItemData {
    static DATA: OnceLock<ItemData> = OnceLock::new();
    DATA.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/poe1");
        ItemData::from_game_data(&pob_data::GameData::load(&dir).expect("game data"))
    })
}

fuzz_target!(|bytes: &[u8]| {
    let Ok(text) = std::str::from_utf8(bytes) else { return };
    for rarity in [None, Some("RARE"), Some("UNIQUE")] {
        if let Ok(item) = load_item_checked(text, rarity, true, data()) {
            let _ = load_item_checked(&item.build_raw(), None, false, data());
        }
    }
});
