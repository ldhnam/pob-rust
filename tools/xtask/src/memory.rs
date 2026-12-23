//! What `cargo xtask check --changed` remembers from its last runs, so that a run after a small fix
//! repeats only what the fix can affect.
//!
//! For each slow check it keeps the files it last ran with (as hashes of their contents) and what
//! failed then. The next run asks the rules in `changed.rs` about the files that differ from those,
//! not about the whole branch. Another base commit or another compiler makes it forget everything.
//!
//! The memory is a text file in `target/`; deleting it only makes the next run longer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

/// The first line of the file. Another version of it is ignored.
const VERSION: &str = "xtask check memory 1";

/// The files of a branch that differ from `main`, with the hash of each. A deleted one has none.
pub type Snapshot = BTreeMap<String, String>;

/// What is known about one check.
#[derive(Debug, Clone, Default, PartialEq)]
struct Entry {
    files: Snapshot,
    /// Tests or fixtures that failed. Everything else the check covers was fine.
    failed: BTreeSet<String>,
}

#[derive(Debug, Default)]
pub struct Memory {
    file: PathBuf,
    /// The base commit and the compiler.
    context: String,
    checks: BTreeMap<String, Entry>,
}

impl Memory {
    /// Reads the memory. What was kept for another base commit or compiler is left out.
    pub fn open(root: &Path, base: &str) -> Self {
        let rustc = Command::new("rustc").arg("-vV").output();
        let compiler = rustc.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let compiler = compiler.unwrap_or_default().lines().collect::<Vec<_>>().join(", ");
        let context = format!("{base} {compiler}");
        let file = root.join("target/xtask-check.txt");
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        Self { checks: parse(&text, &context).unwrap_or_default(), file, context }
    }

    /// The files that changed since this check last ran, and what failed then. A check that isn't
    /// known has to look at every file of `now`.
    pub fn since(&self, check: &str, now: &Snapshot) -> (Vec<String>, BTreeSet<String>) {
        let Some(entry) = self.checks.get(check) else {
            return (now.keys().cloned().collect(), BTreeSet::new());
        };
        let names: BTreeSet<&String> = now.keys().chain(entry.files.keys()).collect();
        let changed = names.into_iter().filter(|name| now.get(*name) != entry.files.get(*name));
        (changed.cloned().collect(), entry.failed.clone())
    }

    /// Notes that a check ran with these files, and what failed.
    pub fn note(&mut self, check: &str, now: &Snapshot, failed: BTreeSet<String>) -> Result<()> {
        self.checks.insert(check.to_string(), Entry { files: now.clone(), failed });
        std::fs::write(&self.file, self.text())
            .with_context(|| format!("writing {}", self.file.display()))
    }

    fn text(&self) -> String {
        let mut out = format!("{VERSION}\n{}\n", self.context);
        for (check, entry) in &self.checks {
            out.push_str(&format!("check\t{check}\n"));
            let files = entry.files.iter().map(|(name, hash)| format!("file\t{hash}\t{name}\n"));
            out.extend(files);
            out.extend(entry.failed.iter().map(|name| format!("failed\t{name}\n")));
        }
        out
    }
}

/// Reads [`Memory::text`] again. `None` for another version or context, or a damaged file.
fn parse(text: &str, context: &str) -> Option<BTreeMap<String, Entry>> {
    let rest = text.strip_prefix(VERSION)?.strip_prefix('\n')?;
    let rest = rest.strip_prefix(context)?.strip_prefix('\n')?;
    let mut checks: BTreeMap<String, Entry> = BTreeMap::new();
    let mut current = None;
    for line in rest.lines() {
        match line.split('\t').collect::<Vec<_>>()[..] {
            ["check", name] => current = Some(checks.entry(name.to_string()).or_default()),
            ["file", hash, name] => {
                current.as_mut()?.files.insert(name.to_string(), hash.to_string());
            }
            ["failed", name] => {
                current.as_mut()?.failed.insert(name.to_string());
            }
            _ => return None,
        }
    }
    Some(checks)
}

/// The hashes of these files as they are now.
pub fn snapshot(root: &Path, files: &[String]) -> Snapshot {
    let hash = |name: &String| match std::fs::read(root.join(name)) {
        Ok(bytes) => Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect(),
        Err(_) => "gone".to_string(),
    };
    files.iter().map(|name| (name.clone(), hash(name))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> Snapshot {
        list.iter().map(|(name, hash)| (name.to_string(), hash.to_string())).collect()
    }

    #[test]
    fn only_what_changed_since_the_last_run_counts() {
        let mut memory = Memory { context: "base rustc".into(), ..Memory::default() };
        let first = files(&[("a.rs", "1"), ("b.rs", "1"), ("c.rs", "1")]);
        let all = vec!["a.rs".to_string(), "b.rs".into(), "c.rs".into()];
        assert_eq!(memory.since("tests", &first), (all, BTreeSet::new()));

        let failed: BTreeSet<String> = ["one".to_string()].into();
        memory
            .checks
            .insert("tests".into(), Entry { files: first.clone(), failed: failed.clone() });
        assert_eq!(memory.since("tests", &first), (vec![], failed.clone()));
        // One edited, one changed back to what `main` has, one new.
        let second = files(&[("a.rs", "2"), ("b.rs", "1"), ("d.rs", "1")]);
        let changed = vec!["a.rs".to_string(), "c.rs".into(), "d.rs".into()];
        assert_eq!(memory.since("tests", &second), (changed, failed));
        assert_eq!(memory.since("wasm build", &second).0.len(), 3, "each check on its own");
    }

    #[test]
    fn the_file_is_read_as_it_was_written() {
        let entry = Entry { files: files(&[("a b.rs", "1")]), failed: ["x::y z".into()].into() };
        let memory = Memory {
            context: "base rustc".into(),
            checks: [("tests".to_string(), entry), ("wasm build".into(), Entry::default())].into(),
            ..Memory::default()
        };
        let text = memory.text();
        assert_eq!(parse(&text, "base rustc"), Some(memory.checks));
        assert_eq!(parse(&text, "other rustc"), None);
        assert_eq!(parse(&text, "base"), None, "not only the start of it");
        assert_eq!(parse("", "base rustc"), None);
        assert_eq!(parse(&format!("{text}rubbish\n"), "base rustc"), None);
    }
}
