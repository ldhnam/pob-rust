//! Lists skill mods in the `skill_stats` fixture that the mod parser can't read, with the error.
//! `cargo run -p pob-calc --example bad_mods`
use std::io::Read;
fn main() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skill_stats.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for case in v["cases"].as_array().unwrap() {
        for m in case["mods"].as_array().into_iter().flatten() {
            if let Err(e) = pob_modparser::mods_from_json(serde_json::Value::Array(vec![m.clone()]))
            {
                let key = format!("{}: {}", case["id"], m["name"]);
                if seen.insert(key.clone()) {
                    println!("{key}\n    {m}\n    {e}");
                }
            }
        }
    }
}
