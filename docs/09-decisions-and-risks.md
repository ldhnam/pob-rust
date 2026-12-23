# 09 — Decisions and Risks

Path of Building (PoB) is the community build planner for Path of Exile, written in Lua. This doc
records the main design decisions for the Rust port, open questions, and risks.

## Decision log (ADRs)

An ADR ("architecture decision record") is a short note on one decision and why it was made.
Status values: **Proposed** (until the owner confirms), **Accepted**, **Superseded**, **Open**.

### ADR-001 · Target game: PoE 1 first — *Proposed*
PoE 1 PoB (`PathOfBuildingCommunity/PathOfBuilding`) is mature and has a huge build corpus, which
makes it the best oracle (source of right answers). PoE 2 has its own fork (`PathOfBuilding-PoE2`)
with different mechanics. **Implication:** keep game-specific rules inside `pob-calc`/`pob-data`.
No generic "game abstraction" layer now. Revisit after M8: a PoE 2 engine would likely share
`pob-mods`, `pob-lua-pattern`, `pob-export`, the GUI shell and the parity tools, but fork the calc
crate. In practice everything built so far is PoE 1 (`data/poe1/`).

### ADR-002 · Port strategy: faithful translation, then refactor — *Proposed*
Alternatives:
- (a) Clean-room redesign from game mechanics: can't be verified, and years of tuning are lost.
- (b) Rust host running PoB's Lua inside (replacing only its graphics layer): fastest route to an
  app, but not "PoB in Rust", and none of the speed or type-safety gains.
- (c) **Module-by-module translation that keeps PoB's structure** ✅. Can be checked against the
  oracle, and changes in PoB map to our code.

Refactors (typed output structs, fewer passes) happen only while parity stays green. As built so
far: names stay exactly as in PoB (for example `ModFlags::Attack`), and ModParser's function
entries were translated by a transpiler (ADR-012), which is the same strategy, automated.

### ADR-003 · Oracle-driven correctness — *Proposed*
PoB itself, run without a window under LuaJIT and pinned by commit in `upstream.toml`, is the
source of truth. See [07](07-testing-and-parity.md). As built: tests compare against fixtures
(recorded PoB answers committed under `crates/*/tests/fixtures/`), so `cargo test` needs neither
Lua nor the PoB checkout.

### ADR-004 · Data from PoB's Lua via embedded Lua, not GGPK — *Proposed*
Reading PoB's data files is cheaper than reading the game's GGPK archive, includes PoB's manual
fixes, and is versioned by the PoB commit. Cost: we lag behind by however long PoB takes to update
after a patch (usually hours to days). Direct GGPK export is an optional later milestone.
As built: `pob-export` boots all of PoB in an embedded LuaJIT and reads its tables at runtime.

### ADR-005 · GUI toolkit: egui/eframe — *Accepted* (2026-11-22, after a trial)
The same prototype was built in both toolkits (tab bar, 3.30 passive tree with zoom/pan and
colour-coded tooltips, sortable gem table; code in `prototypes/`), measured in release on an Apple
Silicon Mac (120 Hz display):

| Measure | egui 0.37 | GPUI Kit 0.10 |
|---------|-----------|---------------|
| Full tree, 1× (3,022 nodes, 2,971 connections) | ~118 fps (display cap) | ~120 fps (display cap) |
| Tree drawn 10× per frame | ~117 fps | under 1 fps; a single huge path took 31 s/frame, chunked paths still didn't finish a 20 s run |
| Tree drawn 30× per frame | ~78 fps | not measurable |
| Prototype size | 288 lines | 420 lines |

**Decision: egui.** The passive tree (thousands of lines and nodes, redrawn while panning) is the
app's hardest view. egui has lots of headroom there; GPUI's path rendering doesn't. egui's web
(wasm) support is also proven. GPUI Kit's strengths (rich tables, docking, native look) matter less
than the tree. The GPUI prototype was deleted. The egui prototype is still in
`prototypes/egui-trial`; the real app is `pob-gui`.

### ADR-006 · Exact Lua pattern engine instead of regex translation — *Accepted* (built)
Thousands of ModParser patterns, plus item parsing, rely on Lua pattern rules (`-` lazy repeat,
`%f`, `%b`, character classes). An exact port removes a whole class of subtle mismatches.
As built: `pob-lua-pattern` is ported from LuaJIT's `lib_string.c` (what PoB runs), works on bytes,
has a step budget so bad patterns can't hang, and a test runs thousands of calls through real
LuaJIT and requires identical results. Speed comes from a literal prefilter (`aho-corasick`): each
pattern's longest required literal is looked up before the pattern runs. A parse cache is not
built (not needed so far).

### ADR-007 · Interned string stat keys for `output` — *Proposed* (partly built)
There are thousands of output keys, many built from strings at runtime. Typed structs would make
the port drift from PoB and slow it down. Interned keys plus a dense `Vec<f64>` give near-struct
speed while keeping `output["X"]`-style code. As built: `pob-types` has interned `ModName`,
`StatKey` and `Var` (one global table each; strings are never freed, so only parser and calc names
are interned, never user text). The output vector comes with the calc engine (M6).

### ADR-008 · License — *Accepted (2026-12-22)*
PoB is MIT licensed, so a translation must keep its notice. This project is MIT too (`LICENSE`),
with the notices of PoB and of LuaJIT and Lua (the pattern matcher) in `THIRD_PARTY.md`. The
license doesn't cover the game's assets and data, which belong to Grinding Gear Games.

### ADR-009 · Pure Rust repo, no PoB Lua committed — *Accepted*
No vendored or submoduled PoB source, and no `.lua` files in the repo. PoB is pinned by commit in
`upstream.toml`. `cargo xtask fetch-upstream` keeps a full-history clone at
`upstream/PathOfBuilding/` (gitignored, never committed), used for searching PoB while porting and
by `tools/pob-export` and `tools/parity`. A full clone (not a shallow copy in `target/`) survives
`cargo clean` and can be searched and blamed. What gets committed is the output: JSON in `data/`,
generated Rust code, test fixtures. The tools embed LuaJIT through `mlua` (vendored), so no Lua
install is needed. Small Lua snippets the tools run live as strings in Rust (`tools/pob-lua-host`).
Generated code keeps no PoB Lua source either.

### ADR-010 · GUI first: M9 before M2 — *Accepted* (2026-11-22)
The GUI MVP moved up to right after the data export, before the mod system and calc engine. The
app shows everything that doesn't need calculations (tree, skills, items, build files) early, and
the parts of M4/M5 the GUI needed (tree allocation and links, build files, share codes) were done
early. Stats and the Calcs tab show placeholders until M6. This replaces the old plan (and risk R8
mitigation) of building the GUI only after the calc engine.

### ADR-011 · GUI looks like PoB — *Accepted* (2026-11-22)
The GUI copies PoB's layout and look (milestone M9b) so PoB users feel at home. PoB's own layout
code is the spec: positions and sizes from `Build.lua` and the `*Tab.lua` files, colours from the
`*Control.lua` files. Font: DejaVu Sans, a free superset of PoB's Bitstream Vera Sans. PoB's GUI
only runs on Windows, so checks are against its code plus screenshots.

Confirmed on 2026-12-23: a modern style with new layouts ([12](12-ui-revamp.md)) was tried and
dropped, because the original look is nicer. Our font is wider than PoB's, so texts that don't fit
are drawn a little smaller (`widgets::fitting_size`).

### ADR-012 · Transpile ModParser's Lua functions to Rust — *Accepted*
ModParser has about 2,000 entries that are Lua functions. The plan was to transpile simple ones and
hand-port the rest. Instead `pob-export codegen` gained a small Lua 5.1 parser and a Rust emitter.
It reads each entry's source and captured values from the running PoB, and writes Rust into
`crates/pob-modparser/src/generated/`. It grew to cover every entry (2,012 of 2,012), so nothing
was hand-ported. Benefit: syncing a new PoB version is a re-run, not a re-port. Cost: the generated
code runs on a small Lua-like runtime (`pob_modparser::lua_rt`), not idiomatic Rust.

### ADR-013 · Check against recorded PoB answers, not hand-written expectations — *Accepted*
Where tests need expected values (mod store queries, `EvalMod`, jewel functions, tree positions and
paths), `pob-export` runs PoB's own code on many cases and records the results as a fixture. This
catches mistakes a human translation of the expected values would share with the code.

### ADR-014 · Copy PoB's quirks, and log them — *Accepted*
When PoB does something odd (a misplaced argument, an order-dependent result), we copy the
behaviour, so results match, and log it in [upstream-quirks.md](upstream-quirks.md) with how we
handle it.

### ADR-015 · MessagePack for the game data cache — *Accepted*
The plan said postcard. The raw data types need a self-describing format, so the cache uses
MessagePack (`rmp-serde`). The GUI's cache file name includes a hash of the data manifest, so a
new export rebuilds it.

### ADR-016 · Conventional Commits — *Accepted*
Commit subjects follow `type(scope): summary`, at most 72 characters (rules in the root
[README](../README.md)). A CI job checks this on pull requests.

## Open questions for the owner

1. **PoE 1 vs PoE 2** (ADR-001): confirm PoE 1 first? (Everything so far is PoE 1.)
2. **Primary deliverable**: desktop app for players, or engine/CLI/wasm for tools and web services?
   The GUI-first decision (ADR-010) leans towards the app, but M8 versus M10 order is still open.
3. **PoB compatibility scope**: must saved builds stay loadable by PoB (cross round-trip gate), or
   is one-way import enough? So far we keep everything we don't understand, so PoB can reopen our
   saves.
4. **Historical trees**: all 40+ tree versions (PoB keeps them for old builds) or only recent ones?
   Today three are exported (3.28, 3.29, 3.30).
5. **Open source and naming**: public repo? "Path of Building" is the community project's name, so
   consider a distinct name and contact PoB's maintainers before release.
6. **Team size and timeline**: solo or team changes how much M4/M5 and M6/M7 run in parallel.

## Risk register

| # | Risk | Likelihood | Impact | Mitigation |
|---|------|-----------|--------|------------|
| R1 | Calc port is far larger than estimated (long tail of mechanics) | High | High | Vertical slices, parity per mechanic, ship the headless engine early with documented coverage |
| R2 | PoB moves fast (a league every ~4 months, frequent calc fixes), so we never catch up | High | High | Pin and sync per league. Generated code (data, ModParser) is re-run, not re-ported. Planned: a diff mapper from PoB changes to our code |
| R3 | Borrow checker versus Lua's shared mutable `env`/`output` makes translation awkward | Medium | Medium | Env owns actors. Split borrows. Query macros. Accept some `clone()` early. The mod store already uses a read-only child-to-parent chain |
| R4 | Floating point, rounding or iteration order cause endless near-miss diffs | Medium | Medium | Exact `Common.lua` math, same operation order, tolerance policy, quirks log. Already met once: serde_json's default float parsing was 1 ulp off, fixed with `float_roundtrip` |
| R5 | ModParser function entries take very long to hand-port | — | — | **Resolved:** the transpiler generates all 2,012 (ADR-012) |
| R6 | Oracle setup (LuaJIT + native modules) is fragile across OSes | Medium | Medium | Embedded vendored LuaJIT, cached outputs, committed fixtures. Planned: run the oracle in a container in CI |
| R7 | No broad public build corpus, or site terms forbid one | Low | Medium | Hand-made mechanic builds + generated builds. Only publicly shared codes, anonymized |
| R8 | GUI scope creep delays the usable product | Medium | Medium | MVP tab list fixed in M9. Features that need the calc engine are shown disabled, not built |
| R9 | Legal / IP: GGG assets, naming confusion with the community PoB | Low | High | Attribution, fan content rules, distinct name, talk to PoB's maintainers |
| R10 | Speed targets missed because of the dynamic output map | Low | Low | Profile first. Promote hot keys to fields. Run power calcs in parallel |
