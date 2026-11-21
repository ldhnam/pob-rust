# pob-rust — Planning Docs

A from-scratch Rust implementation of **Path of Building** (PoB), the offline build planner for
*Path of Exile*. The reference implementation is
[PathOfBuildingCommunity/PathOfBuilding](https://github.com/PathOfBuildingCommunity/PathOfBuilding)
(Lua on a C++ "SimpleGraphic" host, MIT licensed). At the time of writing, upstream is at
**v2.68.1** and its newest passive tree is **3.30**.

> Status: **planning**. No code exists yet. These docs are the contract for the first implementation
> phases. Change them through PRs as decisions evolve.

> **Day-to-day work is tracked in [../TASKS.md](../TASKS.md)**: do the first unchecked task, check it off when its "Done when" passes, then move on.

## Reading order

| # | Doc | What it answers |
|---|-----|-----------------|
| 1 | [01-upstream-analysis.md](01-upstream-analysis.md) | What PoB is made of, where the complexity lives, and what we must reproduce |
| 2 | [02-architecture.md](02-architecture.md) | Cargo workspace layout, crate responsibilities, core data flow |
| 3 | [03-data-pipeline.md](03-data-pipeline.md) | How game data (gems, items, mods, tree) gets into Rust and stays in sync with upstream |
| 4 | [04-calc-engine.md](04-calc-engine.md) | Mod system, ModParser, and the calculation pipeline (the heart of the project) |
| 5 | [05-build-io.md](05-build-io.md) | Build XML, build share codes, tree URLs, item text, account import |
| 6 | [06-ui.md](06-ui.md) | Desktop/web GUI plan |
| 7 | [07-testing-and-parity.md](07-testing-and-parity.md) | How we prove our numbers match upstream PoB |
| 8 | [08-roadmap.md](08-roadmap.md) | Milestones, exit criteria, rough sizing |
| 9 | [09-decisions-and-risks.md](09-decisions-and-risks.md) | Decision log (ADRs), open questions, risk register |
| 10 | [10-security.md](10-security.md) | Threats, mitigations, and security rules per component |
| — | [upstream-quirks.md](upstream-quirks.md) | Upstream bugs and oddities we reproduce on purpose |

## The plan in one page

1. **Target PoE 1 first** (upstream `PathOfBuilding`, 3.x trees). PoE 2 has its own upstream fork with
   different rules. We keep the door open for it but do not design for it yet.
2. **Port for parity first, refactor later.** The calc engine is about 1 MB of dense Lua that has
   been tuned against the game for years. We translate it module by module, keep the upstream
   structure and names, and annotate each Rust function with its upstream source. We redesign only
   after the numbers match.
3. **Upstream PoB is our test oracle.** We run upstream headless (`HeadlessWrapper.lua` + LuaJIT) on
   a corpus of builds and diff every output stat against our engine. CI checks this on every change.
4. **Data comes from upstream's Lua data files**, converted by a Rust tool that embeds Lua (`mlua`)
   into versioned, typed, git-diffable data. Parsing GGPK directly is a later, optional step.
5. **ModParser is checked against upstream's `ModCache.lua`**: about 4 MB of mod line → parsed mods
   pairs. Every line must parse to the same result.
6. **The core is a pure library** (no IO, no GUI, compiles to wasm). The CLI, GUI, and network import
   are separate crates on top.
7. **GUI uses `egui`/`eframe`** (native + web) and comes *after* the headless engine reaches parity.

## Upstream reference

The repo contains **only Rust code and exported data**. The upstream commit is pinned in `upstream.toml`.
`cargo xtask fetch-upstream` keeps a full-history clone at `upstream/PathOfBuilding/` (gitignored) for dev tools
(`pob-export`, `parity`) and for searching upstream code while porting.
The app itself never touches it. Every port
references `upstream: <file>:<function>` so future upstream diffs map directly to Rust code.
