# 02 — Architecture

## 1. Principles

1. **Core = pure functions over data.** No filesystem, network, clock, or global state in the
   engine crates. Everything compiles to `wasm32-unknown-unknown`.
2. **Layered crates with one-way dependencies.** UI and IO depend on the engine. The engine never
   depends on them.
3. **Mirror upstream structure inside the calc crate.** One Rust module per upstream Lua module
   (`calc_offence.rs` ↔ `CalcOffence.lua`) until parity is reached.
4. **Data is loaded once, shared immutably** (`Arc<GameData>`). Builds and calc environments borrow it.
5. **Determinism.** Same inputs give bit-identical outputs, with no `HashMap` iteration in
   result-affecting paths (use `IndexMap`/`BTreeMap` or sorted vectors).

## 2. Workspace layout

```
pob-rust/
├── Cargo.toml                 # [workspace]
├── upstream.toml              # pinned upstream PoB commit (used only by tools/, never by the app)
├── data/                      # exported game data (JSON, committed, git-diffable)
│   └── poe1/                  # manifest.json + gems, skills/, mods/, bases, uniques, tree/<ver>/, stat_descriptions/, ...
├── crates/
│   ├── pob-lua-pattern/       # exact port of Lua 5.1 pattern matching (find/match/gsub/gmatch)
│   ├── pob-types/             # ModFlag, KeywordFlag, SkillType bitflags; ids; StatKey interning
│   ├── pob-data/              # GameData model + loader (JSON → typed structs, MessagePack cache)
│   ├── pob-mods/              # Mod, ModValue, Tag, ModList, ModDb, query engine (EvalMod)
│   ├── pob-modparser/         # mod text → Vec<Mod>  (huge; isolated for compile times)
│   ├── pob-tree/              # PassiveTree graph, PassiveSpec, pathing, jewels, URL codec
│   ├── pob-items/             # Item model, item text parse/serialize, ranges, influences
│   ├── pob-skills/            # Gem/skill instances, socket groups, support matching
│   ├── pob-calc/              # Calc engine: setup, perform, active_skill, offence, defence, triggers, mirages, breakdown
│   ├── pob-build/             # Build aggregate, config options, XML (de)serialize, build codes
│   ├── pob-import/            # (feature "net") PoE API/OAuth, pobb.in/pastebin; native only
│   ├── pob-cli/               # `pob` binary: calc/diff/decode/encode/export
│   └── pob-gui/               # eframe app (native + wasm)
├── tools/
│   ├── pob-export/            # mlua-based converter: upstream Lua data → data/*.json  (+ codegen)
│   ├── parity/                # runs upstream headless (embedded LuaJIT) + pob-calc, diffs outputs
│   ├── pob-lua-host/          # shared: boots upstream PoB headless in embedded LuaJIT (used by parity + pob-export)
│   ├── pob-upstream/          # shared: reads upstream.toml, locates the upstream clone
│   └── xtask/                 # `cargo xtask fetch-upstream`: clones upstream into upstream/PathOfBuilding/ at the pinned commit
└── docs/
```

**No upstream Lua source is committed to this repo.** `upstream/PathOfBuilding/` is a gitignored,
full-history local clone of upstream, checked out at the pinned commit by `cargo xtask fetch-upstream`.
Use it to search upstream code, `git log`/`git blame` while porting, and diff between upstream releases. Every crate under `crates/`
builds and runs without it. Only `tools/pob-export` (data refresh) and `tools/parity` (oracle) need it.


### Dependency graph

```
pob-lua-pattern ─┐
pob-types ───────┼─► pob-data ─► pob-mods ─► pob-modparser ─┐
                 │                                          ├─► pob-tree ─┐
                 │                                          ├─► pob-items ├─► pob-calc ─► pob-build ─┬─► pob-cli
                 │                                          └─► pob-skills┘                          ├─► pob-gui
                 │                                                                                    └─► pob-import (net)
```

`pob-modparser` is used by `pob-data` consumers (items, tree, uniques). It sits below items, tree, and skills
because tree nodes and item lines are both parsed into mods.

## 3. Core data flow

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
      (JSON out)   (sidebar/calcs)  (diff vs upstream)
```

### Incremental recalculation

Upstream recalculates everything when anything changes, and caches parsed mods for items and nodes.
We do the same at first. Performance targets (release build, typical endgame build):

| Operation | Target |
|-----------|--------|
| Full `build_output` | < 10 ms |
| `misc_calculator` delta (one node or item) | < 5 ms |
| Node power for whole tree (~1,500 candidates) | < 2 s on 8 cores (rayon) |

Upstream takes seconds for power reports, so this is our clearest user-visible win. Parallelism comes
from cloning a *base env* per worker. `Env` must be `Clone + Send`.

## 4. Key type decisions (details in [04](04-calc-engine.md))

| Upstream | Rust |
|----------|------|
| `mod.type` string | `enum ModType { Base, Inc, More, Flag, Override, List, Max, Min, Chance, Dummy, NumericFlag }` (`NumericFlag` is upstream's lower-case `"Flag"`, see Q9) |
| `mod.value` | `enum ModValue { Number(f64), Bool(bool), List(ListValue) }`, where `ListValue` is an enum of known payloads |
| `mod.name` string | `ModName(u32)`, interned. Unknown names are allowed, since parser output defines the universe |
| `ModFlag.*` / `KeywordFlag.*` | `bitflags!` u64 generated from `Data/Global.lua` |
| `SkillType.*` | `bitflags!` or `FixedBitSet` generated from exported data |
| `output["TotalDPS"]` | `Output` = `Vec<f64>` indexed by `StatKey` (interned), plus side maps for bool/table values |
| `breakdown[...]` | `Breakdown` structs, built only when `CalcMode::Main` asks for them |
| `env.player.modDB.parent` chain | `ModDb` + borrowed layers: `ModQuery<'a> { layers: [&'a ModDb; N] }` |
| actor cross references | `ActorId { Player, Minion, Enemy }` + `Env` owns all actors |

## 5. Error handling and logging

- Engine crates return `Result<_, PobError>` (thiserror) only at boundaries (load data, parse build).
  Calc functions don't fail. Unknown mods are collected as `unsupported` lines, as upstream does.
- `tracing` for diagnostics. Calc hot paths use no logging unless the `trace-calc` feature is on.

## 6. Tooling and conventions

- Rust stable (pin in `rust-toolchain.toml`). Edition 2024.
- `cargo fmt`, `clippy -D warnings`, `cargo nextest`, `cargo deny`.
- Each ported function carries `/// upstream: CalcOffence.lua `calcs.offence` (L1234–L1890 @ <commit>)`.
- Fixed-point is **not** used. Upstream uses Lua doubles, so we use `f64` everywhere and replicate the
  exact rounding helpers.
- CI: Linux/macOS/Windows build, wasm build check, unit tests, ModCache conformance, parity corpus
  (nightly for the full corpus, PR for a smoke subset).
