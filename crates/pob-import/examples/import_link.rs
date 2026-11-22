//! Live check: downloads a build from a link and prints a summary.
//!
//! Run it with `cargo run -p pob-import --example import_link -- https://pobb.in/<id>`.
//! It needs network access.
fn main() {
    let link_text = std::env::args().nth(1).expect("usage: import_link <link>");
    let link = pob_import::parse_link(&link_text).expect("not a pobb.in / poe.ninja link");
    println!("{} build {} -> {}", link.site.label(), link.id, link.download_url);
    let code = pob_import::download_code(&link).unwrap_or_else(|e| panic!("download failed: {e}"));
    println!("code: {} chars", code.len());
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
    let data = pob_data::GameData::load(&data_dir).expect("game data");
    let (_, build) = pob_build::BuildFile::from_code(&code, &data).expect("decoding build");
    let skills: Vec<String> = build
        .skills
        .groups
        .iter()
        .filter(|g| g.enabled)
        .map(|g| g.display_name())
        .take(4)
        .collect();
    println!(
        "level {} {} ({}), tree {} with {} nodes, {} items, skills: {}",
        build.level,
        build.class_name,
        build.ascend_class_name,
        build.tree.tree_version,
        build.tree.nodes.len(),
        build.items.len(),
        skills.join(" | ")
    );
}
