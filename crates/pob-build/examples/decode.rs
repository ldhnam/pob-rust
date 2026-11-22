//! Prints a summary of a build code read from a file:
//! `cargo run -p pob-build --example decode -- code.txt`.
//!
//! Shows level, class, tree, item count and the first few enabled socket groups.
fn main() {
    let path = std::env::args().nth(1).expect("usage: decode <file with a build code>");
    let code = std::fs::read_to_string(path).expect("reading code");
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
    let data = pob_data::GameData::load(&data_dir).expect("game data");
    let (_, b) = pob_build::BuildFile::from_code(&code, &data).unwrap_or_else(|e| panic!("{e}"));
    let skills: Vec<String> =
        b.skills.groups.iter().filter(|g| g.enabled).map(|g| g.display_name()).take(4).collect();
    println!(
        "level {} {} ({}), tree {} with {} nodes, {} items, {} socket groups: {}",
        b.level,
        b.class_name,
        b.ascend_class_name,
        b.tree.tree_version,
        b.tree.nodes.len(),
        b.items.len(),
        b.skills.groups.len(),
        skills.join(" | ")
    );
}
