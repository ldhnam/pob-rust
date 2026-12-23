# 03 — Data Pipeline

How game data (gems, items, mods, passive trees) gets from Path of Building (PoB), the original
Lua build planner, into Rust.

## 1. Goal

Get every game data table PoB uses into typed Rust structures. Keep it reproducible from the
pinned PoB commit, and make league updates a few commands.

## 2. Source of truth: PoB's exported Lua files

PoB already does the hard work of reading the game's files (the GGPK) with its `src/Export`
scripts. The results are Lua files (`return { ... }` tables) committed to PoB's repo. We **load
those Lua files in an embedded Lua VM** and write the resulting tables out as JSON. This is
cheaper and safer than rewriting PoB's export scripts:

- No game file formats to track. PoB maintains `Export/spec.lua`.
- We get PoB's manual fixes and additions (unique item text, `Misc.lua` constants, SkillStatMap).
- The PoB commit identifies the exact data version.

Reading the game files directly (a Rust port of `Export/`) is a possible later step. It would
let us ship data on patch day without waiting for PoB. See ADR-004 in
[09](09-decisions-and-risks.md).

## 3. The `pob-export` tool (built)

```sh
cargo run -p pob-export -- export [--only gems,skills,...] [--check]   # data/poe1/*.json + test fixtures
cargo run -p pob-export -- codegen [--check]                           # generated Rust code
cargo run -p pob-export -- assets [--check]                            # tree sprite sheets for the GUI
cargo run -p pob-export -- globals                                     # print ModFlag/KeywordFlag/SkillType
```

`--check` writes nothing and fails if a committed file is out of date. `--verbose` prints PoB's
console output. The tool finds the PoB clone through `tools/pob-upstream` (default
`upstream/PathOfBuilding/`, or `POB_UPSTREAM_DIR`).

How `export` works:

1. **Boot PoB.** `tools/pob-lua-host` starts the whole PoB app headless inside an embedded LuaJIT
   (the `mlua` crate). So data files see exactly PoB's globals (`ModFlag`, `KeywordFlag`,
   `SkillType`, ...) and its real mod constructor functions. No stubs are needed.
2. **Load and convert.** Each dataset loads its Lua files (or reads PoB's loaded `data` tables)
   and converts them to JSON. The exporter checks entry counts against PoB's own runtime tables.
   For example, it confirms that the only difference from PoB's `data.gems` is the 50 Vaal gem
   variants PoB generates at load time.
3. **Functions in data.** Lua functions can't be stored as data. Where PoB has them (e.g.
   `preDamageFunc` on some skills, `apply` in map mods), the exporter writes a marker naming the
   source lines, e.g. `"<function Data/Skills/act_dex.lua:1234-1250>"`. They must be ported by
   hand in the calc engine (the skills' functions are in `pob-calc`'s `offence/skill_funcs.rs`).
   A function in any other dataset fails the export.
4. **Write stable JSON.** Output has a fixed layout, so re-exporting gives zero diff and
   `git diff` across PoB versions is readable.
5. **Write the manifest.** `data/poe1/manifest.json` records the PoB tag and commit, the export
   format version, and the SHA-256 hash and size of every data file. It is rebuilt on every
   export.

Dataset names for `--only`: `gems`, `skills`, `skill_stat_map`, `bases`, `uniques`, `tables`,
`minions`, `stat_descriptions`, `trees`, and the test fixtures `modcache`, `modstore`,
`jewelfuncs`, `tree_positions`, `tree_spec`. A *fixture* is a file of recorded inputs and PoB's
outputs that tests read. Fixtures go to `crates/<crate>/tests/fixtures/`, not `data/`.

`codegen` writes:

- `crates/pob-types/src/generated/flags.rs`: `ModFlags`, `KeywordFlags`, `SkillType`.
- `crates/pob-types/src/generated/skill_names.rs`: `SkillFlag` and `SkillDataKey`, collected from
  PoB's skill data and Lua code (see [04](04-calc-engine.md) C.2).
- `crates/pob-mods/src/generated/precision.rs`: PoB's `data.highPrecisionMods`.
- `crates/pob-items/src/generated/item_tags.rs`: special cases for finding "life" or "evasion"
  modifiers on items (PoB's `data.itemTagSpecial` and `data.itemTagSpecialExclusionPattern`).
- `crates/pob-modparser/src/generated/tables.rs`: ModParser's lookup tables (see
  [04](04-calc-engine.md) Part B).
- `crates/pob-modparser/src/generated/functions.rs`: ModParser's Lua functions, converted to Rust.

`assets` copies the sprite sheets named in `tree/<version>/sprites.json` into
`assets/tree/<version>/`, and the pictures for jewels in sockets
(`raw::JEWEL_PICTURES`) into `assets/tree/jewels/`. The pictures of the passives that timeless
jewels change are laid out like a tree version's, in the folders named `legion`.

## 4. Datasets

All types below are in `pob-data::raw`. They mirror the JSON files one-to-one, keep PoB's field
names, and reject unknown fields, so a format change in PoB shows up on the next export.

| Dataset | PoB source | Output | Rust type | Status |
|---------|------------|--------|-----------|--------|
| Enums | `Data/Global.lua` | generated code in `pob-types` | `ModFlags`, `KeywordFlags`, `SkillType` | built |
| Gems | `Data/Gems.lua` | `gems.json` (824) | `RawGem` | built |
| Skills (granted effects) | `Data/Skills/*.lua` | `skills/<file>.json` (1,532) | `RawSkill` | built |
| Skill stat map | `Data/SkillStatMap.lua` | `skill_stat_map.json` (714) | `RawStatMapEntry` | built |
| Minions / spectres | `Data/Minions.lua`, `Spectres.lua` | `minions.json`, `spectres.json` (332 total) | `RawMonster` | built |
| Item bases | `Data/Bases/*.lua` | `bases.json` (1,271) | `RawItemBase` | built |
| Uniques | `Data/Uniques/**` | `uniques.json` (1,344), as item text | `RawUniques` | built |
| Affixes | `Data/Mod*.lua` | `mods/<table>.json` | `RawAffix` | built |
| Smaller tables | `ClusterJewels.lua`, `Essence.lua`, `Enchantment*.lua`, `Pantheons.lua`, `Costs.lua`, `Bosses.lua`, `Rares.lua`, `Misc.lua`, map mods, `ModScalability.lua`, the Foulborn map, rare-like uniques, crucible tag uniques | one JSON file each | plain JSON until the calc port needs them (`raw::JSON_TABLES`) | built (untyped) |
| Stat descriptions | `Data/StatDescriptions/*` | `stat_descriptions/<scope>.json` (22 scopes) | `RawStatScope` | built. Planned: a port of `StatDescriber.lua` to format text |
| Passive trees | `TreeData/<ver>/tree.lua` | `tree/<ver>/tree.json` for 3_28, 3_29, 3_30; every other version in `tree/old_trees.jsonl.xz` (xz, one JSON object per line, art lists dropped; `trees_old` dataset) | `RawTree` (`GameData::old_tree`) | built (versions before 3.10 converted to the current layout) |
| Tree sprites | `TreeData/<ver>/sprites.lua` + images | `tree/<ver>/sprites.json` + `assets/tree/<ver>/` | read by the GUI | built |
| ModCache | `Data/ModCache.lua` | test fixture `crates/pob-modparser/tests/fixtures/modcache.json` | `Mod` (in `pob-mods`) | built |
| Trade site stats | `Data/TradeSiteStats.lua` | `trade_stats.json` (the stat ids, and the lines that are a choice from a list) | `pob_build::trade` reads it when "Buy Similar" first opens (`raw::JSON_TABLES`) | built |
| Timeless jewel keystones | `Data/TimelessJewelData/LegionPassives.lua` (its keystone nodes) | `legion_keystones.json` (name → id and stat lines) | added to every tree's keystone map, as PoB does (`raw::JSON_TABLES`) | built |
| Timeless jewels | `Data/TimelessJewelData/*` (the legion and abyss passives, node indexes, zlib-packed tables) | `timeless.json` (passives, indexes, seed ranges, each table file's size and SHA-256) and `timeless/*.zip` (the five small tables, about 10 MB, copied as they are) | `TimelessData`, `TimelessTables` (`pob_data::timeless`) | built. Glorious Vanity (22 MB) and the five abyss jewels (138 MB) are not in the repo: read from the PoB checkout, else downloaded by the GUI at the pinned commit |
| Others | Crucible, BeastCraft, ModScalability, FlavourText, Viscera, TattooPassives | — | — | not needed yet |
| Trade | `TradeSiteStats.lua`, `QueryMods.lua` | — | — | deferred |

## 5. Runtime loading (built)

`GameData` (in `pob-data`) holds every dataset, keyed with `BTreeMap` so order is stable:

```rust
pub struct GameData {
    pub manifest: Manifest,
    pub gems: BTreeMap<String, RawGem>,
    pub skills: BTreeMap<String, RawSkill>,
    pub skill_stat_map: BTreeMap<String, RawStatMapEntry>,
    pub bases: BTreeMap<String, RawItemBase>,
    pub uniques: RawUniques,
    pub affixes: BTreeMap<String, BTreeMap<String, RawAffix>>,
    pub master_mods: Vec<RawAffix>,
    pub minions: BTreeMap<String, RawMonster>,
    pub spectres: BTreeMap<String, RawMonster>,
    /// Both, as PoB's `data.minions` (spectres merged in with `limit = "ActiveSpectreLimit"`).
    pub monsters: BTreeMap<String, RawMonster>,
    pub stat_descriptions: BTreeMap<String, RawStatScope>,
    pub trees: BTreeMap<String, RawTree>,
    pub tables: BTreeMap<String, Json>,
}
```

- `GameData::load(dir)` reads the JSON and checks it against the manifest: about 100 ms in a
  release build. Measure with `cargo run --release -p pob-data --example load_time`.
- `GameData::encode` / `decode` write and read a MessagePack cache: about 50 ms. MessagePack, not
  postcard, because the raw types need a self-describing format (untagged enums, JSON-valued
  tags, Lua's empty table that may be an array).
- Parsing is pure (`parse_*` take text). File loading (`load_*`) sits behind the default `fs`
  feature, so the web build can turn it off and pass bytes in.
- The desktop GUI keeps the cache as `gamedata-<key>.msgpack` in the OS cache folder. The web
  build fetches one MessagePack file.

*Planned:*

- Load tree versions lazily (`OnceLock`) once more versions are exported. Today all three trees
  load at startup. (Timeless jewel tables are already unpacked only when a build needs them.)
- A shared cache of parsed mod text (affixes, uniques, tree nodes), so each line is parsed once.

## 6. Updating to a new PoB release

Built today:

1. Change `tag` and `commit` in `upstream.toml`, then run `cargo xtask fetch-upstream`.
   `scripts/update-pob.sh [TAG]` does both: it looks up the tag's commit (the newest release by
   default), writes the pin and fetches. `--dry-run` only shows the change.
2. Run `cargo run -p pob-export -- export`, then `codegen` and `assets` (or pass `--regen` to the
   script). Review the JSON diff (new gems, changed numbers).
3. Run the tests. They include ModCache conformance (does every ModCache line still parse to
   PoB's result?) and the other fixture tests.

*Planned (M11):*

4. A tool that lists changed PoB Lua logic files and maps them to Rust modules through the Lua
   source names in comments ([02](02-architecture.md) §6).
5. Re-run the parity corpus, port logic changes, release.
6. Keep a `SYNC.md` log: date, PoB commit, data diff summary, ported logic commits, open gaps.

## 7. Licensing and assets

- PoB is MIT licensed. Our Rust code is a translation of it and our data is derived from it, so
  we credit it (see the root README) and keep its license notice in `THIRD_PARTY.md`. *Planned:*
  credit inside the app.
- Game data and art belong to Grinding Gear Games. We follow the practice of PoB and other fan
  tools: non-commercial fan tool, no claim of ownership, attribution. Revisit before any public
  release.
