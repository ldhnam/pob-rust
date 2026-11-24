//! Fuzz target: a build file (`pob_build::model::load_build`), then saving it again. Loading
//! untrusted build XML must never panic or hang.
//!
//! Run from `fuzz/`: `cargo +nightly fuzz run build_xml`. Seed it with real builds, e.g.
//! `cp ../tests/corpus/hand/*.xml corpus/build_xml/`.

#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use pob_build::model::{LoadContext, load_build};
use pob_build::save::to_pob_xml;

/// The game data, loaded on the first input and kept for the whole run (`Box::leak` gives it
/// the `'static` lifetime the shared context needs).
fn ctx() -> &'static LoadContext<'static> {
    static CTX: OnceLock<LoadContext<'static>> = OnceLock::new();
    CTX.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/poe1");
        let game = Box::leak(Box::new(pob_data::GameData::load(&dir).expect("game data")));
        LoadContext::new(game)
    })
}

fuzz_target!(|bytes: &[u8]| {
    let Ok(text) = std::str::from_utf8(bytes) else { return };
    if let Ok(build) = load_build(text, ctx()) {
        let saved = to_pob_xml(&build, ctx());
        let _ = load_build(&saved, ctx());
    }
});
