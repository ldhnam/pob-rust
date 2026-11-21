//! Game data model and loader.
//!
//! Data is exported from upstream PoB by `tools/pob-export` into `data/poe1/*.json`.
//! [`raw`] mirrors those files one-to-one (upstream field names, strict: unknown fields are an
//! error, so upstream format changes are caught on the next export).

//!
//! Parsing is pure (`parse_*` take the JSON text). File loading (`load_*`) is behind the default
//! `fs` feature, so the web build can disable it and pass data in as bytes.

mod game_data;
pub mod raw;
mod serde_util;

pub use game_data::{
    DataCounts, GameData, Manifest, ManifestFile, SUPPORTED_EXPORT_FORMAT, UpstreamPin,
};

/// Errors from loading game data.
#[derive(Debug, thiserror::Error)]
pub enum DataError {
    #[cfg(feature = "fs")]
    #[error("reading {path}: {source}")]
    Io { path: std::path::PathBuf, source: std::io::Error },
    #[error("parsing {file}: {source}")]
    Json { file: String, source: serde_json::Error },
    #[error("{0}")]
    Format(String),
}

/// Deserializes one JSON data file's text; `file` names it in errors.
pub(crate) fn parse_json<T: serde::de::DeserializeOwned>(
    file: &str,
    text: &str,
) -> Result<T, DataError> {
    serde_json::from_str(text).map_err(|source| DataError::Json { file: file.to_string(), source })
}

/// Reads `<data_dir>/<file>` as text.
#[cfg(feature = "fs")]
pub(crate) fn read_file(data_dir: &std::path::Path, file: &str) -> Result<String, DataError> {
    let path = data_dir.join(file);
    std::fs::read_to_string(&path).map_err(|source| DataError::Io { path, source })
}
