//! What `cargo xtask check --changed` has to run: the checks that the files changed since `main`
//! can affect.
//!
//! Tests are chosen by crate: the changed crates and every crate that uses them. When in doubt
//! (game data, dependencies, a file nobody thought of) everything runs.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Crates that the public API's doc test and nothing below it can notice.
const LEAVES: [&str; 6] = ["pob-gui", "pob-cli", "pob-wasm", "pob-import", "xtask", "parity"];

/// Which checks to run. The quick ones (formatting, clippy, dependencies) always do.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub tests: Tests,
    pub doc_tests: bool,
    pub wasm: bool,
    pub codegen: bool,
    pub fixtures: Fixtures,
}

/// Which test fixtures to compare with what PoB gives now.
#[derive(Debug, Clone, PartialEq)]
pub enum Fixtures {
    None,
    /// Those that what several fixtures share is most likely to change (see `check::FIXTURES`).
    Shared,
    All,
    /// The fixtures of these names: only their own scripts or files changed.
    Of(BTreeSet<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tests {
    All,
    /// The tests of these crates and of the crates that use them.
    Of(BTreeSet<String>),
}

impl Plan {
    /// Everything, with or without the comparison with PoB.
    pub fn full(fixtures: Fixtures) -> Self {
        Self { tests: Tests::All, doc_tests: true, wasm: true, codegen: true, fixtures }
    }

    /// What these changed files (relative to the repository) call for. `known` has the fixtures
    /// that have a script of their own.
    pub fn of(files: &[String], known: &BTreeSet<String>) -> Self {
        let mut crates = BTreeSet::new();
        let (mut all, mut all_fixtures, mut codegen) = (false, false, false);
        let mut fixtures = BTreeSet::new();
        for file in files {
            let parts: Vec<&str> = file.split('/').collect();
            match parts.as_slice() {
                // Before the crates: a read-me in a crate is text too.
                _ if file.ends_with(".md") => {}
                [".gitignore" | "docs" | "prototypes" | "fuzz" | "scripts", ..] => {}
                // The list of fixtures: a new one brings its own file, the others stay the same.
                ["tools", "pob-export", "src", "fixtures.rs"] => {
                    crates.insert("pob-export".into());
                }
                ["tools", "pob-export", "src", "fixtures", script] => {
                    crates.insert("pob-export".into());
                    match fixture_name(script, known) {
                        Some(name) => _ = fixtures.insert(name),
                        None => all_fixtures = true,
                    }
                }
                ["crates" | "tools", name, rest @ ..] => {
                    crates.insert((*name).to_string());
                    // These run PoB, or write the generated code.
                    if matches!(*name, "pob-export" | "pob-lua-host" | "pob-upstream") {
                        (all_fixtures, codegen) = (true, true);
                    }
                    codegen |= rest.contains(&"generated");
                    if let ["tests", "fixtures", inside @ ..] = rest {
                        let own = match inside {
                            [file] => fixture_name(file, known),
                            // Builds, which several fixtures are made from.
                            _ => None,
                        };
                        match own {
                            Some(name) => _ = fixtures.insert(name),
                            None => all_fixtures = true,
                        }
                        // `pob-mods` reads this crate's fixture without depending on it.
                        all |= *name == "pob-modparser";
                    }
                }
                _ => (all, all_fixtures, codegen) = (true, true, true),
            }
        }
        let below_leaves = crates.iter().any(|c| {
            !LEAVES.contains(&c.as_str()) && !matches!(c.as_str(), "pob-export" | "pob-lua-host")
        });
        Self {
            doc_tests: all || below_leaves,
            wasm: all || crates.iter().any(|c| c.starts_with("pob-") && c != "pob-cli"),
            tests: if all { Tests::All } else { Tests::Of(crates) },
            codegen,
            fixtures: match (all_fixtures, fixtures.is_empty()) {
                (true, _) => Fixtures::Shared,
                (false, true) => Fixtures::None,
                (false, false) => Fixtures::Of(fixtures),
            },
        }
    }
}

/// The fixture a file is for, by its name without the endings; `None` if there is no such one.
fn fixture_name(file: &str, known: &BTreeSet<String>) -> Option<String> {
    let stem = file.split('.').next()?;
    known.get(stem).cloned()
}

/// The fixtures with a script of their own in `pob-export`.
pub fn known_fixtures(root: &Path) -> Result<BTreeSet<String>> {
    let folder = root.join("tools/pob-export/src/fixtures");
    let files = std::fs::read_dir(&folder).with_context(|| folder.display().to_string())?;
    let names = files.filter_map(|f| f.ok()?.path().file_stem()?.to_str().map(str::to_string));
    Ok(names.collect())
}

impl Tests {
    /// The tests as `cargo nextest` arguments; `None` when there are none to run.
    pub fn args(&self) -> Option<Vec<String>> {
        match self {
            Tests::All => Some(Vec::new()),
            Tests::Of(crates) if crates.is_empty() => None,
            Tests::Of(crates) => {
                // `=` matches the whole name.
                let sets: Vec<String> = crates.iter().map(|c| format!("rdeps(={c})")).collect();
                Some(vec!["--no-tests=pass".into(), "-E".into(), sets.join(" + ")])
            }
        }
    }
}

/// The commit this branch left `main` at, and the files that differ from it: committed on this
/// branch, not committed yet, and new.
pub fn changed_files(root: &Path) -> Result<(String, Vec<String>)> {
    let git = |args: &[&str]| -> Result<String> {
        let output = Command::new("git").args(args).current_dir(root).output()?;
        if !output.status.success() {
            bail!("git {args:?} failed: {}", String::from_utf8_lossy(&output.stderr));
        }
        Ok(String::from_utf8(output.stdout)?)
    };
    let base = git(&["merge-base", "origin/main", "HEAD"]).context("looking for origin/main")?;
    // Without renames, a moved file counts in the crate it left too.
    let mut files = git(&["diff", "--name-only", "--no-renames", base.trim()])?;
    files.push_str(&git(&["ls-files", "--others", "--exclude-standard"])?);
    Ok((base.trim().to_string(), files.lines().map(str::to_string).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test -p <crate>` must build the dependencies as `--workspace` does, or each has its
    /// own copy of nearly everything. Add what is missing to `tools/shared-features/Cargo.toml`.
    #[test]
    fn every_crate_builds_the_same_dependencies() {
        let features = |of: &[&str]| -> BTreeSet<String> {
            let args = ["tree", "--offline", "-e", "normal,build,dev", "--prefix", "none"];
            let output = Command::new(env!("CARGO"))
                .args(args)
                .args(["-f", "{p} {f}"])
                .args(of)
                .output()
                .unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            let text = String::from_utf8(output.stdout).unwrap();
            // `(*)` marks a crate listed before.
            text.lines().map(|l| l.trim_end_matches(" (*)").trim_end().to_string()).collect()
        };
        let all = features(&["--workspace"]);
        for name in ["pob-calc", "pob-gui", "pob-cli", "pob-export", "parity", "xtask"] {
            let own = features(&["-p", name]);
            let other: Vec<_> = own.difference(&all).collect();
            assert!(other.is_empty(), "{name} builds these with other features: {other:?}");
        }
    }

    fn plan(files: &[&str]) -> Plan {
        let known = ["item_enchant", "node_power", "modcache"].map(String::from).into();
        Plan::of(&files.iter().map(|f| (*f).to_string()).collect::<Vec<_>>(), &known)
    }

    #[test]
    fn a_crate_runs_with_the_crates_that_use_it() {
        let items = plan(&["crates/pob-items/src/edit.rs", "TASKS.md"]);
        let args = items.tests.args().unwrap();
        assert_eq!(args.last().unwrap(), "rdeps(=pob-items)");
        assert!(
            items.doc_tests && items.wasm && items.fixtures == Fixtures::None && !items.codegen
        );
    }

    #[test]
    fn a_screen_change_needs_little() {
        let gui = plan(&["crates/pob-gui/src/tabs/items.rs"]);
        assert!(gui.wasm && !gui.doc_tests && gui.fixtures == Fixtures::None && !gui.codegen);
    }

    #[test]
    fn text_needs_no_tests() {
        assert_eq!(plan(&["docs/06-ui.md", "crates/pob-items/NOTES.md"]).tests.args(), None);
    }

    #[test]
    fn exports_and_fixtures_are_compared_with_pob() {
        let fixtures = |file| plan(&[file]).fixtures;
        for shared in [
            "tools/pob-export/src/datasets.rs",
            "tools/pob-export/src/fixture_shared.rs",
            "tools/pob-export/src/fixtures/removed.rs",
            "tools/pob-lua-host/src/lib.rs",
            "crates/pob-calc/tests/fixtures/builds/01-plain.xml",
        ] {
            assert_eq!(fixtures(shared), Fixtures::Shared, "{shared}");
        }
        let only = |name: &str| Fixtures::Of([name.to_string()].into());
        let script = "tools/pob-export/src/fixtures/item_enchant.rs";
        assert_eq!(fixtures(script), only("item_enchant"));
        let list = "tools/pob-export/src/fixtures.rs";
        assert_eq!(plan(&[list, script]).fixtures, only("item_enchant"));
        let file = "crates/pob-calc/tests/fixtures/node_power.json.gz";
        assert_eq!(fixtures(file), only("node_power"));
        assert_eq!(plan(&["crates/pob-modparser/tests/fixtures/modcache.json"]).tests, Tests::All);
    }

    #[test]
    fn data_dependencies_and_unknown_files_run_everything() {
        for file in ["data/poe1/bases.json", "Cargo.lock", "upstream.toml", "something/new.txt"] {
            assert_eq!(plan(&[file]), Plan::full(Fixtures::Shared), "{file}");
        }
    }
}
