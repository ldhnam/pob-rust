# pob-rust

A Rust implementation of [Path of Building](https://github.com/PathOfBuildingCommunity/PathOfBuilding),
the offline build planner for *Path of Exile*.

The goal is the same numbers as upstream PoB, with a faster engine that also runs as a library, a CLI,
and in the browser (wasm).

> **Status: early development.** Game data is exported from upstream, and the GUI (desktop and web)
> shows and edits the passive tree, skills, items and build files. The calculation engine isn't
> written yet, so there are no stats or DPS numbers. Progress is tracked in [TASKS.md](TASKS.md).

## How it works

- **Port for parity first.** Upstream's Lua calc code is translated module by module, keeping its
  structure, so every result can be checked against upstream and upstream changes are easy to follow.
- **Upstream is the test oracle.** `tools/parity` runs the original PoB headless (embedded LuaJIT) on
  a corpus of builds, and our engine must produce the same stats.
- **Pure Rust repo.** No upstream Lua code is committed. A local clone of upstream, pinned to one
  commit in [`upstream.toml`](upstream.toml), is used only by dev tools.

Details: [docs/README.md](docs/README.md).

## Getting started

Requirements: [Rust](https://rustup.rs) (the right toolchain is picked up from `rust-toolchain.toml`),
`git`, and a C compiler (for the embedded LuaJIT used by the parity tool).

```sh
# Build and test everything
cargo build --workspace
cargo test --workspace

# Clone upstream PoB (about 1.3 GB, first time only) at the pinned commit into upstream/PathOfBuilding/
cargo xtask fetch-upstream

# Compute reference outputs with upstream PoB
cargo run -p parity -- oracle --new-build              # default level 1 character, printed as JSON
cargo run -p parity -- oracle tests/corpus             # all corpus builds, cached in target/parity-cache/
```

Run the desktop app (optionally opening a build file):

```sh
cargo run --release -p pob-gui                                   # empty build
cargo run --release -p pob-gui -- tests/corpus/hand/06-witch-tree.xml
```

Run it in the browser (needs `cargo install wasm-bindgen-cli --version 0.2.130`):

```sh
cargo xtask web
python3 -m http.server -d target/web 8080      # then open http://localhost:8080
```

Optional dev tools: `cargo install cargo-deny --locked` for `cargo deny check`.

## Repository layout

```
crates/          engine and apps (pob-calc, pob-modparser, pob-tree, pob-items, pob-cli, pob-gui, ...)
tools/           dev tools: parity (oracle), pob-export (data), xtask, pob-upstream
tests/corpus/    builds used for parity testing
docs/            planning docs: architecture, data pipeline, calc engine, testing, roadmap, security
upstream/        local clone of upstream PoB (gitignored, created by `cargo xtask fetch-upstream`)
```

## Documentation

| Doc | Topic |
|-----|-------|
| [docs/README.md](docs/README.md) | Overview and reading order |
| [docs/02-architecture.md](docs/02-architecture.md) | Crates and data flow |
| [docs/04-calc-engine.md](docs/04-calc-engine.md) | Mod system, ModParser, calc pipeline |
| [docs/07-testing-and-parity.md](docs/07-testing-and-parity.md) | How results are verified against upstream |
| [docs/08-roadmap.md](docs/08-roadmap.md) | Milestones |
| [docs/09-decisions-and-risks.md](docs/09-decisions-and-risks.md) | Decisions (ADRs) and open questions |
| [docs/10-security.md](docs/10-security.md) | Security |

## Contributing

1. Pick the first unchecked task in [TASKS.md](TASKS.md) and follow its **Done when** check.
2. Before sending changes: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, `cargo deny check`.
3. Ported code notes its upstream source (`upstream: CalcOffence.lua calcs.offence`).
4. Follow the per-PR checklist in [docs/10-security.md](docs/10-security.md#3-secure-development-checklist-per-pr).
5. Write commit messages in the [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/)
   format (see below).

### Commit messages

```
<type>(<scope>): <summary in the imperative, lower case, no final period> (<task id>)

<optional body: what changed and why, wrapped at 72 columns>
```

- **type:** `feat` (new behaviour), `fix` (bug fix), `docs`, `test`, `refactor` (no behaviour change),
  `perf`, `build` (Cargo, dependencies), `ci`, `chore` (setup, tooling, prototypes), `style`.
- **scope** (optional): the area changed, usually the crate without `pob-`: `gui`, `tree`, `build`,
  `import`, `items`, `skills`, `data`, `export`, `types`, `modparser`, `calc`, `parity`, `xtask`,
  `assets`.
- **summary:** at most 72 characters including the prefix, e.g.
  `feat(gui): lay out the Skills tab like SkillsTab.lua (T9.13)`.
- **task id:** add the [TASKS.md](TASKS.md) id at the end when the commit finishes a task; mark
  unfinished work `(T9.9, WIP)`.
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
