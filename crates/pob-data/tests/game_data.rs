//! Loads the full exported dataset through `GameData`.
//!
//! Checks the entry counts, the manifest hashes, and that the binary cache decodes back to the
//! same data.

use std::path::PathBuf;

use pob_data::{DataCounts, GameData};

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1")
}

#[test]
fn loads_everything_with_expected_counts() {
    let data = GameData::load(&data_dir()).unwrap();
    // Counts from Path of Building v2.69.0; `pob-export` checks each against PoB's loaded data.
    assert_eq!(
        data.counts(),
        DataCounts {
            gems: 836,
            skills: 1679,
            skill_stat_map: 714,
            bases: 1271,
            uniques: 1344,
            affixes: 24_268,
            master_mods: 748,
            monsters: 1907,
            stat_descriptors: 14_860,
            tree_nodes: vec![("3_28".into(), 3345), ("3_29".into(), 3397), ("3_30".into(), 3469)],
        }
    );
    assert_eq!(data.manifest.game, "poe1");
    assert_eq!(data.manifest.upstream.tag, "v2.69.0");
    // Every gem points at a skill that exists.
    for (id, gem) in &data.gems {
        assert!(
            data.skills.contains_key(&gem.granted_effect_id),
            "{id} -> {}",
            gem.granted_effect_id
        );
    }
}

#[test]
fn manifest_hashes_match_files() {
    use sha2::{Digest, Sha256};
    let data = GameData::load(&data_dir()).unwrap();
    for (file, entry) in &data.manifest.files {
        let bytes = std::fs::read(data_dir().join(file)).unwrap();
        let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hash, entry.sha256, "{file} changed since export; re-run pob-export");
        assert_eq!(bytes.len() as u64, entry.bytes, "{file}");
    }
}

#[test]
fn binary_cache_round_trips() {
    let data = GameData::load(&data_dir()).unwrap();
    let bytes = data.encode().unwrap();
    let back = GameData::decode(&bytes).unwrap();
    assert!(back == data, "decoded data differs from the original");
}
