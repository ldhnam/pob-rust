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
    pub fixtures: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tests {
    All,
    /// The tests of these crates and of the crates that use them.
    Of(BTreeSet<String>),
}

impl Plan {
    /// Everything, with or without the comparison with PoB.
    pub fn full(fixtures: bool) -> Self {
        Self { tests: Tests::All, doc_tests: true, wasm: true, codegen: true, fixtures }
    }

    /// What these changed files (relative to the repository) call for.
    pub fn of(files: &[String]) -> Self {
        let mut crates = BTreeSet::new();
        let (mut all, mut fixtures, mut codegen) = (false, false, false);
        for file in files {
            let parts: Vec<&str> = file.split('/').collect();
            match parts.as_slice() {
                // Before the crates: a read-me in a crate is text too.
                _ if file.ends_with(".md") => {}
                [".gitignore" | "docs" | "prototypes" | "fuzz" | "scripts", ..] => {}
                ["crates" | "tools", name, rest @ ..] => {
                    crates.insert((*name).to_string());
                    // These run PoB, or write the generated code.
                    if matches!(*name, "pob-export" | "pob-lua-host" | "pob-upstream") {
                        (fixtures, codegen) = (true, true);
                    }
                    codegen |= rest.contains(&"generated");
                    if rest.contains(&"fixtures") {
                        fixtures = true;
                        // `pob-mods` reads this crate's fixture without depending on it.
                        all |= *name == "pob-modparser";
                    }
                }
                _ => (all, fixtures, codegen) = (true, true, true),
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
            fixtures,
        }
    }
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

/// The files that differ from `main`: committed on this branch, not committed yet, and new.
pub fn changed_files(root: &Path) -> Result<Vec<String>> {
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
    Ok(files.lines().map(str::to_string).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(files: &[&str]) -> Plan {
        Plan::of(&files.iter().map(|f| (*f).to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_crate_runs_with_the_crates_that_use_it() {
        let items = plan(&["crates/pob-items/src/edit.rs", "TASKS.md"]);
        let args = items.tests.args().unwrap();
        assert_eq!(args.last().unwrap(), "rdeps(=pob-items)");
        assert!(items.doc_tests && items.wasm && !items.fixtures && !items.codegen);
    }

    #[test]
    fn a_screen_change_needs_little() {
        let gui = plan(&["crates/pob-gui/src/tabs/items.rs"]);
        assert!(gui.wasm && !gui.doc_tests && !gui.fixtures && !gui.codegen);
    }

    #[test]
    fn text_needs_no_tests() {
        assert_eq!(plan(&["docs/06-ui.md", "crates/pob-items/NOTES.md"]).tests.args(), None);
    }

    #[test]
    fn exports_and_fixtures_are_compared_with_pob() {
        assert!(plan(&["tools/pob-export/src/datasets.rs"]).fixtures);
        assert!(plan(&["crates/pob-calc/tests/fixtures/node_power.json.gz"]).fixtures);
        assert_eq!(plan(&["crates/pob-modparser/tests/fixtures/modcache.json"]).tests, Tests::All);
    }

    #[test]
    fn data_dependencies_and_unknown_files_run_everything() {
        for file in ["data/poe1/bases.json", "Cargo.lock", "upstream.toml", "something/new.txt"] {
            assert_eq!(plan(&[file]), Plan::full(true), "{file}");
        }
    }
}
