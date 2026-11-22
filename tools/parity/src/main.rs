//! Parity tool: runs the original Lua Path of Building (PoB) headless as an "oracle".
//!
//! The `oracle` subcommand loads build XML files into PoB and caches the computed stats as JSON
//! (see [`cache`]). Later these outputs will be compared with pob-calc's.
//! See docs/07-testing-and-parity.md.

mod cache;
mod oracle;

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value as Json, json};

use crate::cache::Cache;
use crate::oracle::Oracle;

#[derive(Parser)]
#[command(about = "Upstream parity tooling for pob-rust")]
struct Cli {
    /// Print PoB's console output to stderr.
    #[arg(long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run PoB headless on builds and cache the computed outputs as JSON.
    ///
    /// Outputs go to `target/parity-cache/<commit>/<build-hash>.json`.
    Oracle {
        /// Compute the default "new build" and print it (not cached).
        #[arg(long, conflicts_with = "builds")]
        new_build: bool,
        /// Also print each build's JSON to stdout.
        #[arg(long)]
        print: bool,
        /// Recompute even if a cached result exists.
        #[arg(long)]
        no_cache: bool,
        /// Build XML files, or directories searched recursively for *.xml.
        builds: Vec<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Oracle { new_build, print, no_cache, builds } => {
            run_oracle(new_build, print, no_cache, &builds, cli.verbose)
        }
    }
}

fn run_oracle(
    new_build: bool,
    print: bool,
    no_cache: bool,
    inputs: &[PathBuf],
    verbose: bool,
) -> Result<()> {
    if !new_build && inputs.is_empty() {
        bail!("pass --new-build or one or more build XML files/directories");
    }
    let mut files = Vec::new();
    for p in inputs {
        collect_files(&oracle::absolute(p)?, "xml", &mut files)?;
    }
    if !new_build && files.is_empty() {
        bail!("no .xml files found");
    }
    let pin = pob_upstream::read_pin()?;
    let upstream = pob_upstream::require_checkout()?;
    let cache = Cache::new(&pin.commit);

    // Booting PoB takes about 2 s, so boot it lazily, only once something isn't cached.
    let mut oracle: Option<Oracle> = None;

    if new_build {
        let o = booted(&mut oracle, &upstream, verbose)?;
        o.new_build()?;
        println!("{}", serde_json::to_string_pretty(&o.outputs()?)?);
        return Ok(());
    }

    let (mut computed, mut cached, mut failed) = (0, 0, 0);
    for path in &files {
        let xml = std::fs::read_to_string(path)?;
        let (value, status) = match cache.get(&xml).filter(|_| !no_cache) {
            Some(v) => {
                cached += 1;
                (v, "cached")
            }
            None => {
                let o = booted(&mut oracle, &upstream, verbose)?;
                let name = path.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
                match o.load_xml(&xml, &name).and_then(|()| o.outputs()) {
                    Ok(outputs) => {
                        let mut v = json!({
                            "oracle": cache::ORACLE_VERSION,
                            "upstream": { "tag": pin.tag, "commit": pin.commit },
                            "source": path.file_name().map(|s| s.to_string_lossy()),
                        });
                        merge(&mut v, outputs);
                        cache.put(&xml, &v)?;
                        computed += 1;
                        (v, "computed")
                    }
                    Err(e) => {
                        failed += 1;
                        eprintln!("FAILED {}: {e:#}", path.display());
                        continue;
                    }
                }
            }
        };
        eprintln!("{status:>8}  {}  ->  {}", path.display(), cache.path_for(&xml).display());
        if print {
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
    }
    eprintln!("{} builds: {computed} computed, {cached} cached, {failed} failed", files.len());
    if failed > 0 {
        bail!("{failed} build(s) failed");
    }
    Ok(())
}

/// Returns the booted oracle, booting it into `slot` on first use.
///
/// The lifetime `'a` says the returned reference borrows from `slot`, so it stays valid as long
/// as the caller's `Option<Oracle>` does.
fn booted<'a>(slot: &'a mut Option<Oracle>, upstream: &Path, verbose: bool) -> Result<&'a Oracle> {
    if slot.is_none() {
        *slot = Some(Oracle::boot(upstream, verbose)?);
    }
    Ok(slot.as_ref().expect("booted above"))
}

/// Copies the keys of the JSON object `from` into the JSON object `into`.
fn merge(into: &mut Json, from: Json) {
    if let (Some(a), Json::Object(b)) = (into.as_object_mut(), from) {
        a.extend(b);
    }
}

/// Collects files with extension `ext` from `path` (a file, or a directory searched recursively),
/// sorted for deterministic order.
fn collect_files(path: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<()> {
    if path.is_file() {
        out.push(path.to_path_buf());
        return Ok(());
    }
    if !path.is_dir() {
        bail!("{} does not exist", path.display());
    }
    let mut found = Vec::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let p = entry?.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
                found.push(p);
            }
        }
    }
    found.sort();
    out.extend(found);
    Ok(())
}
