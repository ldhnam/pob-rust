# 02 — Architecture

How the Cargo workspace is laid out and how data flows through it. "PoB" means Path of Building,
the original Lua build planner we are rewriting.

## 1. Principles

1. **The core is pure functions over data.** Engine crates do no file, network or clock access
   and keep no hidden global state. They compile to `wasm32-unknown-unknown` (the CI workflow
   checks this). Exceptions: interned string keys live in global tables (see §4), and the
   ModParser builds its lookup tables once and caches them.
2. **Crates depend one way only.** The GUI and network code depend on the engine. The engine never
   depends on them.
3. **Mirror PoB's structure inside the calc crate** (planned). One Rust module per Lua module
   (`offence.rs` ↔ `CalcOffence.lua`) until our numbers match PoB's.
4. **Game data is loaded once and shared read-only.** The GUI holds it as `Arc<GameData>` (`Arc` is
   a thread-safe shared pointer).
5. **Determinism.** The same inputs give bit-identical outputs. Code that affects results must not
   depend on `HashMap` iteration order (use `BTreeMap`, sorted vectors, or per-key lists).

## 2. Workspace layout

```
pob-rust/
├── Cargo.toml              # [workspace]
├── upstream.toml           # the pinned PoB release (used only by tools/, never by the app)
├── data/poe1/              # exported game data (JSON, committed): manifest.json, gems, skills/, mods/, tree/<ver>/, ...
├── assets/                 # fonts and passive tree sprite sheets for the GUI
├── crates/
│   ├── pob-lua-pattern/    # built: exact port of Lua pattern matching (find/match/gmatch/gsub)
│   ├── pob-types/          # built: ModFlags, KeywordFlags, SkillTypes; ModType; ids; interned keys
│   ├── pob-data/           # built: raw game data types + loader (JSON, MessagePack cache)
│   ├── pob-mods/           # built: Mod, ModValue, Tag, ModList, ModDb, ModQuery, EvalMod
│   ├── pob-modparser/      # built: mod text → mods (lookup tables and functions generated from PoB)
│   ├── pob-tree/           # built: layout, allocation, paths, tree links, masteries, node mods, jewel radius, cluster jewels, timeless jewels
│   ├── pob-items/          # partly built: item header (rarity/name/base), slots, item sets. Planned: full item parsing
│   ├── pob-skills/         # skill sets, socket groups, gems, support matching, gem processing
│   ├── pob-calc/           # the calc engine: setup (base mods, passive tree, items), skill stats, active skills, perform, defence, damage estimates, offence and build output
│   ├── pob-build/          # built: build XML load/save (keeps unknown parts), share codes. Planned: config options
│   ├── pob-engine/         # built: the public API: share code or XML in, stats out (`Engine::calc`)
│   ├── pob-import/         # built: pobb.in / poe.ninja build links, characters of public PoE profiles (desktop only). Planned: sign-in
│   ├── pob-cli/            # built: the `pob` command-line tool: decode, encode, inspect, calc, export-data
│   ├── pob-wasm/           # built: the JavaScript package: `calc(shareCode)` returns JSON
│   └── pob-gui/            # built: egui/eframe app, desktop and web
├── tools/
│   ├── pob-export/         # PoB Lua data → data/poe1/*.json, test fixtures, and generated Rust code
│   ├── parity/             # oracle: runs PoB headless and caches its computed stats
│   ├── pob-lua-host/       # shared: boots PoB headless in an embedded LuaJIT (used by parity + pob-export)
│   ├── pob-upstream/       # shared: reads upstream.toml, finds the local PoB clone
│   ├── shared-features/    # empty: makes every cargo command build dependencies the same way
│   └── xtask/              # `cargo xtask fetch-upstream`, `cargo xtask web`, `cargo xtask wasm` and `cargo xtask dist`
├── tests/corpus/           # build files used for parity testing
├── fuzz/                   # fuzz targets (separate workspace, nightly)
├── prototypes/             # GUI toolkit trial (separate workspace)
└── docs/
```

**No PoB Lua code is committed to this repo.** `upstream/PathOfBuilding/` is a gitignored,
full-history clone of PoB, checked out at the pinned commit by `cargo xtask fetch-upstream`. Use
it to search PoB's code, and for `git log`/`git blame` while porting. Every crate under `crates/`
builds and runs without it. Only `tools/pob-export` (data refresh) and `tools/parity` (oracle)
need it. Set `POB_UPSTREAM_DIR` to use a clone somewhere else.

### The public API

Other programs should use `pob-engine` only. `Engine::calc` takes a share code or build XML and
returns a `CalcResult`: the main skill's name and the output tables of the player, the enemy and
the minion, by PoB's output names. Its types follow semver. The crates below it are internal: they
change whenever the port needs it.

`pob-wasm` wraps it for JavaScript. `cargo xtask wasm` writes the package to `target/wasm/`: the
wasm file, its JavaScript and TypeScript files, and the game data (46 MB, much less when the server
compresses it). `loadGameData(bytes)` comes first, once; then `calc(codeOrXml)` returns the
`CalcResult` as JSON text. If `missingTables` isn't empty, the page fetches those files, passes
them to `addTimelessTable` and calculates again. With `--test`, Node checks the package against
`pob calc --json`.

### Dependency graph (today)

Workspace crates each crate uses, as listed in the `Cargo.toml` files today:

| Crate | Uses |
|-------|------|
| `pob-mods` | `pob-types` |
| `pob-modparser` | `pob-mods`, `pob-types`, `pob-lua-pattern` |
| `pob-tree` | `pob-data`, `pob-mods`, `pob-modparser`, `pob-types` |
| `pob-items` | `pob-data`, `pob-lua-pattern`, `pob-modparser`, `pob-mods`, `pob-types` |
| `pob-skills` | `pob-data`, `pob-items`, `pob-lua-pattern` |
| `pob-build` | `pob-data`, `pob-items`, `pob-modparser`, `pob-skills`, `pob-tree` |
| `pob-gui` | `pob-build`, `pob-data`, `pob-items`, `pob-skills`, `pob-tree`; `pob-import` on desktop only |
| `pob-engine` | `pob-build`, `pob-calc`, `pob-data` |
| `pob-cli` | `pob-build`, `pob-data`, `pob-engine` |
| `pob-wasm` | `pob-engine` |
| `pob-calc` | `pob-build`, `pob-data`, `pob-items`, `pob-modparser`, `pob-mods`, `pob-skills`, `pob-tree`, `pob-types` |
| `pob-lua-pattern`, `pob-types`, `pob-data`, `pob-import` | none |

`pob-modparser` does not depend on `pob-data`: the game data it needs (gem ids, cluster jewel
skills, and so on) is generated into its own tables by `pob-export codegen`.

*Planned:* `pob-calc` will sit on top of `pob-data`, `pob-mods`, `pob-modparser`, `pob-tree`,
`pob-items` and `pob-skills`. `pob-cli` and `pob-gui` will call it. Tree nodes and item lines will
be parsed into mods by `pob-modparser`.

## 3. Core data flow (planned)

This is the plan for M6 onward. Today the GUI reads build files with `pob-build` and shows
them; nothing computes stats yet.

```
          ┌─────────────┐     ┌─────────────┐
 XML/code │ pob-build   │     │ GameData    │  (Arc, loaded once)
 ───────► │ Build       │     │ gems/bases/ │
          │  tree spec  │     │ tree/mods   │
          │  items      │     └──────┬──────┘
          │  skills     │            │
          │  config     │            │
          └──────┬──────┘            │
                 ▼                   ▼
          ┌──────────────────────────────────┐
          │ pob-calc::setup::init_env        │  ← CalcSetup.lua
          │  - parse tree nodes / items to mods (cached)
          │  - build player/enemy/minion ModDbs
          │  - create ActiveSkill list
          └──────────────┬───────────────────┘
                         ▼
          ┌──────────────────────────────────┐
          │ pob-calc::perform::perform(env)  │  ← CalcPerform.lua
          │   offence / defence / triggers / mirages passes
          └──────────────┬───────────────────┘
                         ▼
               CalcResult { player: ActorOutput, minion, enemy, breakdowns, skills[] }
                         │
          ┌──────────────┼───────────────┐
          ▼              ▼               ▼
       pob-cli        pob-gui      parity tool
      (JSON out)   (sidebar/calcs)  (diff vs PoB)
```

### Recalculation and speed targets (planned)

PoB recalculates everything when anything changes, and caches parsed mods for items and nodes.
We will do the same at first. Targets (release build, typical endgame build):

| Operation | Target |
|-----------|--------|
| Full `build_output` | < 10 ms |
| `misc_calculator` delta (one node or item) | < 5 ms |
| Node power for the whole tree (~1,500 candidates) | < 2 s on 8 cores (rayon) |

PoB takes seconds for power reports, so this is our clearest visible win. Each worker thread
clones a *base env*, so `Env` must be `Clone + Send`.

## 4. Key type decisions (details in [04](04-calc-engine.md))

| PoB (Lua) | Rust | Status |
|-----------|------|--------|
| `mod.type` string | `enum ModType { Base, Inc, More, Flag, Override, List, Max, Min, Chance, Dummy, NumericFlag }` in `pob-types`. `NumericFlag` is PoB's lower-case `"Flag"` (quirk Q9) | built |
| `mod.value` | `enum ModValue { Number(f64), Bool(bool), List(Box<ListValue>) }`. `ListValue` is an enum of the payload shapes found in the ModCache | built |
| `mod.name` string | `ModName`, an interned `u32` id. Unknown names are allowed, since parser output defines the set | built |
| `ModFlag.*` / `KeywordFlag.*` | `bitflags!` `u64` types, generated from `Data/Global.lua` | built |
| `SkillType.*` | `SkillType` enum (generated) + `SkillTypes`, a hand-written `[u64; 3]` bit set (135 types don't fit 128 bits) | built |
| `env.player.modDB.parent` chain | `ModQuery<'a>`: a read-only view over a child-to-parent list of stores (`Vec<&dyn ModRead>`), plus the actor and gem lookups `EvalMod` needs | built |
| actor | `ActorId { Player, Minion, Enemy }` in `pob-types`; the `Actor` trait in `pob-mods` is how `EvalMod` reads an actor | built |
| `output["TotalDPS"]` | `Output`: `Vec<f64>` indexed by `StatKey` (interned), plus side maps for bool/table values | planned |
| `breakdown[...]` | `Breakdown` structs, built only when the Calcs tab asks for them | planned |
| actor storage | `Env` owns all actors | planned |

*Interning* stores each string once in a global table and hands out a small `u32` id. `ModName`,
`StatKey` and `Var` each have their own table (`pob-types`, thread-safe, works on wasm).
Each thread keeps its own copy of the entries it has used, so parallel calculations don't wait for
each other on the table's lock. Interned strings are never freed, so only parser and calc names are interned, never raw user text.

## 5. Errors

- **Built:** each crate has its own error enum made with `thiserror`: `DataError` (`pob-data`),
  `BuildError` (`pob-build`), `UrlError` (`pob-tree`), `ImportError` (`pob-import`). They are
  returned only at boundaries (loading data, reading a build, downloading).
- **Built:** the ModParser does not fail on unknown text. Like PoB, it returns the text it could
  not use as leftover (`Parsed::extra`).
- **Planned:** calc functions don't fail. Unknown mods are collected as "unsupported" lines, as
  PoB does.

## 6. Tooling and conventions

- Rust stable (`rust-toolchain.toml`), edition 2024.
- Before a commit: `cargo xtask check` runs formatting, clippy, the tests (`cargo nextest`), the doc
  test, `cargo deny`, the wasm build and the generated code check, one at a time. `--fixtures` also
  compares the fixtures with PoB. `--changed` runs what the branch's changes can affect, and after a
  fix only what that can affect: it remembers the files each check last ran with.
- Ported code names its Lua source (file and function) in a comment, so PoB changes can be traced
  to Rust.
- No fixed-point numbers. Lua uses doubles, so we use `f64` everywhere and copy PoB's rounding
  helpers exactly.
- CI (`.github/workflows/ci.yml`, written but paused): commit message check, fmt, clippy, tests
  on Linux/macOS/Windows (including ModCache conformance), a ModParser speed check, a wasm build
  check, and `cargo deny`. *Planned:* the parity corpus (a small set per PR, the full set
  nightly).
