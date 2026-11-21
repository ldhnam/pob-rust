//! Dev task runner. Usage: `cargo xtask <command>`.
//!
//! Commands:
//!   fetch-upstream   Clone upstream PoB into upstream/PathOfBuilding/ (if missing) and check out
//!                    the commit pinned in upstream.toml

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fetch-upstream") => fetch_upstream(),
        Some(other) => bail!("unknown command `{other}`\n\n{USAGE}"),
        None => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

const USAGE: &str = "usage: cargo xtask <command>

commands:
  fetch-upstream   clone upstream PoB (full history) into upstream/PathOfBuilding/
                   and check out the commit pinned in upstream.toml";

fn fetch_upstream() -> Result<()> {
    let pin = pob_upstream::read_pin()?;
    let dir = pob_upstream::checkout_dir();
    let short = &pin.commit[..12];

    if pob_upstream::head_commit(&dir).as_deref() == Some(pin.commit.as_str()) {
        println!("upstream {} ({short}) already checked out at {}", pin.tag, dir.display());
        return Ok(());
    }

    if !dir.join(".git").exists() {
        if dir.exists() {
            bail!("{} exists but is not a git clone; move it away and retry", dir.display());
        }
        let parent = dir.parent().context("upstream dir has no parent")?;
        std::fs::create_dir_all(parent)?;
        println!("cloning {} into {} (full history, blobs on demand)", pin.repo, dir.display());
        // Partial clone: all commits and trees, file contents fetched lazily. Keeps `git log`/`blame`
        // usable without downloading every historical version of every image.
        git(
            parent,
            &["clone", "--filter=blob:none", "--no-checkout", &pin.repo, &dir.to_string_lossy()],
        )?;
    }

    if !git_ok(&dir, &["cat-file", "-e", &format!("{}^{{commit}}", pin.commit)]) {
        println!("fetching new upstream commits");
        git(&dir, &["fetch", "--tags", "origin"])?;
    }
    println!("checking out {} ({short})", pin.tag);
    git(&dir, &["checkout", "--quiet", "--detach", &pin.commit])?;

    match pob_upstream::head_commit(&dir) {
        Some(head) if head == pin.commit => {
            println!("done: {}", dir.display());
            Ok(())
        }
        other => bail!("expected HEAD {} after checkout, got {other:?}", pin.commit),
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .context("running git (is it installed?)")?;
    if !status.success() {
        bail!("`git {}` failed with {status}", args.join(" "));
    }
    Ok(())
}

fn git_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
