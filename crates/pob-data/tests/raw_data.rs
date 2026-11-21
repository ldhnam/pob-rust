//! Loads the committed exports in `data/poe1` and spot-checks them against upstream.

use std::path::PathBuf;

use pob_data::raw;

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1")
}

#[test]
fn gems() {
    let gems = raw::load_gems(&data_dir()).unwrap();
    // Count from upstream v2.68.1 Gems.lua (pob-export also verifies it against upstream's
    // runtime data at export time).
    assert_eq!(gems.len(), 824);
    let fireball = &gems["Metadata/Items/Gems/SkillGemFireball"];
    assert_eq!(fireball.name, "Fireball");
    assert_eq!(fireball.granted_effect_id, "Fireball");
    assert_eq!(fireball.req_int, 100);
    assert!(fireball.tags.contains_key("spell"));
    assert!(gems.values().all(|g| g.tags.values().all(|&v| v)), "tags are a set (all true)");
}
