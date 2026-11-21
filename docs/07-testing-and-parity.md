# 07 — Testing and Parity

**Definition of correct: same numbers as upstream PoB at the pinned commit.** Everything here exists
to measure that cheaply and continuously.

## 1. Test layers

| Layer | What | Where | When |
|-------|------|-------|------|
| Unit | Lua pattern engine, mod store queries, URL/codes, item parsing, tree pathing | each crate `tests/` | every PR |
| Ported upstream specs | Translate `spec/System/Test*_spec.lua` (busted) cases to Rust tests | `crates/*/tests/upstream_*` | every PR |
| **ModCache conformance** | Every entry of upstream `Data/ModCache.lua` | `pob-modparser/tests/modcache.rs` | every PR |
| **Build parity** | Corpus of builds, all `mainOutput` stats diffed vs upstream headless | `tools/parity` | smoke subset per PR, full corpus nightly |
| Round-trip | XML load→save→load. Item text parse→serialize. Tree URL decode→encode | crate tests + corpus | every PR |
| Cross round-trip | Our saved XML loads in upstream headless with identical outputs | `tools/parity --cross` | nightly |
| Performance | `criterion` benches: full calc, misc calc, node power | `benches/` | tracked in CI, alert on >10% regressions |
| Fuzz | `cargo-fuzz` on build code decode, XML parse, item text parse, Lua patterns | `fuzz/` | periodic |

## 2. The oracle: upstream PoB headless

`cargo run -p parity -- oracle` (a Rust binary):

1. Requires the local upstream clone `upstream/PathOfBuilding/` to be at the pinned commit (`cargo xtask fetch-upstream`).
2. Starts an embedded **LuaJIT** VM (`mlua` with `luajit` + `vendored` features), so no system Lua is needed.
3. Provides the native modules upstream's headless mode expects (`lua-utf8`, zlib/`lzip`, `lcurl` stub)
   as Rust functions registered into the VM.
4. Runs `HeadlessWrapper.lua` from the upstream checkout. For each build: `loadBuildFromXML` → read outputs → serialize to JSON.
   The small driver snippet is a string constant inside the Rust tool, not a `.lua` file in the repo.
- Dump per build (canonical, sorted JSON):
  - `build.calcsTab.mainOutput` (player), `.Minion` sub-output, plus enemy output if exposed.
  - `calcFullDPS` result.
  - For each socket group: main-skill output (iterate `mainSocketGroup`) for broader coverage.
  - Parsed mod lists for each item and allocated node (for faster root-causing).
- Oracle outputs are **cached by (upstream commit, build hash)** under `target/parity-cache/`.
  Regenerated only when the pin in `upstream.toml` changes.

## 3. Build corpus

| Source | Count goal | Notes |
|--------|-----------|-------|
| Upstream `spec/TestBuilds` | all | Old (3.13) but has reference outputs |
| Hand-made minimal builds | ~50 | One mechanic each (e.g. "only Cyclone + Brutality", "CoC + Ice Spear", "Bleed Gladiator", "Ward + EHP"). Written as part of each calc slice |
| Public shared builds (pobb.in / poe.ninja exports) | 500–2,000 | Diverse classes/ascendancies/skills. Store as XML in `tests/corpus/` (or LFS). Respect the site's ToS and rate limits. Strip account/character names |
| Generated fuzz builds | ongoing | Random valid tree + random gems/items from data, to catch crashes and gross diffs |

Tag each build with mechanics (`minion`, `trigger`, `dot`, `totem`, `mirage`, `ward`, …), automatically
from the oracle's skill flags, so we can report parity per mechanic.

## 4. Diff report

`cargo run -p parity -- run [--filter tag=minion] [--build <file>]` gives:

```
corpus: 1,214 builds   upstream: 2f9c1a3   ours: 8e0d77b
exact-match builds: 1,032 (85.0%)   within-tolerance: 1,140 (93.9%)   crashed: 3
top failing stats (by #builds):  TotalDot 41 | IgniteDPS 37 | EffectiveMovementSpeedMod 22 ...
per-mechanic parity: hit 98.7% | dot 88.1% | minion 79.4% | trigger 71.0% ...
```

- For a failing build, `--explain <build> <stat>` prints both values, the **first stat in calc
  order that diverges** (needs the dependency order from upstream's `output` write sequence, which the oracle records),
  and the mod lists that differ.
- Output: terminal + `parity-report.json` + HTML artifact in CI, plus a trend graph over time.

## 5. Gates

| Gate | Threshold | Applies from |
|------|-----------|--------------|
| ModCache conformance | 100% minus documented known-diffs | M3 |
| Smoke parity subset (~50 builds) | 100% within tolerance for implemented slices | M6 |
| Full corpus parity | ≥ 95% → ≥ 99% builds within tolerance | M7 → 1.0 |
| No crashes on corpus | 0 | M6 |
| Round-trip XML | 100% semantic equality | M5 |

## 6. Known-diff registry

`tests/known_diffs.toml`: each entry has the build/line, stat, reason (`upstream-nondeterminism`,
`upstream-bug-reported #1234`, `not-yet-ported`), and an expiry milestone. CI fails on new diffs *and* on
stale entries that now pass, so the list stays honest.
