# Upstream quirks

Oddities found in upstream Path of Building's code and data while porting. We **reproduce them
faithfully** (parity first, see ADR-002) and record them here so they aren't mistaken for porting
bugs, and so they can be reported upstream.

Each entry: where it is, what's odd, what upstream effectively does, and how we model it.

| # | Where (upstream v2.68.1) | What's odd | How we handle it |
|---|--------------------------|------------|------------------|
| Q1 | `Data/SkillStatMap.lua:509` (`cannot_be_stunned_while_leeching`), `Data/Skills/sup_str.lua` (`SupportBloodsoakedBanner` baseMods) | A tag table is passed in the `flags` argument of `mod()` (e.g. `mod("AvoidStun", "BASE", 100, { type = "Condition", var = "Leeching" })`), so the condition is not a tag | `RawFlags::Misplaced` in `pob-data` keeps the value. The calc port must match upstream's handling of a table in `flags` |
| Q2 | `Data/Skills/sup_str.lua:1448` and nearby (`SupportCorruptingCry` statMap, 2 mods) | Arguments shifted by one: `mod("CorruptingCryStagesFromExerted", nil, 0, KeywordFlag.Attack)`, so the mod type is `nil` and the keyword flag lands in `flags` | `RawMod::mod_type` is optional. Same rule: reproduce upstream's behavior |
| Q3 | `Data/Global.lua` `ModFlag.WeaponMask = 0x2FFF0000` | The mask leaves out the `Weapon1H` bit (`0x10000000`) | Generated as-is in `pob-types` |
| Q5 | `Data/StatDescriptions/skill_stat_descriptions.lua:52902` | A stat id is literally the string `"0"` (`["0"]=16` in the stat index), which collides with integer descriptor keys if keys are stringified naively | The exporter splits integer keys from string keys in Lua before converting. Pinned by the `stat_descriptions` test |
| Q6 | `TreeData/3_30/` | The 3.30 sprite metadata references `jewel-3.png` and `jewel-radius.png`, but upstream doesn't ship them for 3.30 (only for 3.29), and its downloader is disabled, so 3.30 draws without them | `pob-export assets` lists them as known missing (`KNOWN_MISSING`); the GUI must cope with absent sheets |
| Q7 | `Classes/PassiveSpec.lua` `BuildAllDependsAndPaths` | When several shortest paths to a node tie, the one allocated depends on the BFS start order, which comes from `pairs(self.allocNodes)` (LuaJIT hash order) | We start from allocated nodes in id order, so ties can resolve to a different, equally short path. Same point cost; loaded builds are unaffected (they store their nodes). The spec test checks exact matches only for unique shortest paths |
| Q8 | `TreeData/3_28/tree.lua` group `25519` | One group lists its node id as a number (`52435`) where every other id is a string; Lua treats both the same | `RawTreeGroup::nodes` accepts strings and numbers (`serde_util::id_list`) |
| Q9 | `Modules/ModParser.lua` ("can't use amulets" etc.), `Modules/CalcSetup.lua:961` | `CanNotUseItem` mods use the mod type `"Flag"` (lower case), a different type from `"FLAG"` because Lua compares strings exactly; CalcSetup queries it with `Tabulate("Flag", ...)`. `"CHANCE"` is also a type, though most lists of mod types leave it out | `ModType::NumericFlag` (`"Flag"`) and `ModType::Chance` in `pob-types`; pinned by `mod_types_match_upstream_strings` |
| Q10 | `Modules/ModParser.lua:5824` ("hits have N% chance to ignore enemy physical damage reduction while you have sacrificial zeal") | `mod(name, "BASE", num, nil, tag)` passes `nil` as the source, so the tag lands in slot 2 with slot 1 empty. `EvalMod` walks tags with `ipairs`, which stops at the first nil, so the Sacrificial Zeal condition is never checked and the mod always applies | `Mod` keeps tags only up to the first hole (`map_while`), like `ipairs`; pinned by `ipairs_holes_drop_later_tags` in `pob-mods` |
| Q11 | ModParser captures (e.g. `div = "4"`, `limit = "30"`, `value = "10"`) | Some numbers stay strings because the parser doesn't call `tonumber`; Lua converts numeric strings in arithmetic, so they act as numbers | `pob-mods` reads numeric strings as numbers (`lua::number`); pinned by `numeric_strings_are_numbers`. Also: our JSON export writes `math.huge` as `"inf"`, which parses to infinity |
| Q12 | `Classes/ModDB.lua` `ReplaceModInternal` / `ConvertModInternal` | The mod put in by a replace (or convert) is marked `replaced` (`converted`), and marked mods are skipped by later replaces, so replacing the same mod twice in a `ModDB` leaves the first replacement and *adds* a duplicate. `ModList` has no marker and replaces again. `MergeMod` ignores the source | `Mod::replaced`/`converted` markers in `pob-mods`; pinned by the `store_operations_match_upstream` fixture cases |
| Q4 | `spec/TestBuilds/*.lua` | Reference outputs are stale; the test has been excluded since 2022 (#4557) | Used only as input builds for the oracle, never as expected values |

When adding an entry, also add a test or an assertion that pins the quirk, so a future upstream fix
shows up as a visible change.
