//! Live check: reads a public profile, imports its highest character and prints a summary.
//!
//! Run it with `cargo run -p pob-import --example import_account -- "Name#1234"`.
//! It needs network access. It prints no names.
use pob_build::character::{ItemImportOptions, TreeImportOptions};
use pob_build::model::{LoadContext, load_build};
use pob_import::account::{AccountClient, Realm};

fn main() {
    let name = std::env::args().nth(1).expect("usage: import_account <account name>");
    let client = AccountClient::default();
    let account = client.account(&name, Realm::Pc).unwrap_or_else(|e| {
        println!("{e}");
        std::process::exit(1);
    });
    println!("{} characters in {:?}", account.characters.len(), account.leagues());
    let character = account.characters.iter().max_by_key(|c| c.level).expect("a character");
    println!("the highest: {} level {}", character.class, character.level);
    let tree = client.passive_tree(&account, character).unwrap_or_else(|e| panic!("tree: {e}"));
    let items = client.items(&account, character).unwrap_or_else(|e| panic!("items: {e}"));

    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
    let data = pob_data::GameData::load(&data_dir).expect("game data");
    let ctx = LoadContext::new(&data);
    let xml = "<PathOfBuilding><Build/></PathOfBuilding>";
    let mut build = load_build(xml, &ctx).expect("an empty build");
    let options = TreeImportOptions { delete_jewels: true, extra_points: 0 };
    build.import_passive_tree(&tree, options, &ctx).expect("the tree");
    let options =
        ItemImportOptions { clear_items: true, clear_skills: true, ignore_weapon_swap: false };
    build.import_items_and_skills(&items, options, &ctx).expect("the items");
    let build = build.to_json();
    let count = |path: &str, field: &str| {
        build.pointer(path).map_or(0, |v| {
            v[field]
                .as_array()
                .map_or_else(|| v[field].as_object().map_or(0, |o| o.len()), Vec::len)
        })
    };
    println!(
        "imported: {} passives, {} tree jewels; the site gave {} items",
        count("/tree/specs/0", "nodes"),
        count("/tree/specs/0", "jewels"),
        items["equipment"].as_array().map_or(0, Vec::len),
    );
}
