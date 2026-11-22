# 01 — What Path of Building is made of

Path of Building (PoB) is the offline build planner for *Path of Exile*, written in Lua. This doc
describes the original Lua code we are rewriting, measured at the pinned release (v2.68.1). File
paths are relative to PoB's `src/` folder.

## 1. Runtime shape

```
SimpleGraphic (C++ host: window, GL rendering, input, curl, zlib, file IO)
   └── Launch.lua → Modules/Main.lua (mode switcher: LIST / BUILD)
         └── Modules/Build.lua (one open build)
               ├── Tabs: TreeTab, SkillsTab, ItemsTab, CalcsTab, ConfigTab, ImportTab, NotesTab, PartyTab, CompareTab
               ├── PassiveSpec / PassiveTree      (tree data + allocation)
               ├── Item                           (item text model)
               └── Modules/Calcs.lua              (calc entry points)
                     ├── CalcSetup     → builds env + ModDBs from tree/items/gems/config
                     ├── CalcPerform   → orchestrates passes, buffs/auras/curses, conditions
                     ├── CalcActiveSkill → per-skill mod lists, skill flags, support application
                     ├── CalcOffence   → hit/DoT/ailment/crit/speed/DPS
                     ├── CalcDefence   → resists, block, ES/life/mana, EHP, recovery
                     ├── CalcTriggers  → trigger rate math
                     └── CalcMirages   → mirage/clone skills
```

`HeadlessWrapper.lua` replaces the C++ host with stubs, so the whole app runs under plain LuaJIT.
After `loadBuildFromXML(xml)`, `build.calcsTab.mainOutput` holds all computed stats. Our oracle
(the original PoB, run by our tools to get the right answers) works this way. It uses its own copy
of the wrapper's boot steps (`tools/pob-lua-host/src/driver.rs`) so it can plug in real Rust
functions for compression and file search. See [07](07-testing-and-parity.md).

## 2. Size of the logic (excluding data)

| Area | Files | Size | Notes |
|------|-------|------|-------|
| **ModParser** | `Modules/ModParser.lua` | 687 KB / 7,176 lines | Turns mod text into mods. Its largest table, `specialModList`, has 3,181 entries; 2,012 table entries are Lua functions |
| **CalcOffence** | `Modules/CalcOffence.lua` | 360 KB | Largest calc file |
| **CalcDefence** | `Modules/CalcDefence.lua` | 210 KB | Includes EHP simulation |
| **CalcPerform** | `Modules/CalcPerform.lua` | 204 KB / 4,027 lines | `calcs.perform(env)` entry |
| CalcSections | `Modules/CalcSections.lua` | 193 KB | Calcs tab layout (mostly declarative) |
| ConfigOptions | `Modules/ConfigOptions.lua` | 253 KB | Config tab options + `apply` closures |
| CalcSetup | `Modules/CalcSetup.lua` | 95 KB | `initEnv`, item/tree/gem merge |
| CalcTriggers | `Modules/CalcTriggers.lua` | 90 KB | |
| CalcActiveSkill | `Modules/CalcActiveSkill.lua` | 40 KB | |
| Calcs | `Modules/Calcs.lua` | 38 KB | `buildOutput`, `calcFullDPS`, `getMiscCalculator` |
| CalcMirages | `Modules/CalcMirages.lua` | 20 KB | |
| Mod store | `Classes/ModStore.lua`, `ModDB.lua`, `ModList.lua` | 49 KB | Query engine + tag evaluation |
| Data glue | `Modules/Data.lua`, `ItemTools.lua`, `StatDescriber.lua`, `Common.lua` | ~110 KB | Data loading, helpers |
| Item model | `Classes/Item.lua` | 107 KB | Item text parse/serialize, mod ranges, influences |
| Tree model | `Classes/PassiveTree.lua`, `PassiveSpec.lua` | 131 KB | Graph, pathing, jewels, masteries, URL codec |
| UI tabs | `ItemsTab`, `TreeTab`, `CompareTab`, `SkillsTab`, `ImportTab`, … | ~0.8 MB | Mostly UI, some logic (power reports, comparisons) |
| Trade | `TradeQuery*.lua`, `TradeHelpers.lua` | ~180 KB | Trade site integration (later) |

In total, `Modules/` (2.6 MB) and `Classes/` (1.9 MB) hold 110 files and about 91,000 lines of
Lua. About half of that is calc and mod logic that must be ported exactly.

## 3. Data (in `Data/` and `TreeData/`)

| Data | Source files | Size |
|------|--------------|------|
| Skill gems | `Data/Skills/act_{str,dex,int}.lua`, `sup_*.lua`, `other.lua`, `minion.lua`, `spectre.lua`, `glove.lua` | ~6.6 MB |
| Gem index | `Data/Gems.lua` | 413 KB |
| Item bases | `Data/Bases/*.lua` (23 files) | ~0.9 MB |
| Uniques | `Data/Uniques/*.lua` (items as text) | |
| Affixes | `Data/Mod*.lua` (Explicit, ItemExclusive, Jewel*, Flask, Eldritch, Veiled, Synthesis, …) | ~11 MB |
| ModCache | `Data/ModCache.lua`: ModParser's result for 23,277 mod lines | 4 MB. **Our ModParser test oracle** |
| Minions/spectres | `Data/Minions.lua`, `Spectres.lua` | ~290 KB |
| Stat descriptions | `Data/StatDescriptions/` | Used to render mod text from stat ids |
| Skill stat map | `Data/SkillStatMap.lua` | Maps gem stat ids to mods |
| Misc tables | `Data/Misc.lua`, `Global.lua` (ModFlag, KeywordFlag, SkillType enums), `Costs.lua`, `Pantheons.lua`, `ClusterJewels.lua`, `TimelessJewelData/` | |
| Passive tree | `TreeData/<ver>/tree.lua` (~2 MB each) + `sprites.lua` + images | 43 versions, incl. ruthless/alternate |
| Trade stats | `Data/TradeSiteStats.lua`, `QueryMods.lua` | ~4 MB, only for trade features |

PoB builds this data from the game's files (the GGPK) with the scripts in `src/Export`. We
**read PoB's exported Lua files** instead of reading the game files ourselves (see
[03](03-data-pipeline.md)).

## 4. Core concepts we must reproduce exactly

A *mod* is one effect, like "+10 to Strength". These are the pieces around it. Where a concept is
already built in Rust, the crate is named.

- **Mod** (built: `pob-mods`): `{ name, type, value, flags, keywordFlags, source, [tags...] }`.
  `type` is one of `BASE | INC | MORE | FLAG | OVERRIDE | LIST | MAX | MIN | CHANCE | DUMMY`, plus
  a lower-case `"Flag"` used in one place (quirk Q9). `value` is a number, a bool, or a table
  (`LIST` mods carry structured data).
- **ModFlag / KeywordFlag** (built: generated into `pob-types`): bitmasks from `Data/Global.lua`,
  matched against the query config. Keyword flags have AND/OR rules (`KeywordFlagAnd`,
  `ModFlagOr` tags).
- **Tags** (built: `pob-mods`, evaluated like `ModStore:EvalMod`): 26 types. The common ones are
  `Multiplier`, `MultiplierThreshold`, `PerStat`, `PercentStat`, `StatThreshold`, `DistanceRamp`,
  `MeleeProximity`, `Limit`, `Condition`, `ActorCondition`, `ItemCondition`, `SocketedIn`,
  `SkillName`, `SkillId`, `SkillPart`, `SkillType`, `SlotName`, `BaseFlag`, `ModFlagOr`,
  `KeywordFlagAnd` and `MonsterTag`. Tags can also carry `globalLimit`/`globalLimitKey`.
- **ModStore queries** (built: `pob-mods`): `Sum(type)`, `More`, `Flag`, `Override`, `List`,
  `Tabulate`, `Max`, `Min`, `HasMod`, `GetCondition`, `GetMultiplier`, `GetStat`. The standard
  formula is `base * (1 + inc/100) * more`.
- **ModDB vs ModList** (built: `pob-mods`): a ModDB groups mods by name and has a `parent`
  chain (skill → actor), `conditions` and `multipliers`. A ModList is a flat list.
- **Actors** (planned, M6): `player`, `minion`, `enemy`. Each has a ModDB, an `output` table
  (stats by name), a `breakdown` table (for the Calcs tab), and links to the others
  (`actor.enemy`).
- **`output`** (planned, M6): a dynamic `string → number|bool|table` map with **thousands of
  keys**. The Calcs tab (`CalcSections.lua`) and sidebar (`BuildDisplayStats.lua`) read it by
  name.
- **Multiple calc passes** (planned, M6–M7): CalcPerform runs defence and offence more than once
  (e.g. for "while on full life", reservation, and buff-dependent conditions), and `calcFullDPS`
  re-runs per skill. `getMiscCalculator` re-runs the whole pipeline with a temporary change. This
  powers the "hover a node or item to see the stat change" tooltips and the node power heatmap.

## 5. Lua habits that make a port harder

| Habit | Why it matters | What we do |
|-------|----------------|------------|
| Lua patterns (`%d`, `%a`, `-`, `%b`, `%f`) in ModParser and item parsing | Lua patterns are **not** regexes | Built: `pob-lua-pattern`, a port of LuaJIT's matcher, tested against real LuaJIT |
| `pairs()` iteration order | Order is not defined, and sometimes changes results | Use a fixed order and record each case as a quirk (Q7, Q15). The ModParser counts exact pattern ties; the ModCache has none |
| Dynamic tables everywhere (`output`, `env`, `cfg`) | Hard to type | Interned string keys (built in `pob-types`) and typed structs where the shape is stable (see [04](04-calc-engine.md)) |
| Functions stored in data (`specialModList`, `ConfigOptions.apply`, jewel functions) | Can't be saved as plain data | Built for ModParser: a transpiler turns them into Rust. Planned: `ConfigOptions` |
| `nil` vs `0` vs `false` | Silent behaviour differences | `Option<f64>` where PoB tells `nil` apart, plus tests |
| 1-based indexing, `#t` on tables with holes | Off-by-one bugs | Reproduce on purpose where results depend on it (quirk Q10) |
| `m_floor`/`round`/`m_ceil` at specific points | Displayed numbers differ | Port the math helpers exactly (`pob_mods::precision::round` is built); parity tolerances |

## 6. Features for later

Trade query generator, PoE account import (OAuth, `PoEAPI.lua`), pastebin sharing, build list and
folders, party tab (shared auras), compare tab, timeless jewel search, cluster jewel graph
generation, update checker, crafting (Essence, BeastCraft, Crucible data).
