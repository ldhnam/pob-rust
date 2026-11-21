# 04 — Calc Engine (mods, ModParser, calcs)

This is about 80% of the project's risk. The order of work is: **mod system → ModParser → calc
pipeline**, each verified against upstream before the next starts.

---

## Part A — Mod system (`pob-mods`)

### A.1 Types

```rust
pub struct Mod {
    pub name: ModName,              // interned
    pub ty: ModType,                // Base | Inc | More | Flag | Override | List | Max | Min | Chance | Dummy | NumericFlag
    pub value: ModValue,
    pub flags: ModFlags,            // bitflags u64
    pub keyword_flags: KeywordFlags,// bitflags u64
    pub source: ModSource,          // e.g. Tree(node_id), Item(slot, name), Skill(id), Config, Base
    pub tags: SmallVec<[Tag; 2]>,
}

pub enum ModValue {
    Number(f64),
    Bool(bool),
    List(Box<ListValue>),           // typed payloads for LIST mods (ExtraSkill, ExtraSupport, JewelFunc, ...)
}

pub enum Tag {
    Multiplier { var: VarList, div: f64, limit: Option<f64>, limit_var: Option<Var>, base: f64, actor: Option<ActorRef>, global_limit: Option<(f64, GlobalLimitKey)> },
    MultiplierThreshold { var: VarList, threshold: f64, threshold_var: Option<Var>, upper: bool, actor: Option<ActorRef> },
    PerStat { stat: StatList, div: f64, limit: Option<f64>, base: f64, actor: Option<ActorRef>, global_limit: Option<(f64, GlobalLimitKey)> },
    PercentStat { stat: StatList, percent: f64, actor: Option<ActorRef> },
    StatThreshold { stat: StatList, threshold: f64, threshold_stat: Option<StatKey>, upper: bool, actor: Option<ActorRef> },
    DistanceRamp { ramp: Vec<(f64, f64)> },
    MeleeProximity { ramp: (f64, f64) },
    Limit { limit: f64, limit_var: Option<Var> },
    Condition { var: CondList, neg: bool },
    ActorCondition { actor: ActorRef, var: CondList, neg: bool },
    ItemCondition { /* searchCond, rarityCond, itemSlot, bothSlots, neg */ },
    SocketedIn { slot_name: SlotRef, keyword: Option<..>, socket_color: Option<..> },
    SkillName { names: Vec<String>, include_transfigured: bool, neg: bool },
    SkillId { id: GrantedEffectId },
    SkillPart { parts: Vec<u8>, neg: bool },
    SkillType { types: SkillTypes, neg: bool },
    SlotName { slot: SlotRef, neg: bool },
    BaseFlag(ModFlags),
    ModFlagOr(ModFlags),
    KeywordFlagAnd(KeywordFlags),
    MonsterTag { tags: Vec<String> },
}
```

The implemented types live in `crates/pob-mods/src/{lib,tag,value}.rs` (T2.2): `Tag` has one variant per upstream tag type (26), with the union of the fields `EvalMod` reads and those found in the ModCache; `ListValue` types the `LIST` payloads by shape. The sketch above is the original plan.

Generate the `Tag` field list by **auditing every tag constructor in ModParser and data**. The exporter
can enumerate keys seen per tag type from `ModCache.lua`, so no field goes missing.

### A.2 Stores

- `ModList`: `Vec<Mod>` with the same query API.
- `ModDb`: `IndexMap<ModName, Vec<Mod>>` + `conditions: HashMap<Var, bool>` +
  `multipliers: HashMap<Var, f64>`.
- **Parent chain** (upstream `ModStore.parent`): query through a `ModQuery` view, not ownership:

```rust
pub struct ModQuery<'a> {
    layers: SmallVec<[&'a dyn ModSource; 3]>,  // e.g. skill_mod_list → actor.mod_db
    ctx: EvalCtx<'a>,                           // read-only view needed by EvalMod
}
pub struct EvalCtx<'a> {
    pub actor: ActorId,
    pub outputs: &'a ActorOutputs,              // player/minion/enemy outputs (read-only snapshot)
    pub conditions: &'a ConditionSet,
    pub multipliers: &'a MultiplierSet,
    pub global_limits: &'a mut GlobalLimits,    // or RefCell, see note
}
```

**Borrow-checker hazard.** Upstream `EvalMod` reads `actor.output` (`PerStat`, `StatThreshold`)
while CalcPerform/Offence/Defence write `output` in between queries. Plan:

- Calc code keeps `&mut Output` for the current actor and passes `&Output` to query helpers. Split
  borrows on `Env { player: Actor, enemy: Actor, minion: Option<Actor> }` by field.
- When a query needs the actor's own output while that output is being mutated, read from the same
  `&mut` reborrowed as `&` around the call (sequential, no aliasing). Wrap the pattern in macros
  (`sum!(env.player, Base, cfg, "Life")`) to keep call sites close to the Lua.

### A.3 Query semantics (port exactly from `ModStore.lua` / `ModDB.lua`)

- `sum(ty, cfg, names…)`, `more(cfg, names…)` (multiplicative and rounded the upstream way),
  `flag`, `override`, `list`, `tabulate`, `max`, `min`, `has_mod`.
- `cfg` = `ModCfg { flags, keyword_flags, source, skill_name, skill_id, skill_types, skill_part,
  slot_name, skill_cond, skill_grantedEffect, actor, ... }`. Port `CalcTools.lua` `getSkillCfg`-style helpers.
- Flag matching: `(mod.flags & cfg.flags) == mod.flags`, with the keyword-flag OR/AND rules from
  `ModStore:EvalMod`/`ModDB:Sum`. Copy the bit logic literally.
- `scale_add_mod` / `scale_add_list` rounding rules (they matter for e.g. 50% effect jewels).

### A.4 Tests

Port `spec/System/*` assertions that touch the mod store. Add property tests that compare
`ModDb` and `ModList` (they must agree for the same mods).

---

## Part B — ModParser (`pob-modparser`)

### B.1 Structure of upstream `ModParser.lua`

`parseMod(line)` pipeline:

1. `jewelFuncList` (radius jewel functions) → `JewelFunc` LIST mod
2. cluster jewel skill lookup, `unsupportedModList`
3. `specialModList` (≈4k entries; ~1,280 are functions of the captures). **Must consume the whole line**
4. `preFlagList` (leading "Attacks have …", "Minions deal …"), then `preSkillNameList`
5. `formList` → mod form (`INC`, `RED`, `MORE`, `LESS`, `BASE`, `GAIN`, `PEN`, `DMG`, `FLAG`, …)
6. `modTagList` (per-charge, conditions; may be a function)
7. `modNameList` → stat name(s), then `modFlagList` → flags/keywordFlags/tags
8. Post-processing: damage-type expansion, minion wrapping, `nearbyRewrites`, conquered-tree rewrites

`scan(line, list)` picks the **earliest, then longest, then longest-pattern** match across all
patterns in a table, removes the match, and returns captures. Iteration is `pairs`, so ties at
equal pattern length are order-dependent (rare, and logged as known diffs).

### B.2 Approach

1. **`pob-lua-pattern` crate**: line-by-line port of Lua 5.1 `lstrlib.c` `str_find_aux` /
   `match` / `gsub` (~600 lines of C). Patterns are copied **verbatim** from upstream, so there is no
   regex translation error class. Pre-compile into a small IR for speed if profiling demands it.
   A regex prefilter (literal substrings via `aho-corasick`) narrows the ~4k candidates per line.
2. **Codegen for declarative tables.** `pob-export --codegen modparser` loads `ModParser.lua` in
   mlua, walks `formList`, `modNameList`, `modFlagList`, `preFlagList`, and the **non-function**
   entries of `modTagList` and `specialModList`, and emits Rust source (`generated/*.rs`) with static tables.
3. **Hand-port function entries.** Codegen emits a stub per function entry with the Lua source as
   a comment and a `todo!()` body, keyed by pattern:

   ```rust
   // upstream: ModParser.lua specialModList["(%d+)%% increased life recovery rate per (%d+)%% missing unreserved life"]
   // function(num, _, div) return { mod("LifeRecoveryRate", "INC", num, { type = "PerStat", stat = "MissingUnreservedLifePercent", div = tonumber(div) }) } end
   fn sm_0421(c: &Caps) -> ModVec {
       mods![m("LifeRecoveryRate", Inc, c.num(1), per_stat("MissingUnreservedLifePercent").div(c.num(2)))]
   }
   ```
   A macro DSL (`mods!`, `m()`, `flag()`, `cond()`, `per_stat()`) keeps each port to 1–3 lines.
   Many function entries are mechanical, so a Lua-AST → Rust transpiler for the common
   `return { mod(...) }` shape can do 60–80% automatically. Hand-port the rest.
4. **Upstream helper functions** used in entries (`explodeFunc`, `grantedExtraSkill`,
   `triggerExtraSkill`, `extraSupport`, `getSimpleConv`, `dealNoNonDamageType`, `timelessJewel`,
   jewel funcs) are ported once by hand.
5. **Radius jewel functions** (`jewelOtherFuncs`, `jewelSelfFuncs`, threshold funcs) are closures over the
   tree. Port them as `enum JewelFunc` + `fn apply(&self, node, out, data)`.

### B.3 Acceptance

- **ModCache conformance**: every `(line → mods, leftover)` pair in upstream `ModCache.lua` must
  match exactly (mod name/type/value/flags/keywordFlags/tags deep-equal, leftover string equal).
  Report: total / pass / fail-by-category. Gate: **100%** except listed known diffs.
- Plus upstream `spec/System/TestItemMods_spec.lua` / `TestItemParse_spec.lua` style unit tests.

---

## Part C — Calc pipeline (`pob-calc`)

### C.1 Module mapping (keep 1:1 until parity)

| Rust module | Upstream | Responsibility |
|-------------|----------|----------------|
| `calcs.rs` | `Calcs.lua` | `build_output`, `calc_full_dps`, `misc_calculator`, `build_active_skill` |
| `setup.rs` | `CalcSetup.lua` | `init_env`, `init_mod_db`, tree/item/jewel merging, gem → active skill construction |
| `perform.rs` | `CalcPerform.lua` | `perform(env)`: attributes, conditions, charges, buffs, auras, curses, reservation, passes |
| `active_skill.rs` | `CalcActiveSkill.lua` | `create_active_skill`, `build_active_skill_mod_list`, support compat, skill flags |
| `offence.rs` | `CalcOffence.lua` | hit damage, conversion, crit, accuracy, speed, DoT, ailments, impale, DPS combine |
| `defence.rs` | `CalcDefence.lua` | resists, armour/evasion/ES/ward, block/suppression, recovery, EHP, "max hit" |
| `triggers.rs` | `CalcTriggers.lua` | trigger rates (CoC, CwC, totems, Mjolner…) |
| `mirages.rs` | `CalcMirages.lua` | mirage archer, general's cry, saviour… |
| `tools.rs` | `CalcTools.lua` | `calc_val`, `calc_mod`, `skill_cfg`, damage-type helpers |
| `breakdown.rs` | `CalcBreakdown.lua` | breakdown structures for Calcs tab |
| `sections.rs` | `CalcSections.lua` | **data** (exported/codegen) describing Calcs tab rows |
| `config.rs` (in `pob-build`) | `ConfigOptions.lua` | option definitions (codegen) + `apply` fns (hand-port) |
| `display_stats.rs` | `BuildDisplayStats.lua` | sidebar stat list (data) + formatting |

### C.2 Env model

```rust
pub struct Env<'d> {
    pub data: &'d GameData,
    pub mode: CalcMode,                 // Main | Calculator | CalcMisc …
    pub build: &'d BuildInput,          // tree spec, items, skills, config (immutable)
    pub player: Actor,
    pub enemy: Actor,
    pub minion: Option<Actor>,
    pub party: Option<PartyInput>,
    pub skills: Vec<ActiveSkill>,       // arena; actors refer by SkillIdx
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

### C.3 `Output` representation

Upstream writes thousands of distinct string keys, and many are composed at runtime
(`output[damageType.."MinBase"]`, `"MainHand"`/`"OffHand"` sub-tables).

- `StatKey` = interned string id. A generated `const` set covers known keys (scraped from upstream by grepping
  `output%.(%w+)` / `output%[...%]` and from `CalcSections`/`BuildDisplayStats`). Runtime interning handles composed keys.
- `Output { nums: Vec<f64> (dense by StatKey, NaN = nil), bools, tables (MainHand/OffHand sub-outputs) }`.
- Accessors mirror Lua: `out[k]`, `out.get(k) -> Option<f64>`, `out.set(k, v)`.
- After parity, hot keys may be promoted to struct fields if profiling shows a need.

### C.4 Porting order (vertical slices, each gated by parity on a build subset)

1. **Skeleton**: `init_env` for a blank level-1 character, attributes, life/mana/ES, base resists.
   Default Attack DPS. *(Parity: "new build" output.)*
2. **Tree + items**: node/item mod merging, weapon data, armour/evasion/ES, resists, block.
3. **Simple hits**: a non-triggered spell (Fireball/Arc) and a melee attack (Cyclone), including conversion,
   crit, speed, accuracy, and supports.
4. **Buffs/auras/curses/charges** and reservation (`perform.rs` passes).
5. **Ailments + DoT**: ignite/bleed/poison, skill DoT, impale.
6. **Minions/totems/traps/mines/brands**, then **triggers** and **mirages**.
7. **Defence depth**: EHP, max hit, recovery, recoup, guard, MoM/EB/Petrified Blood, etc.
8. **Full DPS**, party tab inputs, `misc_calculator` (stat deltas), node/item power.
9. **Long tail** driven by the parity report (sort failing builds by first differing stat).

Within each slice, **translate the Lua faithfully, including its quirks**. File any suspected upstream
bug as an issue, and keep the upstream behavior (behind a comment) until parity is reached.

### C.5 Numeric parity rules

- `f64` everywhere. Port `Common.lua` `round`, `m_floor`, `m_ceil`, `m_min/m_max` semantics exactly
  (incl. `round(x, digits)` implementation).
- Keep operation order where floating point could differ (e.g. `a * b / c` vs `a * (b / c)`).
- Tolerance in parity: `|a-b| <= 1e-9 * max(|a|,|b|,1)` by default. Per-stat overrides are documented.
