//! Game data model and loader.
//!
//! The tool `tools/pob-export` dumps Path of Building's game data (gems, skills, items, mods,
//! passive trees, ...) into `data/poe1/*.json`. The [`raw`] module mirrors those files
//! one-to-one, with PoB's own field names. The types are strict: an unknown field is an error,
//! so a format change in PoB shows up on the next export instead of being silently dropped.
//! [`GameData`] bundles every dataset into one value.
//!
//! The `parse_*` functions only take JSON text, so they work anywhere. The `load_*` functions
//! read files and sit behind the default `fs` feature, so the web build can turn it off.

// Not used by code: it keeps the dependencies' features the same in every build.
#[cfg(not(target_arch = "wasm32"))]
use shared_features as _;

mod game_data;
pub mod raw;
mod serde_util;
pub mod timeless;

pub use game_data::{
    DataCounts, GameData, Manifest, ManifestFile, SUPPORTED_EXPORT_FORMAT, UpstreamPin,
    old_tree_in, old_tree_versions_in,
};

/// Errors from loading or parsing game data.
///
/// `thiserror` generates the `Display` and `Error` impls from the `#[error(...)]` messages.
/// The `Io` variant only exists when the `fs` feature is on, thanks to `#[cfg(feature = "fs")]`.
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

/// Parses one JSON data file's text into any type serde can build.
///
/// `file` is only used to name the file in error messages. The bound `DeserializeOwned` means
/// the result owns its data and doesn't borrow from `text`. `pub(crate)` keeps the helper
/// private to this crate.
pub(crate) fn parse_json<T: serde::de::DeserializeOwned>(
    file: &str,
    text: &str,
) -> Result<T, DataError> {
    serde_json::from_str(text).map_err(|source| DataError::Json { file: file.to_string(), source })
}

/// Reads `<data_dir>/<file>` as text. Only built with the `fs` feature.
#[cfg(feature = "fs")]
pub(crate) fn read_file(data_dir: &std::path::Path, file: &str) -> Result<String, DataError> {
    let path = data_dir.join(file);
    std::fs::read_to_string(&path).map_err(|source| DataError::Io { path, source })
}
