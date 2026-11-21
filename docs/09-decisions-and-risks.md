# 09 — Decisions and Risks

## Decision log (ADRs)

Status values: **Proposed** (default until the owner confirms), **Accepted**, **Superseded**.

### ADR-001 · Target game: PoE 1 first — *Proposed*
PoE 1 PoB (`PathOfBuildingCommunity/PathOfBuilding`) is mature and has a huge build corpus, which makes it
the best oracle. PoE 2 has its own fork (`PathOfBuilding-PoE2`) with different mechanics (spirit, weapon
sets, new gem system). **Implication:** keep game-specific rules inside `pob-calc`/`pob-data`. Do not add a
generic "game abstraction" layer now. Revisit after M8: a PoE 2 engine would likely share `pob-mods`,
`pob-lua-pattern`, `pob-export`, the GUI shell, and the parity tooling, but fork the calc crate.

### ADR-002 · Port strategy: faithful translation, then refactor — *Proposed*
Alternatives:
- (a) Clean-room redesign from game mechanics: unverifiable, years of tuning lost.
- (b) **Rust host + embedded Lua running upstream code** (replace SimpleGraphic only): fastest route to
  a working app, but the result is not "PoB in Rust" and gains none of the performance or typing benefits.
- (c) **Module-by-module translation preserving structure** ✅. Verifiable against the oracle, and upstream
  diffs map to code.
Refactors (typed output structs, removing passes) happen only behind green parity.

### ADR-003 · Oracle-driven correctness — *Proposed*
Upstream headless under LuaJIT is the source of truth, pinned by commit in `upstream.toml`. See [07](07-testing-and-parity.md).

### ADR-004 · Data from upstream Lua via embedded Lua, not GGPK — *Proposed*
Cheaper, includes PoB's manual curation, and is versioned by the upstream commit. Cost: we lag upstream by
however long it takes them to export after a patch (usually hours to days). Direct GGPK export is an
optional later milestone.

### ADR-005 · GUI toolkit: egui/eframe, GPUI Kit as alternative — *Proposed*
See [06](06-ui.md) §1. egui is the default: mature, proven on web, and its immediate mode suits the
passive tree canvas and upstream's UI loop. **GPUI Kit** (`gpui-kit`, on Zed's GPUI) is the alternative if
desktop polish becomes the priority (data tables, docking, native feel), at the cost of pre-1.0 API churn
and newer wasm support. **Final choice after a 1–2 week trial at M9** (task T9.0 in [TASKS.md](../TASKS.md)):
build the passive tree with zoom/pan, an item tooltip with PoB color codes, and the Calcs stat table in both.
The engine is UI-agnostic, so the cost of switching stays bounded.

### ADR-006 · Exact Lua pattern engine instead of regex translation — *Proposed*
About 4k ModParser patterns plus item parsing rely on Lua pattern semantics (`-` lazy quantifier, `%f`, `%b`,
character classes). An exact port of `lstrlib` removes a whole class of subtle mismatches. Performance
is recovered with a literal prefilter (`aho-corasick`) and the parse cache.

### ADR-007 · Interned string stat keys for `output` — *Proposed*
Thousands of keys, many composed at runtime. Typed structs would make the port diverge from upstream
and slow it down. Interned keys + dense `Vec<f64>` give near-struct performance while keeping
`output["X"]`-style code.

### ADR-009 · No upstream Lua in the repo — *Accepted*
The project is pure Rust. No vendored or submoduled upstream source. Upstream is pinned by commit hash in
`upstream.toml`. `cargo xtask fetch-upstream` keeps a full-history clone at `upstream/PathOfBuilding/` (gitignored,
never committed) for searching upstream while porting, and for `tools/pob-export` and
`tools/parity`. Its outputs (exported JSON in `data/`, `ModCache` fixture, cached oracle results) are what get
committed. The parity tool embeds LuaJIT through `mlua` (vendored feature), so no Lua toolchain is
installed and no `.lua` files are kept in the repo.

### ADR-008 · License — *Open*
Upstream is MIT, so a derived translation must keep the notice. Proposed: MIT for this project, with
upstream copyright retained in `THIRD_PARTY.md`. Game assets/data follow GGG fan content norms.

## Open questions for the owner

1. **PoE 1 vs PoE 2** (ADR-001): confirm PoE 1 first?
2. **Primary deliverable**: desktop app for players, or engine/CLI/wasm for tooling and web services?
   This decides whether M9–M10 or M8 + an API come first.
3. **Upstream compatibility scope**: must saved builds stay loadable by upstream PoB (cross round-trip
   gate), or is one-way import enough?
4. **Historical trees**: support all 40+ tree versions (upstream does, for old builds) or only the current one plus
   the previous one? This affects data size and migration work.
5. **Open source and naming**: public repo? "Path of Building" is the community project's name, so
   consider a distinct name and contact the upstream maintainers before release.
6. **Team size and timeline**: solo vs team changes how much we parallelize M3/M4 and M6/M7.

## Risk register

| # | Risk | Likelihood | Impact | Mitigation |
|---|------|-----------|--------|------------|
| R1 | Calc port is far larger than estimated (long tail of mechanics) | High | High | Vertical slices, parity dashboards per mechanic, ship headless engine early with documented coverage |
| R2 | Upstream moves fast (a league every ~4 months, frequent calc fixes), so we never catch up | High | High | Pin and sync per league. Upstream-diff mapper via `upstream:` annotations. Port diffs instead of re-porting |
| R3 | Borrow checker vs Lua's shared mutable `env`/`output` makes translation awkward and slow | Medium | Medium | Env owns actors. Split borrows. Query macros. Accept some `clone()` in early slices and optimize later |
| R4 | Floating point / rounding / iteration-order mismatches cause endless near-miss diffs | Medium | Medium | Exact `Common.lua` math port, preserved op order, tolerance policy, known-diff registry |
| R5 | ModParser function entries (~1,280) take very long to hand-port | Medium | High | Lua-AST transpiler for common shapes. ModCache tells us exactly what's left. Batch by prefix |
| R6 | Oracle environment (LuaJIT + native modules) is fragile across OSes | Medium | Medium | Containerize the oracle (Docker image mirroring upstream CI). Cache outputs |
| R7 | Lack of a broad public build corpus, or ToS concerns | Low | Medium | Hand-made mechanic builds + generated builds. Use only publicly shared codes, anonymized |
| R8 | GUI scope creep delays the usable product | Medium | Medium | GUI only after M6 gate. MVP tab list fixed in M9 |
| R9 | Legal / IP: GGG assets, naming confusion with the community PoB | Low | High | Attribution, fan-content norms, distinct name, talk to upstream maintainers |
| R10 | Performance targets missed because of the dynamic output map | Low | Low | Profile first. Promote hot keys to fields. Parallelize power calcs |
