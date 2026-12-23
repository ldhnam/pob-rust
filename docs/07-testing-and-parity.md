# 07 — Testing and Parity

Path of Building (PoB) is the community build planner for Path of Exile, written in Lua.
**Our definition of correct: the same results as PoB at the pinned commit** (set in
`upstream.toml`). Everything here exists to measure that cheaply and often.

Terms used below:
- **Oracle:** the original Lua PoB, run inside our tools, used as the source of right answers.
- **Fixture:** a file of recorded oracle answers, committed under `crates/*/tests/fixtures/`, that
  tests compare against. Tests then don't need Lua or the PoB checkout.
- **Conformance:** the share of inputs where our code gives exactly PoB's answer. Used for the mod
  parser, measured against PoB's own cache of parsed mods (`Data/ModCache.lua`).
- **Parity:** the same idea for whole builds: our calculated stats versus PoB's.

## 1. Test layers

| Layer | What | Where | Status |
|-------|------|-------|--------|
| Unit | Lua patterns, mod store, codes, tree links, item headers, tree paths | each crate | **Built** |
| Oracle fixtures | Recorded PoB answers for mod store queries, `EvalMod`, jewel functions, tree positions, paths, links, masteries, node mods and jewels, item rolls and item parsing | `crates/*/tests/fixtures/` | **Built** |
| Differential | Every Lua pattern call also run in real LuaJIT; results must match | `crates/pob-lua-pattern/tests/differential.rs` | **Built** |
| **ModCache conformance** | Every one of the 23,277 lines in PoB's ModCache | `crates/pob-modparser/tests/conformance.rs` | **Built**, 100% |
| Data checks | Exported JSON, generated code and tree art are current; counts and hashes match | `pob-export ... --check`, `crates/pob-data/tests/` | **Built** |
| Round trip | Build XML load → save → load, share codes, tree links | `crates/pob-build/tests/`, `crates/pob-tree/tests/` | **Built**. Item text: planned (M4) |
| Performance | ModParser speed gate | `crates/pob-modparser/examples/throughput.rs` | **Built**. `criterion` benches for calcs: planned |
| Fuzz | `cargo-fuzz` targets | `fuzz/` | **Built**: `lua_pattern`, `item_text`, `build_xml`, `share_code`, `tree_link` (run from `fuzz/` with `cargo +nightly fuzz run <target>`; on macOS arm64 add `--sanitizer none`, as AddressSanitizer hangs there) |
| **Build parity** | Corpus builds, every player output compared with the oracle | `tools/parity` (`compare`), `crates/pob-calc/tests/calc_output.rs` | **Built** (§4) |
| Cross round trip | Our saved XML loads in PoB with identical results | `tools/parity` | Planned |
| Ported PoB specs | PoB's `spec/System/Test*_spec.lua` cases as Rust tests | crate tests | Planned |

### Fixtures

`tools/pob-export` boots PoB and writes the fixtures. Regenerate one with
`cargo run -p pob-export -- export --only <name>`:

| Name | File | Used by |
|------|------|---------|
| `modcache` | `crates/pob-modparser/tests/fixtures/modcache.json` | ModCache conformance |
| `jewelfuncs` | `crates/pob-modparser/tests/fixtures/jewelfuncs.json` | jewel function tests (162 lines, all match) |
| `modstore` | `crates/pob-mods/tests/fixtures/modstore.json` | flag matching, `ModList`/`ModDb` operations, queries, `EvalMod` |
| `tree_positions` | `crates/pob-tree/tests/fixtures/node_positions_<version>.json` | tree layout |
| `tree_spec` | `crates/pob-tree/tests/fixtures/spec_3_30.json` | paths, point counts, tree links |
| `tree_masteries` | `crates/pob-tree/tests/fixtures/masteries.json` | mastery options, official/PoE Planner links, saved node lists |
| `tree_stats` | `crates/pob-tree/tests/fixtures/node_stats.json` | every node's mods (older versions store only what differs from 3.30) |
| `tree_clusters` | `crates/pob-tree/tests/fixtures/clusters.json.gz` | cluster jewel subgraphs: every node, allocation through them, tree links, the rings' backgrounds and connections; each build loaded again from old node numbers; Putrid Seeds in the six large sockets |
| `tree_jewels` | `crates/pob-tree/tests/fixtures/jewels.json` | jewel radius sets, Intuitive Leap / Thread of Hope / Impossible Escape / Split Personality; for trees 3.6, 3.15 and 3.16, the count and id sum of each socket's radius sets |
| `apply_range` | `crates/pob-items/tests/fixtures/apply_range.json` | item mod rolls (`itemLib.applyRange`) |
| `items_parse` | `crates/pob-items/tests/fixtures/items_parse.json.gz` | item text parsing (`Item:ParseRaw`) for every unique and rare template |
| `items_game` | `crates/pob-items/tests/fixtures/items_game.json.gz` | game clipboard and advanced copy item texts, taken from PoB's own item specs |
| `items_mods` | `crates/pob-items/tests/fixtures/items_mods.json.gz` | item mod lists and stats (`BuildModList`) for all of the above |
| `item_db` | `crates/pob-items/tests/fixtures/item_db.json.gz` | the item browser (`ItemDBControl`): which uniques and rare templates every filter choice and some searches list, and the templates' text after `Item:Craft` |
| `item_craft` | `crates/pob-items/tests/fixtures/item_craft.json.gz` | crafting, from the popup and controls of PoB's Items tab: the types and bases to choose from, the new item on every base, what each affix place offers (`UpdateAffixControl`) for every kind of base, with each influence, for each cluster jewel type and for uniques crafted like rares, and the item's text after choosing affixes with the sliders |
| `item_edit` | `crates/pob-items/tests/fixtures/item_edit.json.gz` | the text of 55 items after each edit made with the controls of the shown item: quality, catalyst, influences, affixes, sockets and links, variants, rolls. Apart from `item_craft`, which takes 40 s to export |
| `item_cluster` | `crates/pob-build/tests/fixtures/item_cluster.json.gz` | cluster jewels crafted with PoB's controls: the bonuses to choose from, the text and the notable positions after each choice of 51 jewels, and which jewels each notable can be on |
| `item_added` | `crates/pob-items/tests/fixtures/item_added.json.gz` | "Add modifier...": for 213 items of every type, the popup's sources, the mods each lists, and the item's text after adding one of them |
| `item_enchant` | `crates/pob-items/tests/fixtures/item_enchant.json.gz` | "Change Enchantment..." and "Anoint...": for 870 items, the buttons, the lists and the item's text after using them; the notable search |
| `item_corrupt` | `crates/pob-items/tests/fixtures/item_corrupt.json.gz` | "Corrupt..." for items of every type and many uniques: the lists, the scales, and the item's text after using them; the Foulborn check box on every unique that has one |
| `item_crucible` | `crates/pob-items/tests/fixtures/item_crucible.json.gz` | "Add Crucible mod..." for every weapon and shield type and the uniques with rules of their own |
| `item_implicit` | `crates/pob-items/tests/fixtures/item_implicit.json.gz` | "Add Implicit...": which items of every type and rarity, and which uniques, have the button; for every item type, eldritch armour and some uniques, what the popup lists and the item's text after adding some of it |
| `build_load` | `crates/pob-build/tests/fixtures/build_load.json.gz` | the whole loaded state of every committed build file (`tests/corpus/hand`, `upstream_saved`, `tests/fixtures/load`) |
| `sets` | `crates/pob-build/tests/fixtures/sets.json.gz` | three builds after each of 27 changes to their passive trees, skill sets, item sets, config sets and custom modifier groups; `sets_change_like_pob` makes the same changes |
| `party` | `crates/pob-calc/tests/fixtures/party.json.gz` | the texts each of 114 builds exports to its party; three builds after each of 14 imports and clears on the party tab: its saved section, its lists and every stat |
| `compare_tab` | `crates/pob-calc/tests/fixtures/compare_tab.json.gz` | the texts of the Compare tab's pages (all but the tree) for 20 pairs of builds, with and without their filters |
| `compare_power` | `crates/pob-calc/tests/fixtures/compare_power.json.gz` | the rows of 39 "Compare Power" reports: pairs of builds, each with several stats |
| `buy_similar` | `crates/pob-build/tests/fixtures/buy_similar.json.gz` | the "Buy Similar" window and its search for 151 items (takes 16 s) |
| `build_save` | `crates/pob-build/tests/fixtures/build_save.json.gz` | the XML PoB writes when saving each committed build right after loading it (calculations switched off) |
| `calc_setup` | `crates/pob-calc/tests/fixtures/calc_setup.json.gz` | player and enemy mod databases after the calc setup (`calcs.initEnv`) for the committed builds and the calc test builds: the base setup's mods, the passive tree's mods and the equipped items' mods apart (both compared as sets), every condition and multiplier, and the active skills made from the socket groups, including granted skills and explosions (effects with their levels and qualities, slot, flags, mod config, own mods, the main skill), with the gems' requirements; all compared for every build, apart from those whose timeless jewel table isn't on the computer (Glorious Vanity and the abyss jewels without the PoB checkout) |
| `timeless_search` | `crates/pob-calc/tests/fixtures/timeless_search.json.gz` | PoB's timeless jewel search: the passives to choose from with their weights' labels, the sockets, 71 searches over all eleven jewel types (results, item texts, tooltips) and the generated fallback weights; `crates/pob-calc/tests/timeless_search.rs` replays it |
| `timeless_nodes` | `crates/pob-tree/tests/fixtures/timeless.json.gz` | the passives conquered by several seeds of all eleven timeless jewel types (40 cases, 2,587 passives: name, stat lines, mods, keystone, picture, and PoB's tooltip lines with their colours); `conquered_passives_match_pob` checks them, skipping the big tables without the PoB checkout |
| `config_apply` | `crates/pob-build/tests/fixtures/config_apply.json.gz` | every config option's `apply` function for sample values: mods, enemy mods, changed placeholders and inputs |
| `skill_stats` | `crates/pob-calc/tests/fixtures/skill_stats.json.gz` | every skill's instance stats and merged skill mods at levels 1 and 20 (`buildSkillInstanceStats`, `mergeSkillInstanceMods`) |
| `active_skills` | `crates/pob-calc/tests/fixtures/active_skills.json.gz` | every active skill built at level 20 without supports in a new build (`createActiveSkill`, `buildActiveSkillModList`) |
| `calc_output` | `crates/pob-calc/tests/fixtures/calc_output.json.gz` | player and enemy output tables, player conditions and main skill after a full calculation of a new build, every committed build, and the calc test builds in `crates/pob-calc/tests/fixtures/builds/` (config tab modifiers, and passive trees, items and socket groups made by PoB itself); the test checks the whole output tables: every output PoB has, with an equal value, and no other, plus the sidebar, the Configuration tab's shown options and the Calcs tab; only builds whose timeless jewel table isn't on the computer are skipped. Builds whose main skill has a minion also check the minion's table (`MINION_BUILDS`) |
| `node_power` | `crates/pob-calc/tests/fixtures/node_power.json.gz` | PoB's node power (`CalcsTab:PowerBuilder`) on the calc test builds with passive trees (06, 07, 10), with the offence/defence measure and with life, up to two points away: every node's distance, single stat, path power, offence, defence and mastery effects, and with life each cluster jewel notable's single stat (by name, PoB's `clusterNodeMap`); `node_power_matches_pob` checks them all, apart from nodes listed in `KNOWN_ORDER` (PoB's `pairs` order: quirks Q7 and Q69) and compares the power report row by row with PoB's (`BuildPowerReportList`, for life); `power_stats_match_pob` checks the stats the heat map offers |
| `gem_sort` | `crates/pob-calc/tests/fixtures/gem_sort.json.gz` | PoB's "Sort gems by DPS" (`GemSelectControl:UpdateSortCache` and `DPSBuilder`) for four gem slots of calc test builds 31, 44 and 66 (empty slots and a replaced support; combined, full and hit DPS): the gems the picker offers, the supports that fit, the build's DPS, each calculated gem's DPS and colour, and the sorted list; `gem_sort_matches_pob` checks them all (see quirk Q70 for how the export settles which gems PoB calculates) |
| `item_sort` | `crates/pob-calc/tests/fixtures/item_sort.json.gz` | the item browser's "Sort by" a stat (`ItemDBControl:ListBuilder`): the stats offered, and each listed unique's power and the sorted list for six stats on calc test builds 09, 10, 11, 23, 31 and 66 |
| `item_choices` | `crates/pob-calc/tests/fixtures/item_choices.json.gz` | The popups that change an item, and the affix lists, on six builds: sorted by a stat with each row's value, and the stat changes in some rows' tooltips |
| `item_compare` | `crates/pob-calc/tests/fixtures/item_compare.json.gz` | the stat differences in PoB's item tooltips (`ItemsTab:AddItemStatDifferences`) for every item of fourteen calc test builds (one uses its second weapon set) and eleven new items on each, two jewels that change the tree on four of them, sixteen flasks and tinctures on four (with PoB's "Effective flask stats"), copies of worn limited uniques, plus rings compared with one slot only, and the comparison flags of PoB's display stats; `item_comparisons_match_pob` checks every line, `comparison_flags_match_pob` the flags |
| `node_compare` | `crates/pob-calc/tests/fixtures/node_compare.json.gz` | the stat differences in PoB's passive tooltips (`PassiveTreeView:AddNodeTooltip`) on seven calc test builds, one of them again with another anoint: every allocated or granted node, those up to two points away and some up to eight, with PoB's path to each; `node_comparisons_match_pob` checks every line |
| `tree_sockets` | `crates/pob-calc/tests/fixtures/tree_sockets.json.gz` | jewels in the tree's sockets on ten calc test builds: the tooltip's threshold jewel lines, the distance to the start, the jewel's picture and rings, the radius sizes under the pointer, and which jewel base fits which socket (`IsItemValidForSlot`); `sockets_match_pob` checks all of them |
| `mastery_choices` | `crates/pob-calc/tests/fixtures/mastery_choices.json.gz` | PoB's mastery popup (`TreeTab:OpenMasteryPopup`) on four calc test builds: the closed tooltip, the effects offered and each one's tooltip with its stat changes, for 21 masteries; then 14 masteries per build given an effect in turn, with the tree after each; and a sixth Life Mastery effect that PoB counts too early (Q86); `mastery_choices_match_pob` checks all of them |
| `change_compare` | `crates/pob-calc/tests/fixtures/change_compare.json.gz` | the stat differences in the tooltips of PoB's controls that change the build, on eleven calc test builds: each gem's enabled box and quality, some of the picker's gems in two slots per group, every check box and list choice of the Configuration tab, custom modifier groups, and another build's tree in the tree list; `change_comparisons_match_pob` checks every line |
| `calc_calculator` | `crates/pob-calc/tests/fixtures/calc_calculator.json.gz` | PoB's misc calculator (`calcs.getMiscCalculator`) on eleven calc test builds: the player's output table with no override, a condition, a node added, a node removed, an amulet swapped in, and cases pinning quirks Q66–Q68 and Q77; `misc_calculator_matches_pob` checks each table in full |
| `offence_skills` | `crates/pob-calc/tests/fixtures/offence_skills.json.gz` | every active skill (level 20, no supports) as the main skill of a new build, calculated in full; keeps the outputs of the offence code ported so far (with each hand's values for attacks, as `MainHand.<key>`/`OffHand.<key>`), which must match for every skill. For a skill that summons a minion it also keeps the same outputs of the minion (`minionOutput`), which must match too. Triggered skills must match too; the fixture still marks the skills whose trigger data PoB's `calcs.triggers` changed (`triggers`, compared when offence starts). The fixture also names each skill's Lua functions (`funcs`), and a test checks that each has a Rust port |
| `offence_parts` | `crates/pob-calc/tests/fixtures/offence_parts.json.gz` | every active skill with a Lua skill function, once per skill part, calculated like `offence_skills` in a new build holding a weapon the skill can use (the first of: unarmed, bow, wand, one-handed sword, two-handed axe where the skill isn't disabled); the bases' build XML is in the fixture. Parts that differ for a reason the fixture doesn't mark are listed in the test (`KNOWN_PART_GAPS`, empty now). The exporter runs every case in one PoB session, whose skill cache keeps what earlier cases cached until a new build empties it (a skill's second part reads its first part's outputs); the offence tests share one cache per such session to match |
| `offence_supports` | `crates/pob-calc/tests/fixtures/offence_supports.json.gz` | every support gem (level 20) on an active skill it supports (the first of a list of common skills that takes it, else the first in id order), calculated like `offence_skills` with the same outputs (the minion's too) and markers; PoB itself fails on a few trigger supports, which are skipped. Supports that differ for a reason the fixture doesn't mark would be listed in the test (`KNOWN_SUPPORT_GAPS`, empty now) |
| `skills_gems` | `crates/pob-skills/tests/fixtures/skills_gems.json.gz` | support × active skill compatibility, gem processing (`ProcessSocketGroup`) by gem id, skill id and name |

Large fixtures are stored gzipped (`.json.gz`); the exporter writes them deterministically, and
`--check` compares the decompressed text.

`crates/pob-build/tests/fixtures/upstream_saved/` holds build files saved by PoB itself.

`cargo run -p pob-export -- export --check` (also `codegen --check`, `assets --check`) fails if a
committed file is out of date.

### Conformance and speed

- `modcache_conforms_fully` parses every ModCache line and fails on any mismatch, unported entry,
  runtime error or ambiguous match. `parsing_is_order_independent` checks that shared state between
  calls doesn't change results.
- For a readable report: `cargo run --release -p pob-modparser --example conformance`.
- Speed gate: `cargo run --release -p pob-modparser --example throughput -- 3 --min 50000`.
  It fails below 50,000 lines/s. Measured: about 133,000 lines/s warm.

## 2. The oracle: PoB without a window

**Built.** `cargo run -p parity -- oracle` (a Rust program):

1. Needs the local PoB clone at `upstream/PathOfBuilding/`, checked out at the pinned commit
   (`cargo xtask fetch-upstream`). It refuses to run otherwise.
2. Starts an embedded **LuaJIT** VM (`mlua` with the `luajit` and `vendored` features), so no
   system Lua is needed. The VM setup lives in `tools/pob-lua-host`, shared with `pob-export`.
3. Provides what PoB's headless mode expects from its host: Rust versions of `Inflate`/`Deflate`,
   `GetTime` and `NewFileSearch` (PoB's own versions are empty stubs), a minimal `lua-utf8`
   module, and a stubbed `lcurl` (no network).
4. Boots PoB with our own copy of `HeadlessWrapper.lua`'s steps, kept as strings in
   `tools/pob-lua-host/src/driver.rs` (no `.lua` files in the repo). For each build it calls
   `loadBuildFromXML` and reads the results. A build for an older game version (no
   `targetVersion`) makes PoB open its "convert this build" popup and stop loading; the oracle
   then presses the convert button, as a user would (our loader converts such builds too).

Output per build: sorted JSON with the `player` and `minion` output tables (these include
`FullDPS`). Only plain values (numbers, flags, text) and the attack tables per hand (`MainHand`,
`OffHand`) are kept: some outputs are PoB objects (`ReqStrItem` is the item or gem with an unmet
requirement), and copying their links took gigabytes. Results are cached in
`target/parity-cache/<commit>/<build-hash>.json`. The hash covers the build XML and the oracle
version, so results are recomputed only when the pin, the oracle or the build changes.

Usage: `oracle --new-build` (default new character), `oracle tests/corpus` (all builds),
`--print`, `--no-cache`, `--verbose`.

**Planned:** per-socket-group main skill outputs, parsed mod lists per item and node (to find
causes faster), and the order in which PoB writes output stats (for `--explain`, §4).

## 3. Build corpus

| Source | Status | Notes |
|--------|--------|-------|
| PoB's `spec/TestBuilds` | **Used as input** | Their stored reference outputs are stale (PoB stopped running that test in 2022), so the oracle recomputes them |
| Hand-made minimal builds | **6 built** in `tests/corpus/hand/` (goal ~50) | One mechanic each. Format and tags in `tests/corpus/README.md` |
| Public shared builds (pobb.in, poe.ninja) | Planned (goal 500–2,000) | Anonymized. Respect site rules and rate limits |
| Generated builds | Planned | Random valid tree, gems and items, to catch crashes |

Planned: tag builds by mechanic automatically from the oracle's skill flags, to report parity per
mechanic. Today tags are written by hand in the corpus README.

## 4. Diff report

**Built:** `cargo run --release -p parity -- compare [--diffs N] [--no-cache] <builds>` computes
each build with pob-calc and with the oracle (cached as above) and compares every player output
PoB has that is a number, a flag or text, at 14 significant digits, plus each hand's
(`MainHand.<key>`). It prints, per build, the share that match and how many differ, are PoB's
only or are ours only, with up to `N` examples of each:

```
100.00%    765/765    02-cyclone-melee.xml  (0 differ, 0 missing, 0 extra)
 99.58%    705/708    05-raise-zombie-minion.xml  (0 differ, 3 missing, 0 extra)
6 builds: 5 match fully; 4496 of 4499 outputs (99.93%) match; 0 failed
```

Today every calc test build and every committed build matches in full. `cargo run -q -p pob-cli -- calc build.xml [--json]` prints one build's numbers
(`--json`: the main skill and the player and enemy output tables).

**Planned:** `cargo run -p parity -- run [--filter tag=minion] [--build <file>]` will print a
corpus summary like:

```
corpus: 1,214 builds   PoB: 2f9c1a3   ours: 8e0d77b
exact-match builds: 1,032 (85.0%)   within-tolerance: 1,140 (93.9%)   crashed: 3
top failing stats (by #builds):  TotalDot 41 | IgniteDPS 37 | EffectiveMovementSpeedMod 22 ...
per-mechanic parity: hit 98.7% | dot 88.1% | minion 79.4% | trigger 71.0% ...
```

- `--explain <build> <stat>` will print both values, the **first stat in calc order that differs**,
  and the mod lists that differ.
- Output: terminal, `parity-report.json`, and an HTML report from CI.

None of `run`, `--explain` or `--cross` exists yet. `oracle` and `compare` do.

## 5. Gates

| Gate | Threshold | Applies from | Status |
|------|-----------|--------------|--------|
| ModCache conformance | 100% | M3 | **Enforced** by `modcache_conforms_fully` |
| ModParser speed | ≥ 50k lines/s | M3 | **Enforced** by the throughput example (and a CI job) |
| Round trip XML | 100% for the corpus | M5 | Corpus builds round-trip today; full gate at M5 |
| Smoke parity subset (~50 builds) | 100% within tolerance for built slices | M6 | **Enforced** by `calc_output` (whole output table of every build the port covers: 34 of 37 today); `parity compare` for a report |
| No crashes on corpus | 0 | M6 | **Enforced** by `every_committed_build_calculates` |
| Full corpus parity | ≥ 95%, then ≥ 99% within tolerance | M7, then 1.0 | Planned |

## 6. Known-diff registry — planned

A planned `tests/known_diffs.toml` would list accepted differences: build or line, stat, reason
(for example a PoB bug or not yet ported), and the milestone by which it should be gone. CI would
fail on new differences *and* on listed ones that now pass. ModParser reached 100% with no known
differences, so the file doesn't exist yet. PoB behaviour we copy on purpose, even when odd, is
logged in [upstream-quirks.md](upstream-quirks.md).

## 7. CI

`.github/workflows/ci.yml` exists, but the owner has **disabled the workflow on GitHub for now**.
Its jobs, which all pass when run locally:

- `commit-messages` (pull requests only): every commit subject is a Conventional Commit of at most 72 characters
- `fmt`: `cargo fmt --all --check`
- `clippy`: `cargo clippy --workspace --all-targets -- -D warnings`
- `test`: `cargo test --workspace` on Linux, macOS and Windows
- `modparser-perf`: the speed gate above
- `wasm`: `cargo check --target wasm32-unknown-unknown` for the engine crates and `pob-gui`
- `deny`: `cargo-deny`, see [10](10-security.md) §2.4

Not in CI yet: the `--check` data commands (they need the PoB checkout), the oracle, fuzzing.
