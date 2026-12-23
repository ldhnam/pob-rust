# 11 — Calc formulas

This page lists the formulas the calc engine (`pob-calc`) computes, in the order PoB runs them.
Each section names PoB's Lua function and the Rust function that ports it, so you can read the
two side by side. Everything here is checked against PoB by the `calc_output` test
([07](07-testing-and-parity.md)).

The page covers what is ported so far: the start of `calcs.perform`, the defence pass, the
damage estimates, offence (skill setup, durations, costs, hit chance, speed, crits, the
damage passes, leech, ailments, damage over time, self hits and combined DPS), and the output
step after it. For builds with passives, items, jewels, flasks, gems, granted skills and
minions, the whole output table matches PoB.

## 0. Notation

PoB stores everything as mods and asks its mod database for totals. These short forms are used
below:

| Short form | Meaning | PoB | Rust |
|---|---|---|---|
| `base(X)` | sum of `BASE` mods named X | `modDB:Sum("BASE", nil, "X")` | `Q::sum(ModType::Base, &["X"])` |
| `inc(X)` | sum of `INC` (increased/reduced) mods, in percent | `modDB:Sum("INC", nil, "X")` | `Q::sum(ModType::Inc, ..)` |
| `more(X)` | product of `MORE` (more/less) mods: `Π (1 + v/100)` | `modDB:More(nil, "X")` | `Q::more` |
| `flag(X)` | whether any `FLAG` mod X applies | `modDB:Flag(nil, "X")` | `Q::flag` |
| `override(X)` | the first `OVERRIDE` mod X, if any | `modDB:Override(nil, "X")` | `Q::override_number` |
| `max(X)` | the largest `MAX` mod above 0, if any | `modDB:Max(nil, "X")` | `Q::max` |
| `mod(X, ..)` | `(1 + inc(X, ..)/100) × more(X, ..)` | `calcLib.mod` | `Q::modv` |
| `val(X)` | `base(X) × mod(X)`, or 0 when `base(X)` is 0 | `calcLib.val` | `Q::val` |
| `round(x)` | half up: `floor(x + 0.5)` | `round` | `tools::round` |
| `round(x, d)` | half up at `d` decimals | `round(x, d)` | `tools::round_dec` |
| `trunc(x)` | towards zero (Lua's `math.modf`) | `m_modf` | `f64::trunc` |

Several names in one query are summed together, e.g. `inc(Armour, Defences)`. Constants such as
`LowPoolThreshold` come from PoB's `data.misc` (`data/poe1/data_misc.json`).

`more(X)` rounds as it goes: for each name, the product of one list's mods is rounded to two
decimals (more for a few names). A skill's query reads three lists: the mods it gained during the
calculation, its own mods, and its actor's. So where a mod is kept can change the result: 35% more
and 30% less damage in one list make 0.95, in two lists 0.945. That is why `perform` starts a new
list on top of each skill's own (`ModList::start_layer`), as PoB does.

Outputs PoB never sets stay missing rather than 0 or false. PoB's `Flag` returns nil when no mod
matches, so flag outputs (`ChaosInoculation`, the immunities) only appear when true.

PoB's main output is built in `MAIN` mode, which also builds breakdowns (the text shown when
hovering a stat). Code inside `if breakdown then` therefore runs, and a few of those blocks
change outputs (quirk Q46). The port copies those changes and leaves out the rest.

## 1. Perform: attributes, life and mana

PoB: `calcs.perform` (`CalcPerform.lua`). Rust: `perform::perform`.

### The passive tree (setup)

PoB: `calcs.initEnv` and `calcs.buildModListForNode` (`CalcSetup.lua`). Rust: `tree.rs`.

- Each allocated node gives its mods (a mastery, its selected effect's; a keystone, a
  `Keystone` list mod). A node with "has no effect" loses its mods; `PassiveSkillEffect` scales
  them by `mod(PassiveSkillEffect)`.
- Counts: `Multiplier:AllocatedNotable`, `…Keystone`, `…Mastery`, `…MasteryType` and
  `…LifeMastery`.
- At the start of perform, each named keystone adds its mods once (`modLib.mergeKeystones`).
  A keystone from an item gets the item's source. The names are the tree's keystones, then the
  timeless jewels' (Divine Flesh, Corrupted Soul, Inner Conviction, ...), which items grant too.
- Timeless jewels conquer the passives in their radius: PoB's tables give, for a jewel's seed and
  a passive, the passive that replaces it or the stats added to it. This comes after tattoos
  and before other radius jewels (`pob_tree::timeless`).
- Tattoos replace a node's mods (the node keeps its type); cluster jewels add their nodes,
  with their own mods.
- Radius jewels (from the items step) run their functions on the nodes in their radius:
  "Other" ones (conversions) before the "no effect" and effect scaling steps, threshold and
  "Self"/"SelfUnalloc" ones after. Conversion and threshold jewels also see the unallocated
  nodes in their radius, and each jewel may add mods once every node is done. Passives with
  `ExtraJewelFunc` give jewels more functions; PoB then runs the whole setup again with them.
  The radius sizes depend on the tree: those before 3.16 have their own (`radii_of`, quirk Q72).
- Granted nodes count as allocated (Rust `setup::granted_nodes`): "Allocates <notable>"
  (anoints, Putrid Seed) looks the name up among the notables, then the ascendancy notables.
  Forbidden Flame and Forbidden Flesh grant an ascendancy notable both name, from opposite
  sides, when both jewels are for the character's class. Granted nodes don't change the
  allocation counts.

### Items (setup)

PoB: the item part of `calcs.initEnv`. Rust: `items.rs`.

- Slots in PoB's order. The second weapon set counts when chosen; grafts only on 3.27 trees,
  Wickerman slots only on 3.30 trees, the third ring only with "AdditionalRingSlot". An abyss
  jewel needs its item to have enough abyssal sockets and is scaled by its socketed jewel effect.
  "Can't use <slot>" items switch off every other item along a chain.
- Each item's mods (from `Item:BuildModList`) go into the item database. Gloves and boots with
  increased bonus effect are scaled by `mod(EffectOfBonusesFrom<Slot>) − 1` and merged; a
  quiver with Widowhail by `1 + inc/100`. Kalandra's Touch copies the other ring's mods.
- Counts per item: `<Rarity>Item`, influences (`ShaperItem`, `NonShaperItem`, …), `<Type>Item`,
  ring bases, empty sockets per colour; abyss jewel counts; flasks give `Have<Flask>`.
- The weapon data comes from each hand's item: unarmed without a main hand weapon, unarmed in
  both hands with Hollow Palm Technique.
- Jewel sockets come after the equipment: a jewel counts when its socket is allocated and
  within its limit ("Limited to"). Split Personality's effect grows by its value per node
  between the socket and the class start; The Adorned raises corrupted magic and rare jewels'
  effect. Jewels with a radius list their functions for the tree.

### Skills from socket groups (setup)

PoB: the skill part of `calcs.initEnv`. Rust: `skills.rs`.

- Groups in use: the main group (`mainSocketGroup`, at most the number of groups) and every
  enabled group whose slot isn't in the other weapon set.
- Supports: each group collects its support gems and the supports its item grants
  (`ExtraSupport`, not for granted skills). Of two copies, the higher level (then quality)
  wins; a "plus" version (`plusVersionOf`) replaces the plain one. "Socketed support gems have
  no effect" drops the group's support gems.
- A gem's level and quality: its own, plus `GemProperty` mods whose keyword matches the gem
  (e.g. "+1 to Level of Socketed Gems"; a gem name also matches its transfigured versions),
  plus `MatchingSocketQualityBonus` (10) quality in a socket of the gem's colour.
- Each socketed gem adds its slot's `SocketProperty` mods once, and each group its
  `GroupProperty` mods (quirk Q49).
- Each active gem effect (a Vaal gem has two; one with global effects only when enabled)
  becomes an active skill with the group's supports. Its mod list adds supports that raise the
  supported gem's level or quality (`SupportedGemProperty`, e.g. Empower), and
  `Gem<Item|Global|Support><Level|Quality>` and `GemSocketQuality` record mods.
- Main skill: the main group's `mainActiveSkill`-th skill (0 picks none); without one, Default
  Attack at level 1.
- Gems add their attribute requirements.
- Granted skills (passives first, then items in slot order, then curses from the config tab
  that need influenced items) get groups of their own: a saved group with the same source,
  slot, skill and level is reused, otherwise a new group goes at the end; groups whose source
  grants nothing any more are dropped. A granted skill has no gem data, takes the supports of
  every group in its slot (unless "no supports"), and supports from items skip it. Granted
  skills that need influenced items count only with enough of them.
- Kills that can explode (items and passives with `CanExplode`) add one "On Kill Monster
  Explosion" gem per source to an `Explode` group.
- A group's imbued support (saved with the group) adds a level 1 support for the group's slot.
  `LinkedSupport` ("Socketed Support Gems can also support Skills from your Main Hand") adds the
  supports of the item's slot to the target slot's skills.
- The gems of a slot's enabled groups count for the item's socket multipliers
  (`SocketedGemsIn<slot>`, per colour, skill gems, empty sockets).

### Flasks and tinctures (`mergeFlasks`, `mergeTinctures`)

PoB: the flask part of `calcs.perform`. Rust: `flasks.rs`.

- Mageblood: `LeftActiveMagicUtilityFlasks` switches on that many magic utility flasks (not
  life, mana or hybrid) from the first flask slot, `RightActiveMagicUtilityFlasks` from the
  last.
- Flask effect: `effect = 1 + (inc(FlaskEffect, player) + the flask's own effectInc +
  inc(<Base>FlaskEffect) for Iron/Granite/Ruby/Sapphire/Topaz + inc(MagicUtilityFlaskEffect)
  for magic utility flasks + inc(MagicFlaskNoAdjacentEffect) for a magic flask with no flask
  next to it) / 100`. The sums are read once, before the first merge.
- Each flask in use whose instant recovery is below 100% sets `UsingFlask` and `Using<Base>`
  (and `UsingLifeFlask`, `UsingManaFlask`). Its buff mods and own mods, scaled by `effect`, go
  into groups: buffs by base, a unique's mods by its name, a magic flask's mods by the mods
  themselves. In each group a mod with the same name, type, flags and tags keeps only the
  highest value (`mergeBuff`). Iron Flask: `UnbrokenWard` when the charges from ward breaking
  cover the charges used.
- A second merge after buffs adds recovery from life and mana flasks whose effect isn't removed
  at full life: `total = base × (1 − instant/100) × (1 + inc(Flask<Type>Recovery)/100) ×
  more(Flask<Type>Recovery) × (1 + inc(FlaskDuration)/100)`, `duration = flask duration ×
  (1 + inc(FlaskDuration)/100) / (1 + inc(FlaskRecoveryRate)/100) /
  (1 + inc(Flask<Type>RecoveryRate)/100) / more(Flask<Type>RecoveryRate)`, giving
  `<Type>Recovery = total / duration`, scaled by `effect`.
- Tinctures need mana to burn (or Weeping Wounds). Up to `TinctureLimit` of them set
  `UsingTincture` and `Using<Base>`; their mods are scaled by `floor((1 + inc/100) ×
  (1 + quality/100) × 100) / 100`. With "TinctureRangedWeapons", melee weapon buffs also apply
  to ranged weapons.
- "Gain maximum Life instead of maximum Energy Shield from equipped Armour items": each armour
  piece's energy shield becomes `Life` (Rust `perform::armour_es_to_life`).

### The active skills in perform

PoB: the loop over `env.player.activeSkillList` at the start of `calcs.perform`. Rust:
`perform::per_skill_effects`.

- Brands: `attachedBrandCount` (the configured count, at most the attach limit) and the
  `ActiveBrand`, `BrandsAttachedToEnemy` and enemy `BrandsAttached` multipliers.
- Totems: `ActiveTotemLimit` from the main skill's limit, `TotemsSummoned`.
- Hexes get `CurseEffect` from Doom (`HexDoomStack`, at most `MaxDoom`).
- Shock Ground and Vaal Lightning Trap: `ShockOverride` on Shocked Ground.
- Bonechill (`HasBonechill`), Skitterbots' shock, chill and scorch, and skills that always
  chill: the enemy is chilled, and after buffs each such skill sets
  `ChillOverride = 10 × mod(EnemyChillEffect)`.
- Rallying Cry and Seismic Cry bonuses once; skills triggered on death.
- Each ailment's maximum is the highest among the active skills.

### Buffs, auras, debuffs and curses

PoB: the buff loop of `calcs.perform`. Rust: `buffs.rs`.

- Each skill's buffs (mods with a `GlobalEffect` tag) are scaled and collected by name; two
  buffs of one name don't stack, the higher value of each mod wins.
- `Buff`: `mult = (1 + (inc(BuffEffect, BuffEffectOnSelf, BuffEffectOnPlayer) +
  inc(<Name>Effect)) / 100) × more(BuffEffect, BuffEffectOnSelf)`, read from the skill's own
  mods when the buff is the skill's own, else from the player's. Sets `AffectedBy<Name>`.
- `Guard`: the same without `<Name>Effect`; every Vaal guard and one other apply (Vaal Molten
  Shell alone).
- `Warcry`: exerted attacks (`Num<Warcry>Exerts`); the buff is scaled by buff effect, by
  `floor(min(power, limit) / div)` for mods tied to warcry power, and by its uptime
  `min(duration / cooldown, 1)`.
- `Aura`: on the player unless it can't affect them, with the player's extra aura mods,
  `mult = (1 + inc(AuraEffect, BuffEffect, BuffEffectOnSelf, AuraEffectOnSelf, AuraBuffEffect,
  SkillAuraEffectOnSelf) / 100) × more(...)`; `AffectedByAura` and `AffectedBy<Name>`. A totem
  main skill gets `Totem` copies of the defences and resistances; with "auras affect enemies",
  enemies get the aura as a debuff.
- `Debuff` and `AuraDebuff` (effective mode): on the enemy, scaled by
  `mod(DebuffEffect)` (an aura's debuff by `mod(AuraEffect, BuffEffect, DebuffEffect)`, with
  the extra aura debuff mods) times its stacks; `AffectedBy<Name>` on both.
- `Curse` and `CurseBuff`: scaled by `(1 + (inc(CurseEffect) + enemy inc(CurseEffectOnSelf)
  [+ inc(AuraEffect) for curse auras]) / 100) × more(CurseEffect) × enemy
  more(CurseEffectOnSelf)` (marks skip the enemy's more). Hexproof enemies need "curses ignore
  hexproof". `ExtraCurse` mods add curses (or curse the player). Each curse's priority adds
  its own, its gem's socket (× 100), its item slot and whether it comes from an aura or
  equipment (`data.cursePriority`); curses fill `EnemyCurseLimit` slots by priority, one mark
  at most, then curses that ignore the limit. The slotted curses set `Cursed`, `Marked` and
  `Multiplier:CurseOnEnemy`.
- After the enemy's ailments: the `ChillEffect`/`ShockEffect` multipliers; each element's
  lowest exposure (plus extra exposure, times exposure effect, at least `ExposureMin`) lowers
  the enemy's resistance; Consecrated Ground raises its damage taken.
- After the loop: the buffs apply (each counting for `Multiplier:BuffOnSelf`), then the extra
  auras one at a time, scaled by `1 + inc(BuffEffectOnSelf, AuraEffectOnSelf) / 100` (times
  more), each a buff too; then keystones again and The Dancing Dervish.
- `buildOutput` (main calculation only) calculates every active skill as the main skill (the
  skill cache) and lists the skills whose cost, from that calculation, is more than the main
  calculation's pool: `LifeUnreserved`, `ManaUnreserved` (plus energy shield when it protects
  mana), `Rage`, `EnergyShield`, each unless the skill's own reservation would leave room
  (`pool + ceil(raw pool × reservedPercent / 100) ≥ cost`); and the percent costs against
  `LifeUnreservedPercent`/`ManaUnreservedPercent`. The main skill's own shortfall also sets
  `<Cost>Warning`. The sidebar shows the lists as "You do not have enough <pool> to use: ...".

### The skill cache (`GlobalCache`, Rust `skill_cache`)

- Every `perform` ends by caching its outputs under the main skill's id (`cacheSkillUUID`:
  `name_SLOT_gem_group`, spaces removed, `NO_SLOT` without a slot). `buildActiveSkill`
  calculates a skill as the main skill in a fresh environment of the same build and mode,
  without breakdowns (`buildBreakdown`, so breakdown-only outputs such as the blended ailment
  multipliers, the flask outputs and red requirement strings stay out) and without the damage
  estimates and allies' life (`skipEHP`). `limitedSkills` lists skills that mustn't start their
  own calculation again.
- Before the buff loop, skills on their second part take stages from their cached outputs:
  Blight `min(floor(Speed × Duration) − 1, BlightBaseMaxStages − 1)` (read with the main
  skill's config), Penance Brand of Dissipation `clamp(floor(HitSpeed × Duration) − 1, 0, 19)`,
  Scorching Ray 7, as `Multiplier:<name>MaxStages` and `…StageAfterFirst`; Earthquake of
  Amplification `Multiplier:100msEarthquakeDuration = floor(Duration × 10)`.

### Triggers (`calcs.triggers`, Rust `triggers`)

- Run after defence, before offence, for the main skill (and the minion's, between its defence
  and offence). Skipped for a disabled or limited skill. The entry is looked up by skill id,
  skill name, trigger support name (`triggeredBy`: the first support with `isTrigger`; a second
  one disables the skill), that name without "Awakened ", and for triggered skills the item's
  name (`getUniqueItemTriggerName`: the skill's `triggerSource`, a non-support skill an item
  adds, else the name in the group's `Item:<id>:<name>, <base>` source); no entry removes
  `triggered`. A skill an item or passive grants as triggered counts as triggered and takes
  its chance ("20% chance to Trigger ...") unless the entry sets one.
- Item entries: Maloney's Mechanism reads the name of the item in the skill's slot (a Replica
  triggers on spells, else on bow attacks); the trigger craft's source is the fastest
  damaging, attacking or casting skill not from an item (a totem, golem, banner or ballista
  skill gives `1 / (cast time + cooldown)`), shared by the crafted skills in the slot; Kitava's
  Thirst takes only sources whose cached `ManaCost` (`LifeCost` for the Foulborn one) is at
  least the item's amount; Blood Shrine's toad adds the shrine's chance to the item's
  (at most 100%).
- Source: among the player's skills meeting the entry's condition (not triggered themselves,
  not the main skill), the one with the highest cached `HitSpeed` (else `Speed`), each
  calculated as the main skill. No source: "No <trigger> Triggering Skill Found", the skill is
  shown as self-cast.
- The source rate is halved for weapon triggers or item supports when dual wielding (unless
  the source hits with both weapons), multiplied by Unleash's seals or by the projectiles of
  "All Projectiles" parts, divided by repeats where they don't count, replaced by warcry
  uptime (`min(rate × duration, exerts) / (cast time + cooldown)`, durations rounded up to
  ticks) for Battlemage's Cry and Combust, and divided by `ceil(threshold / source mana cost)`
  for Manaforged Arrows.
- `TriggerRateCap = 1 / max(ceil_tick((triggerCD + added cast time) / icdr),
  ceil_tick((cooldown + added cooldown) / icdr))` (a cooldown override replaces both; skills
  ignoring the tick rate aren't rounded), where `icdr = mod(CooldownRecovery)` and the trigger
  cooldown is the trigger support's level's (Automation, Autoexertion and Call to Arms take
  their active part's). `EffectiveSourceRate` is the source rate, or the cap for global
  triggers (Cast when Damage Taken, Stunned, Ward Break, Cast on Death, Automation, ...).
- Trigger chance: the source's cached hit chance (both hands for skills hitting with both),
  its crit chance for crit triggers, and the entry's chance. `SkillTriggerRate`: the capped
  source rate for a lone skill ignoring the tick rate (quirk Q63), the source rate for global
  triggers, else a simulation of 1000 source uses rotating through the skills sharing the
  trigger (each off cooldown in turn, cooldowns from the server tick of the use to the tick
  after they end), each skill's rate `1 / (simTime / count + increment × (100 / chance − 1))`;
  doubled with trigger bots for spells. It becomes `skillData.triggerRate` (offence's speed)
  and `TriggeredDamage` mods become `Damage` mods.
- Cast while Channelling: the channelling skill in the group (supported by the gem's own
  part) triggers every `triggerTime`; `TriggerRateCap = min(1 / ceil_to(ceil_tick(cooldown /
  icdr), interval), 1 / interval)`, and the linked spells share it through the simulation.
  Focus: once per Focus use, `1 / (duration + cooldown / mod(FocusCooldownRecovery))`.
- Snipe on its own channels stages for more damage (`hitTimeMultiplier = max(1, stages) −
  0.5`); with skills it triggers it deals none, and each of them needs enough stages.

### States after buffs (`doActorMisc`)

PoB: `doActorMisc`. Rust: `actor_misc.rs`. For the player (after counting charges again)
and the enemy, with the combat mode:

- Cruelty sets `Multiplier:Cruelty` (40 unless overridden); minimum rage raises
  `Multiplier:Rage`.
- Fortification: `stacks = min(override or (fortified ? max : min), max)` with `max` from
  `MaximumFortification`; `DamageTakenWhenHit` less by the stacks; outputs
  `FortificationStacks`, `FortifyDuration = 6 × (1 + inc(FortifyDuration) / 100)` and more.
- Onslaught: `floor(20 × (1 + inc(OnslaughtEffect, BuffEffectOnSelf) / 100 [+ the best Silver
  Flask's effect]))` increased attack, cast and movement speed.
- Arcane Surge: mana regeneration (30%) and cast speed (20%), times `1 + inc(ArcaneSurgeEffect,
  BuffEffectOnSelf) / 100` (plus flask effect with the right mod).
- Fanaticism, spirit infusion, Unholy Might, Shepherd of Souls, Chaotic Might, Tailwind,
  Adrenaline, Wild Savagery, Convergence, Her Embrace, consecrated ground, Phantasmal Might,
  Elusive (its average effect over its duration), wither, Excommunicated, blind, and chill,
  shock, scorch and freeze on the actor itself.
- Rage: `stacks = max(min(configured, max), minimum)`, `RageEffect = floor(stacks ×
  mod(RageEffect))` as more attack (or spell) damage.
- Mana burn, Covered in Ash and Frost, Malediction, the presences, Soul Eater.
- Last, the actor's enemy modifiers not applied yet (from buffs) go to its enemy.

### The main skill's minion (`initMinionModDB`, Rust `minion::setup_minion`)

- The skill's minion (`buildActiveSkillModList`): the gem's chosen type from the skill's list
  (supports add theirs), its level (`minionLevel`, the enemy's or the player's level, a support's
  level requirement, else the skill's), and its weapon: the monster's attack with
  `PhysicalMin/Max = round(damageTable[level] × damage × attackTime × (1 ∓ damageSpread))`
  (ally damage table, or the monster table for spectres and hostile minions), or the player's
  weapon when the minion uses it. A skill whose minion has an item set (`minionHasItemSet`:
  Animate Guardian, Animate Weapon) takes the gem's `skillMinionItemSet` (else the first set):
  its weapon slots give the minion's weapons only when they hold a weapon, else it keeps the
  monster's attack.
- A hostile minion (`hostile` in the monster data, e.g. Penance Mark's phantasms) fights for
  the enemy: its parent is the enemy and its enemy is the player, so its hits meet the player's
  defences (no armour by default) and `actor = "parent"` tags read the enemy.
- Its skills (`createMinionSkills`, built for every skill that summons minions): the monster's
  skill list plus `ExtraMinionSkill`s, each at the highest level the minion's level allows, with
  `minion`, `minionSkill`, `haveMinion` and `damageEffectiveness = 1 +
  minionDamageEffectiveness / 100`. The summoning skill's supports apply when they could
  support the summoning skill (its types and minion types decide), without their flags. Skill
  data from the config tab is read from the player's mods (`env.modDB`), as for any skill.
- Its mod database: the base mods every actor gets, `Life = floor(lifeTable[level] × life)`,
  armour and evasion from the monster tables, the monster's resistances, crit multiplier 130%,
  the charge bonuses of `monsterConstants`, the monster's own mods, the skill's `ExtraSkillMod`s,
  Necromantic Aegis's and The Iron Mass's mods (the shield counts as its "Weapon 3"), the
  player's bow and quiver (`minionUseBowAndQuiver`, the quiver scaled by Widowhail, gloves with
  `BlinkAndMirrorUseGloves`) or main hand weapon (`minionUseMainHandWeapon`), the items of the
  slots it uses (`addMinionItems`, from its item set or the player's), and
  `StrengthAddedToMinions`.
- Then `perform` calculates it with the player's code (Rust `minion::with_minion` puts it in the
  player's place): its enemy modifiers, the summoning skill's `MinionModifier`s and keystones,
  attributes, life and mana, charges (no inspiration charges) and `doActorMisc`, defence (with a
  second life and mana pass and an empty reservation), damage estimates and offence. Only the
  actor's items (`itemList`) are swapped; `env.itemModDB` and the flasks stay the player's (so
  the minion's `LifeFlaskRecovery`/`LifeFlaskCharges` are the player's).
- Buffs reach the minion when they apply to minions or allies: each buff's mods go through
  `addMinionModifiers` alone (a skill's own list also with the player as parent), scaled by the
  minion's own buff effect; auras (not self-only), warcries (Rallying Cry's weapon damage from
  the minion's own weapon) and curse slots' minion buffs too.
- Minions' own skills give buffs when their skill data has `enable` (the config tab sets it,
  e.g. Summon Elemental Relic's Anger and Hatred): a `Buff` with `applyAllies` goes on the
  player (buff effect from the minion, `BuffEffectOnSelf` from the player) and on the main
  skill's minion, merged scaled and unscaled (quirk Q62); an `Aura` goes on the player (unless
  already affected by one of that name), on the main skill's minion and on a totem main skill;
  a `Curse` (with the effective mode) competes for curse slots after the player's curses, with
  a limit of one; debuffs go on the enemy. `ExtraCurse` mods on the minion curse the enemy the
  same way.
- Links (`Link` buffs) go only on the main skill's minion, and only the first link: when the
  player has `Condition:CanLinkToMinions` and `Condition:LinkedToMinion` (the config tab) and
  the minion can be damaged. Scaled by `LinkEffect`/`BuffEffect` of the link skill and the
  minion's `BuffEffectOnSelf`/`LinkEffectOnSelf`, with the player's `ExtraLinkEffect` mods (one
  that is `ParentNonUniqueFlasksAppliedToYou` also turns on non-unique flasks for the flask
  recovery pass). On the minion, mods that copy the parent read the player's outputs:
  `MaximumBlockAttackChanceIsEqualToParent`, `BlockAttackChanceIsEqualToParent`,
  `MaximumLifeLeechIsEqualToParent`, `YourFortifyEqualToParent`, `TakenFromParentESBeforeYou`
  (`AlliedEnergyShield = parent's EnergyShieldRecoveryCap`) and `MainHandCritIsEqualToParent`
  (the parent's main hand crit chance, else its weapon's); `AttackCritIsEqualToParentMainHand`
  takes the parent's weapon's base crit.
- Spectres: before the buff loop, each spectre in the build's list that an active Raise Spectre
  skill raises sets `HaveBeastSpectre` (a beast), the minions' curse limit
  (`EnemyCurseLimit + 1`), and a "Spectre" buff from its `AllyModifier` (player and minion),
  `MinionModifier` (minion) and `PlayerModifier` (player) mods. PoB's `data.minions` holds the
  spectres too (`GameData::monsters`).
- The active Animated Guardian (of a skill that isn't disabled, the main skill's first): when it
  isn't the main skill's minion its mods are its items' (`addMinionItems`, from its item set);
  in the effective mode its `EnemyModifier`s go to the enemy, and its `ScorchBase` times
  `mod(EnemyScorchEffect)` becomes the player's `ScorchOverride`. Its `ExtraAura`s reach the
  player (unless `SelfAurasCannotAffectAllies` on it or `AlliesAurasCannotAffectSelf` on the
  player) and the minion. The player's own extra auras reach the minion too, each scaled by the
  receiver's `BuffEffectOnSelf`/`AuraEffectOnSelf`.
- A minion gets every shrine in its attribute step (PoB's stage "all"; the player gets the life
  shrines there and the others after reservation).
- Allies' life (before defence, when a `takenFrom…BeforeYou` redirect is set): each summoning
  skill whose minion can be damaged fills its pool once: Sentinel of Radiance, Void Spawns
  (times their limit), Stone Golem of Safeguarding, spectres (one per Raise Spectre group, the
  first group filling the slots left of `min(ActiveSpectreLimit, summoned override)`), and the
  minion a Companionship support names (`TotalMinionLife`; with both redirects the two share
  one pool, `MinionLifeShares<pool>`). The main skill's minion's life is worked out again;
  another skill's minion is set up for it (its mod database, the skill's and buffs'
  `MinionModifier`s, the minion buffs, keystones, attributes, life). Totems: the totem with the
  most life (`calcTotemLife`) fills `TotalTotemLife`, unless Vaal Rejuvenation Totem has more,
  which then fills its own pool for both redirects.
- Flasks (`mergeFlasks`): with `FlasksApplyToMinion` (or `ParentNonUniqueFlasksAppliedToYou`
  for non-unique flasks) the minion gets every flask condition and a copy of every flask's
  mods, scaled by flask effect without the `actor = "player"` mods; with
  `QuickSilverAppliesToAllies` only the Quicksilver flasks' copies and `UsingFlask`/
  `UsingQuicksilverFlask`. The recovery pass makes minion copies only for non-unique flasks.
- The player counts each skill's minions: `<limit> = floor(override or val(limit) ×
  more(ActiveMinionLimit))`, one for skills without a limit, summed into
  `Multiplier:SummonedMinion` (in combat); offence sets `ActiveMinionLimit` and
  `SummonedMinionsPerCast = floor(val(MinionPerCastCount))`, at least 1.

### Warcry power and loot

- `WarcryPower = override(WarcryPower) or base(WarcryPower)`, also set as the multiplier
  `WarcryPower`. Cry Wolf raises it to at least 10; "infinite power" sets 999,999.
- Bisco's Collar: `LootQuantityNormalEnemies = inc(LootQuantityNormalEnemies) + inc(LootQuantity)`
  when the first is above 0, else 0 (rarity for magic enemies works the same way).

### Attributes (`doActorAttribsConditions`, Rust `attributes_and_conditions`)

For `S` in Str, Dex, Int:

```text
S = max(round(val(S)), 0)
```

PoB runs this twice, because conditions like "Strength higher than Dexterity" can add attributes.
Then:

- `LowestAttribute = min(Str, Dex, Int)`, `TotalAttr = Str + Dex + Int`.
- Conditions such as `StrHighestAttribute` (`Str >= Dex and Str >= Int`) and
  `TwoHighestAttributesEqual`.
- **Omniscience:** attributes stay at the class's base values. Everything they would gain becomes
  `Omni = max(round(val(Omni)), 0)`, minus mods to two or three attributes counted more than once.

### Attribute bonuses

| From | Bonus |
|---|---|
| Strength | `Life BASE += floor(Str / 2)`; melee `PhysicalDamage INC += floor((Str + DexIntToMeleeBonus) / 5)` (or `× StrDmgBonusRatioOverride`) |
| Dexterity | `Accuracy BASE += Dex × AccuracyPerDexBase` (2); `Evasion INC += floor(Dex / 5)` |
| Intelligence | `Mana BASE += floor(Int / 2)`; `EnergyShield INC += floor(Int / 10)` |

Keystones like Iron Will switch individual bonuses off (`NoStrBonusToLife` and similar).

### Life and mana (`doActorLifeMana`, Rust `life_and_mana`)

```text
Life = override(Life) or max(round(base(Life) × (1 + inc(Life)/100) × more(Life)
                                   × (1 − base(LifeConvertToEnergyShield)/100)), 1)
Mana = round(val(Mana) × (1 − base(ManaConvertToArmour)/100))
```

With Chaos Inoculation, `Life = 1`. `LowLifePercentage = 100 × (base(LowLifePercentage) or
LowPoolThreshold)`, which is 50 by default.

### Reservation (`doActorLifeManaReservation`, Rust `life_mana_reservation`)

For each pool (life, mana), with `max` the pool size:

```text
reserved           = reservedBase + ceil(max × reservedPercent / 100)
<Pool>Reserved     = min(reserved, max)
<Pool>Unreserved   = max − reserved
<Pool>UnreservedPercent = (max − reserved) / max × 100
```

`Low<Pool>` is set when the unreserved share is at or below the low threshold.

Each reserving skill (Rust `perform::skill_reservations`) adds to `reservedBase` and
`reservedPercent`, on top of `ExtraLifeReserved`:

```text
mult     = floor(more(SupportManaMultiplier), 4 decimals)
base     = trunc(baseFlat × mult)          (percent: trunc(basePercent × 100 × mult))
v        = base + trunc(base × inc(<Pool>Reserved, Reserved) / 100)
v        = v + trunc(v × (more(<Pool>Reserved) − 1))
v        = v + trunc(v × (more(Reserved) − 1))
reserved = max(round(v / (1 + efficiency / 100) / more(efficiency)), 0)   (percent: / 100)
```

`efficiency` is `inc(<Pool>ReservationEfficiency, ReservationEfficiency)`, at least −100.
Blood Magic ("reserves life instead") moves the mana values to life; forced values replace
the result; mine counts and Blood Sacrament's stages multiply it. The skill keeps
`<Pool>ReservedBase` (flat plus `ceil(max × percent / 100)`) and `<Pool>ReservedPercent`.
A skill that needs reserved mana is disabled without mana. Stats like "per 1% of mana
reserved" read the reserving skill's share of the pool (`GetStat`, Rust
`CalcActor::special_stat`). Heralds and auras affecting the player count as
`Multiplier:Herald` and `Multiplier:AuraAffectingSelf`.

### Charges (`doActorCharges`, Rust `perform::charges`)

```text
<Charge>Max      = override or max(base(<Charge>Max), 0)
<Charge>Min      = max(base(<Charge>Min), 0)
<Charge>Duration = floor(base(ChargeDuration) × mod(<Charge>Duration, ChargeDuration))
<Charge>s        = override or max   (when the config tab says to use them, else 0)
                   then at least min(max, min)
```

Inspiration charges are always at maximum for the player. Every count is also set as a
multiplier (`PowerCharge`, `FrenzyCharge`, ...) for mods that scale with charges.

## 2. Defence

PoB: `calcs.defence` and `calcs.resistances` (`CalcDefence.lua`). Rust: `defence::defence`.

### Action speed

```text
ActionSpeedMod = max(1 + (max(inc(TemporalChainsActionSpeed), −TemporalChainsEffectCap)
                         + inc(ActionSpeed)) / 100,
                     max(MinimumActionSpeed)/100)
```

capped by `MaximumActionSpeedReduction` when present.

### Resistances (`resistances`)

For each of Fire, Cold, Lightning (elemental) and Chaos:

```text
max   = override(XResistMax) or min(base(XResistMax, ElementalResistMax), MaxResistCap)
total = override(XResist)    or base(XResist, ElementalResist) × max(mod(XResist, ElementalResist), 0)
XResist      = clamp(trunc(total), ResistFloor, trunc(max))     (ResistFloor is −200)
XResistOverCap = max(0, total − max)
```

Damage over time uses the same formula with the `Dot` mod flag (`XResistOverTime`). Before
this, resistance conversion mods move a share of one resistance (and its maximum) to another.

### Block

```text
BlockChance = min(round((shieldBlock + base(BlockChance)) × (1 + inc(BlockChance)/100)
                        × more(BlockChance)),
                  BlockChanceMax)
BlockChanceMax = min(base(BlockChanceMax), BlockChanceCap)   (cap 90)
```

Spell block works the same way with `SpellBlockChance`. Effective block subtracts the enemy's
`reduceEnemyBlock`. Then luck applies: lucky rolls twice and keeps the better
(`1 − (1 − p)²`), unlucky keeps the worse (`p²`), and Unexciting keeps the median
(`3p² − 2p³`).

### Armour, evasion, energy shield, ward

Each piece of gear (helmet, gloves, boots, body armour, shield) adds its own values, scaled by
the mods for its slot (`slotName` in the config, plus `<Slot>ESAndArmour`); then the global
bases:

```text
EnergyShield = override or max(round(Σ gear ES × mod(EnergyShield, Defences)
                                     + base(EnergyShield) × mod(EnergyShield, Defences)), 0)
Armour       = override or max(round(Σ gear armour × mod(Armour, ArmourAndEvasion, Defences)
                                     + base(Armour, ArmourAndEvasion) × mod(…)), 0)
Evasion      = max(round(Σ gear evasion × mod(Evasion, ArmourAndEvasion, Defences)
                         + base(Evasion, ArmourAndEvasion) × mod(…)), 0)
Ward         = max(floor(Σ gear ward × mod(Ward, Defences) + base(Ward) × mod(Ward, Defences)), 0)
```

`GainNo<Defence>From<Slot>` mods remove a slot's value. Iron Reflexes turns evasion into armour. Mana, life and evasion "gained as" armour or energy
shield add their share.

### Evade chance

PoB's `calcs.hitChance`, the chance for an attack with accuracy `A` to hit evasion `E`:

```text
hitChance(E, A) = clamp(round(A / (A + (E / 5)^0.9) × 125), 5, 100)
EvadeChance     = 100 − (hitChance(Evasion, enemyAccuracy) − base(EvadeChance)) × mod_enemy(HitChance)
```

Melee and projectile evade chance use their own evasion and are capped at `EvadeChanceCap` (95).

### Suppression and dodge

- `SpellSuppressionChance = min(base, SuppressionChanceCap)`.
- `SpellSuppressionEffect = max(40 + base(SpellSuppressionEffect), 0)`.
- Dodge chances are capped at `DodgeChanceCap` (75), minus the enemy's `reduceEnemyDodge` for the
  effective value.

### Recovery

```text
<Pool>RecoveryRateMod = mod(<Pool>RecoveryRate)
MaxLifeLeechRate      = Life × val(MaxLifeLeechRate) / 100
<Pool>Regen           = round((base(<Pool>Regen) + pool × base(<Pool>RegenPercent)/100)
                              × (1 + inc/100) × more × RecoveryRateMod, 1)
<Pool>RegenRecovery   = Regen − Degen + Recovery
EnergyShieldRecharge  = round(EnergyShield × EnergyShieldRechargeBase (1/3)
                              × (1 + inc/100) × more × RecoveryRateMod)
EnergyShieldRechargeDelay = 2 / (1 + inc(EnergyShieldRechargeFaster)/100)
```

Base mana regeneration is a mod from setup: `ManaRegen BASE = ManaRegenBase (1.8%) per point of
Mana`. Recoup is `base(<Pool>Recoup) × RecoveryRateMod × mod(RecoupRecoveryAmount)`.

### Damage reduction and avoidance

- `Base<Type>DamageReduction = override or min(max(0, base(<Type>DamageReduction,
  ElementalDamageReduction)), DamageReductionMax)`. The maximum is 90.
- Avoid chances are capped at `AvoidChanceCap` (75).
- Ailment avoidance is `floor(min(base(Avoid<Ailment>, AvoidAilments, ...), 100))`, or 100 when
  immune.
- Self ailment duration is `inc × more / (100 + DebuffExpirationRate + ...)`.

## 3. Damage estimates

PoB: `calcs.buildDefenceEstimations` (`CalcDefence.lua`). Rust: `estimates::defence_estimations`,
with the pool code in `pools.rs`.

### Chance not to be hit

```text
MeleeNotHitChance = 100 − (1 − MeleeEvade/100) × (1 − AttackDodge/100) × (1 − AvoidAllHits/100) × 100
```

The spell, projectile and untyped versions are built the same way. The configured one (by the
config tab's enemy damage type, `Average` by default) feeds what follows.

### Enemy damage

For each type, with `D` from the config tab (or its placeholder) plus the enemy's min/max damage
mods:

```text
EnemyCritEffect      = 1 + enemyCritChance/100 × enemyCritDamage/100 × (1 − CritExtraDamageReduction/100)
<Type>EnemyDamage    = D × (1 − conversion/100) × mod_enemy(Damage, <Type>Damage) × EnemyCritEffect
```

The enemy's crit chance is scaled by its increased crit chance and the chance to evade. Physical
damage the enemy converts is added to the converted type.

### Damage taken as, and taken multipliers

"Taken as" mods shift damage between types. A type keeps `max(100 − Σ shifted, 0)` percent of
its own damage:

```text
<Type>TakenDamage = Σ over source types of EnemyDamage(source) × shift[source][Type] / 100
<Type>TakenHitMult = max((1 + inc(DamageTaken, <Type>DamageTaken, ...WhenHit)/100) × more(...), 0)
<Type>TakenDotMult = max((1 − resist/100) × (1 − reduction/100) × (1 + inc/100) × more, 0)
```

### A hit after mitigation

PoB's `calcs.armourReduction`, the share of a hit of `raw` damage stopped by `armour`:

```text
armourReduction(armour, raw) = round(armour / (armour + 5 × raw) × 100)
```

For each type, with `D = <Type>TakenDamage`:

```text
resMult    = 1 − (resist − enemyPen) / 100
armourDR   = min(armourReduction(appliedArmour, D × resMult), DamageReductionMax)
reductMult = 1 − clamp(min(armourDR + flatDR, DRMax) − overwhelm, 0, DRMax) / 100
<Type>TakenHit = max(D × resMult × reductMult + takenFlat, 0) × takenMult × suppressMult + impale
```

`appliedArmour = Armour × share of armour that applies to the type × (1 + ArmourDefense)`.
Armour applies 100% to physical damage by default.

### Stun

```text
StunThreshold  = Life × (1 + inc(StunThreshold)/100)
SelfStunChance = (base > MinStunChanceNeeded ? base : 0) × notAvoid / 100
  where base = min(StunBaseMult (200) × effectiveDamage / StunThreshold, 100)
StunDuration   = ceil(0.35 × (1 + inc(StunDuration)/100) / (1 + inc(StunRecovery)/100) × tick) / tick
```

The two branches for the effective damage look swapped in PoB
([quirk Q35](upstream-quirks.md)).

### Pools

- `LifeRecoverable = LifeUnreserved` (capped at low life when the config says so), at least 1.
- **Life hit pool**, with part of life loss prevented (Petrified Blood):

  ```text
  LifeHitPool = max(life − Life/2, 0) / (1 − prevented/100)
              + min(life, Life/2) / (1 − belowHalfPrevented/100) / (1 − prevented/100)
  ```

- **Mind over Matter**, with effect `m` (share taken from mana):

  ```text
  maxManaPool = lifePool / (1 − m) − lifePool
  pool        = lifePool + floor(min(maxManaPool, ManaUnreserved))
  ```

  With Eldritch Battery, energy shield protects mana, up to its own limits.
- **Total pool**: the Mind over Matter pool plus the energy shield the type doesn't bypass.
  Chaos bypasses energy shield entirely unless a mod says otherwise.

### Hits to die and effective health

PoB's `numberOfHitsToDie` (Rust `number_of_hits_to_die`) drains the pools hit after hit with
`reducePoolsByDamage`, in this order:

1. allies that take damage first;
2. aegis;
3. guard skills;
4. ward;
5. energy shield;
6. mana (Mind over Matter);
7. life (with prevented loss taken over time instead).

It stops when life reaches 0. It speeds itself up by running ahead with 8× hits (4× when
Mind over Matter or life loss prevention could fold too many hits into one), then counts that
many hits at once. Damage left over after life hits 0 is taken off the count.

```text
NumberOfDamagingHits          = hits to die from the hits as they are
NumberOfMitigatedDamagingHits = the same with block, suppression and avoidance applied
TotalNumberOfHits             = NumberOfMitigatedDamagingHits / (1 − ConfiguredNotHitChance/100)
TotalEHP                      = TotalNumberOfHits × totalEnemyDamageIn
EHPSurvivalTime               = TotalNumberOfHits × enemySkillTime
```

`enemySkillTime` is the config tab's enemy attack time (0.7 s by default), divided by the enemy's
attack speed and action speed.

### Maximum hit taken

PoB works backwards from each type's pool (plus ward, aegis, guard and allies) to the biggest raw
hit. With armour, the damage chain gives a quadratic in the raw hit `R`:

```text
a = 5 × (1 − flatDR + overwhelm) × takenMult × (resMult × share)²
b = ((overwhelm − flatDR) × armour × takenMult − 5 × (pool − takenFlat × takenMult)) × resMult × share
c = −armour × (pool − takenFlat × takenMult)
R = (√(b² − 4ac) − b) / 2a
```

`R` is capped between the values with no reduction and with maximum reduction. When a hit
converts into several types, PoB refines the estimate with up to 8 passes through the real pool
code. `<Type>MaximumHitTaken = round(R / EnemyDamageMult)`.

### Damage over time

- `<Type>DotEHP = <Type>TotalPool / <Type>TakenDotMult`.
- The build's own degeneration (`<Type>Degen` mods, shifted and multiplied the same way) gives
  `TotalBuildDegen` and the net regeneration left.
- Enemy ignite and poison add their degeneration when the enemy can apply them.

## 4. Offence: skill setup

PoB: `calcs.offence` (`CalcOffence.lua`), up to "Skill duration". Rust: `offence::offence`.
Queries here go to the skill's own mod list, with the player's mods as its parent
(`skillModList`), under the skill's config (`skillCfg`).

### Conversions and repeats

Many uniques and notables turn one stat into another before anything is calculated. They copy
each matching mod under a new name, for example:
- spell damage applying to attacks;
- claw mods applying to unarmed attacks;
- light radius applying to accuracy.

Repeats:

```text
Repeats = 1 + base(RepeatCount)    (only for attacks and spells that can repeat)
```

With more than one repeat, the "final repeat" and "per repeat" damage and area mods become
ordinary mods. In the default `AVERAGE` repeat mode they're averaged over the repeats.

### Skill type stats

- **Projectiles:**

  ```text
  ProjectileCount = clamp(floor(base(ProjectileCount) × more(ProjectileCount)),
                          base(ProjectileCountMinimum), override(ProjectileCountMaximum) or ∞)
  ```

  Pierce, chain, fork and split counts are sums capped by their maximums.
- **Melee range** (melee single-target skills):

  ```text
  weaponRange = weapon range + MeleeWeaponRange + 10 × MeleeWeaponRangeMetre
                (unarmed: 6 + UnarmedRange + 10 × UnarmedRangeMetre)
  WeaponRange = min(100, weapon ranges) + 2
  ```

- **Area of effect** (PoB's `calcAreaMod` and `calcRadius`):

  ```text
  areaPercent    = trunc(roundSym(inc × 100) × roundSym(max(more, 0) × 100) / 100)
  AreaOfEffectMod = max(areaPercent, 0) / 100
  radius          = floor(base × floor(floor(100 × √AreaOfEffectMod) × radiusMod) / 100)
  ```

  `inc` here is `1 + inc(AreaOfEffect)/100`. Secondary and tertiary radii work the same way.
  Molten Strike's balls scale past a dead zone with projectile speed.
- **Cooldown:** `(base + added) / mod(CooldownRecovery)`, rounded up to server ticks (1/30.3 s)
  unless the skill stores several uses.
- **Traps and mines:**

  ```text
  throwing speed = 1 / base time × mod(speed) × ActionSpeedMod    (capped at the tick rate)
  ```

  Each extra mine thrown at once adds 10% to the laying time.
- **Totems:**

  ```text
  TotemLife = round(floor(monsterAllyLife[totemLevel] × totemLifeMult[totemId]) × mod(TotemLife))
  ```

- **Effect multipliers:** auras, curses, links, heralds and warcries use
  `mod(<Effect>, BuffEffect, ...)`. A warcry's is scaled by its uptime,
  `min(duration / cooldown, 1)`.

### Mirages (`calcs.mirages`, Rust `mirages`)

Run after triggers, before offence, unless the main skill is used by a mirage or disabled. A
mirage's skill is a copy (`copyActiveSkill`: the gem's own level and quality, the same
supports and group; quirk Q64) calculated as the main skill of a side environment in PoB's
`CALCULATOR` mode (no breakdowns; skill cache reads always calculate again), marked
`usedByMirage`, `OtherThingUsesSkill` and limited, with `mirageUses = storedUses` and
`HasNoCost`.

- Mirage Archer: the copy gets `MORE Damage = MirageArcherLessDamage` and
  `MORE Speed = MirageArcherLessAttackSpeed`; `count = MirageArcherMaxCount`. The main skill's
  offence runs as usual.
- Sacred Wisps: `MORE Damage = SacredWispsLessDamage` and `MORE Speed = SacredWispsChance − 100`
  (from the Summon Sacred Wisps skill); `count = SacredWispsMaxCount`.
- For both, at the end of offence: `MirageDPS = TotalDPS × count`, plus the mirage's ignite or
  bleed when larger than the player's (the player's is then 0), its poison and impale × count,
  its decay, and its `TotalDot` (× count when it stacks; only if the player has none
  otherwise); each part but ignite and bleed is added to `CombinedDPS` too. Burning and caustic
  ground count the larger of the player's and the mirage's; the culling multiplier is the larger.
- Saviour's Reflection: the copy of the one-handed sword attack with the highest cached
  `TotalDPS` among those with a crit chance, with `MORE Damage = SaviourMirageWarriorLessDamage`
  and `BASE QuantityMultiplier = SaviourMirageWarriorMaxCount` (halved with two weapons of the
  same name). It replaces the main skill and its outputs; none found disables the skill.
- Tawhoa's Chosen: the copy of the melee or slam attack (not Vaal or totem, not triggered) with
  the highest cached `TotalDPS`, with `MORE Damage = ChieftainMirageChieftainMoreDamage`,
  triggered at the rotation simulation's rate for its cooldown and Tawhoa's Chosen's
  (`EffectiveSourceRate` = the source's cached `Speed`, `TriggerRateCap = 1 / max(both
  cooldowns / icdr, rounded up to ticks)`); it replaces the main skill.
- General's Cry: the main skill itself gets `QuantityMultiplier` from the cry's
  `GeneralsCryDoubleMaxCount`, `MORE DPS = (1 / max(cry cooldown, cached HitTime or Time) − 1)
  × 100`, `hitTimeOverride = 1` (not for channelled skills), and its exert mods as `Damage`
  and `DoubleDamageChance`. Its offence then runs.

## 5. Offence: durations, costs and how often the skill hits

PoB: `calcs.offence` from "Skill duration" to the hands merged after the hit rate.

### Durations

```text
DurationMod = max(mod(Duration, PrimaryDuration), 0)
Duration    = ceilTick((skillData.duration + base(Duration, PrimaryDuration)) × DurationMod)
```

`ceilTick` rounds up to whole server ticks: `ceil(x × 30.3) / 30.3`. Debuffs are scaled by the
enemy's faster or slower debuff expiry, at most 4 times longer. Secondary and tertiary durations,
aura, reserve, totem and impale durations work the same way. Uptime is
`min(duration / cooldown, 1)` (quirk Q41: the reserve duration gets none).

### Costs

For each resource (mana, life, energy shield, souls, rage, percent and per-second costs):

```text
base       = round(level cost / divisor, 2) + base(<Res>CostBase)
final base = floor(base × floor(more(SupportManaMultiplier), 4)) + base(<Res>CostNoMult)
cost       = final base, then × (1 + inc/100), × more(<Type>Cost), × more(Cost),
             each rounded towards the cheaper side, then / cost efficiency,
             rounded for upfront costs, + base(<Res>Cost, Cost)
```

Blood Magic and Lifetap move mana costs to life, Whispers of Infinity to energy shield, and
Hateforge souls to rage. Petrified Blood and the life/mana mastery add a share of the mana cost
as life.

### Skill functions

About 130 skills carry small Lua functions in PoB's skill data, which offence runs at fixed
points (Rust: `offence/skill_funcs.rs`, ported by hand, looked up by granted effect id):

| PoB name | When | What they do (examples) |
|----------|------|-------------------------|
| `initialFunc` | start of offence | Cyclone's melee range as `Multiplier:AdditionalMeleeRange`; Blood Sacrament's life per stage |
| `preSkillTypeFunc` | before the skill type stats | Bane counts the curses in its group; Rage Vortex the rage it sacrifices |
| `preDamageFunc` | after the costs | hit rates (`hitTimeOverride`: brands, orbs, Tornado; `hitTimeMultiplier`: channelled releases), DPS multipliers (`dpsMultiplier`: projectiles that all hit, traps out at once, overlapping areas), added damage from life, mana or a flask, extra mods (distance ramps, per-duration damage) |
| `explosiveArrowFunc` | each damage pass, before crits | Explosive Arrow's sustainable fuses and explosion rate |
| `postCritFunc` | each damage pass, after crits | Kinetic Fusillade's wasted attacks; Lightning Tendrils' average pulse |
| `preDotFunc` | before the skill's damage over time | (no skill has one now) |

The trap and area functions share one formula for the chance that an area landing at random
in a larger one reaches the enemy:

```text
chance = min((area radius + enemy radius − 1)² / spread radius², 1)
```

A function's DPS multiplier other than 1 multiplies both `skillData.dpsMultiplier` and the
`SkillDPSMultiplier` output. `postCritFunc` gets the main output even inside an attack's
per-hand pass (quirk Q50). Brands multiply their DPS (and the damage over time of each brand)
by the attached brand count unless their damage already counts it.

### Accuracy and hit chance

```text
Accuracy          = floor(base(Accuracy) × (1 + inc(Accuracy)/100) × more(Accuracy))
AccuracyHitChance = hitChance(enemy evasion, accuracy vs enemy) × mod(HitChance)   (attacks)
HitChance         = AccuracyHitChance × (1 − enemy block / 100)
```

Spells always hit, apart from block. More accuracy ignores the skill's config (quirk Q42).

### Speed

```text
base time = 1 / weapon attack rate + base(Speed)     (attacks)
          = cast time                                 (spells)
Speed     = 1 / (base time / round((1 + inc(Speed)/100) × more(Speed), 2)
                 + TotalAttackTime + TotalCastTime)
```

- Self-cast skills multiply by `ActionSpeedMod`; totems by their action speed.
- Speed is capped by the cooldown, and at one use per server tick (times repeats).
- Fixed cast times, time overrides (traps, mines) and trigger rates replace the formula.
- For attacks, each hand is calculated on its own. Then hit chance is the average of the two
  hands and speed their harmonic mean, `2 / (1/main + 1/off)`, when both hands attack.

## 6. Offence: the damage passes

PoB: `calcs.offence` from "Calculate damage" to the crit, damage and leech stats merged after
the passes. Rust: `offence/damage.rs`. Each pass (one per attacking hand, or one for the skill)
runs the steps below; attacks write per hand, then merge.

### Warcries, exerts, Pacts, Ruthless and Fist of War

```text
uptime ratio    = min(min(exerts / Speed / (cooldown + cast time), 1) × 100 × stored uses, 100)
exerted uptime  = the longest uptime of the exerting warcries
exerted damage  = exert mods × exerted uptime / 100       (in full with "warcry max hit")
Pact uptime     = min(min(count / (Speed / Repeats) / (cooldown + cast time), 1) × 100 × uses, 100)
Ruthless effect = 1 − chance/100 + chance/100 × multiplier,  chance = round(100 / max count)
Fist of War     = 1 + multiplier × min(1 / Speed / cooldown, 1)
```

Intimidating Cry gives double damage (`2 × (1 − double damage chance/100)`, scaled by uptime);
Rallying Cry gives more damage per nearby ally (at most 5). Seismic Cry and Fist of War add area,
and the area is worked out again. PoB looks through all active skills for warcries and Pacts; so
far only the main skill is built, so only it is looked at.

### Crits

```text
CritChance  = round((base crit + base(CritChance)) × (1 + inc/100) × more × 100) / 100
              capped at CritChanceCap; then lucky:     1 − (1 − c)^(rolls + 1)
                                       Unexciting:     3c² − 2c³
                                       Bifurcate:      1 − (1 − c)²
                                       every N uses:   ((N − 1) × c + 100) / N
              × AccuracyHitChance / 100
CritMultiplier = 1 + max(0, base(CritMultiplier)/100)   (enemy's SelfCritMultiplier added, round(.., 2))
CritEffect     = 1 − c + c × CritMultiplier
```

The base crit comes from the weapon (attacks) or the skill. With Bifurcate, the multiplier also
counts the chance to crit twice.

### Double and triple damage, culling

```text
TripleDamageEffect = 2 × min(base(TripleDamageChance), 100) / 100        (quirk Q43)
DoubleDamageChance = min(base(DoubleDamageChance) + enemy chance + on-crit chance × c, 100)
                     + Intimidating Cry uptime, minus the share of triple damage
ScaledDamageEffect = 1 + DoubleDamageEffect + TripleDamageEffect
hit rate           = HitChance/100 × (HitSpeed or Speed) × dpsMultiplier
CullMultiplier     = 100 / (100 − max(CullPercent, critical cull × (1 − (1 − c)^hitRate)))
```

### Base and hit damage

```text
<Type>MinBase = (weapon or skill min + bonus min) × baseMultiplier
                + added min × damageEffectiveness × mod(Added<Type>Damage, AddedDamage)
hit (min/max) = round(((base × inc × more) × more(MinDamage) + converted in)
                      × more(Min<Type>Damage) × (1 + inc(Min<Type>Damage)/100))
```

`inc` and `more` cover `Damage` and every type the damage passed through on the way (physical
converted to fire counts physical, elemental and fire damage mods). The conversion table
(`buildConversionTable`) takes skill conversions first; other conversions scale down to fit in
what is left of 100%, and each share is rounded to a whole percent. "Gained as" adds on top.

Each type's hit is then multiplied by:

- the share it keeps after conversion, `ScaledDamageEffect`, Ruthless, Fist of War and the
  warcry effect; and the crit multiplier for the crit pass;
- luck: the average of `n + 2` rolls keeping the best (`(min + (n + 1) × max) / (n + 2)`), mixed
  with the plain average by the lucky chance (unlucky works the other way);
- the enemy: `(1 + taken inc/100) × taken more × (1 − (resistance − penetration)/100)`.
  Physical damage uses armour (`armourReductionF`) plus physical damage reduction instead of
  resistance. Resistance is read with no skill config (quirk Q44), and can be inverted by a
  chance.

### Leech, gain on hit, average damage and DPS

```text
leech per hit   = Σ type hit × leech%/100, capped per instance, weighted by crit chance
leech duration  = leech / pool / LeechRateBase;  instances = duration × hit rate
AverageHit      = hit average × (1 − c) + crit average × c
AverageDamage   = AverageHit × HitChance / 100
TotalDPS        = AverageDamage × (HitSpeed or Speed) × dpsMultiplier × QuantityMultiplier
```

For attacks, crit chance and multiplier are the average of the hands; damage, DPS, leech and
gain stats are their sum, halved unless the skill hits with both weapons at once.

## 7. Offence: leech rates and ailments

PoB: `calcs.offence` from "Calculate leech rates" to the secondary effect stats merged after the
ailment passes. Rust: `offence/ailments.rs`.

### Leech rates

```text
instance rate = pool × LeechRateBase × mod(<Res>LeechRate)
LeechRate     = instant rate + min(instances × instance rate, Max<Res>LeechRate) × RecoveryRateMod
LeechPerHit   = instant leech + min(instance rate, max rate) × leech duration × RecoveryRateMod
GainRate      = LeechRate + OnHitRate      (GainPerHit for skills shown as average damage)
```

Immortal Ambition moves life leech to energy shield; "unaffected by non-instant life leech"
zeroes it.

### Chance to inflict

Per pass, the chance on a hit and on a crit for bleed (attacks), poison (hits), the elemental
ailments, knockback and impale. Chill always has a 100% base chance; crits always inflict the
elemental ailments except the "alternative" ones (scorch, brittle, sap). The enemy's avoidance
and immunities scale them; the `CRIT` ailment mode and "ailments only from crits" zero the hit
chances; Elemental Overload makes crits use the hit chances.

### Bleed, poison and ignite

Each runs only when the skill can deal the source type and has a chance. With an ailment config
(damage over time, the ailment's keyword, the pass's weapon flags):

```text
duration    = base duration × max(mod(ailment and ailment duration) × enemy's, 0) / rate × debuff mult
stacks      = HitChance/100 × chance per hit × dpsMultiplier × duration × (HitSpeed or Speed)
roll        = 50, or (stacks − (max − 1)/2) / (stacks + 1) × 100 past the stack limit
source      = calcDamage for the source types (non-crit and crit), × the type's kept share,
              × (1 + (override or DotMultiplier + <Type>DotMultiplier)/100)
base        = (hit source × chance from hits + crit source × chance from crits) / total chance
DPS         = base × percent base × Ruthless × Fist of War × warcry × mod(AilmentEffect)
              × rate × active stacks × enemy multiplier, capped at DotDpsCap
```

Bleed and ignite use the roll average and a crit chance raised by stacking
(`1 − (1 − c)^stacks`); poison averages min and max. The enemy multiplier is physical damage
reduction for bleed and resistance for poison (chaos) and ignite (fire, or chaos with "ignites
deal chaos damage"), with damage taken over time. The shown damage over time multiplier is the
hit and crit multipliers weighted by how often each inflicts the ailment (quirk Q46).

### Non-damaging ailments, knockback, stun, impale

- Chill, freeze, shock, scorch, brittle, sap: the chance, and for those whose source damage is
  above 0, duration (`base × (1 + inc/100) × more × debuff mult`) and effect modifiers. Chilling
  areas get their own effect.
- Knockback: chance on hit and crit, and distance `round(4 × mod(EnemyKnockbackDistance))`.
- Stun: threshold reduction (with diminishing returns past 75%) and duration.
- Impale: `stored = 10% × (1 + inc/100) × round(more, 2)`, against armour and physical damage
  reduction, times stacks and chance.

For attacks, chances and durations are the average of the hands; ailment damage is weighted by
each hand's chance.

## 8. Offence: damage over time, costs per second, self hits, combined DPS

PoB: the end of `calcs.offence`. Rust: `offence/finish.rs`.

### Damage over time

```text
DecayDPS      = decay × (1 + inc(Damage, ChaosDamage)/100) × more × (1 + DoT multi/100) × enemy mult
burning ground (player) = DropsBurningGround × the player's fire damage over time mods × enemy mult
<Type>Dot     = skillData.<Type>Dot × (1 + inc/100) × more × (1 + DoT multi/100)
                × mod(AuraEffect) (auras) × enemy mult
TotalDot      = TotalDotInstance × Speed × Duration × dpsMultiplier × quantity   (stacking DoT)
              = 0, with the DoT shown as burning, caustic or corrupting ground instead
              = TotalDotInstance                                                   (otherwise)
```

The damage over time config is the skill's flags plus `Dot`, without area, projectile, spell,
attack and hit unless the skill data says its DoT counts as them. The enemy multiplier is
`(1 − resistance/100) × (1 + taken inc/100) × taken more`, with damage taken over time.

### Costs per second

For skills that pay on use: `<Res>PerSecondCost += cost × uses per second`, where uses per
second come from trap throwing, mine laying, totem placement or the skill's speed (or one over
the cooldown), divided by repeats. Eldritch Battery moves mana to energy shield.

### Self hits

Heartbound Loop, Storm Secret, Eye of Innocence, Echoes of Creation, Scold's Bridle, Trauma and
Enmity's Embrace deal damage to the player. Each goes through damage taken as other types,
the player's resistances, armour (`round(armour / (armour + 5 × damage) × 100)`, for the share
of armour that applies) and damage reduction (`applyDmgTakenConversion`), and adds to
`SelfHitDamage` (quirk Q48: not Forbidden Rite).

### Combined DPS

```text
base        = TotalDPS (or AverageDamage for skills shown as average damage)
With<X>DPS  = base + poison, ignite, bleed, impale or skill DoT
ImpaleDPS   = impaleStoredHitAvg × (ImpaleModifier − 1) × HitChance/100 × dpsMultiplier × speed
TotalDotDPS = min(TotalDot + poison + caustic ground + ignite + burning ground + bleed
                  + corrupting blood + decay, DotDpsCap)
CombinedDPS = (base + ImpaleDPS + TotalDotDPS) × max(CullMultiplier, 1) × ReservationDpsMultiplier
```

`CullingDPS` and `ReservationDPS` are the parts the two multipliers add.

### Also in perform and `buildOutput`

- Flask and tincture effect and charge generation (outputs PoB builds for its breakdowns;
  `FlaskChargesGeneratedPerEmptyFlask` counts the flasks not in use).
- Brutal and affliction charges: the mods each charge gives.
- Attribute requirement strings (0 without items and gems; an unmet requirement is the red
  string `^xDD0022<value>`, which PoB writes in a breakdown block), the enemy's curse limit.
  A gem's requirement uses its skill's `GlobalAttributeRequirements` multiplier.
- At the end: the main gem's level (`GemLevel`) and quality (`GemQuality` = the gem's own plus
  what supports, items, global mods and the socket colour add).
- The strongest chill, shock, scorch, brittle and sap on the enemy, capped at their maximum
  (`Current<Ailment>`, `Maximum<Ailment>`; quirk Q47).
- `calcs.buildOutput`: `FullDPS` and `FullDotDPS` (below), `ExtraPoints`, and the tree's
  increased life, mana and defences (`Spec:*`).

### Weapons for spells and Energy Blade (`calcs.offence`; Rust `stat_bonuses`)

- Energy Blade: with an enabled Energy Blade gem the setup runs again with the condition
  `AffectedByEnergyBlade`. Each weapon but a bow becomes a plain "Energy Blade One Handed" or
  "Two Handed" that keeps its sockets, without the weapon's mods. Its attack rate is the base's ×
  `mod(EnergyBladeAttackSpeed)`, and each damage type is the base's plus
  `floor(EnergyBladeMin/Max<type> × mod(EnergyBladeDamage))`.
- Battlemage: `floor(main hand damage × MainHandWeaponDamageAppliesToSpells%)` (100% by default)
  is added to spells.
- Spellblade, with a one-handed melee weapon: the same with
  `OneHandWeaponDamageAppliesToSpells%`; with two weapons, 60% of that from each hand.

### The misc calculator and node power (`getMiscCalculator`, `PowerBuilder`; Rust `MiscCalculator`, `power`)

The misc calculator calculates the build in `CALCULATOR` mode (no breakdowns) with an override:
conditions, nodes added or removed (the allocation counts follow), a mastery's effect, an item in
a slot. The socket groups stay the build's. Its calculations share one `CALCULATOR` cache.

Node power compares each calculation with the build's (`calcBase`):

- A node without mods, a granted passive or a node past the depth limit gets none; a node's
  distance is its path length (1000 when unreachable).
- Unallocated node: the build with the node added. With a stat: `singleStat = stat(added) −
  stat(base)`, and, for a reachable non-ascendancy node, `pathPower` = the same with the whole
  path added (the single stat at distance 1). Without one: `offence = (CombinedDPS + minion's) /
  base's − 1`, `defence = Δunreserved life / max(3000, life) + Δarmour / max(10000, armour) +
  ΔES / max(3000, ES) + Δevasion / max(10000, evasion) + Δlife regen / 500 + ΔES regen / 1000`
  (recoverable ES when known), `singleStat = offence`.
- Allocated node (with a stat only): the build without it; `pathPower` with it and the nodes
  that depend on it removed.
- Unallocated mastery: each effect no other mastery took, as an added node; the mastery keeps
  the largest of its effects'.
- Nodes with the same mods share the first one's calculation (quirk Q69). The heat map's scale
  is the largest single stat, offence and defence (and per point) over reachable nodes.
- With a stat, each cluster jewel notable and keystone (a tree node without a group, PoB's
  `clusterNodeMap`), unless granted, also gets `singleStat` with it added, at any depth, for
  the power report.

### Stat comparisons in tooltips (`AddStatComparesToTooltip`; Rust `compare`)

- A line for each sidebar stat that differs by more than 0.001 between the build (`calcBase`) and
  the calculation with the change, if its condition holds for either: the difference, in green
  when better (some stats are better when lower) and red when worse, and for most stats
  `new / old × 100 − 100` in percent when neither is 0. The minion's stats come first.
- An item is put in each shown slot it fits (`repItem`), or taken out where it is equipped. The
  slots are ordered by: empty first, then ones holding the same unique or the same kind of
  non-unique item, then the highest full DPS, combined DPS and effective hit pool. A limited
  unique equipped as often as allowed is compared only with its copies.
- A flask or tincture is switched on, or off when it's on, even without a slot.
- An unallocated passive is added alone, then with the nodes on the path to it (not when an
  Intuitive Leap-like jewel reaches it); a mastery without a chosen effect only counts its path.
  An allocated one is removed alone, then with the nodes that depend on it. The second list also
  shows each difference divided by the number of nodes ("per point"). A passive granted by an
  item is taken away, alone.
- A gem in the picker is put in the slot as for the gem sort (below). Full DPS counts only when
  the gems are sorted by it.
- A gem's enabled box, its quality (raised to 20), a config option, a custom modifier group and
  another tree are changed in the build itself, which is calculated and put back. We change a
  copy. A config option's change also redoes the boss presets, which fill in other options'
  placeholders.

### Sort gems by DPS (`GemSelectControl`'s sort cache; Rust `gem_sort`)

For a gem slot of a socket group:

- `canSupport`: the supports among the picker's gems that can support one of the group's
  skills (from the main calculation). A group without skills but with a slot uses the skills
  granted by items in that slot, and the skills of groups in slots that its slot's supports are
  cross-linked to.
- Every gem that can support, and every active gem with a global effect, is calculated with the
  misc calculator with the gem in the slot (`CalcOverride::gem`): a filled slot keeps its
  gem's quality, count and boxes and takes the new gem and its default level; the empty slot
  gets a new gem with the default quality. Full DPS is added when sorting by it.
- A gem's DPS: `FullDPS` when sorting by it and present, else the minion's `CombinedDPS` when
  there is a minion, else the chosen output, else 0. Gems not calculated keep the build's.
  Colours: more than the build's green, less red, the same yellow.
- The list: supports that fit first; then, with "Sort gems by DPS", higher DPS first; then by
  name.

### Sort items by a stat (`ItemDBControl:ListBuilder`; Rust `item_sort`)

Each listed unique is calculated with the misc calculator in every shown slot it fits (the same
slots as in the item tooltips; a flask or tincture is switched on instead). Its power is the
highest value of the stat (`GetFromOutput`, as for node power; "taken" stats are negated). Most
first, then by name; an item that fits nowhere is last.
- Default gem level: normal maximum, corrupted maximum (+1, but an awakened support stays at
  its maximum), awakened maximum (+1), level 1, or the highest level up to the normal maximum
  whose requirement the character level meets.

### The party tab (`PartyTab:ParseBuffs`, Rust `party`)

The tab's saved text (another build's exported buffs) gives a party member:

- Its stats: flags (`PartyMemberFortifyEqualToYours`, `EnemyFireResistEqualToYours`, ...) and
  outputs (`Key=value`, `Table.Key=value`, `Key|percent|max=value`).
- Its enemy conditions (`Condition:X` becomes `Condition:Party:X`) and enemy mods, added with the
  config tab's.
- After the skills' buffs: its "other effects" at `(effect + inc buff effect on self) / 100 ×
  more`; its auras (not with "allies' auras can't affect you") and aura debuffs (effective mode)
  at `effect / 100` where the actor isn't affected by that aura yet; its warcries and links at
  `effect / 100`. A link's `Parent` mods read the member (`BlockAttackChanceIsEqualToPartyMember`,
  `TakenFromPartyMemberESBeforeYou`, `actor = "partyMembers"` tags). A party aura with more effect
  than the player's own copy (`effect / 100 > mult`) replaces it (the own aura isn't applied; an
  own aura debuff is applied at 0).
- Its curses take slots after the player's and the minions' (priority 0, the party's curse
  limit), scaled by `effect / 100` and, but for marks, the enemy's `CurseEffectOnSelf`.
- Its extra auras apply to the player and the minion.
- The player copies its block and maximum block, maximum leech rate, movement speed, Soul Link's
  energy shield and main hand crit chance; any actor copies its maximum endurance charges and
  fortification, and the enemy its resistances, when it has the matching flag.

The other way round (`PartyTab:exportBuffs`, Rust `party_export`), a build with "Export Support"
saves what it gives. `collect_buffs` notes each buff that reaches allies with its effect in percent:
auras (a debuff with the name of a noted aura gets `_Debuff`), curses, warcries (their mods carry
the warcry power as `warcryPowerBonus`), links and extra auras. `perform` adds the curse limit, the
enemy's conditions and mods (mines' auras stacked by the mine count) and the member's stats. PoB
overwrites them in its Calcs tab calculation, so one calculation in that mode gives the texts.

PoB writes a mod's flags as names joined by commas and looks the whole text up when reading,
so a mod with two flags keeps none.

### Full DPS (`calcs.calcFullDPS`, Rust `full_dps`)

Each skill in a group marked "Include in Full DPS" (and, for a Vaal gem's skill, enabled) is
calculated as the main skill in a `CALCULATOR` environment without damage estimates. Its count
is the group's count, else the count of the first gem with that skill.

- Hits: `TotalDPS × count` for the skill, its minion's `TotalDPS × count` (Absolution,
  Dominating Blow and Holy Strike count themselves once when their minions' damage is counted
  once), and its mirages' `TotalDPS × mirage count × count`.
- Poison (`TotalPoisonDPS × count`) and impale (`ImpaleDPS × count`) add up; decay adds up;
  `TotalDot` adds up (× count when it stacks; a mirage's only when it stacks or the player's is 0).
- Bleed, ignite, Corrupting Blood and burning and caustic ground keep the largest, with the
  skill it comes from ("Best Ignite DPS from Fireball").
- `FullDotDPS = min(bleed + Corrupting Blood + ignite + burning ground + min(poison, cap) +
  caustic ground + decay + damage over time, DotDpsCap)`; `FullDPS = hits + impale + FullDotDPS`,
  then times the largest culling multiplier ("Full Culling DPS").
- The sidebar lists each line, largest first (`SkillDPS`), with the trigger, the skill part (a
  minion's "Raised Zombie: Default Attack") and the source under it.

## 9. Oddities

PoB's formulas have a few oddities we copy on purpose. They are listed in
[upstream-quirks.md](upstream-quirks.md):

- Q33: Breach ring conversion needs the "improved" mod.
- Q34: average evade chance divides by 4.
- Q35: the stun damage branches look swapped.
- Q36: the enemy overwhelm placeholder key never matches.
- Q37: impale avoidance is subtracted as a fraction.
- Q38: only the shared guard values count for the maximum hit.
- Q41: the reserve duration gets no uptime.
- Q42: more accuracy ignores the skill's config.
- Q43: only the skill's own triple damage chance counts.
- Q44: enemy resistance against hits ignores the skill's config.
- Q45: the older Perfect Agony drops the tags of non-attack mods.
- Q46: breakdown code blends the ailment damage over time multipliers.
- Q47: every non-damaging ailment is applied to the enemy in perform, even at 0.
- Q48: Forbidden Rite's self damage never reaches `SelfHitDamage`.
- Q49: socket and group property mods change the item mod's own source.
- Q50: a skill's `postCritFunc` gets the main output, even in an attack hand's pass.
