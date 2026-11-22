//! Dev-tool helper: reads `upstream.toml` and finds the pinned Path of Building (PoB) checkout.
//!
//! The checkout is a full-history git clone of the Lua PoB at `upstream/PathOfBuilding/`
//! (gitignored, never committed). `cargo xtask fetch-upstream` creates it and moves it to the
//! pinned commit. It doubles as a local copy of PoB for searching, `git log` and `git blame` while
//! porting. Set `POB_UPSTREAM_DIR` to use an existing clone somewhere else instead.
//! Main entry points: [`read_pin`] and [`require_checkout`].

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// The whole `upstream.toml` file; the pin lives under its `[upstream]` table.
///
/// `#[derive(Deserialize)]` lets serde (here via the `toml` crate) fill the struct from the file,
/// matching field names to keys.
#[derive(Debug, Clone, Deserialize)]
struct UpstreamFile {
    upstream: Pin,
}

/// The pinned PoB revision from `upstream.toml`: repository URL, release tag and commit SHA.
#[derive(Debug, Clone, Deserialize)]
pub struct Pin {
    pub repo: String,
    pub tag: String,
    pub commit: String,
}

/// Root of the cargo workspace (this crate lives at `tools/pob-upstream`).
///
/// `env!("CARGO_MANIFEST_DIR")` is filled in at compile time with this crate's directory.
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("pob-upstream is two levels below the workspace root")
        .to_path_buf()
}

/// Reads and validates `upstream.toml` at the workspace root.
pub fn read_pin() -> Result<Pin> {
    let path = workspace_root().join("upstream.toml");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let file: UpstreamFile =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let pin = file.upstream;
    if pin.commit.len() != 40 || !pin.commit.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("upstream.toml: `commit` must be a full 40-character hex SHA, got {:?}", pin.commit);
    }
    Ok(pin)
}

/// Where the PoB clone lives (whether or not it exists yet).
pub fn checkout_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("POB_UPSTREAM_DIR") {
        return PathBuf::from(dir);
    }
    workspace_root().join("upstream").join("PathOfBuilding")
}

/// The commit currently checked out in `dir`, if it is a git clone.
pub fn head_commit(dir: &Path) -> Option<String> {
    let out = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(dir).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The PoB clone root, checked out at the pinned commit.
///
/// Returns an error telling the user how to fix it when the clone is missing or at another commit.
pub fn require_checkout() -> Result<PathBuf> {
    let pin = read_pin()?;
    let dir = checkout_dir();
    match head_commit(&dir) {
        Some(head) if head == pin.commit => Ok(dir),
        Some(head) => bail!(
            "upstream clone at {} is at {} but upstream.toml pins {} ({})\n  run: cargo xtask fetch-upstream",
            dir.display(),
            &head[..12.min(head.len())],
            pin.tag,
            &pin.commit[..12]
        ),
        None => bail!(
            "upstream PoB is not cloned yet at {}\n  run: cargo xtask fetch-upstream",
            dir.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_in_repo_is_valid() {
        let pin = read_pin().unwrap();
        assert!(pin.repo.starts_with("https://"));
        assert!(!pin.tag.is_empty());
    }
}
