//! The `pob` binary end to end: every committed build file round-trips through `encode` and
//! `decode`, and `inspect` loads it (as XML and as a share code).

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Runs `pob` with `args`, feeding `input` on standard input; returns standard output.
fn pob(args: &[&str], input: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pob"))
        .args(args)
        .arg("--data")
        .arg(root().join("data/poe1"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "pob {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn build_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in [
        "tests/corpus/hand",
        "crates/pob-build/tests/fixtures/upstream_saved",
        "crates/pob-build/tests/fixtures/load",
    ] {
        out.extend(
            std::fs::read_dir(root().join(dir))
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|x| x == "xml")),
        );
    }
    out.sort();
    out
}

#[test]
fn builds_round_trip_and_inspect() {
    // One thread per build: each `inspect` loads the game data, so running them one after
    // another took over 20 seconds. `thread::scope` lets the threads borrow local data and
    // joins them all at the end (a panic in one fails the test).
    let files = build_files();
    std::thread::scope(|scope| {
        for path in &files {
            scope.spawn(move || {
                let xml = std::fs::read_to_string(path).unwrap();
                let code = pob(&["encode"], &xml);
                assert_eq!(pob(&["decode"], &code), xml, "{}", path.display());
                let json: serde_json::Value =
                    serde_json::from_str(&pob(&["inspect", "--json"], &code)).unwrap();
                assert!(json["build"]["level"].is_number(), "{}", path.display());
                let summary = pob(&["inspect", path.to_str().unwrap()], "");
                assert!(summary.starts_with("Level "), "{}: {summary}", path.display());
            });
        }
    });
}
