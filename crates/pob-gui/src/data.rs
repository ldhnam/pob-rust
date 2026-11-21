//! Loading game data, with a MessagePack cache in the OS cache folder.

use std::path::PathBuf;
use std::sync::Arc;

use pob_data::GameData;
use sha2::{Digest, Sha256};

/// Where exported data lives: `POB_DATA_DIR`, or the repo's `data/poe1` in development builds.
pub fn data_dir() -> PathBuf {
    std::env::var_os("POB_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1"))
}

/// Where tree art lives: `POB_ASSETS_DIR`, or the repo's `assets/` in development builds.
pub fn assets_dir() -> PathBuf {
    std::env::var_os("POB_ASSETS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets"))
}

/// Loads game data from the cache when it matches the current manifest, else from JSON (and then
/// writes the cache). The cache key is the SHA-256 of `manifest.json`, which covers every file.
pub fn load_game_data() -> Result<Arc<GameData>, String> {
    let dir = data_dir();
    let manifest = std::fs::read(dir.join("manifest.json"))
        .map_err(|e| format!("reading {}: {e}", dir.join("manifest.json").display()))?;
    let key: String =
        Sha256::digest(&manifest).iter().take(12).map(|b| format!("{b:02x}")).collect();
    let cache = directories::ProjectDirs::from("", "", "pob-rust")
        .map(|d| d.cache_dir().join(format!("gamedata-{key}.msgpack")));

    if let Some(path) = &cache {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(data) = GameData::decode(&bytes) {
                return Ok(Arc::new(data));
            }
        }
    }
    let data = GameData::load(&dir).map_err(|e| format!("loading game data: {e}"))?;
    if let Some(path) = &cache {
        // A cache write failure only costs startup time next run.
        if let (Some(parent), Ok(bytes)) = (path.parent(), data.encode()) {
            let _ = std::fs::create_dir_all(parent).and_then(|_| std::fs::write(path, bytes));
        }
    }
    Ok(Arc::new(data))
}
