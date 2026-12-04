# pob-rust

A Rust implementation of [Path of Building](https://github.com/PathOfBuildingCommunity/PathOfBuilding)
(PoB), the offline build planner for *Path of Exile*. The original PoB is written in Lua.

The goal is the same numbers as PoB, with a faster engine that also runs as a library, a CLI,
and in the browser (wasm).

> **Status: early development.** Built so far: game data exported from PoB; the mod system; the
> mod text parser, which matches PoB on all 23,277 lines of its parsed-mod cache; and a GUI
> (desktop and web) that shows and edits the passive tree, skills, items and build files. The
> calculation engine is in progress: for builds with passives, items, jewels, flasks, gems,
> auras, buffs, curses, links, minions and triggered skills (but no mirages yet), its whole output table
> matches PoB, and the GUI
> shows it (sidebar stats, Configuration and Calcs tabs). Progress is tracked in
> [TASKS.md](TASKS.md).

## How it works

- **Match PoB first, clean up later.** PoB's Lua calc code will be translated module by module,
  keeping its structure, so every result can be checked against PoB and PoB's changes are easy to
  follow. The mod text parser was converted from Lua to Rust by a code generator instead of by
  hand.
- **PoB is the test oracle.** `tools/parity` runs the original PoB headless (in an embedded
  LuaJIT) on a set of builds, saves its stats, and compares them with our calc engine's.
- **Pure Rust repo.** No PoB Lua code is committed. A local clone of PoB, pinned to one commit in
  [`upstream.toml`](upstream.toml), is used only by dev tools.

Details: [docs/README.md](docs/README.md).

## Getting started

Requirements: [Rust](https://rustup.rs) (the right toolchain is picked up from `rust-toolchain.toml`),
`git`, and a C compiler (for the embedded LuaJIT used by the dev tools).

```sh
# Build and test everything
cargo build --workspace
cargo test --workspace          # or, faster: cargo nextest run --workspace

# Clone PoB (about 1.4 GB, first time only) at the pinned commit into upstream/PathOfBuilding/
cargo xtask fetch-upstream

# Compute reference outputs with PoB
cargo run -p parity -- oracle --new-build              # default level 1 character, printed as JSON
cargo run -p parity -- oracle tests/corpus             # all corpus builds, cached in target/parity-cache/
cargo run --release -p parity -- compare tests/corpus  # how many of PoB's outputs we match, per build

# Our own numbers for a build (--json for the whole output table)
cargo run -q -p pob-cli -- calc tests/corpus/hand/02-cyclone-melee.xml

# Check that the committed game data and generated code match PoB (drop --check to rewrite them)
cargo run -p pob-export -- export --check
cargo run -p pob-export -- codegen --check
```

Run the desktop app (optionally opening a build file):

```sh
cargo run --release -p pob-gui                                   # empty build
cargo run --release -p pob-gui -- tests/corpus/hand/06-witch-tree.xml
```

Run it in the browser (needs `cargo install wasm-bindgen-cli --version 0.2.130`, the version in
`Cargo.lock`):

```sh
cargo xtask web
python3 -m http.server -d target/web 8080      # then open http://localhost:8080
```

Optional dev tools: `cargo install cargo-deny --locked` for `cargo deny check`.

## Repository layout

```
crates/          engine and apps (pob-mods, pob-modparser, pob-tree, pob-items, pob-calc, pob-gui, ...)
tools/           dev tools: parity (oracle), pob-export (data and code generation), xtask, ...
data/poe1/       game data exported from PoB (JSON)
assets/          fonts and passive tree art for the GUI
tests/corpus/    builds used for parity testing
fuzz/            fuzz targets (separate workspace, nightly Rust)
prototypes/      GUI toolkit trial (separate workspace)
docs/            design docs: architecture, data pipeline, calc engine, testing, roadmap, security
upstream/        local clone of PoB (gitignored, created by `cargo xtask fetch-upstream`)
```

## Documentation

| Doc | Topic |
|-----|-------|
| [docs/README.md](docs/README.md) | Overview, status and reading order |
| [docs/02-architecture.md](docs/02-architecture.md) | Crates and data flow |
| [docs/03-data-pipeline.md](docs/03-data-pipeline.md) | How game data gets from PoB into Rust |
| [docs/04-calc-engine.md](docs/04-calc-engine.md) | Mod system, mod text parser, calc pipeline |
| [docs/07-testing-and-parity.md](docs/07-testing-and-parity.md) | How results are checked against PoB |
| [docs/08-roadmap.md](docs/08-roadmap.md) | Milestones |
| [docs/09-decisions-and-risks.md](docs/09-decisions-and-risks.md) | Decisions (ADRs) and open questions |
| [docs/10-security.md](docs/10-security.md) | Security |
| [docs/11-calc-formulas.md](docs/11-calc-formulas.md) | The calc formulas, with their PoB and Rust functions |
| [docs/upstream-quirks.md](docs/upstream-quirks.md) | PoB oddities we reproduce on purpose |

## Contributing

1. Pick the first unchecked task in [TASKS.md](TASKS.md) and follow its **Done when** check.
2. Before sending changes: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo nextest run --workspace` (or `cargo test --workspace`), `cargo deny check`.
3. Write comments for a reader who is learning Rust: say "Path of Building" (or "PoB") in plain
   words instead of "upstream", explain why a behaviour copies PoB, and leave out task ids.
4. Follow the per-PR checklist in [docs/10-security.md](docs/10-security.md#3-secure-development-checklist-per-pr).
5. Write commit messages in the [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/)
   format (see below).

### Commit messages

```
<type>(<scope>): <summary in the imperative, lower case, no final period>

<optional body: what changed and why, wrapped at 72 columns>
```

- **type:** `feat` (new behaviour), `fix` (bug fix), `docs`, `test`, `refactor` (no behaviour change),
  `perf`, `build` (Cargo, dependencies), `ci`, `chore` (setup, tooling, prototypes), `style`.
- **scope** (optional): the area changed, usually the crate without `pob-`: `gui`, `tree`, `build`,
  `import`, `items`, `skills`, `data`, `export`, `types`, `mods`, `modparser`, `lua-pattern`, `calc`,
  `parity`, `xtask`, `assets`.
- **summary:** at most 72 characters including the prefix, e.g.
  `feat(gui): lay out the Skills tab like SkillsTab.lua`.
- **no task ids:** don't put [TASKS.md](TASKS.md) ids (`T3.7`, `D1`) in the subject or body.
  TASKS.md records which task is done; CI rejects subjects that contain one.
- **breaking changes:** add `!` after the type or scope (`feat(build)!: ...`) and explain in the body
  with a `BREAKING CHANGE:` footer.

Security issues: see [SECURITY.md](SECURITY.md). Please don't open public issues for them.

## License and credits

Licensed under the MIT license (to be confirmed, see ADR-008 in
[docs/09-decisions-and-risks.md](docs/09-decisions-and-risks.md)).

This project is a translation of [Path of Building Community](https://github.com/PathOfBuildingCommunity/PathOfBuilding)
(MIT, © David Gowor and contributors). All credit for the original design and calculations goes to them.

Path of Exile and its game data and art belong to Grinding Gear Games. This is an unofficial fan
project and isn't affiliated with or endorsed by Grinding Gear Games.
