//! [`GameData`]: every exported dataset, loaded together.
//!
//! [`Manifest`] describes an export: which Path of Building release it came from and a hash for
//! each file. [`GameData::load`] reads the JSON files and checks them against the manifest.
//! [`GameData::encode`] and [`GameData::decode`] write and read a faster binary cache.
//! [`DataCounts`] holds entry counts for quick sanity checks.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::DataError;
use crate::raw::{
    RawAffix, RawGem, RawItemBase, RawMonster, RawSkill, RawStatMapEntry, RawStatScope, RawTree,
    RawUniques,
};
use crate::timeless::{TimelessData, TimelessTables};

/// `data/poe1/manifest.json`: where the data came from, and a hash per file.
///
/// `rename_all = "camelCase"` maps Rust's `export_format` to JSON's `exportFormat`.
/// `deny_unknown_fields` makes any extra JSON field an error instead of ignoring it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub game: String,
    pub upstream: UpstreamPin,
    pub export_format: u32,
    /// Path relative to the data directory, mapped to that file's hash and size.
    pub files: BTreeMap<String, ManifestFile>,
}

/// The Path of Building release the data was exported from: its git tag and commit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamPin {
    pub tag: String,
    pub commit: String,
}

/// The SHA-256 hash and byte size of one exported file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    pub sha256: String,
    pub bytes: u64,
}

/// The export format version this crate understands.
///
/// It must match `EXPORT_FORMAT_VERSION` in the `pob-export` tool.
pub const SUPPORTED_EXPORT_FORMAT: u32 = 1;

/// All game data, exactly as exported from Path of Building (the raw layer).
///
/// It is large, so load it once and share it, e.g. as `Arc<GameData>` (`Arc` is a thread-safe
/// shared pointer). Load it with [`GameData::load`] (JSON from `data/poe1`) or from the faster
/// binary cache ([`GameData::encode`] / [`GameData::decode`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameData {
    pub manifest: Manifest,
    /// Gems by gem id.
    pub gems: BTreeMap<String, RawGem>,
    /// Granted effects (skills and supports) by skill id.
    pub skills: BTreeMap<String, RawSkill>,
    /// How shared skill stats turn into mods, by stat id.
    pub skill_stat_map: BTreeMap<String, RawStatMapEntry>,
    /// Item bases by base name.
    pub bases: BTreeMap<String, RawItemBase>,
    /// Unique items as text blocks, grouped by item type.
    pub uniques: RawUniques,
    /// Affix tables by file name (`explicit`, `jewel`, ...), each keyed by mod id.
    pub affixes: BTreeMap<String, BTreeMap<String, RawAffix>>,
    /// Crafting bench mods.
    pub master_mods: Vec<RawAffix>,
    /// Minions (summoned creatures), by monster id.
    pub minions: BTreeMap<String, RawMonster>,
    /// Spectres (raised enemy monsters), by monster id.
    pub spectres: BTreeMap<String, RawMonster>,
    /// Both, as PoB's `data.minions` holds them after loading: the spectres are merged in with
    /// `limit = "ActiveSpectreLimit"`. The calculation looks minions up here.
    pub monsters: BTreeMap<String, RawMonster>,
    /// Stat description scopes by scope name.
    pub stat_descriptions: BTreeMap<String, RawStatScope>,
    /// Passive trees by version (e.g. `3_30`).
    pub trees: BTreeMap<String, RawTree>,
    /// Smaller tables kept as JSON until typed (see [`crate::raw::JSON_TABLES`]), by file name.
    pub tables: BTreeMap<String, Json>,
    /// Older passive tree versions, still xz-compressed (`tree/old_trees.jsonl.xz`, about
    /// 1 MB). Read one with [`GameData::old_tree`]. Empty when the file is absent.
    #[serde(default, with = "serde_bytes_vec")]
    pub old_trees: Vec<u8>,
    /// What timeless jewels can turn passives into.
    #[serde(default)]
    pub timeless: TimelessData,
    /// Their tables, one entry per seed and passive. They are read when a build needs one, so
    /// the binary cache leaves them out; after decoding it, name their folder with
    /// [`TimelessTables::add_data_dir`].
    #[serde(skip)]
    pub timeless_tables: TimelessTables,
}

/// The tree versions in unpacked bundle text ([`GameData::old_trees_text`]).
pub fn old_tree_versions_in(text: &str) -> Vec<String> {
    text.lines().filter_map(|l| line_version(l).map(String::from)).collect()
}

/// One tree version from unpacked bundle text ([`GameData::old_trees_text`]).
pub fn old_tree_in(text: &str, version: &str) -> Option<Result<RawTree, DataError>> {
    #[derive(Deserialize)]
    struct Line {
        tree: RawTree,
    }
    let line = text.lines().find(|l| line_version(l) == Some(version))?;
    Some(
        serde_json::from_str::<Line>(line)
            .map(|l| l.tree)
            .map_err(|e| DataError::Format(format!("tree {version}: {e}"))),
    )
}

/// The version of one bundle line, read from its end: lines are written with sorted keys, so
/// they end in `"version":"3_6"}`.
fn line_version(line: &str) -> Option<&str> {
    let rest = line.rsplit_once("\"version\":\"")?.1;
    rest.strip_suffix("\"}")
}

/// Stores the compressed bundle as MessagePack binary rather than a list of numbers.
mod serde_bytes_vec {
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(v)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        /// A serde *visitor* says what to do with each kind of value the decoder finds.
        struct Bytes;
        impl<'de> serde::de::Visitor<'de> for Bytes {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("bytes")
            }
            fn visit_bytes<E>(self, v: &[u8]) -> Result<Vec<u8>, E> {
                Ok(v.to_vec())
            }
            fn visit_byte_buf<E>(self, v: Vec<u8>) -> Result<Vec<u8>, E> {
                Ok(v)
            }
        }
        d.deserialize_byte_buf(Bytes)
    }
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
    /// `(version, node count)` for each passive tree.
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
        let mut monsters = minions.clone();
        for (id, spectre) in &spectres {
            let limit = Some("ActiveSpectreLimit".to_string());
            monsters.insert(id.clone(), RawMonster { limit, ..spectre.clone() });
        }
        let mut trees = BTreeMap::new();
        for ver in raw::TREE_VERSIONS {
            trees.insert((*ver).to_string(), raw::load_tree(data_dir, ver)?);
        }
        let mut tables = BTreeMap::new();
        for file in raw::JSON_TABLES {
            tables.insert((*file).to_string(), raw::load_table(data_dir, file)?);
        }
        let timeless_tables = TimelessTables::default();
        timeless_tables.add_data_dir(data_dir);
        Ok(GameData {
            timeless: crate::parse_json(
                "timeless.json",
                &crate::read_file(data_dir, "timeless.json")?,
            )?,
            timeless_tables,
            gems: raw::load_gems(data_dir)?,
            skills: raw::load_skills(data_dir)?,
            skill_stat_map: raw::load_skill_stat_map(data_dir)?,
            bases: raw::load_bases(data_dir)?,
            uniques: raw::load_uniques(data_dir)?,
            affixes: raw::load_affixes(data_dir)?,
            master_mods: raw::load_master_mods(data_dir)?,
            minions,
            spectres,
            monsters,
            stat_descriptions: raw::load_stat_descriptions(data_dir)?,
            trees,
            tables,
            old_trees: std::fs::read(data_dir.join(raw::OLD_TREES_FILE)).unwrap_or_default(),
            manifest,
        })
    }

    /// The old tree bundle unpacked: one JSON object per line. Unpacking takes a moment
    /// (about 70 MB of text), so callers that need several versions should keep the result.
    pub fn old_trees_text(&self) -> String {
        let mut out = Vec::new();
        let mut reader = std::io::Cursor::new(&self.old_trees);
        if lzma_rs::xz_decompress(&mut reader, &mut out).is_err() {
            return String::new();
        }
        String::from_utf8(out).unwrap_or_default()
    }

    /// The tree versions in [`GameData::old_trees`], in file order.
    pub fn old_tree_versions(&self) -> Vec<String> {
        old_tree_versions_in(&self.old_trees_text())
    }

    /// One older passive tree version from [`GameData::old_trees`], if the bundle has it.
    pub fn old_tree(&self, version: &str) -> Option<Result<RawTree, DataError>> {
        old_tree_in(&self.old_trees_text(), version)
    }
    /// Encodes all data as MessagePack, for a cache that loads faster than the JSON.
    ///
    /// MessagePack is a binary format that, like JSON, records each value's type. We need that
    /// because the raw types use untagged enums and free-form JSON values, which formats without
    /// type info (such as bincode) can't decode.
    pub fn encode(&self) -> Result<Vec<u8>, DataError> {
        rmp_serde::to_vec_named(self).map_err(|e| DataError::Format(format!("encoding cache: {e}")))
    }

    /// Decodes data written by [`GameData::encode`].
    ///
    /// Fails if the cache was written for a different export format version.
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
