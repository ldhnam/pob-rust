//! On-disk cache of oracle outputs, stored at
//! `target/parity-cache/<commit>-<version>/<build-hash>.json`.
//!
//! The *oracle* is the original Lua Path of Building (PoB), run headless to get reference numbers.
//! A cache entry is keyed by the pinned PoB commit plus a hash of the oracle driver version and the
//! build XML. So outputs are recomputed only when the pin, the driver, or the build changes.
//! [`Cache`] reads and writes entries; [`build_hash`] computes the file name.

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

/// Bump when the oracle driver or the output format changes, to invalidate old cache entries.
pub const ORACLE_VERSION: &str = "oracle-v4";

/// The cache directory for one pinned PoB commit.
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    /// Points at `target/parity-cache/<commit>-<version>` (the directory is created on first write).
    pub fn new(commit: &str) -> Self {
        let all = pob_upstream::workspace_root().join("target/parity-cache");
        Self { dir: all.join(format!("{commit}-{ORACLE_VERSION}")) }
    }

    /// The cache file path for this build XML.
    pub fn path_for(&self, xml: &str) -> PathBuf {
        self.dir.join(format!("{}.json", build_hash(xml)))
    }

    /// Returns the cached outputs, or `None` if the entry is missing or unreadable.
    pub fn get(&self, xml: &str) -> Option<Json> {
        let text = std::fs::read_to_string(self.path_for(xml)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Stores `value` for this build and returns the file path it was written to.
    pub fn put(&self, xml: &str, value: &Json) -> Result<PathBuf> {
        // The first entry for a new commit or version: nothing reads the older ones any more.
        if !self.dir.exists()
            && let Some(all) = self.dir.parent().filter(|all| all.exists())
        {
            std::fs::remove_dir_all(all).with_context(|| format!("clearing {}", all.display()))?;
        }
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("creating {}", self.dir.display()))?;
        let path = self.path_for(xml);
        // Write to a temp file first so an interrupted run never leaves a truncated entry.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(value)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(path)
    }
}

/// Short, stable hash that names a build's cache file.
///
/// It is the first 16 bytes of SHA-256 over the oracle version, a zero separator byte and the XML,
/// written as 32 hex characters.
pub fn build_hash(xml: &str) -> String {
    let mut h = Sha256::new();
    h.update(ORACLE_VERSION.as_bytes());
    h.update([0]);
    h.update(xml.as_bytes());
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}
