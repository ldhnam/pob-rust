# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

A from-scratch Rust rewrite of **Path of Building** (PoB), the Path of Exile build planner. The
original is Lua.

The goal is the same numbers as PoB. Every behaviour is checked against the original, which runs
headless in an embedded LuaJIT and acts as the "oracle".

Progress lives in `TASKS.md`:
- Done: the data export, the GUI (desktop and wasm), the mod system, the ModParser, and build
  load/save.
- The calc engine (M6 done, M7 in progress). For builds with passives, items, jewels (timeless
  ones too), flasks, gems, granted skills, auras, buffs, debuffs, curses, skill Lua functions, states like
  fortification, onslaught and rage, links, minions (spectres, the Animated Guardian, allies'
  life pools), triggered skills (by skills, supports and items) and mirages, the whole output table (defences, effective health, offence up to the
  combined DPS and the full DPS, and the minion's) matches PoB, and so does every support gem's effect on a
  skill. The GUI shows it: the sidebar, the Configuration tab and the Calcs tab match PoB's text
  for those builds. `pob calc` and `parity compare` show it per build. The misc
  calculator, node power, its report, the gem sort and the stat comparisons (items, passives, gems,
  config options, trees) match too. Next: the rest of M7 (the long tail). Formulas: `docs/11-calc-formulas.md`.

## Commands

The commit gate, one check at a time:

```sh
cargo xtask check --changed    # before a commit: what the files changed since origin/main can affect;
                               # after a fix, only what the fix can affect
cargo xtask check              # fmt, clippy, tests, doc tests, cargo deny, wasm, codegen: 1 to 2 minutes
cargo xtask check --fixtures   # the same, and all fixtures against PoB, in up to six processes
```

If formatting, clippy or cargo deny fails, it stops there: those take seconds. Otherwise everything
runs and all failures are listed at the end, so fix them together. `--changed` remembers in
`target/xtask-check.txt` what each slow check last ran with (`tools/xtask/src/memory.rs`) and repeats it
only for files changed since then, and for what failed. Don't pipe it into `head` or `grep` without
`set -o pipefail`: that once hid a failure. `--changed` runs the tests of the changed
crates and of the crates that use them (`tools/xtask/src/changed.rs`); run `--fixtures` after
moving to another PoB version. When something that fixtures share changes, `--changed` compares the ones
it is most likely to affect; `--fixtures` compares all of them (the list is in `tools/xtask/src/check.rs`;
a test fails when a new fixture isn't in it). A change to one
fixture's own script (`tools/pob-export/src/fixtures/<name>.rs`) compares only that fixture, so put
nothing there that another one uses: that goes in `fixture_shared.rs`.

`cargo deny` needs `cargo install --locked cargo-deny` and the network (it fetches the advisory
list). A new advisory can fail the check without any change here: update the crate, or add an
exception with its reason to `deny.toml`.

The tests run with `cargo nextest` (install: `cargo install --locked cargo-nextest`), one per CPU
(`.config/nextest.toml`); `cargo test --workspace` works too. While working, test one crate
(`cargo nextest run -p pob-calc`). Nextest skips doc tests; `pob-engine` has one (the API example),
which `check` runs. `tools/shared-features` makes `-p <crate>` and `--workspace` build the
dependencies the same way, so switching between them compiles nothing twice; the test
`every_crate_builds_the_same_dependencies` says what to add there after a new dependency. Cargo never
deletes old builds: when `target/` passes 16 GB, `check` deletes those of our crates
(`cargo clean`; building them again takes under a minute). Our crates
build with `opt-level = 1` and without thin-local LTO in the dev
profile (see `Cargo.toml`): the fixture tests stay fast and a rebuild after an edit stays small.

Run part of the test suite:

```sh
cargo test -p pob-modparser --test conformance                    # one integration test file
cargo test -p pob-modparser --test conformance modcache_conforms  # one test by name filter
cargo test -p pob-mods --lib store::                              # unit tests in one module
```

### PoB checkout

The tools that run PoB need a local clone of it:
- `cargo xtask fetch-upstream` clones it into `upstream/PathOfBuilding/`. That folder is
  gitignored, and the clone is pinned in `upstream.toml`.
- `scripts/update-pob.sh [TAG] [--regen] [--dry-run]` moves the pin to a release (the newest by
  default) and fetches it; `--regen` also reruns `export`, `codegen` and `assets`.
- Grep that clone to see how PoB does something.

### pob-export

Exports data, fixtures and generated code from PoB:

```sh
cargo run --release -p pob-export -- export [--only gems,modcache,...] [--check]  # data/poe1/*.json + test fixtures
cargo run --release -p pob-export -- codegen [--check]                           # crates/*/src/generated/
cargo run --release -p pob-export -- assets [--check]                            # tree sprites -> assets/tree/
```

To look into PoB's state while porting, `cargo run --release -p pob-export -- lua file.lua` runs
a Lua snippet in the booted PoB (with `newBuild()`, `loadBuildFromXML(xml)`) and prints what it
returns as JSON.

Game data exports are in `tools/pob-export/src/datasets.rs`; test fixtures have a file each in
`tools/pob-export/src/fixtures/`, listed in `fixtures.rs`. Some datasets write test
fixtures:
- `modcache` writes `crates/pob-modparser/tests/fixtures/modcache.json`.
- `jewelfuncs` writes `crates/pob-modparser/tests/fixtures/jewelfuncs.json`.
- `modstore` writes `crates/pob-mods/tests/fixtures/modstore.json`.

### ModParser reports and perf gate

```sh
cargo run --release -p pob-modparser --example conformance              # full ModCache report
cargo run --release -p pob-modparser --example throughput -- 3 --min 50000
```

### CLI

```sh
cargo run -q -p pob-cli -- inspect build.xml          # summary; --json for the whole loaded build
cargo run -q -p pob-cli -- decode <code> | ... encode # share code <-> XML (stdin when no file)
cargo run -q -p pob-cli -- calc build.xml             # main stats; --json for the output tables
cargo xtask dist                                      # archive with `pob` and its data in target/dist/
cargo run --release -p parity -- compare [--diffs 10] <builds>   # our outputs vs PoB's, per build
```

### wasm package

```sh
cargo xtask wasm --test    # JavaScript package in target/wasm/, checked in Node against `pob calc`
```

### GUI

```sh
cargo run --release -p pob-gui [-- build.xml]
cargo xtask web && python3 -m http.server -d target/web 8080   # wasm build
```

The GUI reads debug hooks from environment variables. They are documented in
`crates/pob-gui/src/debug.rs`. Examples: `POB_GUI_SCREENSHOT=out.png`, `POB_GUI_TAB=skills`,
`POB_GUI_IMPORT=<code>`, `POB_GUI_TREE_URL=...`. Use them to check the UI without a human.

## Architecture

### The pipeline

```text
upstream/PathOfBuilding (Lua, gitignored)
  -> tools/pob-lua-host   boots PoB in LuaJIT (mlua); the oracle
  -> tools/pob-export     writes data/poe1/*.json, tests/fixtures/*.json, src/generated/*.rs
  -> crates/*             engine reads the data; tests replay the fixtures
```

Never edit `*/src/generated/*` by hand. Change the generator in `tools/pob-export` (`codegen.rs`,
`transpile/`), then rerun `codegen`. Codegen output must be deterministic: `--check` must pass on
reruns. So sort anything that comes from a hash order.

### Engine crates (bottom-up)

- `pob-types`:
  - flags such as `ModFlag`/`KeywordFlag`, generated from PoB's globals
  - skill flags, skill types and skill data keys as enums (`SkillFlag`, `SkillType`,
    `SkillDataKey`), also generated; `pob-calc` uses them instead of text
  - interned names (`ModName`, `StatKey`)
  - `ModType`
- `pob-lua-pattern`: a byte-exact port of LuaJIT's string patterns. The ModParser depends on its
  exact semantics. It's differential-tested against LuaJIT, and a fuzz target is in `fuzz/`.
- `pob-data`: serde types for the exported game data.
- `pob-mods`: the mod system.
  - `Mod` serializes in PoB's JSON shape.
  - Storage: `ModList`/`ModDb`.
  - Queries: `ModQuery` (sum/more/flag/override/list/tabulate).
  - `eval.rs` is PoB's `EvalMod` (tags, conditions, multipliers).
- `pob-modparser`: turns text lines into mods.
  - `scan.rs` uses PoB's earliest/longest match rule over the generated pattern tables. A
    required-literal prefilter plus an Aho-Corasick index make it fast.
  - Many table entries are Lua functions. The transpiler turns them into Rust in
    `generated/functions.rs`, and they run on a small Lua-like runtime in `lua_rt.rs` (`LV`
    values, `Rc<RefCell>` tables, closures).
  - Helpers cross the boundary as JSON.
  - Radius jewels: `JewelFunc`/`jewel_func`.
- `pob-tree` (passive tree, jewels, cluster subgraphs), `pob-items` (item text, mod lists),
  `pob-skills` (socket groups, support rules, gem processing), `pob-build` (build XML and share
  codes), `pob-import` (build sites), `pob-gui` (egui, laid out like PoB's UI). `pob-cli` (the
  `pob` binary: decode, encode, inspect, calc, export-data). `pob-calc` (the calc engine: setup,
  skills, buffs, perform, defence, damage estimates, offence, and `build_output`; `calculate`
  runs it all, the main skill's minion, triggers, mirages, full DPS and the party tab's
  members included; `MiscCalculator` recalculates with overrides, for `power` (node power and
  its report), `gem_sort`, `item_sort`, `item_choice` and `compare` (the stat changes in tooltips)).
- `pob-engine` is the public API (`Engine::calc`: share code or XML in, stats out). `pob calc` uses
  it. Its types must stay compatible; the other crates are internal.
  `pob-wasm` wraps it for JavaScript.
- Timeless jewel tables: the small ones are in `data/poe1/timeless/`. Glorious Vanity's and the
  abyss jewels' are read from the PoB checkout, or downloaded by the GUI into its cache folder
  (`pob-gui/src/timeless.rs`). `GameData::timeless_tables` lists those a calculation missed.

### Parity rules

- Copy PoB's behaviour faithfully, oddities included. Log each oddity in
  `docs/upstream-quirks.md` (Q1…), with a test that pins it.
- A behaviour change must keep the oracle fixtures passing:
  - ModCache conformance is 100% over all 23,277 lines.
  - Tests check `pass == total`.
- Numbers are compared at 14 significant digits, because PoB's cache uses `%.14g`.
- `serde_json` has `float_roundtrip` enabled workspace-wide. Keep it.

## Conventions

- **Speed matters.** The owner waits for every run, so keep the work loop short, without skipping
  checks:
  - While working, run only the one or two tests for what you're changing, or its one dataset
    (`export --only <name>`).
  - Run `check --changed` once, before merging; it adds the PoB comparison by itself when an
    export, a fixture or data changed. If it fails, rerun only the failed part until it's fixed.
  - Never run all the tests just to measure speed: time one test, crate or fixture.
  - Think a change through before a slow run, and collect several fixes into one run.
  - Put logic that changes often in its own small dataset and test (`item_edit` takes 5 s,
    `item_craft` 40 s).
  - When a step takes over 30 s, measure it, then split it or run its parts side by side.
  - A new feature must not make the app or the tests noticeably slower: measure before and after.
- **Task workflow.**
  - Take the first unchecked task in `TASKS.md` and meet its "Done when".
  - Check it off with `✅ <date>` and add a short note.
  - Work on one branch per task (e.g. `feat/t3.7-jewel-funcs`).
  - Commit, push, fast-forward merge into `main`, push `main`, then delete the branch locally and
    on origin.
- **Commits.** Conventional Commits, as in `CONTRIBUTING.md`:
  - Subject format: `type(scope): summary`, ≤72 chars.
  - **No task ids** (`T3.7`, `D1`) anywhere in the message. TASKS.md tracks tasks, not commits.
  - Scope is the crate name without `pob-`.
  - Git email is the GitHub noreply address set in the repo config.
- **Code comments.** The owner is learning Rust.
  - Say "Path of Building"/"PoB" in plain words, not "upstream".
  - No task ids in comments.
  - A `//!` overview per file.
  - One-line notes on non-obvious Rust.
  - Pointers like `(see docs/upstream-quirks.md, Q12)` are fine.
  - Keep `docs/` in sync with the code.
- **Pure Rust repo.** Never commit PoB's Lua source. Only tools read the gitignored clone.
- **Rust specifics:**
  - Edition 2024, so `gen` is a reserved word.
  - `unsafe_code` is denied.
  - `max_width = 100`.
- **CI** (`.github/workflows/ci.yml`) is disabled on GitHub by the owner. Don't re-enable it;
  run the gate locally.
- **Never commit or upload user build codes.** Keep pasted ones in scratch space. Don't push test
  builds to poe.ninja without approval.
