//! [`GameData`]: every exported dataset, loaded together.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::DataError;
use crate::raw::{
    RawAffix, RawGem, RawItemBase, RawMonster, RawSkill, RawStatMapEntry, RawStatScope, RawTree,
    RawUniques,
};

/// `data/poe1/manifest.json`: where the data came from, and a hash per file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub game: String,
    pub upstream: UpstreamPin,
    pub export_format: u32,
    /// Path relative to the data dir → hash and size.
    pub files: BTreeMap<String, ManifestFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamPin {
    pub tag: String,
    pub commit: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    pub sha256: String,
    pub bytes: u64,
}

/// The export format this crate understands (matches pob-export's `EXPORT_FORMAT_VERSION`).
pub const SUPPORTED_EXPORT_FORMAT: u32 = 1;

/// All game data, as exported from upstream (raw layer).
///
/// Load once and share (`Arc<GameData>`). Use [`GameData::load`] (JSON, from `data/poe1`) or the
/// faster binary cache ([`GameData::encode`] / [`GameData::decode`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameData {
    pub manifest: Manifest,
    /// Gems by gem id.
    pub gems: BTreeMap<String, RawGem>,
    /// Granted effects (skills and supports) by skill id.
    pub skills: BTreeMap<String, RawSkill>,
    pub skill_stat_map: BTreeMap<String, RawStatMapEntry>,
    /// Item bases by base name.
    pub bases: BTreeMap<String, RawItemBase>,
    pub uniques: RawUniques,
    /// Affix tables by file name (`explicit`, `jewel`, ...), each keyed by mod id.
    pub affixes: BTreeMap<String, BTreeMap<String, RawAffix>>,
    pub master_mods: Vec<RawAffix>,
    pub minions: BTreeMap<String, RawMonster>,
    pub spectres: BTreeMap<String, RawMonster>,
    /// Stat description scopes by scope name.
    pub stat_descriptions: BTreeMap<String, RawStatScope>,
    /// Passive trees by version (e.g. `3_30`).
    pub trees: BTreeMap<String, RawTree>,
    /// Smaller tables kept as JSON until typed (see [`crate::raw::JSON_TABLES`]), by file name.
    pub tables: BTreeMap<String, Json>,
}

/// Entry counts per dataset, for sanity checks and diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataCounts {
    pub gems: usize,
    pub skills: usize,
    pub skill_stat_map: usize,
    pub bases: usize,
    pub uniques: usize,
    pub affixes: usize,
    pub master_mods: usize,
    pub monsters: usize,
    pub stat_descriptors: usize,
    /// (version, nodes in file) per tree.
    pub tree_nodes: Vec<(String, usize)>,
}

impl GameData {
    /// Loads every dataset from a data directory (e.g. `data/poe1`) and checks it against the
    /// manifest (all listed files present, export format supported).
    #[cfg(feature = "fs")]
    pub fn load(data_dir: &std::path::Path) -> Result<GameData, DataError> {
        use crate::raw;

        let manifest: Manifest =
            crate::parse_json("manifest.json", &crate::read_file(data_dir, "manifest.json")?)?;
        if manifest.export_format != SUPPORTED_EXPORT_FORMAT {
            return Err(DataError::Format(format!(
                "data export format {} is not supported (expected {SUPPORTED_EXPORT_FORMAT}); \
                 re-run pob-export or update pob-data",
                manifest.export_format
            )));
        }
        for file in manifest.files.keys() {
            if !data_dir.join(file).is_file() {
                return Err(DataError::Format(format!(
                    "{file} is listed in the manifest but missing"
                )));
            }
        }
        let (minions, spectres) = raw::load_monsters(data_dir)?;
        let mut trees = BTreeMap::new();
        for ver in raw::TREE_VERSIONS {
            trees.insert((*ver).to_string(), raw::load_tree(data_dir, ver)?);
        }
        let mut tables = BTreeMap::new();
        for file in raw::JSON_TABLES {
            tables.insert((*file).to_string(), raw::load_table(data_dir, file)?);
        }
        Ok(GameData {
            gems: raw::load_gems(data_dir)?,
            skills: raw::load_skills(data_dir)?,
            skill_stat_map: raw::load_skill_stat_map(data_dir)?,
            bases: raw::load_bases(data_dir)?,
            uniques: raw::load_uniques(data_dir)?,
            affixes: raw::load_affixes(data_dir)?,
            master_mods: raw::load_master_mods(data_dir)?,
            minions,
            spectres,
            stat_descriptions: raw::load_stat_descriptions(data_dir)?,
            trees,
            tables,
            manifest,
        })
    }

    /// Encodes all data as MessagePack, for a fast-loading cache. (MessagePack rather than a
    /// non-self-describing format because the raw types use untagged enums and JSON values.)
    pub fn encode(&self) -> Result<Vec<u8>, DataError> {
        rmp_serde::to_vec_named(self).map_err(|e| DataError::Format(format!("encoding cache: {e}")))
    }

    /// Decodes data written by [`GameData::encode`].
    pub fn decode(bytes: &[u8]) -> Result<GameData, DataError> {
        let data: GameData = rmp_serde::from_slice(bytes)
            .map_err(|e| DataError::Format(format!("decoding cache: {e}")))?;
        if data.manifest.export_format != SUPPORTED_EXPORT_FORMAT {
            return Err(DataError::Format("cache was written for another export format".into()));
        }
        Ok(data)
    }

    /// Entry counts per dataset.
    pub fn counts(&self) -> DataCounts {
        DataCounts {
            gems: self.gems.len(),
            skills: self.skills.len(),
            skill_stat_map: self.skill_stat_map.len(),
            bases: self.bases.len(),
            uniques: self.uniques.values().map(Vec::len).sum(),
            affixes: self.affixes.values().map(BTreeMap::len).sum(),
            master_mods: self.master_mods.len(),
            monsters: self.minions.len() + self.spectres.len(),
            stat_descriptors: self.stat_descriptions.values().map(|s| s.descriptions.len()).sum(),
            tree_nodes: self.trees.iter().map(|(v, t)| (v.clone(), t.nodes.len())).collect(),
        }
    }
}
