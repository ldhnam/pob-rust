//! Dev task runner. Usage: `cargo xtask <command>`.
//!
//! Commands (see `USAGE`):
//! - `fetch-upstream`: clone the Lua Path of Building (PoB) into `upstream/PathOfBuilding/` if it
//!   is missing, then check out the commit pinned in `upstream.toml` ([`fetch_upstream`]).
//! - `web`: build the GUI for the browser into `target/web/` ([`build_web`]).
//! - `check`: every check to pass before a commit ([`check::check`]).
//! - `dist`: pack the `pob` program and its game data into `target/dist/` ([`build_dist`]).
//! - `wasm`: build the JavaScript package into `target/wasm/` ([`build_wasm`]).

mod changed;
mod check;
mod memory;

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use pob_data::raw::LEGION_ART;
use sha2::{Digest, Sha256};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fetch-upstream") => fetch_upstream(),
        Some("web") => build_web(),
        Some("check") => match args.get(1).map(String::as_str) {
            None => check::check(check::Scope::All),
            Some("--fixtures") => check::check(check::Scope::WithFixtures),
            Some("--changed") => check::check(check::Scope::Changed),
            Some(other) => bail!("unknown option `{other}`\n\n{USAGE}"),
        },
        Some("dist") => build_dist(match args.get(1).map(String::as_str) {
            Some("--target") => Some(args.get(2).context("--target needs a name")?),
            Some(other) => bail!("unknown option `{other}`\n\n{USAGE}"),
            None => None,
        }),
        Some("wasm") => build_wasm(args.get(1).is_some_and(|a| a == "--test")),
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
                   (serve it with: python3 -m http.server -d target/web 8080)
  check [--changed | --fixtures]
                   run the checks to pass before a commit; --changed runs those that the
                   files changed since origin/main can affect, and after a fix only those
                   that the fix can affect; --fixtures runs all of them and compares the
                   fixtures with PoB
  dist [--target <triple>]
                   pack the `pob` program with its game data into target/dist/, for this system
                   or another one (which needs its Rust target and a linker)
  wasm [--test]    build the JavaScript package into target/wasm/; --test also checks it
                   in Node against the native `pob` program";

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
        // The two settings stop Git for Windows from changing the line endings: the exports must
        // read the same bytes on every system. PoB's `.gitattributes` has `text=auto`, which alone
        // means the system's own endings.
        let endings = ["--config", "core.autocrlf=false", "--config", "core.eol=lf"];
        let options = ["clone", "--filter=blob:none", "--no-checkout"];
        git(parent, &[&options[..], &endings, &[&pin.repo, &dir.to_string_lossy()]].concat())?;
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

/// Compiles a crate to wasm and lets `wasm-bindgen` write its JavaScript files to `out`.
/// `artifact` is the compiled file's name, where a library's dashes become underscores.
fn wasm_package(root: &Path, krate: &str, artifact: &str, out: &Path, types: bool) -> Result<()> {
    println!("building {krate} for wasm32 (release)");
    let status = Command::new(env!("CARGO"))
        .args(["build", "--release", "--target", "wasm32-unknown-unknown", "-p", krate])
        .current_dir(root)
        .status()?;
    if !status.success() {
        bail!("wasm build failed");
    }
    let mut bindgen = Command::new("wasm-bindgen");
    bindgen.args(["--target", "web", "--out-dir"]).arg(out);
    if !types {
        bindgen.arg("--no-typescript");
    }
    let status = bindgen
        .arg(root.join(format!("target/wasm32-unknown-unknown/release/{artifact}.wasm")))
        .status()
        .context("running wasm-bindgen (install: cargo install wasm-bindgen-cli --version <same as Cargo.lock>)")?;
    if !status.success() {
        bail!("wasm-bindgen failed");
    }
    Ok(())
}

/// Writes the game data to `out` as one MessagePack file, `gamedata.msgpack`.
fn write_game_data(root: &Path, out: &Path) -> Result<pob_data::GameData> {
    println!("encoding game data");
    let data =
        pob_data::GameData::load(&root.join("data/poe1")).map_err(|e| anyhow::anyhow!("{e}"))?;
    std::fs::write(
        out.join("gamedata.msgpack"),
        data.encode().map_err(|e| anyhow::anyhow!("{e}"))?,
    )?;
    Ok(data)
}

/// Builds the JavaScript package (`pob-wasm`) into `target/wasm/`: wasm, JS glue, TypeScript
/// types, `package.json` and the game data. With `test`, checks it in Node.
fn build_wasm(test: bool) -> Result<()> {
    let root = pob_upstream::workspace_root();
    let out = root.join("target/wasm");
    wasm_package(&root, "pob-wasm", "pob_wasm", &out, true)?;
    let package = format!(
        r#"{{
  "name": "pob-wasm",
  "version": "{}",
  "description": "Path of Building's numbers for a build, in the browser or Node",
  "license": "MIT",
  "type": "module",
  "main": "pob_wasm.js",
  "types": "pob_wasm.d.ts",
  "files": ["pob_wasm.js", "pob_wasm.d.ts", "pob_wasm_bg.wasm", "gamedata.msgpack"]
}}
"#,
        env!("CARGO_PKG_VERSION")
    );
    std::fs::write(out.join("package.json"), package)?;
    write_game_data(&root, &out)?;
    if test {
        println!("checking the package in Node");
        let built = Command::new(env!("CARGO"))
            .args(["build", "--release", "-p", "pob-cli"])
            .current_dir(&root)
            .status()?;
        if !built.success() {
            bail!("building the `pob` program failed");
        }
        let status = Command::new("node")
            .arg(root.join("crates/pob-wasm/tests/node.mjs"))
            .args([&out, &root.join("target/release/pob"), &root])
            .status()
            .context("running node (is it installed?)")?;
        if !status.success() {
            bail!("the package gives other results than the native program");
        }
    }
    println!("done: {}", out.display());
    Ok(())
}

/// Packs the `pob` program, the game data and the licences into one archive in `target/dist/`,
/// with its SHA-256 next to it. An archive for this system is unpacked elsewhere and tried out.
fn build_dist(target: Option<&String>) -> Result<()> {
    let root = pob_upstream::workspace_root();
    let host = host_target()?;
    let target = target.unwrap_or(&host);
    println!("building pob for {target} (release)");
    let mut build = Command::new(env!("CARGO"));
    build.args(["build", "--release", "-p", "pob-cli", "--target", target]).current_dir(&root);
    if target.ends_with("windows-msvc") {
        // Puts Microsoft's C runtime into the program. Otherwise it needs `VCRUNTIME140.dll`, which
        // a new Windows doesn't have.
        let flags = r#"rustflags=["-C", "target-feature=+crt-static"]"#;
        build.args(["--config", &format!("target.{target}.{flags}")]);
    }
    if !build.status()?.success() {
        bail!("the build failed (for another system: `rustup target add {target}` and a linker)");
    }

    let windows = target.contains("windows");
    let program = if windows { "pob.exe" } else { "pob" };
    let name = format!("pob-{}-{target}", env!("CARGO_PKG_VERSION"));
    let dist = root.join("target/dist");
    let folder = dist.join(&name);
    // Start clean, so files from an earlier run don't end up in the archive.
    if folder.exists() {
        std::fs::remove_dir_all(&folder)?;
    }
    copy_dir(&root.join("data/poe1"), &folder.join("data/poe1"))?;
    for file in ["LICENSE", "THIRD_PARTY.md"] {
        std::fs::copy(root.join(file), folder.join(file))?;
    }
    std::fs::copy(
        root.join("target").join(target).join("release").join(program),
        folder.join(program),
    )?;

    let archive = format!("{name}.{}", if windows { "zip" } else { "tar.gz" });
    println!("packing {archive}");
    // `-a` picks the format from the file name (zip needs the `tar` of macOS or Windows).
    run(Command::new("tar").args(["-a", "-cf", &archive, &name]).current_dir(&dist))?;

    let bytes = std::fs::read(dist.join(&archive))?;
    let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(dist.join(format!("{archive}.sha256")), format!("{hash}  {archive}\n"))?;

    if *target == host {
        println!("trying it out");
        let dir = std::env::temp_dir().join(format!("pob-dist-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let tried = try_archive(&root, &dist.join(&archive), &dir.join(&name).join(program), &dir);
        std::fs::remove_dir_all(&dir)?;
        tried?;
    }
    println!("done: {} ({} MB)", dist.join(&archive).display(), bytes.len() / 1_000_000);
    Ok(())
}

/// Unpacks an archive in `dir`, outside the repository, and calculates a build with it.
fn try_archive(root: &Path, archive: &Path, program: &Path, dir: &Path) -> Result<()> {
    run(Command::new("tar").arg("-xf").arg(archive).current_dir(dir))?;
    let build = root.join("tests/corpus/hand/02-cyclone-melee.xml");
    let out = Command::new(program).arg("calc").arg(build).current_dir(dir).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !text.starts_with("Main skill: Cyclone") {
        bail!("the packed program failed: {text}{}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(())
}

/// This computer's target name, such as `aarch64-apple-darwin`, from `rustc -vV`.
fn host_target() -> Result<String> {
    let out = Command::new("rustc").arg("-vV").output().context("running rustc")?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: ").map(String::from))
        .context("`rustc -vV` names no host")
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let path = entry?.path();
        let dest = to.join(path.file_name().expect("a folder entry has a name"));
        if path.is_dir() {
            copy_dir(&path, &dest)?;
        } else {
            std::fs::copy(&path, &dest)?;
        }
    }
    Ok(())
}

/// Runs a command, failing if it exits with an error.
fn run(command: &mut Command) -> Result<()> {
    // `cargo xtask` runs with variables about the xtask package. Passed on, they make some crates
    // (`ring`, and all that use it) build again each time after a plain `cargo` command.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("CARGO_PKG_") || text.starts_with("CARGO_MANIFEST_") {
            command.env_remove(&name);
        }
    }
    let status = command.status().with_context(|| format!("running {command:?}"))?;
    if !status.success() {
        bail!("{command:?} failed with {status}");
    }
    Ok(())
}

/// Builds the web version of the GUI into `target/web/`: wasm + JS glue, `index.html`, the game
/// data as one MessagePack file, and the tree sprite metadata and art.
fn build_web() -> Result<()> {
    let root = pob_upstream::workspace_root();
    let out = root.join("target/web");
    wasm_package(&root, "pob-gui", "pob-gui", &out.join("pkg"), false)?;

    std::fs::write(out.join("index.html"), INDEX_HTML)?;

    let data = write_game_data(&root, &out)?;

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
    for ver in pob_data::raw::TREE_VERSIONS.iter().chain(&[LEGION_ART]) {
        let rel = format!("data/poe1/tree/{ver}/sprites.json");
        std::fs::create_dir_all(out.join(&rel).parent().expect("has parent"))?;
        std::fs::copy(root.join(&rel), out.join(&rel))?;
    }
    for dir in pob_data::raw::TREE_VERSIONS.iter().chain(&[LEGION_ART, "jewels"]) {
        let src = root.join("assets/tree").join(dir);
        let dst = out.join("assets/tree").join(dir);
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
