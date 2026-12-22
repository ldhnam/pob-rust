//! Loads game data and other resource files: from disk natively, over HTTP in the browser.
//!
//! `load_game_data` returns the parsed [`GameData`], and `read_resource` / `fetch_resource`
//! read raw files such as tree sprite sheets. Each function has a native and a web version,
//! picked at compile time with `#[cfg(target_arch = "wasm32")]`.

use std::sync::Arc;

use pob_data::GameData;

/// Returns the repo root, found from this crate's folder at compile time (native only).
///
/// The env vars `POB_DATA_DIR` and `POB_ASSETS_DIR` override the data and asset folders; see
/// `read_resource` and `load_game_data`.
#[cfg(not(target_arch = "wasm32"))]
fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Reads a resource file by its path relative to the repo root (native).
///
/// Examples: `data/poe1/tree/3_30/sprites.json` or `assets/tree/3_30/skills-3.jpg`. Paths under
/// `data/poe1/` or `assets/` are redirected when `POB_DATA_DIR` or `POB_ASSETS_DIR` is set.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_resource(path: &str) -> Result<Vec<u8>, String> {
    let full = if let (Some(rest), Some(dir)) =
        (path.strip_prefix("data/poe1/"), std::env::var_os("POB_DATA_DIR"))
    {
        std::path::PathBuf::from(dir).join(rest)
    } else if let (Some(rest), Some(dir)) =
        (path.strip_prefix("assets/"), std::env::var_os("POB_ASSETS_DIR"))
    {
        std::path::PathBuf::from(dir).join(rest)
    } else {
        root().join(path)
    };
    std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))
}

/// Fetches a resource file over HTTP, relative to the page's URL (web).
///
/// The browser's `fetch` returns JavaScript promises; `JsFuture` turns each one into a Rust
/// future we can `.await`, and `dyn_into` casts the untyped JS value to a `Response`.
#[cfg(target_arch = "wasm32")]
pub async fn fetch_resource(path: &str) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window().ok_or("no browser window")?;
    let resp =
        JsFuture::from(window.fetch_with_str(path)).await.map_err(|e| format!("{path}: {e:?}"))?;
    let resp: web_sys::Response = resp.dyn_into().map_err(|_| format!("{path}: not a response"))?;
    if !resp.ok() {
        return Err(format!("{path}: HTTP {}", resp.status()));
    }
    let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{path}: {e:?}"))?)
        .await
        .map_err(|e| format!("{path}: {e:?}"))?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// Loads game data, using an on-disk cache when it is still valid (native).
///
/// The cache key is a SHA-256 hash of `manifest.json` (which lists every data file) plus a
/// parser version. On a cache hit we decode the MessagePack file; otherwise we parse the JSON
/// and write a new cache. The result is wrapped in an `Arc` (a shared, reference-counted
/// pointer) so the app and background threads can share one copy without cloning it.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_game_data() -> Result<Arc<GameData>, String> {
    use sha2::{Digest, Sha256};
    let dir = std::env::var_os("POB_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root().join("data/poe1"));
    let manifest = std::fs::read(dir.join("manifest.json"))
        .map_err(|e| format!("reading {}: {e}", dir.join("manifest.json").display()))?;
    // Bump PARSE_VERSION when JSON parsing changes the decoded values, so old caches are
    // rebuilt. v2 switched to exact float parsing (serde_json `float_roundtrip`).
    const PARSE_VERSION: &[u8] = b"parse-v3";
    let mut hasher = Sha256::new();
    hasher.update(&manifest);
    hasher.update(PARSE_VERSION);
    // First 12 bytes of the hash, as 24 hex characters.
    let key: String = hasher.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect();
    let cache = directories::ProjectDirs::from("", "", "pob-rust")
        .map(|d| d.cache_dir().join(format!("gamedata-{key}.msgpack")));

    if let Some(path) = &cache {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(data) = GameData::decode(&bytes) {
                data.timeless_tables.add_data_dir(&dir);
                add_downloaded_tables(&data);
                return Ok(Arc::new(data));
            }
        }
    }
    let data = GameData::load(&dir).map_err(|e| format!("loading game data: {e}"))?;
    add_downloaded_tables(&data);
    if let Some(path) = &cache {
        // A cache write failure only costs startup time next run.
        if let (Some(parent), Ok(bytes)) = (path.parent(), data.encode()) {
            let _ = std::fs::create_dir_all(parent).and_then(|_| std::fs::write(path, bytes));
        }
    }
    Ok(Arc::new(data))
}

/// Lets the calculation find the timeless jewel tables downloaded earlier.
#[cfg(not(target_arch = "wasm32"))]
fn add_downloaded_tables(data: &GameData) {
    if let Some(dir) = crate::timeless::cache_dir() {
        data.timeless_tables.add_dir(dir);
    }
}

/// Loads game data in the browser.
///
/// The data is served as one MessagePack file next to the page; `cargo xtask web` builds it.
#[cfg(target_arch = "wasm32")]
pub async fn load_game_data() -> Result<Arc<GameData>, String> {
    let bytes = fetch_resource("gamedata.msgpack").await?;
    GameData::decode(&bytes).map(Arc::new).map_err(|e| e.to_string())
}
