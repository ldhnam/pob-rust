# pob-rust

An unofficial Rust rewrite of [Path of Building](https://github.com/PathOfBuildingCommunity/PathOfBuilding)
(PoB), the offline build planner for *Path of Exile*. The original PoB is written in Lua.

The goal is the same numbers as PoB, with a faster engine that also runs as a library, a CLI,
and in the browser (wasm).

> **Early development.** There are no releases yet, and parts are missing (see below). To plan a
> character today, use the [original PoB](https://pathofbuilding.community).

![The Tree tab: a passive's tooltip shows what allocating it changes](docs/images/tree-tab.png)

## Status

Results are checked against the original PoB, which the project runs as a reference.

**Works:**
- The calculation engine: defences, damage, minions, auras, curses, triggered skills and full
  DPS. PoB's whole output table matches on the project's test builds.
- The mod text parser: matches PoB on all 23,277 lines of its parsed-mod cache.
- The GUI, on desktop and in the browser: passive tree, skills, items, configuration, and the
  Calcs tab.
- Node power, sorting gems by DPS, and the stat changes in the tooltips of items, passives, gems
  and config options.
- The timeless jewel search: the seeds that give the passives you want.
- The Compare tab: two builds side by side, with their differences, and what each part of the other
  build would do for yours.
- A trade site search for an item like one you have (it opens in your browser).
- PoB build files and share codes, both ways, and a CLI for them.

**Not yet:**
- Searching the trade site inside the app, and the weights for it.
- Choosing tattoos and runegrafts on the tree.
- Signing in to import a character from a private Path of Exile profile.

[TASKS.md](TASKS.md) has the details and what comes next.

## Use it as a library

```rust
use pob_engine::{Engine, GameData};

let game = GameData::load("data/poe1".as_ref())?; // once: it takes a moment
let engine = Engine::new(&game);
let result = engine.calc(&share_code_or_xml)?;
println!("{:?} life", result.player.num("Life"));
```

`pob-engine` is the public API; the other crates are internal and may change. Stats have PoB's
output names.

`cargo xtask dist` packs the `pob` command-line program with its game data into
`target/dist/`; `pob calc build.xml --json` prints the same stats.

In JavaScript, `cargo xtask wasm` builds a package into `target/wasm/` (it needs
`wasm-bindgen-cli`, as the web app does):

```js
import init, { loadGameData, calc } from "./pob_wasm.js";
await init();
const data = await fetch("gamedata.msgpack");
loadGameData(new Uint8Array(await data.arrayBuffer())); // once
const result = JSON.parse(calc(shareCodeOrXml));
console.log(result.mainSkill, result.player.Life);
```

## How it works

- **Match PoB first, clean up later.** PoB's Lua calc code is translated module by module,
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

See [CONTRIBUTING.md](CONTRIBUTING.md) for the setup, the checks to run and the commit format.

Security issues: see [SECURITY.md](SECURITY.md). Please don't open public issues for them.

## License and credits

The code is under the [MIT license](LICENSE). [THIRD_PARTY.md](THIRD_PARTY.md) has the notices of
the work it builds on, and says what the license doesn't cover (the game's data and art).

This project is a translation of [Path of Building Community](https://github.com/PathOfBuildingCommunity/PathOfBuilding)
(MIT, © David Gowor and contributors). All credit for the original design and calculations goes to them.

Path of Exile and its game data and art belong to Grinding Gear Games. This is an unofficial fan
project and isn't affiliated with or endorsed by Grinding Gear Games.
