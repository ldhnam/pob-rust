//! Lists the tree versions in the old tree bundle and checks that each one parses.
//! `cargo run --release -p pob-data --example old_trees`
fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
    let data = pob_data::GameData::load(&dir).expect("game data");
    for v in data.old_tree_versions() {
        match data.old_tree(&v) {
            Some(Ok(t)) => println!("{v}: {} nodes", t.nodes.len()),
            Some(Err(e)) => {
                println!("{v}: ERROR {}", e.to_string().chars().take(200).collect::<String>())
            }
            None => println!("{v}: missing"),
        }
    }
}
