# 01 — Upstream Analysis

What we are rewriting, measured from upstream `dev` (v2.68.1, Nov 2026).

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

`HeadlessWrapper.lua` stubs out the host so the whole app runs under plain LuaJIT:
`loadBuildFromXML(xml)` then `build.calcsTab.mainOutput` gives all computed stats. This is what our
parity oracle uses (see [07](07-testing-and-parity.md)).

## 2. Size of the logic (excluding data)

| Area | Files | Size | Notes |
|------|-------|------|-------|
| **ModParser** | `Modules/ModParser.lua` | 687 KB / 7,177 lines | ~4,300 pattern entries, ~1,280 of them Lua functions |
| **CalcOffence** | `Modules/CalcOffence.lua` | 360 KB | Largest calc file |
| **CalcDefence** | `Modules/CalcDefence.lua` | 210 KB | Includes EHP simulation |
| **CalcPerform** | `Modules/CalcPerform.lua` | 205 KB / 4,048 lines | `calcs.perform(env)` entry |
| CalcSections | `Modules/CalcSections.lua` | 193 KB | Calcs tab layout (mostly declarative) |
| ConfigOptions | `Modules/ConfigOptions.lua` | 253 KB | Config tab options + `apply` closures |
| CalcSetup | `Modules/CalcSetup.lua` | 95 KB | `initEnv`, item/tree/gem merge |
| CalcTriggers | `Modules/CalcTriggers.lua` | 91 KB | |
| CalcActiveSkill | `Modules/CalcActiveSkill.lua` | 40 KB | |
| Calcs | `Modules/Calcs.lua` | 38 KB | `buildOutput`, `calcFullDPS`, `getMiscCalculator` |
| CalcMirages | `Modules/CalcMirages.lua` | 20 KB | |
| Mod store | `Classes/ModStore.lua`, `ModDB.lua`, `ModList.lua` | 46 KB | Query engine + tag evaluation |
| Data glue | `Modules/Data.lua`, `ItemTools.lua`, `StatDescriber.lua`, `Common.lua` | 110 KB | Data loading, helpers |
| Item model | `Classes/Item.lua` | 104 KB | Item text parse/serialize, mod ranges, influences |
| Tree model | `Classes/PassiveTree.lua`, `PassiveSpec.lua` | 127 KB | Graph, pathing, jewels, masteries, URL codec |
| UI tabs | `ItemsTab`, `TreeTab`, `CompareTab`, `SkillsTab`, `ImportTab`, … | ~1 MB | Mostly UI, some logic (power reports, comparisons) |
| Trade | `TradeQuery*.lua`, `TradeHelpers.lua` | ~175 KB | Trade site integration (later) |

Rough total: **about 3 MB in Modules + about 2 MB in Classes, so roughly 110–130k lines of Lua**. About 45% of that
is calc and mod logic that must be ported exactly.

## 3. Data (in `src/Data`, `src/TreeData`)

| Data | Source files | Size |
|------|--------------|------|
| Skill gems | `Data/Skills/act_{str,dex,int}.lua`, `sup_*.lua`, `other.lua`, `minion.lua`, `spectre.lua`, `glove.lua` | ~6.7 MB |
| Gem index | `Data/Gems.lua` | 403 KB |
| Item bases | `Data/Bases/*.lua` (23 files) | ~0.8 MB |
| Uniques | `Data/Uniques/*.lua` (text-format items) | |
| Affixes | `Data/Mod*.lua` (Explicit, ItemExclusive, Jewel*, Flask, Eldritch, Veiled, Synthesis, …) | ~12 MB |
| Parsed mod cache | `Data/ModCache.lua` | 4 MB. **Our ModParser test oracle** |
| Minions/spectres | `Data/Minions.lua`, `Spectres.lua` | ~290 KB |
| Stat descriptions | `Data/StatDescriptions/` | Used to render mod text from stat IDs |
| Skill stat map | `Data/SkillStatMap.lua` | Maps gem stat IDs to mods |
| Misc tables | `Data/Misc.lua`, `Global.lua` (ModFlag, KeywordFlag, SkillType enums), `Costs.lua`, `Pantheons.lua`, `ClusterJewels.lua`, `TimelessJewelData/` | |
| Passive tree | `TreeData/<ver>/tree.lua` (~2 MB each) + `sprites.lua` + images | 40+ versions, incl. ruthless/alternate |
| Trade stats | `Data/TradeSiteStats.lua`, `QueryMods.lua` | ~4 MB, only for trade features |

Upstream builds this data from the game's GGPK via `src/Export` (Lua dat specs in `spec.lua`, plus
scripts). We **consume upstream's exported Lua output** instead of re-exporting from GGPK (see
[03](03-data-pipeline.md)).

## 4. Core concepts we must reproduce exactly

- **Mod**: `{ name, type, value, flags, keywordFlags, source, [tags...] }` where `type` ∈
  `BASE | INC | MORE | FLAG | OVERRIDE | LIST | MAX | MIN | DUMMY`, and `value` can be a number,
  a bool, or a table (`LIST` mods carry structured payloads).
- **ModFlag / KeywordFlag**: bitmasks (`Data/Global.lua`) matched against the query cfg.
  KeywordFlags have AND/OR semantics (`KeywordFlagAnd`, `ModFlagOr` tags).
- **Tags** (evaluated in `ModStore:EvalMod`): `Multiplier`, `MultiplierThreshold`, `PerStat`,
  `PercentStat`, `StatThreshold`, `DistanceRamp`, `MeleeProximity`, `Limit`, `Condition`,
  `ActorCondition`, `ItemCondition`, `SocketedIn`, `SkillName`, `SkillId`, `SkillPart`,
  `SkillType`, `SlotName`, `BaseFlag`, `ModFlagOr`, `KeywordFlagAnd`, `MonsterTag`, plus
  `globalLimit`/`globalLimitKey`.
- **ModStore queries**: `Sum(type)`, `More`, `Flag`, `Override`, `List`, `Tabulate`, `Max`, `Min`,
  `HasMod`, `GetCondition`, `GetMultiplier`, `GetStat`. The standard formula is
  `base * (1 + inc/100) * more`.
- **ModDB vs ModList**: ModDB is indexed by mod name and has a `parent` chain (skill → actor),
  `conditions`, and `multipliers`. ModList is a flat vector.
- **Actors**: `player`, `minion`, `enemy`. Each has a modDB, an `output` table (string-keyed stats),
  a `breakdown` table (for the Calcs tab), and cross-references (`actor.enemy`).
- **`output`**: a dynamic `string → number|bool|table` map with **thousands of keys**. The Calcs tab
  (`CalcSections.lua`) and sidebar (`BuildDisplayStats.lua`) read from it by name.
- **Multiple calc passes**: CalcPerform runs defence/offence more than once (e.g. for
  "while on full life", reservation, and buff-dependent conditions), and `calcFullDPS` re-runs per
  skill. `getMiscCalculator` re-runs the whole pipeline with a temporary override. This is what
  powers the "hover a node or item to see the stat delta" tooltips and the node power heatmap.

## 5. Lua idioms that complicate a port

| Idiom | Impact | Plan |
|-------|--------|------|
| Lua patterns (`%d`, `%a`, `-`, `%b`, `%f`) in ModParser and Item parsing | Lua patterns are **not** regexes | Port Lua's `lstrlib` matcher to Rust (small, exact semantics). See [04](04-calc-engine.md) |
| `pairs()` iteration order | Nondeterministic and occasionally affects results (ModParser `scan` ties) | Document each case; use the deterministic tie-break and record known diffs |
| Dynamic tables everywhere (`output`, `env`, `cfg`) | Hard to type | Use interned stat keys and typed structs where the shape is stable (see [04](04-calc-engine.md)) |
| Closures stored in data (`specialModList`, `ConfigOptions.apply`, jewel funcs) | Cannot be serialized as data | Port to Rust fns/closures through codegen plus hand-port |
| `nil` vs `0` vs `false` semantics | Silent behavior differences | Use `Option<f64>` where upstream distinguishes `nil`, and tests |
| 1-based indexing, `#t` length on sparse tables | Off-by-one bugs | Code review checklist item |
| `m_floor`/`round`/`m_ceil` at specific points | Displayed numbers differ | Port `Common.lua` math helpers exactly; parity tolerances |

## 6. Non-core features (later phases)

Trade query generator, PoE account import (OAuth `PoEAPI.lua`), pobb.in/pastebin share,
build list/folders, party tab (shared auras), compare tab, timeless jewel search, cluster jewel graph
generation, update checker, crafting (Essence, BeastCraft, Crucible data).
