# 08 — Roadmap

Path of Building (PoB) is the community build planner for Path of Exile, written in Lua. This
roadmap lists the milestones for porting it to Rust. The checkable task list, with notes on what
happened in each task, is [TASKS.md](../TASKS.md).

Effort sizes are **rough, for one experienced Rust developer working full time**, helped by code
generation and an AI pair. Treat them as relative sizes, not commitments.

## Status

| Milestone | Status |
|-----------|--------|
| M0 · Repo and oracle | **Done**, except CI (written, but the owner paused it) |
| M1 · Data export | **Done** |
| M9 · GUI MVP | **Done**, except finishing poe.ninja link import |
| M9b · PoB-style UI | **Done** |
| M2 · Mod system | **Done** |
| M3 · Lua patterns + ModParser | **Done** |
| M4 – M8, M10, M11 | Not started |

> **Order change (2026-11-22):** the GUI MVP (M9) moved up to right after M1, before the mod system
> and the calc engine. The app became usable early for everything that doesn't need calculations
> (tree, skills, items, build files). M9b was then added to make the GUI look like PoB. Stats and
> the Calcs tab follow once M6 lands.

## Phase 0 — Foundations

### M0 · Repo and oracle — done
- Cargo workspace (all crates as empty libraries), `rust-toolchain.toml`, lint and format config,
  `deny.toml`, CI workflow (fmt, clippy, test, wasm check).
- `upstream.toml` pins a PoB release commit. `cargo xtask fetch-upstream` clones PoB into
  `upstream/PathOfBuilding/` (gitignored) at that commit.
- `tools/parity`: PoB runs without a window under LuaJIT and dumps JSON for `spec/TestBuilds` and
  hand-made builds. The PoB run is called the **oracle**: the source of right answers.
- **Exit:** `cargo run -p parity -- oracle` produces JSON outputs for the corpus on macOS + Linux CI.
- **Outcome:** works locally, and matches a standalone LuaJIT running PoB's own `HeadlessWrapper.lua`.
  The CI workflow is written and passes locally, but the owner disabled it on GitHub, so the CI part
  is still open.

## Phase 1 — Data and primitives

### M1 · Data export — done
- `pob-export`: global enums (generated as bitflags), gems, skills, SkillStatMap, bases, uniques
  (text), affix tables, minions/spectres, misc tables, cluster jewels, stat descriptions, passive trees.
- `pob-data` typed model, JSON loader and MessagePack cache.
- **Exit:** `GameData::load()` succeeds. Counts match PoB. Loads in < 500 ms.
- **Outcome:** every count matches PoB's runtime data. Release load: ~97 ms from JSON, ~53 ms from
  the MessagePack cache. Instead of a stub Lua environment, `pob-export` boots PoB fully, so data
  files see exactly PoB's globals. The cache format changed from postcard to MessagePack. Three tree
  versions are exported (3.28, 3.29, 3.30); 3.28 was added because real shared builds use it.

### M2 · Mod system — done (after M9)
- `pob-types`, `pob-mods`: Mod, Tag, ModList, ModDb, ModQuery, EvalMod for all tag types, ScaleAddMod.
- **Exit:** ported ModStore-related PoB specs pass. Property tests show ModDb and ModList agree.
- **Outcome:** instead of translating PoB's specs by hand, a new fixture records PoB's own answers
  (flag matching, store operations, 1,536 queries, 83 `EvalMod` cases, 10 `ScaleAddMod` cases).
  All match exactly. The property test compares ModDb and ModList on 300 random stores.

### M3 · Lua patterns + ModParser — done
- `pob-lua-pattern`: exact port of Lua's pattern matcher.
- Code generation of ModParser's data tables. Translation of its ~2,000 Lua function entries.
- ModCache conformance harness. **Conformance** = the share of lines in PoB's `Data/ModCache.lua`
  that we parse to exactly PoB's result.
- **Exit:** ModCache conformance 100% (minus documented known differences). Parses ≥ 50k lines/s.
- **Outcome:**
  - The plan was to transpile simple function entries and hand-port the rest. Instead the
    transpiler (Lua to Rust, in `pob-export codegen`) grew until it handled all of them:
    **2,012 of 2,012 entries generated, none hand-ported**, including the jewel functions.
  - **100% conformance (23,277 / 23,277 lines) with no known differences.**
  - **~133k lines/s** warm (~100k cold), from a literal prefilter (Aho-Corasick) and shared tables.
  - The pattern matcher was ported from LuaJIT (what PoB runs) and is checked against real LuaJIT.
  - Both gates are enforced by a test and an example. The CI job for speed exists but CI is paused.

## Phase 2 — Build model

### M4 · Tree, items, skills models (≈4–6 weeks) — not started
- `pob-tree`: masteries, jewel radius, cluster jewel subgraphs, timeless jewels.
- `pob-items`: item text parse/serialize, ranges, variants, local/global mods.
- `pob-skills`: support gem compatibility.
- Already done early for the GUI (M9): tree layout, allocation and paths, tree link codec, the
  skills data model, item headers and slots.
- **Exit:** all uniques round-trip. Tree URLs from the corpus round-trip. Cluster jewel node ids
  match PoB for corpus builds.

### M5 · Build I/O + CLI v0 (≈2 weeks) — not started
- `pob-build`: legacy format migration, ConfigOptions definitions (code generation), limits and
  fuzz targets. Basic load/save and share codes were done early in M9.
- `pob-cli`: `pob decode|encode|inspect|export-data`. Today the binary only prints "not implemented".
- **Exit:** 100% corpus XML round-trip. Build codes work with PoB in both directions.

## Phase 3 — Calc engine (the long pole)

### M6 · Calc vertical slices 1–4 (≈8–12 weeks) — not started
Slices from [04](04-calc-engine.md): skeleton → tree + items → simple hits →
buffs/auras/curses/charges/reservation.
- `pob calc build.xml --json` outputs the same stats as PoB for in-scope builds.
- The GUI's stats sidebar and Calcs tab get real numbers.
- **Exit:** smoke subset (hit-based, no minions or triggers) passes 100% within tolerance. No
  crashes on the full corpus.

### M7 · Calc breadth: slices 5–9 (≈10–16 weeks) — not started
Ailments/DoT, minions/totems/traps/mines/brands, triggers, mirages, defence depth (EHP, max hit),
full DPS, party, misc calculator, node/item power.
- **Exit:** full corpus ≥ 95% of builds within tolerance. Per-mechanic parity ≥ 90%. Node power
  for a whole tree < 2 s. (**Parity** = our calculated stats match PoB's.)

### M8 · Library and CLI 1.0 (≈2 weeks) — not started
- Stable public API for `pob-build` + `pob-calc` (semver), docs, examples.
- wasm package (`wasm-bindgen`): `calc(build_code) -> JSON`.
- **Exit:** published crates (if wanted), CLI binaries for 3 OSes. Full corpus ≥ 98%.

## Phase 4 — GUI

### M9 · GUI MVP — done (moved before M2)
- egui shell (chosen after a trial against GPUI Kit, ADR-005), tree view with PoB's art,
  allocation and tree links, Skills tab, Items tab (paste, list, slots, unique and base browsers),
  build files and share codes, web build, import from pobb.in and poe.ninja links.
- **Exit (original):** a user can import a build code, edit tree/gems/items, and see correct
  numbers, natively and on web.
- **Outcome:** everything except the numbers, which need M6. Runs natively and in the browser.
  pobb.in links import. poe.ninja link parsing and downloads are written, but no public poe.ninja
  build link was found to test end to end, so that task stays open.

### M9b · PoB-style UI — done (added 2026-11-22)
- Rebuild the GUI to look and lay out like PoB, using PoB's own layout code as the spec: widget
  style, top bar and sidebar (`Build.lua`), and each tab (`TreeTab.lua`, `SkillsTab.lua`,
  `ItemsTab.lua`, `ImportTab.lua`, `NotesTab.lua`, `ConfigTab.lua`).
- **Exit:** layout follows PoB's code, and every existing feature is still reachable.
- **Outcome:** done. PoB's GUI only runs on Windows, so each tab was checked against PoB's code and
  screenshots rather than side by side.

### M10 · GUI depth (≈8–12 weeks) — not started
- Hover deltas, node power heatmap, item database and crafting, cluster/timeless jewel UI,
  account import, party tab, undo/redo, multiple tree/item/skill sets, compare tab.
- **Exit:** feature checklist vs PoB ≥ 90% (excluding trade).

## Phase 5 — Sustain

### M11 · Sync with PoB and release (ongoing) — not started
- One-command data refresh, logic-diff mapper, `SYNC.md`, release pipeline, signed auto-updates.
- Before going public: pin GitHub Actions by SHA, Dependabot, private vulnerability reporting,
  exact toolchain pin.
- Optional: direct GGPK export (ADR-004), trade integration, PoE 2 (ADR-001).

## Rough total

≈ **12–18 person-months** to a GUI with high parity. A headless engine + CLI with ≥ 95% parity (the
end of M7) is ≈ 8–11 person-months, and is useful on its own (build analysis, bulk evaluation, web
backends, bots).

## Next steps

1. M4: break it into detailed tasks in [TASKS.md](../TASKS.md), then start.
2. When the owner re-enables CI: check a green run to close out M0.
3. When a public poe.ninja build link turns up: test it end to end to close out M9.
