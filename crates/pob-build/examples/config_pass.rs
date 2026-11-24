//! Prints what the config pass did for a build file: unported options, mod counts, enemy level.
//! `cargo run -p pob-build --example config_pass -- build.xml`
fn main() {
    let path = std::env::args().nth(1).expect("build file");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
    let game = pob_data::GameData::load(&dir).expect("game data");
    let ctx = pob_build::model::LoadContext::new(&game);
    let build =
        pob_build::model::load_build(&std::fs::read_to_string(path).unwrap(), &ctx).unwrap();
    let p = &build.config_mods;
    println!("enemy level {}", p.mods.enemy_level);
    println!("{} player mods, {} enemy mods", p.mods.mods.len(), p.mods.enemy_mods.len());
    for u in &p.unported {
        println!("problem: {u}");
    }
}
