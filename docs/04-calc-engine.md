# 04 — Calc Engine (mods, ModParser, calcs)

Path of Building (PoB) is the original Lua build planner we are rewriting. This doc covers the
three layers that compute a build's numbers. They are built in this order, and each one is
checked against PoB before the next starts:

| Part | Crate | Status |
|------|-------|--------|
| A. Mod system | `pob-mods` | **built** (M2) |
| B. ModParser | `pob-lua-pattern`, `pob-modparser` | **built** (M3) |
| C. Calc pipeline | `pob-calc` | **planned** (M6–M7) |

A *mod* (modifier) is one effect, like "+10 to Strength". *Parity* means producing exactly PoB's
result. An *oracle* is the original PoB, run by our tools to get the right answers. A *fixture*
is a file of recorded inputs and PoB's outputs that tests read.

---

## Part A — Mod system (`pob-mods`, built)

### A.1 Types

Simplified from `crates/pob-mods/src/`:

```rust
pub struct Mod {
    pub name: ModName,             // interned string id (pob-types)
    pub ty: Option<ModType>,       // None where PoB data passes nil as the type (quirk Q2)
    pub value: ModValue,
    pub flags: ModFlags,           // bitflags u64
    pub keyword_flags: KeywordFlags,
    pub source: ModSource,         // Unset | Tree(NodeId) | Item { id, name } | Skill(id) | Other(text)
    pub tags: Vec<Tag>,
    // plus private `replaced` / `converted` markers (quirk Q12)
}

pub enum ModValue {
    Number(f64),
    Bool(bool),
    List(Box<ListValue>),          // typed payloads for LIST mods
}
```

- **`ListValue`** has one variant per payload shape found in PoB's ModCache: `Str`, `Mod`,
  `Property`, `Skill`, `Data`, `AscendancyNode`, `Explode`, `SelfDamage`, `LinkedSupport` and
  `JewelFunc`. A new shape fails to load, so it can't slip through unnoticed.
- **`Tag`** is an enum with one variant per PoB tag type (26). Each holds the fields
  `EvalMod` reads plus any found in the data (`crates/pob-mods/src/tag.rs`). Unknown fields are
  rejected.
- PoB stores some numbers as strings (quirk Q11) and cuts tag lists at the first hole (quirk
  Q10). Loading reproduces both.

### A.2 Stores and queries

- **`ModList`**: a flat `Vec<Mod>`, plus `conditions` and `multipliers` maps.
- **`ModDb`**: mods grouped by name (`HashMap<ModName, Vec<Mod>>`; insertion order is kept
  within a name), plus `conditions` and `multipliers`.
- **Parents.** In PoB a store has a `parent` pointer, and queries fall through to it. Here a store
  doesn't own its parent. Operations that change stores (`replace_mod`, `convert_mod`) walk a
  child-to-parent list (`replace_mod_chain`, `convert_mod_chain`).
- **`ModQuery<'a>`** is a read-only view over a child-to-parent list of stores
  (`Vec<&dyn ModRead>`), plus an optional actor and gem lookup. It has PoB's queries: `sum`,
  `more`, `flag`, `override_value`, `list`, `tabulate`, `max`, `min`, `has_mod`, `combine`,
  `get_condition`, `get_multiplier`, `get_stat`, and `eval_mod`.
- **`ModCfg`** is the query configuration (PoB's `cfg`): flags, keyword flags, source filter, and
  the skill context tags read (skill name, id, types, part, slot, socket, gem, ...).
- **Flag matching** copies PoB's bit logic: `match_keyword_flags` and the mod-flag check.
- **`EvalMod`** (`eval.rs`) checks each tag against the cfg, conditions, multipliers, stats and
  actors, scales the value, and applies global limits (`GlobalLimits`).
- **`scale_add_mod` / `scale_add_list`** keep PoB's rounding. `precision::round` and
  `precision::high_precision` copy PoB's `round` and `data.highPrecisionMods`.

**How it plugs into the calc engine.** `EvalMod` needs to read actors (player, minion, enemy),
their outputs and items, and gem data. `pob-mods` defines traits for that: `Actor`, `ItemView`
and `GemLookup`. The calc engine implements them; tests use small mocks. This keeps
`pob-mods` independent of `pob-calc`. PoB reads gem names from its global `data`, so the calc
engine installs one process-wide `GemLookup` (`pob_mods::install_gem_lookup`, from the gem
data) that every query without its own falls back to. `SkillName` tags with
`includeTransfigured` ("Raise Zombie has …") need it.

*Planned (M6): borrowing outputs while they change.* PoB's `EvalMod` reads `actor.output` (e.g.
`PerStat` tags) while the calc code writes `output` between queries. Rust's borrow checker won't
allow a shared and a mutable borrow at the same time. Plan: split the borrows by actor field
(`Env { player, enemy, minion }`), and reborrow `&mut Output` as `&Output` around each query call.

### A.3 Tests

The expected values come from PoB itself, not from hand-written guesses.
`cargo run -p pob-export -- export --only modstore` runs PoB's own code and records the results
in `crates/pob-mods/tests/fixtures/modstore.json`:

- `modcache_types.rs`: every ModCache entry (23,277 lines) loads into these types with no unknown
  fields.
- `modstore.rs`: PoB's keyword flag matching (13,456 flag pairs), store operations (replace,
  convert, merge, parent fall-through) and 1,536 query results all match. A property test
  (`mod_db_and_mod_list_give_equal_results`) checks that `ModDb` and `ModList` agree on random
  stores.
- `evalmod.rs`: 83 `EvalMod` cases and 10 `ScaleAddMod` cases match, and every tag type has a
  case.

---

## Part B — ModParser (`pob-modparser`, built)

The *ModParser* is PoB's code (`Modules/ModParser.lua`) that turns a line of mod text, like
"10% increased Fire Damage", into mods. The *ModCache* (`Data/ModCache.lua`) is a file that ships
with PoB and holds the ModParser's result for 23,277 lines. We use it as the test oracle.

### B.1 How PoB's `parseMod` works

`parseMod(line)` tries these steps in order:

1. `jewelFuncList` (radius jewel functions) → a `JewelFunc` LIST mod
2. cluster jewel skill lookup, `unsupportedModList`
3. `specialModList` (3,181 entries; 1,726 are Lua functions of the captured text). **Must
   consume the whole line**
4. `preFlagList` (leading "Attacks have …", "Minions deal …"), then `preSkillNameList`
5. `formList` → the mod form (`INC`, `RED`, `MORE`, `LESS`, `BASE`, `GAIN`, `PEN`, `DMG`,
   `FLAG`, …)
6. `modTagList` (per-charge, conditions; may be a function)
7. `modNameList` → stat name(s), then `modFlagList` → flags, keyword flags, tags
8. Merge the flags and tags, make one mod per stat name, then wrap them for auras, minions,
   skills or enemies (`ExtraAura`, `MinionModifier`, `ExtraSkillMod`, `EnemyModifier`, ...)

Around this, `parseModOrdered` retries with a second scan order when text is left over, and the
exported `parseMod` retries lines with "within N metres" rewritten to the older "nearby"
wording. Our `parse_mod`, `parse_mod_ordered` and `parse_line` mirror these three levels.

`scan(line, list)` picks the **earliest, then longest, then longest-pattern** match across all
patterns in a table, cuts the match out of the line, and returns the captures. PoB iterates with
`pairs`, so an exact tie depends on table order. Our parser flags such ties
(`ParseStats::ambiguous`). No ModCache line has one.

### B.2 How we built it

1. **`pob-lua-pattern`**: a port of LuaJIT's pattern matcher (`lib_string.c`), working on bytes.
   PoB's patterns are used **verbatim**, so there are no regex translation mistakes. A step
   budget stops pathological patterns. `tests/differential.rs` runs about 4,000 calls through
   real LuaJIT and requires identical results. There is a fuzz target in `fuzz/`.
2. **Lookup tables by codegen.** `pob-export codegen` loads `ModParser.lua` with its local tables
   exposed (a one-line patch before the final `return`). It writes their *runtime* contents (some
   are built from game data) to `generated/tables.rs`: data entries as (pattern, JSON) pairs,
   function entries by pattern, and PoB's entry counts. 22 tables in all. Game data the helpers
   need (`gemIdLookup`, `conquerorList`, cluster jewel skills, support gem info) is generated
   too, so `pob-modparser` does not need `pob-data`.
3. **Function entries by transpiler.** A *transpiler* is a tool that converts source code from
   one language to another. `pob-export codegen` asks the running PoB VM where each function
   entry's source is (`debug.getinfo`) and what values it captured (`debug.getupvalue`). It parses
   that Lua with a small Lua 5.1 parser (`tools/pob-export/src/transpile/`) and writes Rust to
   `generated/functions.rs`. Entries made in a loop share one Rust function, with per-entry
   constants. **All 2,012 function entries are generated; there are no hand-written stubs.**
4. **A small Lua runtime.** The generated code calls `pob_modparser::lua_rt`. It provides a Lua
   value type (`LV`) and the Lua behaviour the entries rely on: truthiness, `and`/`or`, numeric
   strings in arithmetic, `..` with LuaJIT's number format, tables, closures, the builtins they
   call (`gsub`, `gmatch`, ...), and the ModParser helpers. Results become typed `Mod`s through
   JSON, in PoB's shape.
5. **Hand-ported helpers.** `pob_modparser::helpers` ports PoB's helper functions
   (`getSimpleConv`, `explodeFunc`, `grantedExtraSkill`, `triggerExtraSkill`, `extraSupport`,
   `dealNoNonDamageType`, `timelessJewel`, `firstToUpper`, gem id lookup). `pob_modparser::dsl`
   has builders for mods (`create_mod`, `md`, `flag`, `tag!`, `mods!`, `list_value`).
   `tests/helpers.rs` compares each helper with PoB's recorded output.
6. **Radius jewel functions.** These are Lua closures that change nearby tree nodes. A jewel line
   parses to a `JewelFunc` mod (`ListValue::JewelFunc`: the table entry plus the line's captures).
   `jewel_func(&r)` builds the runnable function, and `JewelFunc::run(node, out, data)` calls it.
7. **Speed.** For each pattern we find the longest literal text it requires. One Aho-Corasick pass
   per table finds which of those literals a line contains, so only those patterns are tried
   (`literal_index_never_skips_a_match` checks this is safe). Captured values are built once per
   thread and shared, as PoB builds them once at load.

### B.3 Acceptance (built)

- **ModCache conformance.** *Conformance* means a line gives exactly PoB's result: the same mods
  (name, type, value, flags, keyword flags, tags) and the same leftover text. Numbers are compared
  at 14 significant digits, because that's how ModCache.lua stores them (quirk Q16).
- The test `modcache_conforms_fully` (`crates/pob-modparser/tests/conformance.rs`) parses all
  23,277 lines and requires 0 mismatches, 0 unported entries, 0 runtime errors and 0 exact
  pattern ties. There are no known differences, so there is no exemption list.
  `parsing_is_order_independent` checks that shared captured values don't leak state.
- **Jewel functions.** The ModCache leaves out `JewelFunc` lines (they hold closures), so a
  separate fixture (`tests/fixtures/jewelfuncs.json`, from `pob-export export --only jewelfuncs`)
  records what PoB's functions do on synthetic nodes. `jewel_functions_match_upstream` checks all
  162 jewel lines.
- **Speed.** About 133,000 lines per second warm (about 100,000 cold). The gate is
  `cargo run --release -p pob-modparser --example throughput -- 3 --min 50000`.
- Full report: `cargo run --release -p pob-modparser --example conformance`.

---

## Part C — Calc pipeline (`pob-calc`, partly built)

Built so far: setup, skill stats, active skills, the start of perform (attributes, life, mana,
reservation, charges), defence, the damage estimates, and the start of offence (skill setup and
skill type stats). They match PoB for builds without passives, items or gems, and the offence
setup matches for every active skill. The rest of offence is next. The formulas themselves are in
[11-calc-formulas.md](11-calc-formulas.md); this part describes the design.

### C.1 Module mapping (keep 1:1 until parity)

| Rust module | PoB Lua file | Responsibility |
|-------------|--------------|----------------|
| `output.rs` | `Calcs.lua` | **built:** `build_output` (`calcs.buildOutput`: full DPS, cost warnings, the tree's values) and `MiscCalculator` (`calcs.getMiscCalculator`: the build calculated in `CALCULATOR` mode with a `CalcOverride`: conditions, nodes added or removed, an item in a slot, a gem in a socket group's slot; its calculations share one `CALCULATOR` cache, which mirages and full DPS also use) |
| `power.rs` | `CalcsTab.lua` (`PowerBuilder`), `Data.lua` (`powerStatList`) | **built:** node power for the tree's heat map: each node added (or removed) through the misc calculator, by PoB's stat list or its offence/defence measure, with path power and mastery effects, and the cluster jewel notables for the power report; the calculations are planned, run in parallel (rayon, native only) and put together |
| `gem_sort.rs` | `GemSelectControl.lua` (`UpdateSortCache`, `DPSBuilder`, `CalcOutputWithThisGem`, `SortGemList`), `SkillsTab.lua` (`ProcessGemLevel`) | **built:** the Skills tab's "Sort gems by DPS": the supports that fit a group, each gem's DPS in a slot through the misc calculator (`CalcOverride::gem`, in parallel), PoB's colours and list order, and the default gem level |
| `item_sort.rs` | `ItemDBControl.lua` (`ListBuilder`) | **built:** the item browser's "Sort by" a stat: each item calculated in the slots it fits (in parallel, can be stopped), its best value and the list order |
| `compare.rs` | `Build.lua` (`CompareStatList`, `AddStatComparesToTooltip`), `ItemsTab.lua` (`AddItemStatDifferences`, `IsItemValidForSlot`), `PassiveTreeView.lua` (`AddNodeTooltip`), the tooltips in `SkillsTab.lua`, `GemSelectControl.lua`, `ConfigTab.lua` and `TreeTab.lua` | **built:** the stat changes in tooltips, through the misc calculator: an item equipped in each slot it fits, removed, or a flask or tincture switched; a passive allocated (alone and with its path) or unallocated (alone and with its dependents); a gem picked; and changes to a copy of the build (`BuildChange`, `MiscCalculator::calc_build`): a gem switched on or off or set to 20% quality, a config option, a custom modifier group, another tree |
| `party.rs` | `PartyTab.lua`, `ModTools.lua` | **built:** the party tab's saved text (`<Party>`'s `ImportedBuffs` blocks) parsed as PoB's `ParseBuffs` does: the member's flags and outputs, its auras, curses, warcries and links (`parseFormattedSourceMod`), and the enemy's conditions and mods; the member is an actor tags can name (`actor = "partyMembers"`); `labels` makes the lists the tab shows |
| `build_compare.rs` and `build_compare/` | `CompareTab.lua`, `CompareEntry.lua`, `TradeHelpers.lua` | **built:** the Compare tab's texts for two calculated builds: the stats, the socket groups paired up, the items slot by slot, the Calcs rows and the options; `power.rs` is the "Compare Power Report" (`ComparePowerBuilder`), calculated in parallel |
| `party_export.rs` | `PartyTab.lua`, `CalcPerform.lua` | **built:** what the build gives to its party (PoB's `buffExports` and `exportBuffs`), as the texts another build's party tab reads |
| `full_dps.rs` | `Calcs.lua` | **built:** `calcs.calcFullDPS`: each skill marked "Include in Full DPS" calculated as the main skill (`CALCULATOR` mode), counted by `getActiveSkillCount`, with its minion's and mirages' damage, the best ailments once, and the list the sidebar shows |
| `setup.rs` | `CalcSetup.lua` | `init_env`, `init_mod_db`, tree/item/jewel merging, gem → active skill |
| `perform.rs` | `CalcPerform.lua` | `perform(env)`: attributes, conditions, charges, buffs, auras, curses, reservation, passes |
| `triggers.rs` | `CalcTriggers.lua` | `calcs.triggers`: the trigger config table (lookup by skill, trigger support and granting item, `getUniqueItemTriggerName`), `defaultTriggerHandler` (source search through the skill cache, cooldown caps, hit/crit/trigger chances, the rotation simulation), Cast while Channelling's and Focus's handlers |
| `skill_cache.rs` | `Common.lua`, `Calcs.lua` | the skill cache (`GlobalCache.cachedData`): `skill_uuid` (`cacheSkillUUID`), `cache_data` at the end of `perform`, `build_active_skill` (another skill calculated as the main skill in a fresh environment, without breakdowns or damage estimates), `limited_skills` as the recursion cap |
| `flasks.rs` | `CalcPerform.lua` | Mageblood, `mergeFlasks`, `mergeTinctures` (flasks and tinctures in use) |
| `actor_misc.rs` | `CalcPerform.lua` | `doActorMisc`: fortification, onslaught, rage, Arcane Surge and other states |
| `minion.rs` | `CalcActiveSkill.lua`, `CalcPerform.lua` | the main skill's minion: its skills (`createMinionSkills`, also for the other summoning skills), mod database (`initMinionModDB`, `addMinionItems`), and `with_minion`, which calculates it in the player's place (a hostile one in the enemy's camp) |
| `buffs.rs` | `CalcPerform.lua` | the buff loop: buffs, guards, warcries, auras, debuffs and curses on the player, the minion and the enemy (minions' own skills too), extra auras |
| `skills.rs` | `CalcSetup.lua` | the active skills from the socket groups: supports per group, gem properties, socket mods, main skill |
| `active_skill.rs` | `CalcActiveSkill.lua` | `create_active_skill`, `build_active_skill_mod_list`, support compatibility, skill flags |
| `offence.rs` | `CalcOffence.lua` | hit damage, conversion, crit, accuracy, speed, DoT, ailments, impale, DPS |
| `offence/skill_funcs.rs` | `Data/Skills/*.lua` | the skills' Lua functions (`initialFunc`, `preDamageFunc`, ...), ported by hand |
| `defence.rs` | `CalcDefence.lua` | resists, armour/evasion/ES/ward, block/suppression, recovery, EHP, max hit |
| `triggers.rs` | `CalcTriggers.lua` | trigger rates (CoC, CwC, totems, Mjolner…) |
| `mirages.rs` | `CalcMirages.lua` | **built:** `calcs.mirages`: Mirage Archer and Sacred Wisps (a copy of the main skill calculated in a side `CALCULATOR` environment, its DPS added to the combined DPS), Saviour's Reflection and Tawhoa's Chosen (the best matching skill's copy replaces the main skill's calculation), General's Cry (the mirages' mods on the main skill) |
| `tools.rs` | `CalcTools.lua` | `calc_val`, `calc_mod`, `skill_cfg`, damage-type helpers |
| `breakdown.rs` | `CalcBreakdown.lua` | breakdown structures for the Calcs tab |
| `calc_sections.rs` | `CalcSections.lua`, `CalcFormat.lua`, `CalcsTab:CheckFlag` | **built:** the Calcs tab's sections (exported to `calc_sections.json`), which rows show and each cell's text (`formatCalcStr`), checked cell by cell against PoB's Calcs tab calculation (`CalcMode::Calcs`, PoB's `CALCS` mode: the tab's own socket group, skill choices and buff mode) |
| `config_view.rs` | `ConfigVisibility.lua`, `calcs.buildOutput` | **built:** the Configuration tab's options and which ones a build makes relevant |
| `config.rs` (in `pob-build`) | `ConfigOptions.lua` | option definitions (generated) + `apply` functions (hand-ported) |
| `sidebar.rs` | `BuildDisplayStats.lua`, `Build.lua` | **built:** the sidebar's stat rows (PoB's `displayStats`, `AddDisplayStatList`, `FormatStat`, `formatNumSep`) and warnings, checked row by row against PoB |

### C.2 Env model

```rust
pub struct Env<'d> {
    pub data: &'d GameData,
    pub mode: CalcMode,                 // Main | Calculator | CalcMisc …
    pub build: &'d BuildInput,          // tree spec, items, skills, config (read-only)
    pub player: Actor,
    pub enemy: Actor,
    pub minion: Option<Actor>,
    pub party: Option<PartyInput>,
    pub skills: Vec<ActiveSkill>,       // actors refer to skills by index
    pub main_skill: Option<SkillIdx>,
    pub aux: AuxState,                  // buff/aura/curse lists, global limits, item mod caches
}

pub struct Actor {
    pub mod_db: ModDb,
    pub output: Output,                 // StatKey-indexed f64 + side tables
    pub breakdown: Option<Breakdowns>,
    pub main_skill: Option<SkillIdx>,
    pub weapon_data: [Option<WeaponData>; 2],
    pub item_list: SlotMap,
    // ...
}
```

This `Actor` struct will implement the `pob_mods::Actor` trait (Part A.2).

#### Names of flags, skill types and skill data

PoB keys these by text, so a typo quietly reads `nil`. Here each name is an enum variant, and a
typo doesn't compile:

| PoB | Here | Stored as |
|-----|------|-----------|
| `activeSkill.skillFlags.hit` | `SkillFlag::Hit` | `SkillFlags`, one bit per flag |
| `activeSkill.skillTypes[SkillType.Spell]` | `SkillType::Spell` | `SkillTypes`, one bit per type |
| `activeSkill.skillData.cooldown` | `SkillDataKey::Cooldown` | `BTreeMap<SkillDataKey, DataValue>` |

- The enums are in `pob-types`. `codegen` generates them: PoB has no list of its flags and data
  keys, so `tools/pob-export/src/skill_names.rs` collects them from the game data and PoB's Lua.
- A variant is PoB's name with a capital first letter. `name()` gives PoB's name back.
- `from_name()` is for names that come from data (a stat's flag, a `SkillData` mod) or are built
  from parts (`{damage type}Min`). `tests/typed_names.rs` fails if code uses it on fixed text.
- Output names and mod names stay text: outputs must keep PoB's exact names, many of them built
  from parts, and mod names are an open set that the ModParser makes (interned as `ModName`).

### C.3 `Output` representation

PoB writes thousands of distinct string keys, and many are built at runtime
(`output[damageType.."MinBase"]`, `"MainHand"`/`"OffHand"` sub-tables).

- `StatKey` is an interned string id (built, in `pob-types`). Keys built at runtime are interned
  on first use.
- `Output { nums: Vec<f64> (dense by StatKey, NaN = nil), bools, tables (MainHand/OffHand) }`.
- Accessors mirror Lua: `out.get(k) -> Option<f64>`, `out.set(k, v)`.
- After parity, hot keys may become struct fields if profiling shows a need.

### C.4 Porting order (vertical slices, each gated by parity on a set of builds)

1. **Skeleton**: `init_env` for a blank level-1 character, attributes, life/mana/ES, base resists,
   Default Attack DPS. *(Parity: the "new build" output.)*
2. **Tree + items**: node/item mod merging, weapon data, armour/evasion/ES, resists, block.
3. **Simple hits**: a non-triggered spell (Fireball/Arc) and a melee attack (Cyclone), including
   conversion, crit, speed, accuracy, and supports.
4. **Buffs/auras/curses/charges** and reservation (`perform.rs` passes).
5. **Ailments + DoT**: ignite/bleed/poison, skill DoT, impale.
6. **Minions/totems/traps/mines/brands**, then **triggers** and **mirages**.
7. **Defence depth**: EHP, max hit, recovery, recoup, guard, MoM/EB/Petrified Blood, etc.
8. **Full DPS**, party tab inputs, `misc_calculator` (stat deltas), node/item power.
9. **Long tail** driven by the parity report (sort failing builds by first differing stat).

Within each slice, **translate the Lua faithfully, including its quirks**. Record suspected PoB
bugs in [upstream-quirks.md](upstream-quirks.md) and keep PoB's behaviour until parity is reached.

### C.5 Numeric rules

- `f64` everywhere. Copy PoB's `round`, `m_floor`, `m_ceil`, `m_min`/`m_max` exactly
  (`pob_mods::precision::round` already does `round(x, digits)`).
- Keep the order of operations where floating point could differ (`a * b / c` vs
  `a * (b / c)`).
- Default parity tolerance: `|a-b| <= 1e-9 * max(|a|,|b|,1)`. Per-stat exceptions are documented.
- Decide whether parsed numbers should be rounded to 14 digits like the ModCache (quirk Q16).
