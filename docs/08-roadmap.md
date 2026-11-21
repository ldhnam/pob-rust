# 08 — Roadmap

Effort sizes are **rough, for one experienced Rust developer working full time**, assisted by codegen
and an AI pair. Treat them as relative sizing, not commitments. Milestones are sequential unless
marked parallelizable (∥).

> **Order change (2026-11-22):** the GUI MVP (M9) runs right after M1, before the calc engine, so
> the app is usable early for everything that doesn't need calculations (tree, skills, items, build
> files). Stats and the Calcs tab follow once M6 lands. Detailed tasks are in [TASKS.md](../TASKS.md).

## Phase 0 — Foundations

### M0 · Repo and oracle (≈1–2 weeks)
- Cargo workspace skeleton (all crates as empty libs), `rust-toolchain.toml`, CI (fmt, clippy, test, wasm check).
- `upstream.toml` pinned to the latest release tag. `cargo xtask fetch-upstream` clones upstream into `upstream/PathOfBuilding/` (gitignored) at that commit.
- `tools/parity/oracle`: upstream runs headless under LuaJIT and dumps JSON for `spec/TestBuilds` + 5 hand-made builds.
- **Exit:** `cargo run -p parity -- oracle` produces JSON outputs for the corpus on macOS + Linux CI.

## Phase 1 — Data and primitives

### M1 · Data export (≈2–3 weeks)
- `pob-export`: mlua stub environment, export Global enums (codegen bitflags), Gems, Skills, SkillStatMap,
  Bases, Uniques (text), Mod* affixes, Minions/Spectres, Misc, ClusterJewels, latest 2 tree versions.
- `pob-data` typed model + JSON loader + MessagePack cache.
- **Exit:** `GameData::load()` succeeds. Counts match upstream (gem count, base count, node count). Load in < 500 ms.

### M2 · Mod system (≈2 weeks) ∥ with M1 after enums exist
- `pob-types`, `pob-mods`: Mod, Tag, ModList, ModDb, ModQuery, EvalMod for all tag types, ScaleAddMod.
- **Exit:** ported ModStore-related upstream specs pass. Property tests show ModDb and ModList agree.

### M3 · Lua patterns + ModParser (≈5–8 weeks). *Largest single port before calcs*
- `pob-lua-pattern` (exact port + tests from the Lua test suite).
- Codegen of declarative ModParser tables. Transpiler for simple function entries. Hand-port the rest in batches.
- ModCache conformance harness and dashboard.
- **Exit:** ModCache conformance 100% (minus documented known-diffs). Parses ≥ 50k lines/s.

## Phase 2 — Build model

### M4 · Tree, items, skills models (≈4–6 weeks) ∥ partially with M3
- `pob-tree`: graph, positions, allocation/pathing, URL codec, masteries, jewel radius, cluster subgraphs, timeless LUT.
- `pob-items`: item text parse/serialize, ranges, variants, local/global mods.
- `pob-skills`: socket groups, gem instances, support-compat evaluation.
- **Exit:** all uniques round-trip. Tree URLs from corpus round-trip. Cluster jewel node ids match upstream for corpus builds.

### M5 · Build I/O + CLI v0 (≈2 weeks)
- `pob-build`: XML load/save with unknown-node preservation, build codes, ConfigOptions definitions (codegen).
- `pob-cli`: `pob decode|encode|inspect|export-data`.
- **Exit:** 100% corpus XML round-trip. Build codes are interoperable with upstream both ways.

## Phase 3 — Calc engine (the long pole)

### M6 · Calc vertical slices 1–4 (≈8–12 weeks)
Slices from [04](04-calc-engine.md) §C.4: skeleton → tree+items → simple hits → buffs/auras/curses/charges/reservation.
- `pob calc build.xml --json` outputs the same stats as upstream for in-scope builds.
- **Exit:** smoke subset (hit-based, no minion/trigger) passes 100% within tolerance. No crashes on full corpus.

### M7 · Calc breadth: slices 5–9 (≈10–16 weeks)
Ailments/DoT, minions/totems/traps/mines/brands, triggers, mirages, defence depth (EHP/max hit),
full DPS, party, misc calculator, node/item power.
- **Exit:** full corpus ≥ 95% builds within tolerance. Per-mechanic parity ≥ 90%. Node power for a whole tree < 2 s.

### M8 · Library and CLI 1.0 (≈2 weeks)
- Stable public API for `pob-build` + `pob-calc` (semver), docs.rs docs, examples.
- wasm package (`pob-wasm` via `wasm-bindgen`): `calc(build_code) -> JSON`.
- **Exit:** published crates (if desired), CLI binaries for 3 OSes. Full corpus ≥ 98%.

## Phase 4 — GUI

### M9 · GUI MVP (≈8–10 weeks)
- eframe shell, build list, Import/Export tab, sidebar stats, Calcs tab (sections + breakdowns),
  Config tab (generated), Skills tab, Items tab (paste/list/slots), Tree tab (render, allocate, search, path preview).
- **Exit:** a user can import a build code, edit tree/gems/items, and see correct numbers, natively and on web.

### M10 · GUI depth (≈8–12 weeks)
- Hover deltas for nodes/items/gems, node power heatmap, item DB + crafting, cluster/timeless jewel UI,
  account import, notes with color codes, party tab, undo/redo, multiple tree/item/skill sets, compare tab.
- **Exit:** feature checklist vs upstream ≥ 90% (excluding trade).

## Phase 5 — Sustain

### M11 · Upstream sync and release (ongoing)
- One-command data refresh, logic-diff mapper, `SYNC.md`, release pipeline, auto-update checks.
- Optional: direct GGPK export (ADR-004), trade integration, PoE 2 investigation (ADR-001).

## Rough total

≈ **12–18 person-months** to a GUI with high parity. A headless engine + CLI with ≥ 95% parity
(the end of M7) is ≈ 8–11 person-months and is already useful on its own (build analysis, bulk evaluation,
web backends, bots).

## Immediate next steps (first PRs)

The detailed, checkable task list lives in [TASKS.md](../TASKS.md).

1. `cargo new --lib` the workspace + CI + `rust-toolchain.toml` + `docs/` (this).
2. `xtask fetch-upstream` + `parity oracle` (embedded LuaJIT) dumping JSON for one build.
3. `pob-lua-pattern` crate. It is small, self-contained, and unblocks the exporter tests and ModParser.
4. `pob-export` for `Global.lua` → generated bitflags in `pob-types`.
