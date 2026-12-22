//! Parity tool: runs the original Lua Path of Building (PoB) headless as an "oracle".
//!
//! The `oracle` subcommand loads build XML files into PoB and caches the computed stats as JSON
//! (see [`cache`]). The `compare` subcommand computes the same builds with pob-calc and reports
//! how many of PoB's outputs we match (see [`compare`]). See docs/07-testing-and-parity.md.

mod cache;
mod compare;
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
    /// Outputs go to `target/parity-cache/<commit>-<version>/<build-hash>.json`.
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
    /// Compare pob-calc's player outputs with PoB's for each build (PoB's are cached as by
    /// `oracle`), and report how many match.
    Compare {
        /// Show up to this many differing outputs per build.
        #[arg(long, default_value_t = 0)]
        diffs: usize,
        /// Recompute PoB's outputs even if a cached result exists.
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
        Command::Compare { diffs, no_cache, builds } => {
            run_compare(diffs, no_cache, &builds, cli.verbose)
        }
    }
}

fn run_compare(diffs: usize, no_cache: bool, inputs: &[PathBuf], verbose: bool) -> Result<()> {
    if inputs.is_empty() {
        bail!("pass one or more build XML files/directories");
    }
    let mut files = Vec::new();
    for p in inputs {
        collect_files(&oracle::absolute(p)?, "xml", &mut files)?;
    }
    let pin = pob_upstream::read_pin()?;
    let upstream = pob_upstream::require_checkout()?;
    let cache = Cache::new(&pin.commit);
    let mut oracle: Option<Oracle> = None;
    let mut ctx =
        OracleCtx { pin: &pin, upstream: &upstream, cache: &cache, oracle: &mut oracle, verbose };
    let game = pob_data::GameData::load(Path::new("data/poe1"))
        .map_err(|e| anyhow::anyhow!("loading data/poe1 (run from the repo root): {e}"))?;
    let load_ctx = pob_build::model::LoadContext::new(&game);

    let (mut full, mut equal, mut total, mut failed) = (0, 0, 0, 0);
    for path in &files {
        let xml = std::fs::read_to_string(path)?;
        let name = path.file_name().map(|s| s.to_string_lossy()).unwrap_or_default();
        let theirs = match oracle_outputs(&mut ctx, path, &xml, no_cache) {
            Ok((v, _)) => v,
            Err(e) => {
                failed += 1;
                eprintln!("PoB FAILED {name}: {e:#}");
                continue;
            }
        };
        let build = match pob_build::model::load_build(&xml, &load_ctx) {
            Ok(b) => b,
            Err(e) => {
                failed += 1;
                eprintln!("LOAD FAILED {name}: {e}");
                continue;
            }
        };
        let env = pob_calc::calculate(&build, &load_ctx);
        // Our player outputs, with each hand's as `MainHand.<key>` / `OffHand.<key>`.
        let mut ours = match pob_calc::output_json(&env.player) {
            Json::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        for (i, hand) in ["MainHand", "OffHand"].iter().enumerate() {
            let actor =
                pob_calc::Actor { output: env.player.hands[i].clone(), ..Default::default() };
            if let Json::Object(m) = pob_calc::output_json(&actor) {
                ours.extend(m.into_iter().map(|(k, v)| (format!("{hand}.{k}"), v)));
            }
        }
        let empty = serde_json::Map::new();
        let theirs = compare::flatten(theirs["player"].as_object().unwrap_or(&empty));
        let r = compare::compare(&ours, &theirs);
        println!(
            "{:6.2}%  {:>5}/{:<5}  {name}  ({} differ, {} missing, {} extra)",
            r.percent(),
            r.equal,
            r.total,
            r.differ.len(),
            r.missing.len(),
            r.extra.len()
        );
        for (k, o, t) in r.differ.iter().take(diffs) {
            println!("          {k}: ours {o} PoB {t}");
        }
        if diffs > 0 {
            for k in r.missing.iter().take(diffs) {
                println!("          {k}: PoB only");
            }
            for k in r.extra.iter().take(diffs) {
                println!("          {k}: ours only");
            }
        }
        full += usize::from(r.equal == r.total);
        equal += r.equal;
        total += r.total;
    }
    let share = if total == 0 { 100.0 } else { equal as f64 * 100.0 / total as f64 };
    println!(
        "{} builds: {full} match fully; {equal} of {total} outputs ({share:.2}%) match; {failed} failed",
        files.len()
    );
    Ok(())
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
    let mut ctx =
        OracleCtx { pin: &pin, upstream: &upstream, cache: &cache, oracle: &mut oracle, verbose };
    for path in &files {
        let xml = std::fs::read_to_string(path)?;
        let (value, status) = match oracle_outputs(&mut ctx, path, &xml, no_cache) {
            Ok((v, true)) => {
                cached += 1;
                (v, "cached")
            }
            Ok((v, false)) => {
                computed += 1;
                (v, "computed")
            }
            Err(e) => {
                failed += 1;
                eprintln!("FAILED {}: {e:#}", path.display());
                continue;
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

/// What computing (or reading back) PoB's outputs needs.
struct OracleCtx<'a> {
    pin: &'a pob_upstream::Pin,
    upstream: &'a Path,
    cache: &'a Cache,
    oracle: &'a mut Option<Oracle>,
    verbose: bool,
}

/// PoB's outputs for a build: from the cache (`true`), or computed and cached (`false`).
fn oracle_outputs(
    ctx: &mut OracleCtx<'_>,
    path: &Path,
    xml: &str,
    no_cache: bool,
) -> Result<(Json, bool)> {
    if let Some(v) = ctx.cache.get(xml).filter(|_| !no_cache) {
        return Ok((v, true));
    }
    let o = booted(ctx.oracle, ctx.upstream, ctx.verbose)?;
    let name = path.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default();
    o.load_xml(xml, &name)?;
    let outputs = o.outputs()?;
    let mut v = json!({
        "oracle": cache::ORACLE_VERSION,
        "upstream": { "tag": ctx.pin.tag, "commit": ctx.pin.commit },
        "source": path.file_name().map(|s| s.to_string_lossy()),
    });
    merge(&mut v, outputs);
    ctx.cache.put(xml, &v)?;
    Ok((v, false))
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
