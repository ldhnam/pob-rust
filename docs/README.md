# pob-rust docs

pob-rust is a Rust rewrite of **Path of Building** (PoB), the offline build planner for
*Path of Exile*. The original PoB is written in Lua, runs on a small C++ host called
"SimpleGraphic", and is MIT licensed:
[PathOfBuildingCommunity/PathOfBuilding](https://github.com/PathOfBuildingCommunity/PathOfBuilding).
We follow one PoB release, **v2.69.0**, pinned in `upstream.toml` (`scripts/update-pob.sh` moves
the pin). Its newest passive tree is 3.30.

## Status

Day-to-day progress is tracked in [../TASKS.md](../TASKS.md). Milestones M0–M5, M9 and M9b are
done. M6 (the calc engine) is in progress.

**Built:**

- **Oracle.** `tools/parity` runs the original Lua PoB headless, saves the stats it computes
  for each test build, and compares them with pob-calc's (`parity compare`).
- **Game data.** `tools/pob-export` exports PoB's data to JSON in `data/poe1/`. The `pob-data`
  crate loads it.
- **Mod system** (`pob-mods`). Mods, their tags, mod storage and queries. Results match PoB on
  every recorded test case.
- **ModParser** (`pob-modparser`). Turns mod text into mods. It matches PoB on all 23,277 lines
  of PoB's ModCache and parses about 133,000 lines per second.
- **GUI** (`pob-gui`, desktop and browser). Shows and edits the passive tree, skills, items and
  build files, laid out like PoB. Imports builds from pobb.in links.

- **Build files** (`pob-build`, `pob-cli`). Loads and saves PoB's build XML and share codes like
  PoB, with every config option.
- **Calc engine, first part** (`pob-calc`). Setup, skills, attributes, life, mana, defences and
  the damage estimates (effective health, maximum hit) match PoB for builds with passives,
  items, jewels, flasks, gems in socket groups, granted skills, auras, buffs, curses, links,
  minions (spectres, the Animated Guardian and allies' life pools included), triggered
  skills (by skills, supports and items) and mirages (no timeless jewels), and so does
  offence, up to the combined DPS and the full DPS of several skills, checked for every active
  skill, support and summoned minion. For such builds
  the whole output table matches PoB. The formulas are in
  [11-calc-formulas.md](11-calc-formulas.md).

**Not built yet:** timeless jewels, the stat comparisons for gems and config options, and the
party tab's screen (its saved members are calculated). The misc calculator, node power, the gem
sort and the item and passive comparisons are built.

Each doc says which parts are built and which are still planned.

## Words used in these docs

| Word | Meaning |
|------|---------|
| mod | One effect, like "+10 to Strength". In code it is a record: name, type, value, flags, tags |
| ModParser | PoB's Lua code (`Modules/ModParser.lua`) that turns mod text into mods |
| ModCache | A file that ships with PoB (`Data/ModCache.lua`). It holds ModParser's result for about 23,000 mod lines |
| oracle | The original PoB, run by our tools to produce the right answers |
| fixture | A file of recorded inputs and expected outputs that tests read |
| conformance | How many fixture cases give exactly PoB's result |

## Reading order

| # | Doc | What it answers |
|---|-----|-----------------|
| 1 | [01-upstream-analysis.md](01-upstream-analysis.md) | What PoB is made of, where the complexity lives, what we must reproduce |
| 2 | [02-architecture.md](02-architecture.md) | Cargo workspace layout, what each crate does, how data flows |
| 3 | [03-data-pipeline.md](03-data-pipeline.md) | How game data gets from PoB into Rust |
| 4 | [04-calc-engine.md](04-calc-engine.md) | Mod system, ModParser, and the calculation pipeline |
| 5 | [05-build-io.md](05-build-io.md) | Build XML, build share codes, tree URLs, item text, account import |
| 6 | [06-ui.md](06-ui.md) | Desktop and web GUI |
| 7 | [07-testing-and-parity.md](07-testing-and-parity.md) | How we prove our numbers match PoB |
| 8 | [08-roadmap.md](08-roadmap.md) | Milestones and exit criteria |
| 9 | [09-decisions-and-risks.md](09-decisions-and-risks.md) | Decision log (ADRs), open questions, risks |
| 10 | [10-security.md](10-security.md) | Threats, mitigations, and security rules per component |
| 11 | [11-calc-formulas.md](11-calc-formulas.md) | The calc formulas, each with its PoB and Rust function |
| 12 | [12-ui-revamp.md](12-ui-revamp.md) | The agreed UI revamp: pain points, design system, mockups per screen |
| — | [upstream-quirks.md](upstream-quirks.md) | Oddities in PoB that we reproduce on purpose |

## The plan in one page

1. **Path of Exile 1 first.** PoE 2 has its own PoB fork with different rules. We don't design
   for it yet.
2. **Copy PoB's behaviour exactly first, clean up later.** The calc code is over 1 MB of dense
   Lua, tuned against the game for years. *Planned (M6–M7):* translate it module by module, keep
   PoB's structure and names, and note the Lua source on each Rust function. *Built:* the
   ModParser was not translated by hand. A tool converts its Lua functions into Rust
   automatically (see [04](04-calc-engine.md)).
3. **PoB is the test oracle.** *Built:* `tools/parity` runs PoB headless on a set of builds and
   caches the results, and `parity compare` compares every output with our engine's. A CI
   workflow is written but paused.
4. **Data comes from PoB's Lua data files.** *Built:* `pob-export` starts PoB inside an embedded
   LuaJIT (the `mlua` crate), reads the loaded tables, and writes typed, git-diffable JSON.
   Reading the game files (GGPK) directly is a possible later step.
5. **ModParser is checked against PoB's ModCache.** *Built:* every one of its 23,277 lines parses
   to exactly PoB's result, and a test enforces this.
6. **The core is a pure library.** Engine crates do no file, network or GUI work and compile to
   wasm. The CLI, GUI and network import are separate crates on top.
7. **GUI uses `egui`/`eframe`** (desktop and web). *Changed:* the GUI was built before the
   calculation engine (decided 2026-11-22). The stats sidebar now shows the engine's numbers;
   the Calcs and Configuration tabs follow.

## The Lua reference copy

The repo contains **only Rust code and exported data**. No PoB Lua code is committed.
`cargo xtask fetch-upstream` keeps a full-history clone of PoB at `upstream/PathOfBuilding/`
(gitignored), checked out at the pinned commit. Only the dev tools (`pob-export`, `parity`) use
it. It is also the place to search PoB's code while porting. The app never touches it. Ported
code names its Lua source (e.g. `CalcOffence.lua calcs.offence`), so future PoB changes can be
traced to the Rust code that needs updating.
