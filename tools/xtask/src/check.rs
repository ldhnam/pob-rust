//! `cargo xtask check`: the checks to pass before a commit.
//!
//! The quick ones (formatting, clippy, dependencies) come first; if one of them fails, the rest
//! waits, as the fix changes the code anyway. The slow ones then all run, and every failure is
//! listed at the end, so that several can be fixed at once.
//!
//! With `--changed`, each slow check runs only for what changed since it last ran, and for what
//! failed then (`memory.rs`).

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Result, bail};

use crate::changed::{Fixtures, Plan, Tests, changed_files, known_fixtures};
use crate::memory::{Memory, Snapshot, snapshot};
use crate::run;

/// What to check.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope {
    /// Everything but the comparison with PoB.
    All,
    WithFixtures,
    /// What the files changed since `main` can affect.
    Changed,
}

/// The fixtures `check` compares with what PoB gives now: the seconds each takes, and whether
/// `--changed` compares it when something that several share changed (`--fixtures` always does).
/// Measured 2026-12-23, six at a time; the exporter prints each one's time. The times only have to
/// be right compared to each other: they spread the work evenly.
const FIXTURES: [(&str, u32, bool); 52] = [
    ("active_skills", 2, false),
    ("apply_range", 3, false),
    ("build_load", 18, false),
    ("build_save", 16, false),
    ("buy_similar", 29, false),
    ("calc_calculator", 4, true),
    ("calc_output", 33, true),
    ("calc_setup", 32, true),
    ("change_compare", 27, true),
    ("character_import", 10, true),
    ("compare_power", 12, true),
    ("compare_tab", 12, true),
    ("config_apply", 1, false),
    ("gem_sort", 13, true),
    ("item_added", 16, true),
    ("item_choices", 21, true),
    ("item_cluster", 3, true),
    ("item_compare", 13, true),
    ("item_corrupt", 27, true),
    ("item_craft", 60, false),
    ("item_crucible", 4, true),
    ("item_db", 4, true),
    ("item_edit", 10, true),
    ("item_enchant", 6, true),
    ("item_implicit", 22, true),
    ("item_sort", 13, true),
    ("items_game", 33, false),
    ("items_mods", 34, false),
    ("items_parse", 82, false),
    ("jewelfuncs", 28, false),
    ("mastery_choices", 4, true),
    ("modcache", 1, false),
    ("modstore", 1, false),
    ("node_compare", 13, true),
    ("node_power", 11, true),
    ("offence_parts", 4, true),
    ("offence_skills", 6, true),
    ("offence_supports", 2, true),
    ("party", 37, true),
    ("sets", 3, true),
    ("skill_stats", 1, false),
    ("skills_gems", 1, false),
    ("timeless", 1, true),
    ("timeless_nodes", 2, true),
    ("timeless_search", 48, true),
    ("tree_clusters", 8, false),
    ("tree_jewels", 2, true),
    ("tree_masteries", 3, false),
    ("tree_positions", 1, false),
    ("tree_sockets", 11, true),
    ("tree_spec", 1, false),
    ("tree_stats", 2, false),
];

/// Each PoB uses one core and over 2 GB of memory.
const MOST_PROCESSES: usize = 6;

/// A slow check. The names are also the keys of the memory.
const TESTS: &str = "tests";
const DOC_TESTS: &str = "doc tests";
const WASM: &str = "wasm build";
const CODEGEN: &str = "generated code";
const FIXTURES_CHECK: &str = "fixtures against PoB";

/// How a slow check ended.
enum Outcome {
    Passed,
    /// These tests or fixtures failed; everything else was fine.
    Failed(BTreeSet<String>),
    /// It didn't get far enough to say more.
    Broken(anyhow::Error),
}

pub fn check(scope: Scope) -> Result<()> {
    let root = pob_upstream::workspace_root();
    let known = known_fixtures(&root)?;
    let start = Instant::now();

    let (base, files) = changed_files(&root)?;
    let now = snapshot(&root, &files);
    let mut memory = Memory::open(&root, &base);
    if scope == Scope::Changed {
        println!("{} changed files", files.len());
    }

    let mut failures = Vec::new();
    for (name, args) in [
        ("formatting", &["fmt", "--all", "--check"][..]),
        (
            "clippy",
            &[
                "clippy",
                "-q",
                "--keep-going",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        ),
        ("dependencies", &["deny", "--log-level", "error", "check"]),
    ] {
        if let Err(error) = timed(name, || run(&mut cargo(&root, args))) {
            failures.push(format!("{name}: {error:#}"));
        }
    }
    report(&failures)?;

    for name in [TESTS, DOC_TESTS, WASM, CODEGEN, FIXTURES_CHECK] {
        let (plan, failed) = match scope {
            Scope::All => (Plan::full(Fixtures::None), BTreeSet::new()),
            Scope::WithFixtures => (Plan::full(Fixtures::All), BTreeSet::new()),
            Scope::Changed => {
                let (files, failed) = memory.since(name, &now);
                (Plan::of(&files, &known), failed)
            }
        };
        if !needed(name, &plan) && failed.is_empty() {
            // A check that the whole branch doesn't need isn't worth a line.
            if scope == Scope::Changed && needed(name, &Plan::of(&files, &known)) {
                println!("== {name}\n   passed before; nothing it depends on changed since");
            }
            continue;
        }
        let mut outcome = Outcome::Passed;
        _ = timed(name, || {
            outcome = slow_check(&root, name, &plan, &failed);
            Ok(())
        });
        match outcome {
            Outcome::Passed => note(&mut memory, name, &now, BTreeSet::new()),
            Outcome::Failed(names) => {
                let list = names.iter().map(String::as_str).collect::<Vec<_>>();
                failures.push(format!("{name}: {}", list.join(", ")));
                note(&mut memory, name, &now, names);
            }
            Outcome::Broken(error) => failures.push(format!("{name}: {error:#}")),
        }
    }
    report(&failures)?;
    println!("all checks passed in {:.0} s", start.elapsed().as_secs_f64());
    trim_target(&root);
    Ok(())
}

fn note(memory: &mut Memory, name: &str, now: &Snapshot, failed: BTreeSet<String>) {
    // Without the memory the next run is only longer.
    if let Err(error) = memory.note(name, now, failed) {
        println!("   not remembered: {error:#}");
    }
}

/// Fails if there is a failure, with the list of them.
fn report(failures: &[String]) -> Result<()> {
    if failures.is_empty() {
        return Ok(());
    }
    bail!("{} failed:\n  {}", failures.len(), failures.join("\n  "))
}

/// Runs a check between its title and its time.
fn timed(name: &str, check: impl FnOnce() -> Result<()>) -> Result<()> {
    println!("== {name}");
    let start = Instant::now();
    let result = check();
    println!("   {:.0} s", start.elapsed().as_secs_f64());
    result
}

fn needed(name: &str, plan: &Plan) -> bool {
    match name {
        TESTS => plan.tests.args().is_some(),
        DOC_TESTS => plan.doc_tests,
        WASM => plan.wasm,
        CODEGEN => plan.codegen,
        _ => plan.fixtures != Fixtures::None,
    }
}

/// Runs a slow check for what the plan says, and again for what failed the last time.
fn slow_check(root: &Path, name: &str, plan: &Plan, failed: &BTreeSet<String>) -> Outcome {
    let export = ["run", "-q", "--release", "-p", "pob-export", "--", "codegen", "--check"];
    let wasm =
        ["check", "-q", "--target", "wasm32-unknown-unknown", "-p", "pob-gui", "-p", "pob-wasm"];
    let result = match name {
        TESTS => return run_tests(root, &plan.tests, failed),
        FIXTURES_CHECK => return compare_fixtures(root, &plan.fixtures, failed),
        // Only `pob-engine` has one, but asking for it alone would build its crates again, as Cargo
        // then picks other features for their dependencies.
        DOC_TESTS => run(&mut cargo(root, &["test", "-q", "--doc", "--workspace"])),
        WASM => run(&mut cargo(root, &wasm)),
        _ => run(&mut cargo(root, &export)),
    };
    match result {
        Ok(()) => Outcome::Passed,
        Err(error) => Outcome::Broken(error),
    }
}

/// A Cargo command as the checks run it.
fn cargo(root: &Path, args: &[&str]) -> Command {
    let mut command = polite(Path::new(env!("CARGO")));
    command
        .args(args)
        .current_dir(root)
        // Tests run next to each other already, so many threads inside each only compete. Two
        // still test the code that runs in parallel.
        .env("RAYON_NUM_THREADS", "2");
    command
}

/// A command that leaves the CPU to other programs first. Windows has no `nice`.
fn polite(program: &Path) -> Command {
    if cfg!(unix) {
        let mut nice = Command::new("nice");
        nice.args(["-n", "10"]).arg(program);
        nice
    } else {
        Command::new(program)
    }
}

fn run_tests(root: &Path, tests: &Tests, failed: &BTreeSet<String>) -> Outcome {
    let mut args = ["nextest", "run", "--workspace", "--cargo-quiet", "--no-fail-fast"]
        .map(String::from)
        .to_vec();
    args.extend(["--status-level", "fail", "--color", "never"].map(String::from));
    let filter = tests.args().unwrap_or_default();
    // Without a filter all of them run, those that failed too.
    if *tests != Tests::All {
        args.extend(with_failed(filter, failed));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut command = cargo(root, &args);
    // Nextest writes everything to the error output.
    let mut child = match command.stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(error) => return Outcome::Broken(error.into()),
    };
    let mut lines = Vec::new();
    if let Some(output) = child.stderr.take() {
        // Read as bytes: a test may print anything.
        for line in BufReader::new(output).split(b'\n').map_while(|line| line.ok()) {
            let line = String::from_utf8_lossy(&line).trim_end().to_string();
            eprintln!("{line}");
            lines.push(line);
        }
    }
    match child.wait() {
        Ok(status) if status.success() => Outcome::Passed,
        Ok(status) => match failed_tests(&lines) {
            Some(names) => Outcome::Failed(names),
            None => Outcome::Broken(anyhow::anyhow!("nextest ended with {status}")),
        },
        Err(error) => Outcome::Broken(error.into()),
    }
}

/// The arguments of [`Tests::args`] with the tests that failed the last time (`binary name`).
fn with_failed(mut args: Vec<String>, failed: &BTreeSet<String>) -> Vec<String> {
    let again = failed.iter().filter_map(|test| test.split_once(' '));
    let again: Vec<String> =
        again.map(|(binary, name)| format!("(binary_id(={binary}) & test(={name}))")).collect();
    match args.last_mut() {
        Some(filter) if !again.is_empty() => *filter += &format!(" + {}", again.join(" + ")),
        Some(_) => {}
        None => args.extend(["--no-tests=pass".into(), "-E".into(), again.join(" + ")]),
    }
    args
}

/// The tests that failed, as `binary name`, from what nextest printed. `None` when they don't add
/// up with its summary, as with a test that ran out of time or didn't run.
fn failed_tests(lines: &[String]) -> Option<BTreeSet<String>> {
    let mut failed = BTreeSet::new();
    for line in lines {
        // `        FAIL [   2.443s] (3/4) pob-gui::bin/pob-gui app::tests::name`
        let Some(rest) = line.trim_start().strip_prefix("FAIL [") else { continue };
        let words: Vec<&str> = rest.split_whitespace().collect();
        let [.., binary, name] = words[..] else { continue };
        failed.insert(format!("{binary} {name}"));
    }
    // `     Summary [  62.1s] 312 tests run: 311 passed (2 slow), 1 failed, 0 skipped`
    let summary = lines.iter().rev().find(|l| l.trim_start().starts_with("Summary ["))?;
    let (_, counts) = summary.split_once("] ")?;
    let (ran, counts) = counts.split_once(':')?;
    let ran: usize = ran.split_whitespace().next()?.parse().ok()?;
    let count = |what: &str| -> usize {
        let part = counts.split(',').find(|part| part.contains(what));
        part.and_then(|p| p.split_whitespace().next()?.parse().ok()).unwrap_or(0)
    };
    let adds_up = count("failed") == failed.len() && count("passed") + failed.len() == ran;
    (adds_up && !failed.is_empty()).then_some(failed)
}

/// Deals the fixtures out to processes that run side by side: each goes, the longest first, to the
/// one with the least to do.
fn deal(names: &BTreeSet<String>, processes: usize) -> Vec<Vec<String>> {
    let seconds = |name: &str| FIXTURES.iter().find(|f| f.0 == name).map_or(10, |f| f.1);
    let mut names: Vec<(u32, &String)> = names.iter().map(|n| (seconds(n), n)).collect();
    names.sort_by_key(|(seconds, _)| std::cmp::Reverse(*seconds));
    let mut groups = vec![(0, Vec::new()); processes.clamp(1, names.len().max(1))];
    for (seconds, name) in names {
        let Some(group) = groups.iter_mut().min_by_key(|group| group.0) else { continue };
        group.0 += seconds;
        group.1.push(name.clone());
    }
    groups.into_iter().map(|group| group.1).filter(|group| !group.is_empty()).collect()
}

/// Compares fixtures with PoB, several at the same time. Every process runs to its end, then the
/// output of those that failed is shown.
fn compare_fixtures(root: &Path, fixtures: &Fixtures, failed: &BTreeSet<String>) -> Outcome {
    let mut names: BTreeSet<String> = match fixtures {
        Fixtures::None => BTreeSet::new(),
        Fixtures::Shared => FIXTURES.iter().filter(|f| f.2).map(|f| f.0.to_string()).collect(),
        Fixtures::All => FIXTURES.iter().map(|f| f.0.to_string()).collect(),
        Fixtures::Of(names) => names.clone(),
    };
    names.extend(failed.iter().cloned());
    let build = ["build", "-q", "--release", "-p", "pob-export"];
    if let Err(error) = run(&mut cargo(root, &build)) {
        return Outcome::Broken(error);
    }
    let exe = root.join(format!("target/release/pob-export{}", std::env::consts::EXE_SUFFIX));
    let compare = |group: &[String]| {
        polite(&exe)
            .args(["export", "--only", &group.join(","), "--check"])
            .current_dir(root)
            .output()
    };
    // Two threads of a core share most of it.
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2));
    let groups = deal(&names, cores.min(MOST_PROCESSES));
    // A scope waits for its threads, so they can borrow `compare`.
    let results = std::thread::scope(|scope| {
        let compare = &compare;
        let threads: Vec<_> =
            groups.iter().map(|group| (group, scope.spawn(move || compare(group)))).collect();
        threads.into_iter().map(|(group, thread)| (group, thread.join())).collect::<Vec<_>>()
    });
    let mut different = BTreeSet::new();
    for (group, result) in results {
        let output = match result {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => return Outcome::Broken(error.into()),
            Err(_) => return Outcome::Broken(anyhow::anyhow!("the thread for {group:?} panicked")),
        };
        if !output.status.success() {
            print!("{}", String::from_utf8_lossy(&output.stdout));
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
            // A process stops at its first difference, so those after it are unknown.
            different.extend(unfinished(group, &String::from_utf8_lossy(&output.stderr)));
        }
    }
    if different.is_empty() { Outcome::Passed } else { Outcome::Failed(different) }
}

/// The fixtures of a group that the exporter didn't finish. It prints   name took 1.5 s after each.
fn unfinished(group: &[String], output: &str) -> Vec<String> {
    let finished: BTreeSet<&str> =
        output.lines().filter_map(|l| Some(l.split_once(" took ")?.0.trim())).collect();
    group.iter().filter(|name| !finished.contains(name.as_str())).cloned().collect()
}

/// Deletes the builds of our own crates when `target/` has grown large. Cargo never deletes old
/// ones: after a change of a profile, a dependency or the compiler, a full copy stays there unused.
/// The dependencies' builds are kept, so building ours again takes under a minute.
fn trim_target(root: &Path) {
    // One copy of everything takes about 10 GB on Windows. A limit below that would delete it after
    // every run.
    const LIMIT: u64 = 16_000_000_000;
    let size = folder_size(&root.join("target"));
    if size >= LIMIT {
        println!(
            "target/ takes {} GB: deleting our crates' old builds (the next build is slower)",
            size / 1_000_000_000
        );
        // Not a failed check when it doesn't work: only disk space is at stake.
        let mut clean = Command::new(env!("CARGO"));
        clean.arg("clean").current_dir(root);
        for name in ["crates", "tools"].iter().flat_map(|folder| folder_names(&root.join(folder))) {
            // Windows can't delete a program while it runs, and this is one.
            if name != env!("CARGO_PKG_NAME") {
                clean.args(["-p", &name]);
            }
        }
        let _ = clean.status();
    }
}

/// The names of the packages in a folder: each has its own.
fn folder_names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let packages = entries.filter(|entry| entry.path().join("Cargo.toml").exists());
    packages.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
}

/// The bytes in a folder. What can't be read counts as nothing.
fn folder_size(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    let size = |entry: std::fs::DirEntry| match entry.metadata() {
        Ok(data) if data.is_dir() => folder_size(&entry.path()),
        Ok(data) => data.len(),
        Err(_) => 0,
    };
    entries.filter_map(|entry| Some(size(entry.ok()?))).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(String::from).collect()
    }

    #[test]
    fn failed_tests_are_read_from_nextest() {
        let output = lines(
            "        FAIL [   2.443s] (3/4) pob-gui::bin/pob-gui app::tests::one
  stderr ───
    FAIL is a word a test may print
     Summary [   3.075s] 4 tests run: 3 passed (1 slow), 1 failed, 60 skipped
        FAIL [   2.443s] (3/4) pob-gui::bin/pob-gui app::tests::one
error: test run failed",
        );
        assert_eq!(failed_tests(&output), Some(names(&["pob-gui::bin/pob-gui app::tests::one"])));
        let timeout = "     Summary [ 3s] 4 tests run: 3 passed, 1 timed out, 60 skipped";
        assert_eq!(failed_tests(&lines(timeout)), None);
        assert_eq!(failed_tests(&lines("error: could not compile")), None);
    }

    #[test]
    fn failed_tests_run_again() {
        let failed = names(&["pob-calc::node_power node_power_matches_pob"]);
        let one = "(binary_id(=pob-calc::node_power) & test(=node_power_matches_pob))";
        let args = Tests::Of(names(&["pob-gui"])).args().unwrap();
        let last = |args: Vec<String>| args.last().unwrap().clone();
        assert_eq!(last(with_failed(args.clone(), &failed)), format!("rdeps(=pob-gui) + {one}"));
        assert_eq!(last(with_failed(args, &names(&[]))), "rdeps(=pob-gui)");
        assert_eq!(last(with_failed(Vec::new(), &failed)), one);
    }

    #[test]
    fn fixtures_are_dealt_out_evenly() {
        let all: BTreeSet<String> = FIXTURES.iter().map(|f| f.0.to_string()).collect();
        let groups = deal(&all, 6);
        assert_eq!(groups.len(), 6);
        assert_eq!(groups.iter().map(Vec::len).sum::<usize>(), all.len());
        let seconds = |group: &Vec<String>| -> u32 {
            FIXTURES.iter().filter(|f| group.contains(&f.0.to_string())).map(|f| f.1).sum()
        };
        let times: Vec<u32> = groups.iter().map(seconds).collect();
        assert!(times.iter().max().unwrap() - times.iter().min().unwrap() < 10, "{times:?}");
        assert_eq!(deal(&names(&["party"]), 6), [["party"]]);
        assert!(deal(&names(&[]), 6).is_empty());
    }

    #[test]
    fn only_unfinished_fixtures_run_again() {
        let group = ["sets", "party", "gem_sort"].map(String::from);
        let output = "  PoB started in 2 s\n  sets took 2.2 s\nError: party is out of date";
        assert_eq!(unfinished(&group, output), ["party", "gem_sort"]);
        assert_eq!(unfinished(&group, "").len(), 3);
    }

    /// A new fixture has to be in the list, or `--fixtures` never compares it.
    #[test]
    fn every_fixture_is_compared() {
        let known = known_fixtures(&pob_upstream::workspace_root()).unwrap();
        let listed: BTreeSet<String> = FIXTURES.iter().map(|f| f.0.to_string()).collect();
        let missing: Vec<_> = known.difference(&listed).collect();
        assert!(missing.is_empty(), "not in `FIXTURES`: {missing:?}");
    }
}
