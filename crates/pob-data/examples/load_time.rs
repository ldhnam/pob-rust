//! Measures data load time: `cargo run --release -p pob-data --example load_time`.
//!
//! Times a full JSON load, then a load from the MessagePack cache, and prints both with the
//! entry counts.

use std::path::PathBuf;
use std::time::Instant;

use pob_data::GameData;

fn main() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");

    let t = Instant::now();
    let data = GameData::load(&dir).expect("loading JSON data");
    let json_ms = t.elapsed().as_secs_f64() * 1000.0;

    let bytes = data.encode().expect("encoding cache");
    let t = Instant::now();
    let cached = GameData::decode(&bytes).expect("decoding cache");
    let cache_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(cached.counts(), data.counts());

    println!("JSON load:  {json_ms:7.1} ms  (data/poe1)");
    println!("cache load: {cache_ms:7.1} ms  ({:.1} MB MessagePack)", bytes.len() as f64 / 1e6);
    println!("{:#?}", data.counts());
}
