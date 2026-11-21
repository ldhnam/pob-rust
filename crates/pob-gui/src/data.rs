//! Loading game data and resources: from disk natively, over HTTP in the browser.

use std::sync::Arc;

use pob_data::GameData;

/// Repo root in development builds (native). `POB_DATA_DIR` / `POB_ASSETS_DIR` override the
/// data and asset folders.
#[cfg(not(target_arch = "wasm32"))]
fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Reads a resource by its path relative to the repo root / web root, e.g.
/// `data/poe1/tree/3_30/sprites.json` or `assets/tree/3_30/skills-3.jpg`.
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

/// Fetches a resource relative to the page (web).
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

/// Loads game data from the cache when it matches the current manifest, else from JSON (and then
/// writes the cache). The cache key is the SHA-256 of `manifest.json` (which covers every file)
/// plus a parser version.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_game_data() -> Result<Arc<GameData>, String> {
    use sha2::{Digest, Sha256};
    let dir = std::env::var_os("POB_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root().join("data/poe1"));
    let manifest = std::fs::read(dir.join("manifest.json"))
        .map_err(|e| format!("reading {}: {e}", dir.join("manifest.json").display()))?;
    // Bump PARSE_VERSION when JSON parsing changes the decoded values (v2: exact float parsing,
    // serde_json `float_roundtrip`), so old caches are rebuilt.
    const PARSE_VERSION: &[u8] = b"parse-v2";
    let mut hasher = Sha256::new();
    hasher.update(&manifest);
    hasher.update(PARSE_VERSION);
    let key: String = hasher.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect();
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

/// Web: game data is served as one MessagePack file next to the page (`cargo xtask web`).
#[cfg(target_arch = "wasm32")]
pub async fn load_game_data() -> Result<Arc<GameData>, String> {
    let bytes = fetch_resource("gamedata.msgpack").await?;
    GameData::decode(&bytes).map(Arc::new).map_err(|e| e.to_string())
}
