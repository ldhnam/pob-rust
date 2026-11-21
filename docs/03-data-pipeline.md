# 03 — Data Pipeline

## 1. Goal

Get every game data table that upstream PoB uses into typed Rust structures. Keep it reproducible
from a pinned upstream commit, and make league updates a one-command operation.

## 2. Source of truth: upstream's exported Lua

Upstream already does the hard GGPK work (`src/Export`). Its outputs are Lua files (`return { ... }`
tables) committed to the repo. We **evaluate those Lua files in an embedded Lua VM** and serialize the
resulting tables. This is cheaper and safer than re-implementing their export scripts:

- No `.dat` schema drift to chase. Upstream maintains `Export/spec.lua`.
- We get PoB's manual corrections and additions (uniques text, `Misc.lua` constants, SkillStatMap).
- The upstream commit hash identifies the exact data version.

Direct GGPK/bundle parsing (a Rust port of `Export/`) is a **Phase 2+ option**. It would let us ship data on
patch day without waiting for upstream. See ADR-004 in [09](09-decisions-and-risks.md).

## 3. The `pob-export` tool

```
cargo run -p pob-export -- \
    --upstream upstream/PathOfBuilding \
    --out data/poe1/ \
    [--only gems,skills,bases,uniques,mods,tree,misc,statdesc]
```

Steps:

1. Create an `mlua` VM (Lua 5.1/LuaJIT mode for semantic parity) with a minimal stub environment:
   `ModFlag`, `KeywordFlag`, `SkillType` from `Global.lua`, plus helper functions the data files call
   (e.g. `mod(...)`, `flag(...)`, `skill(...)` constructors used inside `Data/Skills/*.lua`).
2. `dofile` each data file and walk the returned table.
3. Convert to an **intermediate serde model** (`pob-data::raw::*`) and write pretty JSON with sorted keys,
   so `git diff` across upstream versions is reviewable.
4. Write `data/poe1/manifest.json` with the upstream commit, export tool version, and per-file hashes.
5. Runtime: `GameData::load` reads the JSON (~100 ms release); `GameData::encode`/`decode` give a MessagePack
   cache (~50 ms) for the GUI/CLI. MessagePack, not postcard: the raw types need a self-describing format
   (untagged enums, JSON-valued mod tags, Lua's empty-table-as-array). The GUI/CLI can
   `include_bytes!` or load from disk.

Closures in data files (rare outside ModParser/ConfigOptions) are reported as errors with a path. Each
needs an explicit Rust handling strategy.

## 4. Dataset inventory and target types

| Dataset | Upstream | Rust type (in `pob-data`) | Notes |
|---------|----------|---------------------------|-------|
| Enums | `Data/Global.lua` | generated `ModFlag`, `KeywordFlag`, `SkillType` bitflags (codegen into `pob-types`) | Regenerated on export. Values must match upstream |
| Gems | `Data/Gems.lua` | `GemData { id, name, granted_effect_id, secondary_effect_id, tags, req_str/dex/int, natural_max_level, ... }` | |
| Granted effects | `Data/Skills/*.lua` | `GrantedEffect { id, name, skill_types, base_flags, stat_sets/levels, quality_stats, constant_stats, stats, base_mods, parts, support fields (require/exclude/add types) }` | Largest dataset. `statMap` overrides inside skills need care |
| Skill stat map | `Data/SkillStatMap.lua` | `StatMap: HashMap<StatId, Vec<ModTemplate>>` | Mod templates with `nil` placeholders for value |
| Minions / spectres | `Data/Minions.lua`, `Spectres.lua` | `MonsterData` | |
| Item bases | `Data/Bases/*.lua` | `ItemBase { name, type, sub_type, socket_limit, tags, implicit, implicit_mod_types, req, weapon/armour/flask/tincture props }` | |
| Uniques | `Data/Uniques/*.lua` + `Uniques/Special/*` | raw item text strings, parsed later by `pob-items` | Stored as text, exactly like upstream |
| Affixes | `Data/Mod*.lua` | `ModAffix { id, type (Prefix/Suffix/…), affix, lines: Vec<String>, level, group, weight_key/val, mod_tags, stat_order }` | Lines are *text*. They are parsed by ModParser at runtime (cached) |
| Cluster jewels | `Data/ClusterJewels.lua` | `ClusterJewelData` | |
| Timeless jewels | `Data/TimelessJewelData/*` (zipped binary LUTs) | raw bytes + loader port of `DataLegionLookUpTableHelper.lua` | Lazy-load |
| Tree | `TreeData/<ver>/tree.lua` | `TreeData { classes, nodes, groups, constants, jewel_slots, masteries, ... }` | One file per version. Only ship versions referenced by supported builds (minimum: latest + previous) |
| Tree sprites | `TreeData/<ver>/sprites.lua` + images | `SpriteSheet` metadata. Images copied to `assets/` | GUI only |
| Misc | `Data/Misc.lua`, `Costs.lua`, `Pantheons.lua`, `Bosses.lua`, `BossSkills.lua`, `Rares.lua`, `Essence.lua` | small typed structs | |
| Stat descriptions | `Data/StatDescriptions/*` | `StatDescription` tables + formatter port of `StatDescriber.lua` | Needed to render gem stat lines and craftable mod text |
| Mod cache | `Data/ModCache.lua` | **test fixture only** (`tests/fixtures/modcache.json`) | See [07](07-testing-and-parity.md) |
| Trade | `TradeSiteStats.lua`, `QueryMods.lua` | deferred | Trade features only |

## 5. Runtime loading

```rust
pub struct GameData {
    pub version: DataVersion,            // upstream commit + game version ("3.27")
    pub gems: IndexMap<GemId, Gem>,
    pub granted_effects: IndexMap<GrantedEffectId, GrantedEffect>,
    pub bases: IndexMap<String, ItemBase>,
    pub uniques: Vec<UniqueText>,
    pub affixes: AffixTables,            // explicit, jewel, flask, cluster, eldritch, ...
    pub trees: TreeStore,                // lazy per version
    pub monsters: MonsterTables,
    pub stat_map: StatMap,
    pub misc: MiscData,
    pub stat_desc: StatDescriptions,
}
```

- Loaded once into `Arc<GameData>`. Currently both exported tree versions load eagerly; trees and timeless
  LUTs move to lazy loading (`OnceLock`) when more versions are exported.
- Mod text parsed from data (affixes, uniques, tree nodes) is cached in a `ModParseCache`
  (`DashMap<String, Arc<ParsedMod>>`). We can **prewarm** it at export time to reproduce upstream's `ModCache.lua`
  behavior and save startup time.
- Load-time target: < 500 ms native (measured: ~100 ms JSON, ~50 ms MessagePack cache; run
  `cargo run --release -p pob-data --example load_time`). Lazy loading is used on wasm.

## 6. Upstream sync process (each league / patch)

1. Bump the commit in `upstream.toml`, then `cargo xtask fetch-upstream`
2. `cargo run -p pob-export` then review the JSON diff (new gems, changed numbers).
3. `cargo run -p parity -- upstream-diff <old>..<new>` lists **changed upstream Lua logic files**
   and maps them to Rust modules through the `upstream:` annotations ([02](02-architecture.md) §6).
4. Port logic changes, re-run ModCache conformance and the parity corpus, then release.

Track this in a `SYNC.md` log: date, upstream commit, data diff summary, ported logic commits, open gaps.

## 7. Licensing and assets

- Upstream PoB is MIT. The Rust code is a translation of it and the data is derived from it, so keep its
  license notice in `THIRD_PARTY.md` and credit it in the app.
- Game data and art belong to Grinding Gear Games. Follow the same practice upstream and other fan tools
  use: non-commercial fan tool, no claim of ownership, attribution. Revisit before any public release.
