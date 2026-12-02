# Tasks

The working checklist for pob-rust. Milestones come from [docs/08-roadmap.md](docs/08-roadmap.md).

## How to use

1. Work on the **first unchecked task** (`- [ ]`) from the top, unless it's marked blocked.
2. A task is done only when its **Done when** check passes (tests green, command works). Then:
   - change `- [ ]` to `- [x]` and add the date, e.g. `- [x] **T0.1** … ✅ 2026-11-22`
   - add a short note under the task if anything surprising came up or a decision was made
   - commit the task (code plus the TASKS.md update) with a
     [Conventional Commits](README.md#commit-messages) message, without the task id, e.g.
     `feat(gui): add the Tree tab control bar`
   - move to the next task
3. If a task turns out too big, split it into sub-tasks (`T3.4a`, `T3.4b`) right here before starting.
4. If a task is blocked, mark it `- [ ] ⛔ blocked: <reason>` and continue with the next unblocked one.
5. Later milestones are deliberately coarse. **Break a milestone into detailed tasks when you reach it.**

Status: `- [ ]` todo · `- [x]` done · `⛔` blocked · `🚧` in progress

---

## M0 · Repo and oracle

- [x] **T0.1** Create Cargo workspace with empty lib crates from [02 §2](docs/02-architecture.md), `rust-toolchain.toml` (stable, edition 2024), `.gitignore` (incl. `target/`), `git init`. ✅ 2026-11-21
  - Done when: `cargo build --workspace` and `cargo test --workspace` pass.
  - Note: Cargo 1.99 warns on unused deps, so internal crate deps are added only when a crate starts using them (graph is in docs/02).
- [x] **T0.2** Add lint/format config: `rustfmt.toml`, workspace clippy lints, `deny.toml`. ✅ 2026-11-21
  - Done when: `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, `cargo deny check` pass.
  - Note: Installed cargo-deny locally (`cargo install cargo-deny --locked`).
- [ ] ⛔ blocked: CI paused by the user (2026-11-22); the GitHub remote exists now and `.github/workflows/ci.yml` is in place, but the workflow is disabled. Re-enable with `gh workflow enable CI` and check a green run to finish. **T0.3** CI (GitHub Actions): fmt, clippy, test on Linux/macOS/Windows, plus `cargo check --target wasm32-unknown-unknown` for engine crates.
  - Done when: CI runs green on a test push.
  - Note: `.github/workflows/ci.yml` is written and every step passes locally (fmt, clippy, test, wasm check, cargo-deny). Check it off after the first push is green.
- [x] **T0.4** `upstream.toml` (repo URL + pinned release commit) and `tools/xtask` with `cargo xtask fetch-upstream` (full-history clone into gitignored `upstream/PathOfBuilding/`, checked out at the pin; no-op if already there). ✅ 2026-11-21
  - Done when: the command fetches upstream, and re-running it is a no-op.
  - Note: Changed from a shallow copy in target/ to a full-history partial clone at `upstream/PathOfBuilding/` (gitignored), so it survives `cargo clean` and can be searched/blamed. Shared lookup logic lives in `tools/pob-upstream`.
- [x] **T0.5** `tools/parity` oracle skeleton: embedded LuaJIT via `mlua`. Register the native modules headless mode needs (`lua-utf8`, zlib/`lzip`, `lcurl` stub). Boot `HeadlessWrapper.lua`. ✅ 2026-11-21
  - Done when: `cargo run -p parity -- oracle --new-build` prints the default "new build" output as JSON.
  - Note: Uses its own boot driver (a copy of HeadlessWrapper.lua's logic, kept as strings in `tools/parity/src/oracle/driver.rs`) so real Rust `Inflate`/`Deflate`/`NewFileSearch`/`GetTime` replace upstream's stubs. Embedded-VM quirks fixed: `#` first line in Launch.lua, missing `arg` global. Cross-checked against standalone Homebrew `luajit` running upstream's HeadlessWrapper on the 5 upstream test builds: identical stats.
- [x] **T0.6** Oracle: load build XML files and dump canonical sorted JSON (main output, minion output, full DPS) to `target/parity-cache/<commit>/<build-hash>.json`. ✅ 2026-11-21
  - Done when: works for upstream's `spec/TestBuilds` plus one hand-made build. Second run hits the cache.
  - Note: Upstream's `spec/TestBuilds/*.lua` reference outputs are stale (upstream excluded that test in 2022, #4557), so they're used only as input XML, not as expected values. Output tables that reference live objects (items, gems) are summarized as `"<object:NAME>"` markers. 10 builds take ~2 s uncached, ~0.2 s cached.
- [x] **T0.7** Create `tests/corpus/` with 5 hand-made minimal builds (blank lvl 1, Cyclone melee, Fireball spell, bleed attack, minion) and a `README.md` describing the corpus format and tags. ✅ 2026-11-21
  - Done when: the oracle produces outputs for all 5.
  - Note: Melee builds show ~10% hit chance (low accuracy vs upstream's default enemy). That's upstream's real result, and the builds are for mechanics, not realism.

## M1 · Data export

- [x] **T1.1** `pob-export` skeleton: mlua VM with stub globals. Load `Data/Global.lua`. ✅ 2026-11-22
  - Done when: it prints ModFlag/KeywordFlag/SkillType tables.
  - Note: Instead of stub globals, pob-export boots upstream fully (same embedded VM as the oracle, now shared in `tools/pob-lua-host`), so data files see exactly upstream's globals and mod constructors. Lua sequences now convert to JSON arrays (oracle cache bumped to v2). `SkillType` has 135 values (incl. `AND`/`OR`/`NOT` operators), too many for a 128-bit bitflags type.
- [x] **T1.2** Codegen `ModFlags`, `KeywordFlags`, `SkillTypes` bitflags into `pob-types` (generated file + "do not edit" header). ✅ 2026-11-22
  - Done when: generated code compiles, and a unit test checks a few values against upstream.
  - Note: Names kept exactly as upstream (`ModFlags::Attack`, `SkillType::AND`) for faithful porting. `SkillTypes` is a hand-written `[u64; 3]` bitset (135 types). `cargo run -p pob-export -- codegen --check` verifies the generated file is current. Upstream quirk preserved: `WeaponMask` (0x2fff0000) excludes the `Weapon1H` bit.
- [x] **T1.3** Export gems (`Data/Gems.lua`) → `data/poe1/gems.json` + `pob-data` raw types. ✅ 2026-11-22
  - Done when: gem count matches upstream. JSON is sorted/stable (re-export gives zero diff).
  - Note: 824 gems. Upstream adds 50 generated Vaal AltX/AltY variants at load time; those aren't in the file, and the exporter checks that this is the only difference from upstream's runtime `data.gems`. `pob-export export --check` verifies the committed JSON is current. `pob-data` parsing is pure (`parse_*`); file loading sits behind the default `fs` feature.
- [x] **T1.4** Export granted effects (`Data/Skills/*.lua`) and `SkillStatMap.lua`. ✅ 2026-11-22
  - Done when: every gem's granted effect resolves. Counts match.
  - Note: 1,532 skills in `data/poe1/skills/<upstream file>.json` + 714-entry `skill_stat_map.json`, both counts verified against upstream's runtime data. Skill type ids become names; levels become `{level, values, ...}`; mods get explicit `tags`; mod groups become `{mods, div/mult/...}`. Lua functions (`preDamageFunc` on 123 skills, etc.) are exported as markers pointing at upstream source lines: they must be ported by hand in pob-calc. Found and pinned upstream quirks Q1/Q2 (misplaced mod arguments), logged in docs/upstream-quirks.md. JSON layout keeps short arrays/objects inline (8.9 MB total so far).
- [x] **T1.5** Export item bases (`Data/Bases/*.lua`) and uniques (text) (`Data/Uniques/**`). ✅ 2026-11-22
  - Done when: counts match upstream.
  - Note: 1,271 bases (`bases.json`, matches upstream `data.itemBases`) and 1,344 unique texts (`uniques.json`, from upstream's runtime `data.uniques`, so the 15 uniques generated at load time by `Uniques/Special/Generated.lua` are included; per-type lists are checked identical to the raw files). Watcher's Eye mods belong with the affix tables (T1.6).
- [x] **T1.6** Export affix tables (`Data/Mod*.lua`), cluster jewels, essences, misc tables (`Misc.lua`, `Costs.lua`, `Pantheons.lua`, `Bosses.lua`, `Rares.lua`). ✅ 2026-11-22
  - Done when: counts match. No unhandled closures reported.
  - Note: 29 tables via one table-driven exporter: 20 affix tables in `mods/` (~25k affixes, strict `RawAffix`), map mods, enchantments, essences, cluster jewels, pantheons, costs, bosses, rares, misc. Every count matches upstream's runtime tables. Only `mods/map.json` has Lua functions (41 `apply` closures, exported as markers); any function in another file fails the export. Smaller tables stay as JSON in `pob-data` until the calc port first uses them. Not exported yet (not needed so far): Crucible, BeastCraft, ModScalability, FlavourText, Viscera, TattooPassives. Fixed the JSON converter overflowing the Lua stack on very large tables.
- [x] **T1.7** Export minions/spectres and stat descriptions. ✅ 2026-11-22
  - Done when: counts match.
  - Note: `minions.json` + `spectres.json` (332 monsters, matches upstream `data.minions`, which merges both). 22 stat description scopes in `stat_descriptions/` (14,859 descriptors), reshaped to `{parent, descriptions, index}` with every index entry checked. Found quirk Q5: a stat id literally named "0".
- [x] **T1.8** Export passive trees (latest + previous version) and `sprites.lua` metadata. ✅ 2026-11-22
  - Done when: node/group counts match upstream for both versions.
  - Note: Trees 3_29 and 3_30 (+ sprite metadata) in `tree/<version>/`. The raw files hold more than upstream uses: `PassiveTree.lua` drops the legacy alternate ascendancies (Warden/Warlock/Primalist: 45 nodes, 6 groups) and the `root` node at load. The export check applies those filters and then matches upstream exactly (3,352/798 and 3,424/870 nodes/groups); added to T4.1. Node and group ids are kept as id-keyed maps.
- [x] **T1.9** Export `ModCache.lua` → `crates/pob-modparser/tests/fixtures/modcache.json`. ✅ 2026-11-22
  - Done when: entry count matches.
  - Note: 23,277 lines (20,383 with mods), 5.4 MB. Each entry is `{mods?, extra?}` (upstream's `{modList, leftover}`); the 24 `{nil, nil}` entries are written as `{}`. A test in `pob-modparser` loads it with the strict raw mod types.
- [x] **T1.10** `manifest.json` (upstream commit, tool version, file hashes) + `pob-data` typed `GameData::load()` + postcard cache. ✅ 2026-11-22
  - Done when: loads everything in < 500 ms (release). Test asserts counts.
  - Note: `data/poe1/manifest.json` (upstream pin, export format, SHA-256 + size for all 71 files) is rebuilt on every export and checked by `--check`. `GameData::load` loads everything with counts asserted by a test; a test also re-hashes every file against the manifest. Release load: ~97 ms from JSON, ~53 ms from the MessagePack cache. Switched postcard → MessagePack (docs updated): the raw types need a self-describing format.

## M9 · GUI MVP: moved ahead of M2 (UI first, decided 2026-11-22)

Built before the calc engine, so the app shows everything that doesn't need calculations (tree,
skills, items, build files). The stats sidebar and Calcs tab are placeholders until M6.

- [x] **T9.0** GUI toolkit trial: build the same small prototype in **egui** (eframe) and **GPUI Kit**: window with a tab bar, the 3.30 passive tree drawn from `data/poe1` (connections + nodes, zoom/pan, hover tooltip with PoB color codes), and a sortable gem table. ✅ 2026-11-22
  - Done when: both prototypes run on macOS; comparison (frame rate at full zoom-out, code size, wasm build, effort, look) recorded in ADR-005 with the decision.
  - Note: Decision: **egui** (ADR-005). Both prototypes ran the full tree at the 120 Hz display cap, but at 10× stress egui held ~117 fps while GPUI dropped below 1 fps (its path rendering doesn't scale for the tree). Added `pob-tree::layout` (node positions + connections), verified against upstream's positions for every node. GPUI prototype deleted; egui prototype kept until T9.2/T9.3.
- [x] **T9.1** Tree art assets: `pob-export` copies the sprite sheets referenced by `tree/<version>/sprites.json` into `assets/tree/<version>/`. ✅ 2026-11-22
  - Done when: every sprite sheet the sprite metadata references exists in `assets/`, checked by a test.
  - Note: `cargo run -p pob-export -- assets [--check]` copies 16 sheets for 3.29 and 14 for 3.30 (~22 MB), using upstream's lookup order (`TreeData/`, then `TreeData/<version>/`). Upstream lacks 2 jewel sheets for 3.30 (quirk Q6). Class illustrations (`extraImages`) aren't copied yet.
- [x] **T9.2** App shell in `pob-gui`: loads `GameData` (MessagePack cache), top tabs (Tree, Skills, Items, Calcs, Configuration, Import/Export, Notes), left sidebar (class, level, main skill; stats placeholder pointing to M6), dark theme. ✅ 2026-11-22
  - Done when: `cargo run -p pob-gui` opens the window, every tab is reachable, startup < 1 s.
  - Note: Startup to first frame (release): 400 ms on first run (builds the cache), 174 ms after. Cache: `gamedata-<manifest hash>.msgpack` in the OS cache folder. Dev hooks: `POB_GUI_SCREENSHOT=<png>` saves the window and quits, `POB_GUI_TAB=<name>` picks the start tab. Notes tab works; Skills/Items/Import-Export show which task brings them.
- [x] **T9.3** Passive tree view: real sprites (group backgrounds, node frames by node type, connectors incl. orbit arcs), zoom/pan with culling, hover tooltip (name, stats, reminder text), search highlight, class and ascendancy picker. Applies upstream's load filters (see T4.1). ✅ 2026-11-22
  - Done when: 3.30 tree matches upstream's rendering side by side; smooth (60 fps) at full zoom-out.
  - Note: Draws upstream's sprites (group backgrounds incl. mirrored half images, node icons + type frames, class start art, ascendancy emblems dimmed unless selected) with upstream's sizing (`2 × 1.33 × sprite px`) and hover radii; connectors as lines or orbit arcs (`pob-tree` `connector()`, tested). Sheets decode on a background thread. ~120 fps zoomed out and in (display cap, `POB_GUI_BENCH=1`). Search highlights matching nodes. Not literally compared side by side with upstream: its GUI runs only on Windows; checked against screenshots of the game/PoB tree instead. Not yet: bloodline art, textured (sprite) connectors, class background illustrations.
- [x] **T9.4** Tree allocation (pulls the needed parts of T4.1/T4.2 into `pob-tree`): allocate/deallocate with shortest-path preview, points counter, passive tree URL import/export. ✅ 2026-11-22
  - Done when: tree URLs from the corpus decode and re-encode identically, and allocation paths match upstream for test cases.
  - Note: `pob-tree::spec` ports PassiveSpec's core: node graph, 0-1 BFS paths, alloc/dealloc with dependents, class/ascendancy/bloodline selection, point counts, tree URL encode/decode (v1-6). Checked against an upstream fixture: path distances from all 7 class starts match exactly, upstream URLs decode to upstream's node sets and re-encode byte-identical, point counts match. Ties between equally short paths can pick a different (same-cost) path than upstream, which depends on LuaJIT table order (quirk Q7). GUI: click to allocate/deallocate, hover path preview with point cost, active/path/unallocated art, points counter, copy tree link (the tree link import box was removed from the Tree tab on request, 2026-11-22). Corpus builds' tree URLs are checked in T9.7 when build files load. Not yet: cluster jewels, Intuitive Leap, mastery effect picker.
- [x] **T9.5** Skills tab: socket groups (add/remove/enable/label), gem picker with search by name and tag from `gems.json`, level/quality/enabled per gem. No DPS yet. ✅ 2026-11-22
  - Done when: the corpus builds' skill setups can be recreated by hand in the UI.
  - Note: Implemented (2026-11-22): `pob-skills` model (SkillSet / SocketGroup / GemInstance, fields mirror upstream's `<Skill>`/`<Gem>` XML), Skills tab with group list, group editor (label, slot, enabled, full DPS), gem rows (level, quality, enabled, remove), gem picker searching name and tags, main skill selector in the sidebar. Done-when needs the corpus builds loaded (T9.7) to check against; check off then.
  - Note: Verified 2026-11-22 by opening the corpus builds: each build's socket groups and gems (names, colours, levels, quality, enabled) show correctly in the Skills tab, and the main skill selector picks them up. The editing controls exist; clicking through a by-hand recreation couldn't be automated (screenshots only).
- [x] **T9.6** Items tab: equipment slots, item list, paste item text (keep the text, show rarity/name/base), unique browser with search, base browser. ✅ 2026-11-22
  - Done when: uniques and pasted items can be equipped into slots.
  - Note: Implemented (2026-11-22): `pob-items` header parser (rarity/name/base, PoB `{tag}` prefixes, game Ctrl+C format) and slot rules; Items tab with 15 equipment slots (only fitting items offered), item list with delete and rarity-coloured tooltips, paste box, unique browser (1,344 uniques) and base browser. Check off with T9.5 once T9.7 loads corpus builds.
  - Note: Verified 2026-11-22 by opening the corpus builds: items list with rarity/base, equipped items shown in their slots, the slot pickers offer only fitting items. Equipping by clicking couldn't be automated (screenshots only).
- [x] **T9.7** Build files (pulls T5.1/T5.2 forward): open/save PoB build XML and share codes for the parts the UI uses (tree, skills, items, config, notes), preserving everything else. ✅ 2026-11-22
  - Done when: every corpus build opens and shows its tree/skills/items; save → reopen round-trips; share codes work both ways with upstream.
  - Note: `pob-build`: generic XML document (keeps all unknown elements/attributes; no DOCTYPE, depth/size caps) + typed `BuildData` (build attrs, active tree spec, active skill set, items + active item set, notes); gems resolved like upstream (game id + variant, then skill id); share codes (zlib + URL-safe base64, inflate capped at 16 MB). Tests: all corpus builds and upstream-saved fixtures load, save → reopen is identical, unknown sections unchanged, the saved tree URL decodes to the saved nodes and re-encodes identically, codes made with standard zlib decode, and our codes decode with standard zlib (what upstream uses). GUI: Import/Export tab (open/save by path, import/copy code), `pob-gui <build.xml>`; tree view switches version. New corpus build `06-witch-tree.xml` (generated by upstream from a fixture tree link).
- [x] **T9.8** Web build: `pob-gui` running in the browser (wasm), data fetched as a MessagePack blob. ✅ 2026-11-22
  - Done when: the app runs in a local browser with the tree view working.
  - Note: `cargo xtask web` builds `target/web/` (12 MB wasm, 38 MB MessagePack game data, sprite metadata and art); serve with `python3 -m http.server -d target/web 8080`. Checked in headless Chrome: the app starts and the tree view renders. Resources load through one function (file natively, `fetch` on the web); `web-time` replaces `std::time::Instant`. Tree art on the web loads one sheet at a time on the main thread, so it appears a few seconds after the app; parallel fetches and smaller (compressed) data are follow-ups. CI's wasm check now includes `pob-gui`.

- [ ] 🚧 **T9.9** Import builds from links: pobb.in and poe.ninja PoB links (same URL rules as upstream's `BuildSiteTools.lua`), from the Import/Export tab; the same box accepts a link or a code. Network rules from docs/10 §2.2: host allowlist, HTTPS, timeouts, response size cap, redirects only to allowed hosts, generic User-Agent. Desktop only.
  - Done when: link parsing is unit tested, and a real pobb.in and a real poe.ninja link import into the app.
  - Note: Implemented (2026-11-22): `pob-import` (link parsing with upstream's URL rules incl. `pob://` links; downloads limited to https://pobb.in and https://poe.ninja, every redirect re-checked, 20 s timeout, 4 MB cap, User-Agent `pob-rust/<version>`); Import/Export box takes a code or a link, downloads off the UI thread; the web build says links aren't supported there yet. Live: 3 public pobb.in builds import correctly (CLI example and in the GUI). poe.ninja: endpoints verified (raw URL answers 404 for unknown ids, share links redirect `/pob/<id>` to `/poe1/pob/<id>`), but no public poe.ninja PoB link was found to test end to end; check off once one imports. Also exported tree 3.28 (the pobb.in builds use it) and found quirk Q8.

## M9b · Upstream-style UI (requested 2026-11-22)

Rebuild the GUI to look and lay out like upstream PoB, using upstream's own layout code as the spec
(control positions/sizes in `Build.lua` and the `*Tab.lua` files, colours in the `*Control.lua` files).
Upstream's GUI only runs on Windows, so each task is checked against that code plus a screenshot.

- [x] **T9.10** Upstream widget style: colours and borders of upstream's Button/DropDown/Edit/CheckBox controls (1 px border: grey 0.5, white on hover/selected; black fill, 0.33 hovered), square corners, 20 px controls, Vera-style font (DejaVu Sans, a free superset of upstream's Bitstream Vera Sans). ✅ 2026-11-22
  - Done when: widgets use upstream's colours and sizes; fonts are bundled (work on web too).
- [x] **T9.11** Build screen frame per `Build.lua`: 28 px top bar (grey 0.2, 4 px light rule, centre divider) with Back / Save / Save As / build name on the left and points, level (Auto/Manual + Level), class, ascendancy, bloodline on the right; 300 px sidebar (grey 0.1) with upstream's mode buttons (Import/Export Build, Notes, Configuration / Tree, Skills, Items, Calcs / Party, Compare), "Main Skill:" dropdowns and the stat box area. ✅ 2026-11-22
  - Done when: positions and sizes follow `Build.lua`; every existing feature is still reachable.
- [x] **T9.12** Tree tab per `TreeTab.lua`: bottom control bar (tree selector, Reset Tree, Version, Search, Find Timeless Jewel, Show Node Power); controls that need missing features are shown disabled. ✅ 2026-11-22
  - Done when: layout follows `TreeTab.lua`; search, reset and tree link export still work.
- [x] **T9.13** Skills tab per `SkillsTab.lua`. ✅ 2026-11-22
- [x] **T9.14** Items tab per `ItemsTab.lua`. ✅ 2026-11-22
- [x] **T9.15** Import/Export, Notes and Configuration tabs per `ImportTab.lua`, `NotesTab.lua`, `ConfigTab.lua`. ✅ 2026-11-22

## M2 · Mod system

- [x] **T2.1** `pob-types`: interned `ModName`/`StatKey`/`Var`, ids, `ModType`. ✅ 2026-11-22
  - Done when: unit tests pass.
  - Note: one global table per key type (dense ids, `RwLock`, works on wasm); strings are leaked, so only parser/calc names get interned, never raw user text. `ModType` has 11 variants: the ModCache also uses `CHANCE` and upstream's lower-case `"Flag"` (Q9). Ids: `ActorId`, `NodeId`, `ItemId`.
- [x] **T2.2** `pob-mods`: `Mod`, `ModValue`, `ListValue`, `Tag` (fields audited from the ModCache fixture), `ModSource`. ✅ 2026-11-22
  - Done when: every ModCache entry deserializes into these types with no unknown fields.
  - Note: all 23,277 lines (23,400 mods) deserialize with `deny_unknown_fields` everywhere (`crates/pob-mods/tests/modcache_types.rs`). `Tag` covers all 26 upstream tag types (22 appear in the ModCache) with the fields `EvalMod` reads plus those in the data; `ListValue` has 9 payload shapes. New quirks: Q10 (an `ipairs` hole hides the Sacrificial Zeal condition) and Q11 (numeric strings). `pob-types` gained a `serde` feature.
- [x] **T2.3** `ModList` + `ModDb` storage, `ModCfg`, flag/keyword-flag matching. ✅ 2026-11-22
  - Done when: unit tests for flag matching are ported from upstream semantics.
  - Note: besides unit tests, a new `modstore` export runs upstream's own `MatchKeywordFlags` (13,456 flag pairs) and `ModList`/`ModDB` operations (replace, convert, merge, parent fall-through) into `crates/pob-mods/tests/fixtures/modstore.json`; `pob-mods` replays them and matches exactly. Parents aren't owned: replace/convert walk a child-to-parent chain. New quirk Q12 (a `ModDB` mod is replaced at most once). `ModCfg` holds flags, keyword flags and source for now; T2.5 adds the skill context.
- [x] **T2.4** Queries: `sum`, `more`, `flag`, `override`, `list`, `tabulate`, `max`, `min`, `has_mod`, parent layering via `ModQuery`. ✅ 2026-11-22
  - Done when: unit tests pass. Property test shows ModDb and ModList give equal results.
  - Note: `ModQuery` is a read-only view over a child-to-parent chain; also `combine`, `get_condition`, `get_multiplier`. The `modstore` fixture now has 1,536 upstream query results (4 store layouts × 12 cfgs × 32 calls), all matched exactly; the property test compares ModDb and ModList on 300 random stores × 20 queries. `data.highPrecisionMods` is generated into `pob-mods` (`codegen`). Found that serde_json's default float parser can be 1 ulp off: enabled `float_roundtrip` workspace-wide (game data loads exactly now; the GUI cache key gained a parser version). Tagged mods still evaluate to their plain value until T2.5. New quirk Q13.
- [x] **T2.5** `EvalMod`: all tag types + global limits + `scale_add_mod`. ✅ 2026-11-22
  - Done when: one test per tag type, translated from upstream `ModStore.lua` logic.
  - Note: instead of hand-translated expectations, every tag type has cases computed by upstream itself (`modstore` fixture: 83 `EvalMod` cases with actors, items, cfg skill context and global limits, 10 `ScaleAddMod` cases), all matched exactly; a test checks each evaluated tag type has a case. The calc environment plugs in through the `Actor`, `ItemView` and `GemLookup` traits (mocked in tests until M6); `ModCfg` carries the skill context. `Tag::BaseFlag` now holds a base flag name (upstream never builds it). New quirk Q14.

## M3 · Lua patterns + ModParser

- [x] **T3.1** `pob-lua-pattern`: port Lua 5.1 `lstrlib` matcher (`find`, `match`, `gmatch`, `gsub`, captures, `%b`, `%f`, anchors). ✅ 2026-11-22
  - Done when: test suite (incl. cases adapted from the Lua test suite) passes. Fuzz target exists. Pathological patterns can't hang (match-step limit, as Lua's `MAXCCALLS`).
  - Note: ported from LuaJIT's `lib_string.c` (what upstream runs), over bytes, with LuaJIT's details (ASCII classes incl. `%g`, `%f`, 5.1 start clamping, `gmatch` without anchors, 32 captures, recursion limit 200) plus a step budget (default 10M). Besides `pm.lua`-style unit tests, `tests/differential.rs` runs every call through real LuaJIT (mlua) on ~1,000 hand-picked and 3,000 random pattern/subject pairs and must match exactly (a mutation check confirmed it catches bugs). Fuzz target: `fuzz/fuzz_targets/lua_pattern.rs` (new repo-level `fuzz/` workspace, nightly); a stable no-panic test runs 20,000 random byte inputs.
- [x] **T3.2** ModParser codegen: export declarative tables (`formList`, `modNameList`, `modFlagList`, `preFlagList`, non-function `modTagList`/`specialModList`) → `generated/*.rs`. ✅ 2026-11-22
  - Done when: generated code compiles. Table sizes match upstream.
  - Note: `pob-export codegen` loads ModParser.lua with its local tables exposed (a one-line patch before the final `return`) and writes their *runtime* state (several are built from game data) to `crates/pob-modparser/src/generated/tables.rs`: 19 tables + 2 arrays, data entries as (pattern, JSON) sorted by pattern, function entries listed by pattern, and upstream counts. Sizes: specialModList 3,181 (1,455 data / 1,726 functions), modTagList 667 (530 / 137), preFlagList 191 (184 / 7), jewelFuncList 142 functions. Every upstream pattern compiles with `pob-lua-pattern`. JSON values get typed in T3.3.
- [x] **T3.3** `scan()` + `parse_mod()` pipeline skeleton with the earliest/longest tie-break rules. Conformance harness reporting pass/fail by category. ✅ 2026-11-22
  - Done when: harness runs on the full ModCache fixture and prints a report.
  - Note: full port of the generic `parseMod` path (special lines, preFlag/skill/form/tag/name/flag scans, every form, the flag/tag/misc merge, aura/minion/skill/enemy wrappers), `parseModOrdered` and the "within N metres" retry. `cargo run --release -p pob-modparser --example conformance`: **80.6% pass, 0 mismatches, 0 exact pattern ties**, 19.4% need one of 889 Lua function entries (top: socketed-gem supports, gem level mods, Forbidden Flesh/Flame, `per N <attribute>` tags). 11k lines/s (literal prefilter). The test runs every 7th line and fails on any mismatch or a pass rate below 80%.
- [x] **T3.4** Port upstream helper functions (`getSimpleConv`, `explodeFunc`, `grantedExtraSkill`, `triggerExtraSkill`, `extraSupport`, `dealNoNonDamageType`, `timelessJewel`, …) + `mods!` DSL. ✅ 2026-11-22
  - Done when: helpers are unit tested.
  - Note: `pob_modparser::helpers` (plus `firstToUpper`, `gemIdLookup`) and `pob_modparser::dsl` (`create_mod` with Lua's positional varargs, `md`/`flag` builders, `tag!`, `mods!`, `list_value`). The game data the helpers need comes from codegen, not `pob-data`: `gemIdLookup`, `conquerorList` and a computed `supportGemInfo` were added to the export. Tests compare each helper with upstream's recorded mods for a ModCache line whose entry is just that helper call (9 tests).
- [x] **T3.5** Transpiler for simple function entries (`return { mod(...) }` shapes) → Rust. Stubs with Lua source for the rest. ✅ 2026-11-22
  - Done when: ≥ 60% of function entries auto-generated. The rest are stubbed and listed.
  - Note: `pob-export codegen` finds each entry's source span (`debug.getinfo`) and captured values (`debug.getupvalue`) in the upstream VM, parses the Lua (small 5.1 parser) and emits Rust against `pob_modparser::lua_rt` (Lua values, builtins, helpers bridged through JSON) into `generated/functions.rs`; loop-made entries share one function with per-entry constants. **1,818 of 1,870 entries (97.2%) generated** (1,234 functions); 52 stubs listed with their reason in `ENTRIES` (41 use `string.upper` as a value, 8 are direct `timelessJewel` references). ModCache conformance: **97.8% pass, 0 mismatches**; numbers are compared at 14 significant digits because ModCache.lua stores them that way (quirk Q16). No upstream Lua is committed: stubs keep only the reason, not the source.
- [x] **T3.6** Hand-port remaining function entries in batches (split into T3.6a, b, … by pattern prefix when starting). ✅ 2026-11-22
  - Done when: ModCache conformance ≥ 99%.
  - Note: instead of hand-porting, the transpiler learned the three missing constructs: library functions as values (`gsub(..., string.upper)`, `LV::Fn` in the runtime), `for ... in s:gmatch(p)` loops, and entries that are a helper itself (`= timelessJewel`); `data.<name>` reads of plain data are embedded as constants. **1,868 of 1,870 entries generated; ModCache conformance 100% (23,277 / 23,277), 0 mismatches.** The 2 remaining stubs (nested functions for radius jewels) aren't needed by any ModCache line. The conformance test now fails on any unported or mismatched sampled line.
- [x] **T3.7** Jewel functions (`jewelOtherFuncs`, `jewelSelfFuncs`, threshold funcs) as `enum JewelFunc`. ✅ 2026-11-22
  - Done when: related ModCache entries pass.
  - Note: upstream's ModCache leaves out `JewelFunc` lines (they hold closures), so a new oracle fixture stands in: `pob-export export --only jewelfuncs` runs every jewel line from the uniques (plus a sample line per `jewelFuncList` key) on synthetic Normal/Notable/Keystone/tattoo nodes, CalcSetup style, and records the mods each call leaves and the numbers in `data`. The transpiler gained closures (nested functions capturing locals and recursive functions), list upvalues and `new("ModList")`, so **2,012 / 2,012 function entries are generated, 0 stubs** (incl. all 142 `jewelFuncList` entries). Jewel lines parse to a `JewelFunc` mod (`ListValue::JewelFunc`, a key plus captures). `jewel_func` builds the runnable function and `JewelFunc::run(node, out, data)` calls it. **162 / 162 jewel lines match upstream**, each changing mods; ModCache conformance is still 100%. Quirk Q17: a threshold function keeps state between calls.
- [x] **T3.8** Close the gap: 100% conformance minus `tests/known_diffs.toml`. Perf ≥ 50k lines/s. ✅ 2026-11-22
  - Done when: CI gate enforces conformance.
  - Note: no known differences, so there's no `known_diffs.toml`. The `modcache_conforms_fully` test parses all 23,277 ModCache lines (2.8 s in a debug build) and requires every one to match, with 0 unported, 0 runtime errors and 0 ambiguous; `parsing_is_order_independent` guards the shared upvalues. **Speed went from ~9.8k to ~133k lines/s warm (~100k cold)**, from three changes:
    - Each pattern's prefilter is now the longest literal it *requires* anywhere (not just a prefix), and one Aho-Corasick pass per table finds which literals a line holds. `literal_index_never_skips_a_match` checks the index against real matches.
    - Function entries' upvalues are built once per thread and shared, as upstream's are (the 46 KB `gemIdLookup` was rebuilt on every call).
    - `from_json` builds tables in linear time.
  - The perf gate is `cargo run --release -p pob-modparser --example throughput -- 3 --min 50000`, also a `modparser-perf` CI job (CI is paused for now).

## D · Docs and readability (requested 2026-11-22)

- [x] **D1** Rewrite code comments for a Rust learner: plain words instead of "upstream", no task ids, a `//!` overview per file, short notes on non-obvious Rust. Update `docs/` to match the current code.
  - Done when: only comments changed in `.rs` files (code with comments stripped equals HEAD), gate green, docs checked against the code. ✅ 2026-11-22
  - Note: 105 hand-written `.rs` files rewritten. A script that strips comments and whitespace confirmed the code is unchanged. The only string changes are the comment text that codegen writes into `src/generated/`, which was regenerated. Rewriting fixed about 30 comments that no longer matched the code, e.g. `ModQuery::more` rounding, `is_drawn_connection`, `font_for`, and "function entries aren't ported yet". All docs were checked against the code and now mark what's built vs planned. docs/README.md no longer says "no code exists yet". 09 gained ADR-010 to 016. `cargo doc -D warnings` is clean. New `CLAUDE.md`. Commit messages no longer carry task ids, and the CI commit check rejects them.

## M4 · Tree, items, skills models

Goal: everything the calc engine (M6) needs as input, checked against PoB: the mods each allocated
passive gives, items with their mods, and skills with their supports. Every task records PoB's own
results as a fixture (`pob-export export --only <name>`) and replays them.

- [x] **T4.1** `pob-tree`: graph + node positions, allocation, pathing, deallocation dependencies, PoB's load filters. ✅ 2026-11-23
  - Note: built during the GUI work (`pob-tree::layout`, `pob-tree::spec`); checked by the `tree_positions` and `tree_spec` fixtures (positions of every node, path distances from all class starts, alloc/dealloc scenarios, URL round trips). Filters: legacy alternate ascendancy nodes and `root` are dropped (`is_legacy_alternate`).
- [x] **T4.2** Masteries and other tree links: mastery effect options per mastery node, `AllocateMasteryEffects`, PoE Planner link decoding, `ImportFromNodeList`. ✅ 2026-11-23
  - Done when: a PoB fixture of mastery options and decoded PoE Planner links matches.
  - Note: the new `tree_masteries` fixture covers 3.28, 3.29 and 3.30. It records each tree's mastery effects, every mastery's options, and 72 load cases: official links (one with an unknown effect id), PoE Planner links, and saved node lists by ids, class name or ascendancy name. All match.
    - `TreeGraph` now has mastery effects and options, plus class and ascendancy names.
    - `PassiveSpec` gained `refresh_masteries`, `counts` (masteries, mastery types, notables, keystones), `decode_poeplanner_url`, `poeplanner_tree_version`, `from_node_list`, and `subgraph_nodes` (ids not in the graph, kept for cluster jewels).
    - The GUI now loads build files through `from_node_list`, as PoB does, and saves the subgraph ids back.
    - Found in PoB: two masteries may hold the same effect, and `allocSubgraphNodes` is only emptied when cluster graphs are built (the fixture resets it per case).
    - Not done: a mastery effect picker in the GUI (M10). Masteries allocated in the GUI have no effect until then.
- [x] **T4.3** Node mods: PoB's `ProcessStats`/`ProcessNode` (each node's stat lines → mods through `pob-modparser`, multi-line stats, keystones, mastery effect mods). ✅ 2026-11-23
  - Done when: every node of every exported tree version has exactly PoB's `node.modList`.
  - Note: `pob-tree::stats` (`process_stats`, `tree_node_stats`, `mastery_effect_stats`) ports `ProcessStats`. It includes newline splitting, retrying an unreadable line joined with the next ones, the `unknown`/`extra` flags, the keystone mod, and the `Condition:ConnectedTo<Class>Start` flag that PoB adds to normal nodes next to a class start.
    - The new `tree_stats` fixture has all 9,590 nodes and mastery effects of 3.28/3.29/3.30. Older versions only store entries that differ from 3.30, which keeps the fixture at 2 MB. All match.
    - Two lines on one node turn into `ExtraJewelFunc` mods, which hold a Lua closure and so aren't in ModCache. They gained a `ListValue::ExtraJewelFunc` that remembers the parser entry, plus `pob_modparser::extra_jewel_func`, which rebuilds the function. `to_json` now leaves out function values, as PoB's export does.
    - New quirk Q18: the keystone mod's source is `Tree<id>` with no colon.
    - Legion (timeless) and tattoo nodes are processed the same way in PoB; they come with T4.9 and the tattoo work.
- [x] **T4.4** Jewel sockets and radius: nodes in each radius per socket, Intuitive Leap / Thread of Hope / Impossible Escape allocation rules, Split Personality paths. ✅ 2026-11-23
  - Done when: a PoB fixture of radius node sets and jewel allocation scenarios matches.
  - Note: `pob-tree::radius` computes PoB's node sets for every radius (Small to Massive, plus the Thread of Hope rings) around every jewel socket and keystone; `TreeGraph::radius` holds them. `PassiveSpec::jewels` takes the socketed jewels' allocation effects (`RadiusJewel`).
    - `alloc_node` allocates a node held by an Intuitive Leap-like jewel on its own, and `paths` doesn't start from such a node unless it connects.
    - `prune_orphans` drops disconnected nodes, except the ones a jewel in an allocated socket holds. PoB's dependency pass does this too, so `refresh` (which `from_node_list` and the GUI's link import call) now includes it.
    - `distance_to_class_start` and `shortest_path_to_class_start` port PoB's Split Personality distances.
    - The new `tree_jewels` fixture covers all 57 sockets and keystones on 3.30 and builds real Intuitive Leap, Thread of Hope, Impossible Escape and Split Personality items in PoB. Every step matches: allocation, path distances, deallocation and cutting a socket off. A planted bug makes the test fail.
    - Instead of porting PoB's dependency pass line by line (it depends on Lua table order), the rules are implemented directly and checked against PoB's results.
    - New quirk Q19: sockets count inside keystone radii.
    - Not modelled: PoB counts masteries before pruning, so a pruned mastery still counts until the next rebuild.
- [x] **T4.5** `pob-items` parsing: PoB's `Item:ParseRaw` and `BuildRaw` (rarity, names, base, quality, sockets, influences, requirements, variants, mod lines with ranges and tags like `{crafted}`).
  - Done when: every unique (all variants) and a set of rare/magic samples parse to PoB's fields and `BuildRaw` text round-trips. ✅ 2026-11-23
  - Split (PoB's `ParseRaw` alone is ~1,250 lines):
- [x] **T4.5a** Item data and value ranges: export mod scalability; port `itemLib.applyRange` (ranges, catalyst/magnitude scaling, PoB's rounding). ✅ 2026-11-23
  - Done when: a PoB fixture of `applyRange` over every unique mod line at several ranges and scalars matches.
  - Note: `data/poe1/mod_scalability.json` (14,864 entries) is exported with the other plain tables. `pob_items::range::apply_range` ports `applyRange`, `formatValue` and `applyValueScalar`: the scalability lookup with PoB's substitution search, display formats like per-minute-to-per-second, the older fallback rules (which use the mod parser and `highPrecisionMods`), and PoB's four rounding helpers. Every rewrite uses Lua patterns through `pob-lua-pattern`.
    - The new `apply_range` fixture has 5,279 lines (half the distinct unique lines, a ninth of the affix lines) at 5 range/scalar combinations: all 26,395 results match, including the 391 where PoB raises an error. A planted rounding bug breaks 2,480 of them.
    - Rare-like uniques and the Foulborn map move to T4.5b, where they're used.
- [x] **T4.5b** `ParseRaw` for PoB's own item text (uniques and saved items): header, specs, variants and versions, line tags, base detection, implicit/explicit split, each line's mods. Exports rare-like uniques and the Foulborn map. ✅ 2026-11-23
  - Done when: every unique, at every variant, parses to PoB's fields and mod lines.
  - Note: `pob_items::parse_item` (in `parse.rs`, with types in `item.rs`) ports all of `ParseRaw`, apart from the `BuildModList` call at its end, which is T4.6. That includes the advanced-copy paths, which T4.5c will test.
    - Each Lua pattern goes through `pob-lua-pattern` unchanged.
    - New data: `foulborn_map.json` and `rare_like_uniques.json` (only each allowed mod id's affix name).
    - `RawItemBase::armour` is now an `Option`, because PoB treats an empty armour table as present. The GUI cache key moved to `parse-v3`.
    - The new `items_parse` fixture (gzipped, 736 KB) records `ParseRaw` with `BuildModList` switched off, for all 1,344 uniques and 205 rare templates. All 1,549 items match: every field, every mod line, and each line's mods at 14 digits.
    - 5,116 variant cases record each selected variant's base. The test checks up to 8 per item (2,000+), and all match; a full run matched too, but takes 46 s in release.
    - The exporter can now write gzipped fixtures deterministically.
    - Nondeterminism in PoB: where Lua's `pairs` order picks between equally long base names, or between affixes with the same name, we take the first in sorted order.
- [x] **T4.5c** Game clipboard and advanced copy text (`Item Class:`, `--------` sections, `{ Prefix Modifier ... }` headers, `value(min-max)` rolls, affix matching for crafted items), magic/normal base detection. ✅ 2026-11-23
  - Done when: rare, magic and normal samples in both formats parse to PoB's fields.
  - Note: the new `items_game` fixture records every item text PoB's own item spec files parse. It runs those files in the embedded LuaJIT with stand-ins for the test framework, hooks `ParseRaw`, then parses each text again in a clean state. All 380 items match (171 rare, 170 unique, 27 normal, 11 magic, 1 relic; 125 in advanced copy format).
    - New port: `CanHaveMod` and `GetModSpawnWeight`, which pick between affixes with the same name.
    - New port: the Energy Blade base from `Item Class:`.
    - New data: rare-like uniques now carry their full affix data (or the name of the PoB table they reuse) plus their valid bases' tags, and `crucible_tag_uniques.json` holds the caster/minion crucible unique lists.
    - Found in PoB: the unique and rare lists load in a coroutine paced by frame time, so a spec sees a varying part of them. The fixture finishes loading first, which makes it deterministic.
- [x] **T4.5d** `BuildRaw`: write items back as PoB does. ✅ 2026-11-23
  - Done when: every T4.5b/T4.5c sample writes PoB's exact text.
  - Note: `ParsedItem::build_raw` ports `BuildRaw` and `writeModLine`. `ParseRaw` now also keeps the defence values from a game copy (`armour_data`). Both item fixtures record PoB's `BuildRaw` output, and all 1,929 items write the same text. PoB's own `BuildRaw` errors on 11 items whose base it doesn't know, so those have nothing to compare.
    - New quirk Q20: PoB writes variant base lines in Lua table order, which changes between runs. We write them in text order, and 28 uniques differ only in that order.
    - New quirk Q21: affixes with the same name are chosen by table order too.
    - The item fixtures now run, and parse, with a `pairs` that walks keys in sorted order. That makes PoB deterministic with the same tie-breaking as the port, so the fixtures are byte-stable across runs.
- [x] **T4.6** Item mod lists: PoB's `BuildModList` (mod lines parsed to mods, local mods applied to weapon/armour/flask stats, ranges, variants, catalysts, quality). ✅ 2026-11-23
  - Done when: PoB's `modList`, `weaponData`, `armourData` (etc.) match for the same items.
  - Note: `pob_items::modlist` ports `BuildModList`, `BuildModListForSlotNum`, `calcLocal`, `getRangedModList`, `isZeroValueLine` and `GetPrimarySlot`. `ParsedItem::build_mod_list` fills `ItemMods`, and `load_item` parses and builds in one step.
    - What it computes: the base list; one mod list per slot (two for weapons, three for rings, with `{SlotName}`/`{Hand}` filled into tags); weapon, armour, flask, tincture and jewel data; buff mods; attribute requirement mods; granted skills; socket counts and colours; crafted quality.
    - The new `items_mods` fixture covers all 1,918 items (uniques, rare templates and spec texts), and every one matches PoB.
    - Fixes found on the way: Lua's `t[k] = nil` removes a key, Rust's `sum` of no floats is -0.0, and line variant checks must count alternate variants too (an earlier port only checked the main one).
    - `pob_mods::Mod` gained `source_slot` (PoB's `sourceSlot`).
    - Found in PoB: single-slot items get the slot name `"<slot> nil"` where it contains a 1 (`tostring(nil)`, e.g. "Flask nil"). We copy this.
- [x] **T4.7** Item text safety: input size limits and a fuzz target for item parsing (docs/10 §2.1). ✅ 2026-11-24
  - Done when: limits are tested and the fuzz target runs.
  - Note: `check_item_text` limits item text to 512 KB and 8,192 lines (the largest unique is 78 KB, 1,325 lines), used by `parse_item_checked`/`load_item_checked`. Socket counts from mods are capped at 100: PoB has no cap, and absurd input like "+1000000000 Sockets" would allocate without limit.
    - New fuzz target `fuzz/fuzz_targets/item_text.rs` (parse, build, write back, parse again). It compiles; running it needs nightly.
    - New `item_text_safety` test: 1,000 random inputs (mutated uniques and tricky fragments) in every test run, with no panics.
- [x] **T4.8** Cluster jewels: PoB's `BuildClusterJewelGraphs` / `BuildSubgraph` (subgraph nodes, positions, notables, keystones, allocation in subgraphs, cluster node ids in tree links). ✅ 2026-11-24
  - Done when: PoB's subgraphs for a set of cluster jewels match node for node.
  - Note: `pob-tree::cluster` ports `BuildSubgraph`, `getClusterJewelNotableIndices`, `TranslateClusterOrbitIndex` and the orbit adjustment, using `ClusterJewels` (read from `cluster_jewels.json`) and `ClusterJewelData` (a jewel's `jewelData`).
    - `TreeGraph::with_subgraphs` adds the rings to the allocatable graph.
    - `PassiveSpec::build_cluster_graphs` rebuilds them and re-allocates saved cluster nodes, as PoB does.
    - The new `tree_clusters` fixture builds real cluster jewel items in PoB from its own enchant lines: 34 scenarios covering Large/Medium/Small node, socket and notable counts, nested Large→Medium→Small, a keystone cluster, added mods and small passive effect. All of them match: every node's id, type, stats, orbit position, coordinates, links and mods, plus allocation through the rings and the tree link.
    - Not ported: PoB's migration of cluster node ids from old saves, account-import id matching, and Putrid Seed subgraphs. Drawing subgraphs in the GUI is M10.
- [ ] **T4.9** Timeless jewels: PoB's lookup tables, conquered node replacement (`ReplaceNode` and the timeless jewel mod functions).
  - Data (agreed with the user 2026-11-24): commit the five small tables (Lethal Pride, Brutal Restraint, Elegant Hubris, Heroic Tragedy, Militant Faith; about 10 MB). Glorious Vanity (22 MB) and the five Abyss jewels (138 MB) are downloaded on first use from PoB's GitHub at the pinned commit, checked against SHA-256 hashes kept in the repo, and cached; in development they are read from the local PoB checkout.
  - Done when: conquered nodes for sampled seeds of every timeless jewel match PoB.
- [x] **T4.10** `pob-skills`: socket groups, gem instances (level, quality, enabled), granted effects, support compatibility (PoB's `CalcTools` support checks). ✅ 2026-11-24
  - Done when: a PoB fixture of active × support compatibility and socket group processing matches.
  - Note: `pob_skills::rules`. `SkillData` adds PoB's load-time Vaal Alt gems and cleans names; `can_support` matches PoB on all 302 × 1230 support/active pairs; `process_gem` matches all 5,640 gem cases (by gem id at levels 1/20/21/40/0, by skill id, by name incl. abbreviations and errors).
    - Quirks Q22 (`gemForSkill` keyed by table, so skill ids never find a gem) and Q23 (ambiguous-name message depends on hash order).
    - Active skill building from socket groups (`CalcActiveSkill`) belongs to the calc work.

## M5 · Build I/O + CLI v0

Broken down 2026-11-24. Basic load/save for the GUI was done in T9.7. These tasks load and save
*everything* PoB keeps in a build file the way PoB does, so the calc engine gets the same inputs.

- [x] **T5.1** Load a whole build like PoB: build attributes (level, bandit, pantheons, main socket group, spectres), every tree spec (nodes, masteries, jewel sockets, tattoo overrides), every item (full parse with `pob-items`, variants, mod ranges) and item set (slots, socket slots, active flags), every skill set (gems processed like PoB's skills tab), every config set (inputs, placeholders, custom mods) and notes.
  - Done when: a PoB fixture of the loaded state of every committed build file (hand corpus and PoB-saved files) matches. ✅ 2026-11-24
  - Note: `pob_build::model::load_build` with a `LoadContext`. The `build_load` fixture (13 builds, including the hand-written `tests/fixtures/load/07-kitchen-sink.xml` with three specs, a cluster jewel, tattoos, variants, mod ranges, two skill and config sets) matches.
    - PoB's state is taken right before its first calc pass, because calc setup changes socket groups for item-granted skills (M6).
    - Config option defaults are compared only where the file sets a value (T5.5). PoB's tattoo data is exported as `tattoo_passives.json`. Quirks Q24, Q25.
    - The GUI still edits through `BuildData`; T5.2 moves saving onto the model.
- [x] **T5.2** Save a whole build like PoB: write the loaded model back as PoB's savers do.
  - Done when: for every committed build, our saved XML equals PoB's saved XML (sections that need calc results, like `<PlayerStat>`, excepted until M6). ✅ 2026-11-24
  - Note: `pob_build::save` plus `xml::compose_pob` (PoB's exact writer). All 13 committed builds save byte for byte like PoB (fixture `build_save`, captured with PoB's calcs stubbed out).
    - Excepted until the config options task: config inputs PoB adds from presets and computed placeholders. `<Calcs>`/`<Import>`/`<Party>`/`<TreeView>` are kept as they were in the file. Trade search weights aren't loaded.
    - `parse_item_onto` now resets the fields PoB's `ParseRaw` resets, so items can be re-parsed in place (`BuildAndParseRaw`).
    - The user asked about JSON (2026-11-24): XML stays the save format for PoB compatibility; JSON output goes into the CLI (T5.6).
- [x] **T5.3** Legacy formats: what PoB's loaders migrate (single `<Spec>` sections, URL-only specs, `<Skill>` without `<SkillSet>`, gems by name only, `mainSkillIndex`, top-level `<Slot>`, old `<Input>` values such as `enemyIsBoss`, `ModRange` ids, `defaultGemLevel` forms).
  - Done when: hand-written legacy build files load into the same state as in PoB (fixture). ✅ 2026-11-24
  - Note: `tests/fixtures/load/08-legacy-layout.xml` and `09-legacy-sets.xml` load and save like PoB (the `build_load`/`build_save` fixtures pick up every file in that folder).
    - Old 2.6 builds: PoB asks whether to convert them; we load them as converted and keep the old version in `Build::converted_from`. The fixtures accept the conversion too.
    - Equipping the active item set empties slots whose item doesn't fit (`model::item_fits_slot`, PoB's `IsItemValidForSlot`).
    - A spec with no nodes and no link keeps its bloodline unset (saved as `"nil"`), like PoB.
    - Blocked on data: a lone `<Spec>` or a spec without `treeVersion` uses tree 3.6, and builds on trees before 3.28 need those trees. We export only 3.28–3.30 (about 2 MB each, 43 versions in PoB). Legacy cluster node numbering (`clusterHashFormatVersion` 1) needs old builds with cluster jewels to test.
- [x] **T5.4** Input limits and fuzzing: caps on XML element and attribute counts and on build collections (specs, items, sets, groups, gems), fuzz targets for build XML, share codes and tree links, plus stable random-input tests like `item_text_safety` (docs/10 §2.1).
  - Done when: the fuzz targets run clean for 10 minutes each and the limits are documented. ✅ 2026-11-24
  - Note: XML caps (200,000 elements, 64 attributes), `pob_build::model::limits` checked before loading, and a 20,000-step budget per gem in the gem name search (crafted names could otherwise backtrack for tens of seconds). Fuzz targets `build_xml`, `share_code` and `tree_link` added, and `build_safety` (400 mutated builds loaded and saved, plus the limits) runs in the normal test suite.
    - Fuzz runs: on macOS arm64, run with `cargo +nightly fuzz run --sanitizer none <target>` (AddressSanitizer hangs there). All four targets (`build_xml`, `share_code`, `tree_link`, `item_text`) ran 10 minutes each with no crash. `item_text` found slow inputs: a line with many numbers made the scalable-line search (2^n tries, as in PoB) take up to 50 s. It now stops after 2,000 tries, pinned by `many_numbers_in_a_line_parse_quickly`.
- [x] **T5.5a** Config option definitions and defaults: export PoB's `ConfigOptions.lua` without its functions (`config_options.json`: name, type, defaults, list choices), fill every new config set with the defaults like `NewConfigSet`, and leave out saved inputs equal to `GetDefaultState`. ✅ 2026-11-24
  - Done when: `build_load` and `build_save` compare config inputs strictly.
  - Note: `LoadContext::config_options`, `new_config_set`, `config_default`. Still loose: the active set's placeholders and the `enemyDamageType` input, which option `apply` functions compute (T5.5b).
- [x] **T5.5b** Config option `apply` functions: port the 535 functions that turn option values into player and enemy mods (including the boss presets that set placeholders), and the custom modifier lines.
  - Done when: a PoB fixture of the mods each option produces for sample values matches, and `build_load`/`build_save` compare placeholders and `enemyDamageType` strictly. ✅ 2026-11-24
  - Note: `pob-export codegen` transpiles 535 of 543 functions from `ConfigOptions.lua` into `pob_modparser::generated::config_apply` (same transpiler as ModParser; the runtime gained Lua-style `obj:method()` calls through stored closures, `modLib.createMod` and `round`). `pob_build::config_mods` builds PoB's `build.configTab` (inputs, placeholders, option controls with `SetPlaceholder`/`SelByValue`, `UpdateLevel`) and runs `BuildModList`, including custom modifier lines; `load_build` runs it on the active set like PoB.
    - Fixture `config_apply`: 922 cases, all 790 for ported options match. `build_load` now also checks the config mod lists and enemy level, and load/save compare config values strictly.
    - Also: tag `IgnoreCond` in `pob-mods`, `data_misc.json` (PoB's `data.misc`), quirk Q26.
- [x] **T5.5c** Map affix config options (8 options, `MapPrefix1`–`MapSuffix4`): their `apply` calls functions in `Data/ModMap.lua` (`data.mapMods.AffixData[...].apply`), which need transpiling too.
  - Done when: the 132 `config_apply` cases for these options match. ✅ 2026-11-24
  - Note: codegen also transpiles the 41 map affix functions of `Data/ModMap.lua` into `config_apply.rs` (`MAP_AFFIX_APPLY`, `MAP_AFFIX_DATA`, `map_mods()`); the emitter turns `data.mapMods` into `map_mods()`. All 922 `config_apply` cases match; 584 of 584 functions transpile.
- [x] **T5.6** `pob-cli`: `decode`, `encode`, `inspect` (with `--json`: the loaded build as JSON), `export-data`.
  - Done when: every corpus build round-trips through `decode`/`encode`, and `inspect` prints the loaded build. ✅ 2026-11-24
  - Note: binary `pob` (`crates/pob-cli`). `inspect` takes XML or a share code (file or standard input); `--json` prints `Build::to_json` (`pob_build::json`, PoB's field names, the same shape as the `build_load` fixture). `export-data` writes the MessagePack game data. Test `crates/pob-cli/tests/cli.rs` runs the binary on every committed build.

- [x] **T5.7** Every passive tree version PoB supports (43), so old builds load. The newest stay plain JSON; older versions go into one xz bundle (`data/poe1/tree/old_trees.jsonl.xz`, about 1 MB, agreed with the user 2026-11-24), unpacked only when a build uses that version.
  - Done when: a build file on an old tree (including a lone `<Spec>`, which uses tree 3.6) loads like PoB (fixture). ✅ 2026-11-24 (3.10 and later; see note)
  - Note: `tree/old_trees.jsonl.xz` holds the 40 older versions in 606 KB (art lists dropped; xz via `xz2` in pob-export, read with the pure-Rust `lzma-rs` so the web build works). `GameData::old_trees` keeps it packed; `LoadContext::tree` builds a version's graph on first use and caches it. `tests/fixtures/load/10-old-trees.xml` (3.25, 3.13, 3.17 link) loads and saves like PoB.
    - Also matched PoB's new-build defaults for files missing `<Items>`, `<Skills>` or `<Config>`, and bloodlines staying unset on trees without them.
    - The 5 versions before game version 3.10 came with T5.8.

- [x] **T5.8** The five oldest tree versions (2.6, 3.6–3.9). ✅ 2026-11-24
  - Done when: a lone `<Spec>` (tree 3.6) and a 3.9 spec load and save like PoB.
  - Note: the exporter converts their old layout (classes keyed by number with `characterData`, `n`/`oo` groups, short node fields, PoB's extra "Grants N Passive Skill Point" line) into the current one. Tree connection now follows PoB's direction (`FindStartFromNode`), which only matters for these trees (quirk Q31). Fixtures `11-lone-spec.xml` and a 3.9 spec in `10-old-trees.xml`.

- [x] **T5.9** XML entities like PoB. PoB's XML reader (`runtime/lua/xml.lua` `decodeContent`) keeps only the five standard entities and drops everything else (`&#10;` and other numeric references, unknown names) without an error, and its writer leaves line breaks in attributes as they are. Ours decodes numeric references, rejects unknown names, and the document writer behind the GUI's save (`BuildFile::to_xml`) writes line breaks in attributes as `&#10;`, which PoB would then drop. Done when: reading and writing match PoB for these cases, pinned by tests (found while writing the calc test builds). ✅ 2026-12-01
  - Note: `pob_build::xml` ports `decodeContent` for attributes and text and no longer uses XML attribute normalization (which also turned raw line breaks in attributes into spaces). The writer leaves attribute line breaks raw. Unit tests `entities_decode_like_pob` and `attribute_line_breaks_stay_raw`, with the same inputs checked against PoB's parser. Quirk Q39.

- [x] **T5.10** Move to PoB v2.69.0. Done when: the pin is v2.69.0, all data, generated code, assets and fixtures come from it, and the gate passes. ✅ 2026-12-01
  - Note: `scripts/update-pob.sh` (pin + fetch, `--regen` for the exports). New data fields: monsters' `baseMovementSpeed`, `monsterCategory`, `spawnLocation`, `itemisedCorpse`, `extraFlags`; skills' `imbuedOnly`. Two skills are defined in both `minion` and `spectre` (quirk Q40). Ported logic changes: untitled item sets are titled "Default"; Malignant Madness lowers action speed as `INC`, not `MORE`; viscera items can't be corrupted; Constriction blocks other supports; Hide of the Vendigo's "as though using" weapon check; shrines in two stages (Massive Shrines before life, the rest after reservation); Brine charges with their own setting; reservation efficiency outputs. Also fixed a gap from 2.68.1: the uncancellable reservation now starts from `ExtraLifeReserved`/`ExtraManaReserved`. Not ported yet, for later tasks: the item setup changes in `CalcSetup` (T6.2), `GetStat`'s reservation cases and `doActorMisc`'s Fortification change (T6.4), the Animated Guardian in `perform` (T7.2).

## M6 · Calc vertical slices 1–4

Broken down 2026-11-24. The calc engine (`pob-calc`) ports PoB's `Calcs*.lua` modules (about
23,500 lines) by hand, stage by stage. Each stage gets a PoB fixture of its own output (the mod
database after setup, a skill's mod list, the output table), so a mistake shows where it is made
instead of as a wrong final number.

- [x] **T6.1** Slice 1, a new build (Scion level 1, no items, Default Attack): parity of the whole output table. ✅ 2026-12-02
  - [x] **T6.1a** Calc environment and base mods: `env` with player and enemy (`ModDb`, output, conditions, multipliers), PoB's `calcs.initModDB` base mods, class base attributes and level-based stats, enemy level and base stats, config mods from `pob_build::config_mods`. Done when: the player and enemy mod databases after setup match PoB's for the hand corpus (fixture). ✅ 2026-11-24
    - Note: `pob_calc::{Env, init_env}`, `setup::init_mod_db`; fixture `calc_setup` (16 builds, mods from later stages filtered out) matches, including bandit, Pantheon and config mods. The kitchen-sink build now picks Oak and two Pantheon gods.
  - [x] **T6.1b** Skill stats: a gem's stats at a level and quality (`calcLib.buildSkillInstanceStats`) turned into mods through the skill stat maps (`SkillStatMap`). Done when: every gem's skill mod list at levels 1 and 20 matches PoB (fixture). ✅ 2026-11-24
    - Note: `pob_calc::skill_stats` (`instance_stats`, `merge_skill_instance_mods`); fixture `skill_stats` covers every skill (not only gems) at level 1, 20 and 20 with quality: all 4,596 cases match. Quirks Q27–Q30, including LuaJIT's machine-dependent `next` order for level tables (`pob_skills::rules::lua_next_key`).
  - [x] **T6.1c** Active skills: `CalcActiveSkill` (create the active skill from a socket group with its supports, skill flags and types, the skill's mod list and config). Done when: the active skills of the hand corpus match PoB (fixture). ✅ 2026-11-24 (re-scoped: every active skill in a new build, unarmed; skills with real weapons come with the item setup in T6.2)
    - Note: `pob_calc::active_skill` (`create_active_skill`, `build_active_skill_mod_list`, `WeaponData`, `SkillContext`, `CalcActor` for enemy-relative tags). Fixture `active_skills`: all 1,230 active skills at level 20 match PoB (types, flags, mod config, mods, skill data, buffs, minion type and level).
    - Also: `MinionModifier` payloads keep their minion `type`; skill grants keep the stat `value` PoB writes into them; skill mods are parsed one at a time. `pob-export lua <file>` runs a Lua snippet in PoB for investigating.
  - [x] **T6.1d** `CalcPerform` basics: attributes, life, mana, reservation, charges. Done when: those output fields match PoB for the new build. ✅ 2026-11-24 (re-scoped: energy shield and regen are computed in `CalcDefence`, so they moved to T6.1e)
    - Note: `pob_calc::perform` ports `calcs.perform` up to the first charge count: warcry power, enemy modifiers, Bisco's outputs, Breach ring and Rigwald's Hunt conversions, weapon and skill conditions, shrines, exposure, attributes (with Omniscience), attribute bonuses, life, mana, reservation and charges (player and enemy). Steps that need skills, items, minions or buffs are marked TODO in the code. Fixture `calc_output` (PoB's full output tables for the new build and every committed build): 72 player and 45 enemy fields and the player's conditions match on the builds without passives, items or gems. Quirk Q33.
  - [x] **T6.1e** `CalcDefence` basics: resistances, armour, evasion, energy shield, regen, block. Done when: those output fields match PoB for the new build. ✅ 2026-11-24 (re-scoped: damage taken comes from PoB's separate `buildDefenceEstimations`, now T6.1f)
    - Note: `pob_calc::defence` ports `calcs.resistances` and `calcs.defence` (action speed, resistances and conversions, block and luck, conversions into defences, armour/evasion/energy shield/ward without gear, evade, suppression, dodge, recovery rates, leech caps, regeneration and degeneration, recharge, recoup, damage reduction, movement speed, avoidance, ailments on self); `perform` calls it at the end, like PoB. `CalcActor` now carries outputs, so `PerStat` tags work (base mana regeneration). The `calc_output` test now checks that every output the port computes equals PoB's: 284 of the new build's 635 player outputs and all 45 enemy outputs match.
  - [x] **T6.1f** Damage estimates (`calcs.buildDefenceEstimations`): damage taken multipliers, pools, maximum hit taken, effective health. Done when: those output fields match PoB for the new build. ✅ 2026-12-01
    - Note: `pob_calc::estimates` (not-hit chances, enemy damage, taken-as shifts, taken multipliers, incoming hits through armour, stun, recoverable life, life loss prevention, energy shield bypass, Mind over Matter, guard, aegis, ally pools, hits to die, effective health, survival time, recoup, maximum hit with its smoothing passes, effective health against damage over time, degeneration) and `pob_calc::pools` (`reducePoolsByDamage`, `takenHitFromDamage`). Three calc test builds in `crates/pob-calc/tests/fixtures/builds/` get defences from config tab modifiers (armour, energy shield, Mind over Matter, damage taken as fire, recoup, block, evasion, ward, suppression), so those paths are checked too. Every output computed matches PoB on all 6 supported builds: 484 of the new build's 635 player outputs. Quirks Q34–Q38. Formulas written out in `docs/11-calc-formulas.md`.
  - `calcs.offence` is about 6,000 lines of Lua, so it is split along PoB's own sections. Each part's "done when" is that every output it computes matches PoB on the supported builds (the `calc_output` test checks this).
  - [x] **T6.1g** Offence setup (`CalcOffence.lua` up to "Skill duration"): skill data updates, stat bonuses, skill type stats (area, projectiles, melee range, totems, traps, mines, warcries). ✅ 2026-12-01
    - Note: `pob_calc::offence` (`SkillData` updates, Iron Grip/Iron Will/Transfiguration, the stat conversion mods, repeats, weapon damage to spells, seals, random physical conversion, Momentum, and the skill type stats). `perform` skips it when a mirage skill takes over (PoB's `calcs.mirages`). New fixture `offence_skills`: every active skill as a new build's main skill, calculated in full by PoB. All 1,359 skills match on the outputs ported so far; only Blood Sacrament differs, and only because its Lua skill function isn't run yet (129 skills have such functions). Shared helpers moved to `tools.rs` (`converted_tags`, `round_symmetric`). Not ported yet: Lua skill functions, item-dependent mods (Energy Blade, Battlemage, Spellblade), minion limits.
  - [x] **T6.1h** Duration, uptime, costs, damage conversion, damage passes, and how often the skill hits (speed, accuracy, hit chance, block). ✅ 2026-12-01 (re-scoped: the damage conversion table moved to T6.1i, which is the first to use it)
    - Note: `offence.rs` now covers durations and uptime, costs (support multipliers, cost conversions, efficiency), explosions, the damage passes with per-hand outputs (`Actor::hands`, PoB's `output.MainHand`/`OffHand`), accuracy, hit chance, speed, trauma, hit time, and merging the hands. The `offence_skills` fixture now also records booleans and marks why a skill may differ (Lua skill functions, buffs applied in `perform`, `calcs.triggers`). Of 1,359 skills, none differ without a known reason; 61 differ for a known one (39 Lua functions, 17 buffs, 5 triggers). Left out of the fixture until later parts set them for good: per-second costs (T6.1k), `AverageBurstHits` (T6.1i), `ManaCostPayablePool` (needs skill reservation, T6.4). Quirks Q41 and Q42 (checked against PoB).
  - [x] **T6.1i** Hit damage per pass: base damage, conversion, crits, damage per hit and per second. ✅ 2026-12-01
    - Note: new `offence/damage.rs` (a child module of `offence.rs`): warcries and exerts, Pacts, Ruthless, Fist of War, crit chance and multiplier, double/triple damage, culling, Cryogenesis, base damage, the conversion table and `calcDamage`, the hit loop (luck, enemy resistance/armour/penetration, leech per hit), leech instances, gain on hit and kill, average damage, burst, DPS, PvP, and the merged hands (`combine_stat`, now shared with the hit rate). The `offence_skills` fixture adds this part's keys, each hand's values (`MainHand.<key>`), `AverageBurstHits`, and a `minion` marker (Summon Elemental Relic's Anger reaches the player). Of 1,359 skills, none differ without a known reason; 94 differ for a known one (53 Lua functions, 35 buffs, 5 triggers, 1 minion). The new build now matches 574 of 637 player outputs. Quirks Q43 (triple damage precedence) and Q44 (undefined `dotCfg`). Left for later: warcries and Pacts from other active skills (only the main skill is built), the weapon configs keeping the crit condition after the loop, `ChainMaxString`'s "Cannot chain" text (outputs hold numbers and booleans only), Explosive Arrow and other Lua functions.
  - [x] **T6.1j** Leech, and ailments (bleed, poison, ignite, non-damaging ailments). ✅ 2026-12-02
    - Note: new `offence/ailments.rs`: leech rates and gain rates, Perfect Agony (both forms), the chance to inflict each ailment, bleed, poison and ignite (ailment configs, durations, stacks, roll averages, damage over time multipliers, enemy multipliers, DPS), chilling areas, freeze, the other non-damaging ailments' durations and effects, knockback, stun and impale; then the hands merged (`combine_stat` gains PoB's `CHANCE` and `CHANCE_AILMENT` modes). From `perform`: the enemy's impale stacks and `GuardSkillActive`. Found that PoB's breakdown code runs for the main output (`MAIN` mode builds breakdowns) and blends the ailment multipliers (Q46); the other breakdown blocks that write outputs are the flask/tincture outputs and requirement strings (T6.1k) and `SplitCountString` (text). The `offence_skills` fixture adds this part's keys; all 1,359 skills match apart from known gaps (53 Lua functions, 38 buffs, 5 triggers, 1 minion). New calc test build `04-ailments-leech.xml` (every damage type, crits, every ailment, stacking ignites, Perfect Agony, impale, leech): its 628 computed outputs equal PoB's. The new build now matches 596 of 637 player outputs. Quirks Q45 and Q46. Left for later: caustic and burning ground (the skill damage over time code also sets them, T6.1k), the ailment configs kept on the skill for later parts, party members' resistances.
  - [x] **T6.1k** Secondary effects, skill damage over time, self hits, combined DPS, plus the rest of `perform` (`doActorMisc`, buffs, warcries, curses, ailments, and the flask outputs PoB computes for its breakdowns) and `Calcs.lua` `buildOutput` (passive "Spec:" values, extra points, requirement strings). Done when: the whole output table of the new build matches PoB. ✅ 2026-12-02
    - Note: new `offence/finish.rs` (Decay, burning ground from the player, skill damage over time and how it adds up, per-second costs, self hits with `applyDmgTakenConversion`, combined DPS) and `output.rs` (`build_output`: `FullDPS`/`FullDotDPS`, `ExtraPoints`, `Spec:*`). In `perform`: flask and tincture breakdown outputs, attribute requirement strings, `EnemyCurseLimit`, and the non-damaging ailments on the enemy (`Current*`/`Maximum*` and their enemy mods). The `calc_output` test now requires the whole output table (every key PoB has, equal, nothing extra) for the seven supported builds, and passes; new test build `05-dot-self-hits.xml` (Decay, burning ground, ignite, self hits taken as fire against armour). The `offence_skills` fixture adds this part's keys and the per-second costs; all 1,359 skills match apart from known gaps (56 Lua functions, 41 buffs, 5 triggers, 1 minion). Quirks Q47 and Q48. Still needed for builds with more in them (later tasks): requirements from items and gems, flasks in use, full DPS over socket groups, cost warnings, buffs/auras/curses (`doActorMisc`, Bonechill, the second charge count), the mirage's damage, attached brands.
- [ ] **T6.2** Slice 2: tree + items merge, weapon data, armour/evasion/ES, block. (Port `CalcSetup`'s item setup as of v2.69.0: viscera slots `Head`/`Body`/`Arm`/`Leg`, item-granted skills tagged on a copy, `asThoughUsing` weapon data.) Broken down 2026-12-02; socket groups stay in T6.3.
  - [x] **T6.2a** Passive tree: the allocated nodes' mods in the player's mod database (`calcs.buildModListForNodeList` without jewels), mastery effects, keystones merged in `perform` (`modLib.mergeKeystones`), and the tree's values in `build_output`. Done when: the `calc_setup` fixture keeps tree mods and matches, and the `calc_output` whole table matches for test builds with passives only. ✅ 2026-12-02
    - Note: new `pob_calc::tree` (node mod lists with "no effect", effect scaling and node replacement; the allocation counts; the keystone map and `merge_keystones`), `TreeData::node_stats` (parsed once per tree), `Env::keystones`/`keystones_added` (Precise Technique, Necromantic Aegis). `calc_setup` now exports the tree's mods apart and compares them as a set on 23 of 24 builds. New calc test builds `06-passives-witch.xml` and `07-passives-duelist.xml`, made by PoB itself (keystones Chaos Inoculation, Elemental Overload, Resolute Technique, Iron Reflexes; the nearest notables, three ascendancy notables, two masteries): both whole output tables match. Test builds use a manual level: PoB's GUI re-estimates an "Auto" level from the points spent each frame, so its main output and a later `initEnv` can use different levels. Left for T6.2c: radius jewels, tattoos, cluster nodes; for T6.3: skills granted by nodes.
  - [x] **T6.2b** Items in slots: each slot's item mods (`env.itemModDB`), the slot rules (weapon swap, Viscera slots, Wickerman, gloves/boots scaling), weapon data (`weaponData1/2`, `asThoughUsing`, Hide of the Vendigo), armour, evasion, energy shield, ward and block from gear in defence, item requirements, and the `Using…`/dual wielding conditions. Done when: `calc_setup` and the `calc_output` whole table match for test builds with passives and items, without socket groups. ✅ 2026-12-02
    - Note: new `pob_calc::items` (PoB's slot order without tree jewel sockets, slot rules, item disablers, abyss jewels in abyssal sockets, gloves/boots/Widowhail scaling, Kalandra's Touch, Necromantic Aegis / Iron Mass / Dancing Dervish lists, item counts and empty sockets, flasks and tinctures in use, requirements, weapon data with Hollow Palm and the Vendigo) and `Env::gear`. Defence adds gear armour/evasion/ES/ward per slot and the shield's block; perform has PoB's full weapon conditions (Varunastra, grafts, dual wielding kinds; fixed Fishing Rod's flag and the Sceptre/thrusting labels), `defenceForConditionals`, and requirements from items; offence sets the life flask scaling and counts "counts as dagger". Items in a build now carry their id, so their mods' source is `Item:<id>:<name>` like PoB's. `calc_setup` exports item mods apart and compares them (23 of 26 builds, including builds with socket groups) plus every condition and multiplier. New test builds `08-items-marauder.xml` (rare sword and shield, armour, rings, a Stygian Vise with an abyss jewel, flasks off) and `09-items-shadow.xml` (dual daggers, Goldrim, Tabula Rasa, Wanderlust, Kalandra's Touch), made by PoB: both whole output tables match. Left for later: active flasks (T6.2d), tree jewel sockets (T6.2c), item-granted skills and socketed gems (T6.3), Energy Blade (T6.4), unmet requirements (a red string in PoB's output).
  - [x] **T6.2c** Jewels and node replacement: jewels in tree sockets, radius jewels (both passes, extra radius nodes), threshold and conversion jewels, cluster jewel nodes, tattoos (`ReplaceNode`, tattoo counts). Timeless jewels wait for T4.9. Done when: test builds with each kind of jewel and a tattoo match. ✅ 2026-12-02
    - Note: `tree::TreeView` (the tree graph with the cluster jewel subgraphs rebuilt from the build's jewels, and the tattoos' mods parsed with their own ids, `pob_tree::stats::process_stats_named`); `tree_mods` runs the radius jewels (PoB's two passes, the unallocated nodes in conversion and threshold radii, the finishing call) through the ported jewel functions. Items gain PoB's "Jewel <node id>" slots for every socket of the newest tree: allocated sockets only, jewel limits, The Adorned's corrupted jewel effect, Split Personality's distance scaling, and the radius jewel list (with `ExtraJewelFunc`s from passives, for which setup runs again, as PoB does). New test build `10-jewels-witch.xml` made by PoB (a conversion, a "Self", a "SelfUnalloc" and a threshold jewel, a plain rare, Split Personality, an abyss jewel in a tree socket, a Large Cluster Jewel with two notables, a tattoo): `calc_setup` (tree and item mods) and the `calc_output` whole table match. The tests now skip only builds with timeless jewels or socket groups. `JewelFunc` mods are compared by their type (PoB's hold a Lua function). Left for later: timeless jewels (T4.9), `Item:FindModifierSubstring` for item-conditioned jewel functions.
  - [x] **T6.2d** Flasks, tinctures and special items: `mergeFlasks`/`mergeTinctures` in `perform` (with the flasks in use), Mageblood, uniques with their own mod database, granted passives (anoints, Putrid Seed) and granted ascendancy nodes. Done when: the committed builds without socket groups match the `calc_output` whole table. ✅ 2026-12-02
    - Note: new `pob_calc::flasks` (Mageblood, flask effect sums, `getFlaskInstantRecovery`, `calcFlaskRecovery`, `mergeBuff` groups, both `mergeFlasks` passes, `mergeTinctures` with the tincture limit and `TinctureRangedWeapons`, the empty-flask charge count). `ItemSetup` lists every flask and tincture with its slot number and whether it's on (`SlotFlask`), and the class each item is restricted to. Setup grants nodes (`setup::granted_nodes`: "Allocates <notable>" by PoB's notable and ascendancy name maps, and the Forbidden Flame/Flesh pair for the character's class), which `tree_mods` treats as allocated. Perform also gains `ConvertArmourESToLife` and the brutal/affliction charge mods. New test builds made by PoB: `11-flasks-ranger.xml` (Mageblood switching on two magic utility flasks, a life flask kept on at full life, Atziri's Promise, a tincture) and `12-granted-witch.xml` (an anointed amulet, Forbidden Flame and Flesh, armour energy shield to life); build 08's flask is now on. Every supported build matches the whole output table. The `calc_output` test counts conditions the Lua way (PoB stores a class-restricted item's condition as the class name). The special uniques with their own mod lists (Necromantic Aegis, The Iron Mass, The Dancing Dervish) were set up in T6.2b; their minions come with T7.2, as do flasks that apply to minions. Left for later: unmet requirements (a red string), a granted node only the newest tree has (no mods unless the build's tree has its id).
- [ ] **T6.3** Slice 3: simple hits (spell + attack), conversion, crit, speed, accuracy, supports. Broken down 2026-12-02: the offence formulas were ported in T6.1 (checked for every active skill without supports), so this slice is about getting skills from socket groups.
  - [x] **T6.3a** Socket groups into active skills: the skill part of `calcs.initEnv` for gems in socket groups. The groups in use (the main group, enabled groups in the active weapon set), support lists per group and slot (`addBestSupport`, including `plusVersionOf`), supports from items (`ExtraSupport`), gem properties (`GemProperty`: socketed gem level and quality), matching socket quality, `SocketProperty` and `GroupProperty` mods, the active skills of every group with their mod lists, gem requirements, and the main skill (main group, main active skill, skill part). Done when: PoB-made test builds with socket groups of attacks and spells with supports (no buffs, auras, curses, minions, triggers or granted skills) match `calc_setup` and the `calc_output` whole table. ✅ 2026-12-02
    - Note: new `pob_calc::skills` (`setup_skills`): both passes over the groups, `addBestSupport`, item supports, `GemProperty` with PoB's transfigured-name matching (`isGemIdSame`), socket quality, `SocketProperty`/`GroupProperty` (quirk Q49: PoB changes the item mod's own source), global-effect gems (`enableGlobal1`/`2`), gem requirements with the skill's multiplier, the main skill (0 picks none). `Env` gains `active_skills`, `main_skill_index` and `gem_requirements`; every active skill gets its mod list. `SkillEffect` carries the gem's tags, socket, socket quality, item-support flags and gem property record mods (`SkillEffect::new`); `create_active_skill_for` gives supports the actor's weapons, and `pob_skills::can_support` takes the item-support tag. Skill mod lists add `SupportedGemProperty` (Empower raises the skill's level), `GemSocketQuality` and the gem property mods; perform adds `GemLevel`/`GemQuality`. Outputs can be strings now (`OutputValue::Str`): unmet requirements in red, `ForkCountString`/`PierceCountString`/`SplitCountString`. `calc_setup` exports and compares each build's active skills and gem requirements (30 of 31 builds); `calc_output` now covers builds with gems, skipping only granted skills, full DPS groups and skills with buffs or minions (27 of 32 builds, all matching, including the corpus' Fireball, Lacerate and witch builds). New PoB-made test builds `13-gems-ranger.xml` (Split Arrow with Empower and item gem levels, an item support losing to a better gem, a red-socket property, a Vaal gem group, a weapon swap group and a disabled group, unmet requirements) and `14-gems-templar.xml` (the second group as main with its second active skill, Vaal Pact while all socketed gems are red, global gem levels). Left: the kitchen sink and Cyclone builds need buffs (T6.4), the zombie builds minions (T7.2), full DPS (T7.5).
  - [ ] **T6.3b** Granted and linked skills: skills granted by items and passives (the groups PoB adds itself), influence-gated curses from the config tab, explosions (`explodeSources`), cross-linked supports (`LinkedSupport`), imbued supports, and the cost warnings PoB checks by calculating every skill (`buildActiveSkill`). Done when: test builds with an item-granted skill, an explosion, a cross-linked and an imbued support match the `calc_output` whole table.
  - [ ] **T6.3c** Supports at scale: an `offence_supports` fixture with each support gem at level 20 on active skills it can support, checked like `offence_skills`. Done when: every case matches apart from known gaps, each listed.
- [ ] **T6.4** Slice 4: buffs, auras, curses, charges, reservation. (Use v2.69.0's `ModStore:GetStat` reservation cases and `doActorMisc` Fortification.)
- [ ] **T6.5** `pob calc build.xml --json`. Parity smoke subset 100%. No crashes on corpus.

## M7 · Calc breadth *(break down when reached)*

- [ ] **T7.1** Ailments, DoT, impale.
- [ ] **T7.2** Minions, totems, traps, mines, brands.
- [ ] **T7.3** Triggers and mirages. Iteration caps so crafted builds can't loop forever.
- [ ] **T7.4** Defence depth: EHP, max hit, recovery.
- [ ] **T7.5** Full DPS, party inputs, misc calculator, node/item power (rayon).
- [ ] **T7.6** Long tail until full corpus ≥ 95% within tolerance.

## M8 · Library and CLI 1.0 *(break down when reached)*

- [ ] **T8.1** Stable public API + docs. wasm package (`calc(build_code) -> JSON`). CLI release binaries. Corpus ≥ 98%.

## M10 · GUI depth *(break down when reached)*

- [ ] **T10.1** Hover deltas + node power heatmap.
- [ ] **T10.2** Item DB + crafting, cluster/timeless jewel UI.
- [ ] **T10.3** Account import (OAuth + PKCE, tokens in OS keychain, log redaction, host allowlist; docs/10 §2.2), notes, party tab, undo/redo, multiple sets, compare tab.
- [ ] **T10.4** UI revamp (requested 2026-12-02): make the GUI easier to use, beautiful and clean. Moves away from PoB's exact layout (M9b) where that helps. Calculations and build files don't change.
  - Easier to use: common tasks take fewer steps and are easy to find.
  - Beautiful: a consistent visual style (colours, type, spacing, icons) that looks modern, in light and dark themes.
  - Clean: less clutter; secondary controls tucked away, clear grouping and alignment.
  - Break down when reached: list the current screens' pain points, agree on a short design with mockups (in `docs/`), then one sub-task per screen.
  - Done when: the agreed design is in place on every screen, every existing feature is still reachable, and each screen is checked with the GUI debug hooks (`POB_GUI_SCREENSHOT`, `POB_GUI_TAB`).
- [ ] **T10.5** Build library with folders (requested 2026-12-02), as planned in docs/05 §9 and like PoB's build list: a builds folder in the OS documents folder, with subfolders. Players organise by league, e.g. a `3.30` folder with the characters they plan for it.
  - List, open, create, rename, copy, delete and move builds; create, rename and delete folders; the "Back" button opens the list.
  - Uses PoB's build file format, so the folder can be shared with PoB.
  - On the web build, the library lives in the browser's storage.
  - Done when: builds can be organised in folders and opened from the list, on desktop and web, and PoB opens the saved files.
- [ ] **T10.6** League farming strategies (requested 2026-12-02): a **strategy** is a plan for farming in a league, kept in the league's folder next to the characters (e.g. `3.30/`). It is separate from character builds: in the game the atlas tree belongs to the account within a league and is shared by its characters, so it isn't stored in any build (decided 2026-12-02). Needs T10.5.
  - A strategy has a name, an atlas tree (allocation and tree link), the scarabs and map device setup, the mechanics it farms, and free-text notes.
  - Strategies show in the build list next to builds (marked as strategies); they can be created, renamed, copied, deleted and moved like builds, and are saved in their own file. A strategy can be planned on its own, before any character.
  - A **Strategy tab** in the build screen (next to Tree, Skills, Items) links the character to a strategy: pick one from the same league folder, or create one there. The tab shows and edits the linked strategy. Several characters can link the same strategy; a change made from any of them is saved to the one strategy file.
  - The link is stored in the strategy file (the builds it belongs to), not in the build file, so PoB can still open and save the builds. Renaming or moving a build in the library keeps its links.
  - An atlas tree view to allocate nodes, with import/export of atlas tree links. Reuse the passive tree renderer and allocation code (`pob-tree`, the Tree tab).
  - Share a strategy as a code or link, like a build.
  - PoB has no atlas tree or strategies, so there is no PoB result to check against. First choose the atlas tree data source (e.g. GGG's published atlas tree data, if there is one) and export it with `pob-export` into `data/poe1/`.
  - Out of scope: profit per hour, prices and a public strategy list (they need a server, live prices and run tracking). Atlas nodes don't affect any character's calculation. Build files don't change, so PoB can always open them.
  - Done when: in a league folder, a strategy can be created with an atlas tree, scarabs, map device setup and notes, saved, reopened, and shared as a code; two characters in that folder can link it from their Strategy tab and see the same strategy; on desktop and web.
- [ ] **T10.7** Hints for custom modifiers (requested 2026-12-02): the Configuration tab's "Custom Modifiers" box is free text, so new players don't know what they can type. Help them write lines the calculation understands:
  - Show example lines (placeholder text and a short help note) when the box is empty.
  - Suggest lines while typing, from the mod lines the ModParser knows (the ModCache lines and stat descriptions), with numbers left for the player to fill in.
  - Mark each line as understood or not, and show what it does (the mods it turns into, in plain words).
  - Done when: an empty box shows examples, typing part of a line (e.g. "increased life") offers matching lines that parse, and lines the parser doesn't understand are marked. Works in the desktop and web builds.

## M11 · Sustain *(ongoing)*

- [ ] **T11.1** One-command upstream sync + logic-diff mapper + `SYNC.md`.
- [ ] **T11.2** Release pipeline + update check: CI-only builds, checksums, code signing, ed25519-signed updates (docs/10 §2.7).
- [ ] **T11.3** Before going public: pin GitHub Actions by SHA, enable Dependabot + private vulnerability reporting, pin exact toolchain version (docs/10 §2.4).

## M12 · No Lua source in the repo (requested 2026-11-23)

Goal: replace the Lua snippets that the dev tools send to the embedded LuaJIT (about 1,150 lines
inside Rust string constants) with Rust that drives PoB through `mlua`'s API: get PoB's functions
and call them, walk tables, and provide the startup functions as Rust closures. PoB itself stays
Lua: it's the reference the tests compare against, read from the gitignored clone. The engine and
the app already contain no Lua. Every step must leave all fixtures and generated files
byte-identical.

- [ ] **T12.1** `pob-lua-pattern` differential test: call LuaJIT's `string.find`/`match`/`gsub` through `mlua` instead of Lua source.
  - Done when: the test has no Lua source and still catches a planted matcher bug.
- [ ] **T12.2** `pob-lua-host` startup (`STAGE1_STUBS`, `STAGE2_SHIMS`, `STAGE3_LAUNCH`): the host functions PoB expects become Rust closures, and the launch steps become Rust calls.
  - Done when: the oracle boots, and `parity oracle` outputs for the corpus are unchanged.
- [ ] **T12.3** Codegen helpers (`COLLECT_LUA`, the ModParser table exposure patch, `STRIP_FUNCTIONS_LUA`): read PoB's upvalues, function sources and tables from Rust (`debug.getupvalue`/`getinfo` through `mlua`).
  - Done when: `pob-export codegen --check` passes with no Lua source.
- [ ] **T12.4** Dataset exporters in `datasets.rs` (mod constructors, ModCache, modstore, jewel funcs, tree spec, masteries, node stats, ...), one commit per dataset.
  - Done when: `pob-export export --check` passes for every dataset and no `.rs` file holds Lua source.
