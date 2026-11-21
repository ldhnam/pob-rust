//! On-disk cache of oracle outputs: `target/parity-cache/<upstream-commit>/<build-hash>.json`.
//!
//! The key is the upstream commit plus a hash of (oracle driver version, build XML), so outputs are
//! recomputed only when the pin, the driver, or the build changes.

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

/// Bump when the oracle driver or the output format changes, to invalidate old cache entries.
pub const ORACLE_VERSION: &str = "oracle-v1";

pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn new(commit: &str) -> Self {
        Self { dir: pob_upstream::workspace_root().join("target/parity-cache").join(commit) }
    }

    pub fn path_for(&self, xml: &str) -> PathBuf {
        self.dir.join(format!("{}.json", build_hash(xml)))
    }

    pub fn get(&self, xml: &str) -> Option<Json> {
        let text = std::fs::read_to_string(self.path_for(xml)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn put(&self, xml: &str, value: &Json) -> Result<PathBuf> {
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

/// Short, stable hash identifying a build for the cache.
pub fn build_hash(xml: &str) -> String {
    let mut h = Sha256::new();
    h.update(ORACLE_VERSION.as_bytes());
    h.update([0]);
    h.update(xml.as_bytes());
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}
