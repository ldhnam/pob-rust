//! Fuzz target: a build share code (`pob_build::code::decode`): base64 plus zlib. Decoding must
//! never panic, and the 16 MB output cap must hold against compression bombs.
//!
//! Run from `fuzz/`: `cargo +nightly fuzz run share_code`.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let Ok(code) = std::str::from_utf8(bytes) else { return };
    if let Ok(xml) = pob_build::code::decode(code) {
        assert!(xml.len() <= pob_build::xml::MAX_XML_BYTES);
        let again = pob_build::code::encode(&xml);
        assert_eq!(pob_build::code::decode(&again).ok().as_deref(), Some(xml.as_str()));
    }
});
