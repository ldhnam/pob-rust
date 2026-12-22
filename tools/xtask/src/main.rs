//! Dev task runner. Usage: `cargo xtask <command>`.
//!
//! Commands (see `USAGE`):
//! - `fetch-upstream`: clone the Lua Path of Building (PoB) into `upstream/PathOfBuilding/` if it
//!   is missing, then check out the commit pinned in `upstream.toml` ([`fetch_upstream`]).
//! - `web`: build the GUI for the browser into `target/web/` ([`build_web`]).

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fetch-upstream") => fetch_upstream(),
        Some("web") => build_web(),
        Some(other) => bail!("unknown command `{other}`\n\n{USAGE}"),
        None => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

/// Help text printed with no command, or after an unknown one.
const USAGE: &str = "usage: cargo xtask <command>

commands:
  fetch-upstream   clone upstream PoB (full history) into upstream/PathOfBuilding/
                   and check out the commit pinned in upstream.toml
  web              build the GUI for the browser into target/web/
                   (serve it with: python3 -m http.server -d target/web 8080)";

/// Clones PoB if needed and checks out the pinned commit. Does nothing if it is already there.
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
        // Partial clone: all commits and trees, file contents fetched lazily. Keeps `git log` and
        // `git blame` usable without downloading every historical version of every image.
        git(
            parent,
            &["clone", "--filter=blob:none", "--no-checkout", &pin.repo, &dir.to_string_lossy()],
        )?;
    }

    // `^{commit}` asks git whether the commit exists locally; `{{` is an escaped `{` in format!.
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

/// Runs `git` with `args` in `dir`, failing if it exits with an error.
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

/// Runs `git` quietly and reports only whether it succeeded.
fn git_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Builds the web version of the GUI into `target/web/`: wasm + JS glue, `index.html`, the game
/// data as one MessagePack file, and the tree sprite metadata and art.
fn build_web() -> Result<()> {
    let root = pob_upstream::workspace_root();
    let out = root.join("target/web");
    println!("building pob-gui for wasm32 (release)");
    let status = Command::new(env!("CARGO"))
        .args(["build", "--release", "--target", "wasm32-unknown-unknown", "-p", "pob-gui"])
        .current_dir(&root)
        .status()?;
    if !status.success() {
        bail!("wasm build failed");
    }
    let wasm = root.join("target/wasm32-unknown-unknown/release/pob-gui.wasm");
    let status = Command::new("wasm-bindgen")
        .args(["--target", "web", "--no-typescript", "--out-dir"])
        .arg(out.join("pkg"))
        .arg(&wasm)
        .status()
        .context("running wasm-bindgen (install: cargo install wasm-bindgen-cli --version <same as Cargo.lock>)")?;
    if !status.success() {
        bail!("wasm-bindgen failed");
    }

    std::fs::write(out.join("index.html"), INDEX_HTML)?;

    println!("encoding game data");
    let data =
        pob_data::GameData::load(&root.join("data/poe1")).map_err(|e| anyhow::anyhow!("{e}"))?;
    std::fs::write(
        out.join("gamedata.msgpack"),
        data.encode().map_err(|e| anyhow::anyhow!("{e}"))?,
    )?;

    // The page fetches a timeless jewel's table when a build needs it. The big ones come from
    // PoB's checkout; without one, those jewels do nothing in this web build.
    println!("copying timeless jewel tables");
    let tables = out.join("data/poe1/timeless");
    std::fs::create_dir_all(&tables)?;
    let sources = [
        root.join("data/poe1/timeless"),
        pob_upstream::checkout_dir().join("src/Data/TimelessJewelData"),
    ];
    for f in data.timeless.files.values().flatten() {
        match sources.iter().map(|d| d.join(&f.file)).find(|p| p.is_file()) {
            Some(path) => {
                std::fs::copy(path, tables.join(&f.file))?;
            }
            None => println!("  {} is missing (run `cargo xtask fetch-upstream`)", f.file),
        }
    }

    println!("copying tree sprites and art");
    for ver in pob_data::raw::TREE_VERSIONS {
        let rel = format!("data/poe1/tree/{ver}/sprites.json");
        std::fs::create_dir_all(out.join(&rel).parent().expect("has parent"))?;
        std::fs::copy(root.join(&rel), out.join(&rel))?;
        let src = root.join("assets/tree").join(ver);
        let dst = out.join("assets/tree").join(ver);
        std::fs::create_dir_all(&dst)?;
        for entry in std::fs::read_dir(&src)? {
            let p = entry?.path();
            if p.is_file() {
                std::fs::copy(&p, dst.join(p.file_name().expect("file")))?;
            }
        }
    }
    println!("done: {}\n  serve: python3 -m http.server -d target/web 8080", out.display());
    Ok(())
}

/// The page that loads the wasm build. `r#"..."#` is a raw string, so quotes need no escaping.
const INDEX_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Path of Building (Rust)</title>
<style>
  html, body { margin: 0; height: 100%; background: #1b1b1b; color: #ccc; font-family: sans-serif; overflow: hidden; }
  #pob_canvas { width: 100%; height: 100%; display: block; }
  #status { position: absolute; top: 45%; width: 100%; text-align: center; }
</style>
</head>
<body>
<canvas id="pob_canvas"></canvas>
<div id="status">Loading game data...</div>
<script type="module">
  import init from "./pkg/pob-gui.js";
  init();
</script>
</body>
</html>
"#;
