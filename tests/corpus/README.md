# Build corpus

Builds used for parity testing: upstream PoB computes reference outputs (the "oracle"), and pob-calc
must match them. See [docs/07-testing-and-parity.md](../../docs/07-testing-and-parity.md).

## Layout

```
tests/corpus/
  hand/      small hand-made builds, one mechanic each (committed)
  local/     builds you paste from build sites, for your machine only (gitignored; see local/README.md)
  public/    (later) anonymized publicly shared builds
```

Every build is a PoB build XML file (`*.xml`), exactly what upstream saves or loads.

## Running the oracle

```sh
cargo xtask fetch-upstream                     # once: local upstream clone at the pinned commit
cargo run -p parity -- oracle tests/corpus     # computes and caches outputs for every *.xml
cargo run -p parity -- oracle --print tests/corpus/hand/03-fireball-spell.xml   # also print JSON
```

Outputs are cached in `target/parity-cache/<upstream-commit>/<build-hash>.json` and reused until the
build, the upstream pin, or the oracle version changes. Each file holds `player` and `minion` output
tables (as upstream's `build.calcsTab.mainEnv.*.output`), which include `FullDPS`.

## Comparing with pob-calc

```sh
cargo run --release -p parity -- compare tests/corpus             # match share per build
cargo run --release -p parity -- compare --diffs 10 tests/corpus/local   # with differing outputs
cargo run -q -p pob-cli -- calc tests/corpus/hand/02-cyclone-melee.xml   # our numbers for one build
```

## Hand-made builds

Minimal on purpose: latest tree (3.30) with no passives allocated, normal (white) items, default
configuration. They test mechanics, not realistic damage (e.g. melee builds hit only 10% of the time
because a level 30 character has little accuracy against upstream's default enemy).

| File | Class / level | Skill setup | Tags |
|------|---------------|-------------|------|
| `hand/01-blank-scion-lvl1.xml` | Scion 1 | none (Default Attack) | `baseline` |
| `hand/02-cyclone-melee.xml` | Marauder 30 | Cyclone + Melee Physical Damage, Rusted Sword | `attack`, `melee`, `hit`, `channel` |
| `hand/03-fireball-spell.xml` | Witch 30 | Fireball + Added Fire Damage, Driftwood Wand | `spell`, `projectile`, `hit`, `ignite`, `dot` |
| `hand/04-lacerate-bleed.xml` | Duelist 30 | Lacerate + Chance to Bleed, Rusted Sword | `attack`, `melee`, `bleed`, `dot` |
| `hand/05-raise-zombie-minion.xml` | Witch 30 | Raise Zombie | `minion` |

Tags group builds in parity reports (per-mechanic parity). Later they will be derived automatically
from the oracle's skill flags. Until then, keep this table updated when adding a build.

## Adding a build

1. Save or export it from upstream PoB (or write a minimal XML like the ones in `hand/`).
2. Strip personal data: account and character names in `<Import>`, and notes you don't want public.
3. Name it `NN-short-description.xml` and add a row to the table above.
4. Run the oracle on it and check that the numbers it reports make sense, then `parity compare`.
