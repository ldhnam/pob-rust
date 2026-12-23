# 05 — Build I/O (`pob-build`, `pob-tree`, `pob-items`, `pob-skills`, `pob-import`)

Path of Building (PoB) is the community build planner for Path of Exile, written in Lua. This doc
covers how pob-rust reads and writes PoB's build files, share codes, passive tree links and build
site links.

Compatibility rule: **any build PoB can open, we can open. Anything we save, PoB can open.**
Round trips are tested (see [07](07-testing-and-parity.md)).

## Status

| Part | Status |
|------|--------|
| Build XML load/save for the parts the GUI edits, everything else kept as is | **Built** (`pob-build`) |
| Loading the whole build like PoB (every spec, item, item set, skill set, config set) | **Built** (`pob_build::model`) |
| Saving the whole build like PoB, in PoB's exact XML layout | **Built** (`pob_build::save`) |
| Build share codes | **Built** (`pob_build::code`) |
| Passive tree links (formats 1–6), allocation and paths | **Built** (`pob_tree::spec`) |
| Socket groups and gems: data model, support gem rules, gem processing | **Built** (`pob-skills`) |
| Item header (rarity, name, base), slots, item sets | **Built** (`pob-items`) |
| Import from pobb.in and poe.ninja links | **Built** (`pob-import`), desktop only |
| Full item parsing, cluster jewels | **Built** (`pob-items`, `pob_tree::cluster`) |
| Timeless jewels | **Built** (`pob_tree::timeless`) |
| Legacy format migration, config options, more limits, fuzz targets | Planned (M5) |
| Characters of public profiles, by account name | **Built** (`pob_import::account`, `pob_build::character`), desktop only |
| Import with a sign-in, build library | Planned (M10) |

## 1. Build XML

PoB saves a `PathOfBuilding` root element with children such as:

```xml
<PathOfBuilding>
  <Build level="95" className="Witch" ascendClassName="Elementalist" mainSocketGroup="1" viewMode="TREE" ...>
    <PlayerStat stat="TotalDPS" value="..."/> ...      <!-- cached sidebar stats (informational) -->
  </Build>
  <Import .../>
  <Calcs> <Input name="..." .../> <Section .../> </Calcs>
  <Skills activeSkillSet="1" ...> <SkillSet id="1"> <Skill slot="..." enabled="true" ...> <Gem skillId="..." level="20" quality="20" .../> </Skill> </SkillSet> </Skills>
  <Tree activeSpec="1"> <Spec treeVersion="3_30" classId="3" ascendClassId="2" nodes="..." masteryEffects="{..}"> <URL>...</URL> <Sockets> <Socket nodeId="..." itemId="..."/> </Sockets> <Overrides/> </Spec> </Tree>
  <Notes>...</Notes>
  <Items activeItemSet="1"> <Item id="1">raw item text</Item> <ItemSet id="1"> <Slot name="Weapon 1" itemId="1"/> </ItemSet> </Items>
  <Config activeConfigSet="1"> <ConfigSet id="1"> <Input name="enemyIsBoss" string="Pinnacle"/> </ConfigSet> </Config>
  <Party .../>
  <TreeView .../>
</PathOfBuilding>
```

**Built:**
- `pob_build::xml` is a small document model on top of `quick-xml`. It keeps element order,
  attribute order and text. Saving writes the whole document back, so anything we don't model
  (Calcs, the import settings, the sets that aren't active, unknown attributes) survives
  unchanged.
- `BuildData` is the part the app edits:
  - level, class, ascendancy, main socket group, and the tab the build was saved on (`viewMode`)
  - the active tree spec: version, class, ascendancy, bloodline, allocated nodes, mastery effects, tree URL
  - the active skill set
  - the items and the active item set
  - the active config set: its inputs and its groups of custom modifiers
  - the notes
  - the party tab: the texts taken from party members and its settings (`pob_build::party`), and
    whether the build exports its own buffs
- `BuildFile` holds the document. `parse` and `from_code` read a build. `to_xml` and `to_code`
  write `BuildData` back into the document and return the result. `new_empty` makes a blank build.
- `pob_build::sets` changes the lists of passive trees, skill sets, item sets and config sets in the
  document (`BuildFile::change_sets`: select, new, copy, rename, delete, move). When it says that
  another set is active, the app reads that part again. It also finds the items that other sets and
  trees use, and takes deleted ones out of them. The `sets` fixture makes the same 27 changes to three
  builds in PoB and here, and compares the build after each.
- `pob_build::party` reads and writes `<Party>`. `PartyTab::import` takes `<ExportedBuffs>` from a
  member's build into `<ImportedBuffs>`. `BuildFile::set_exported_buffs` puts this build's own in; the
  app works them out when it saves or makes a code with "Export Support" ticked.
- Gems are looked up the way PoB does it: by game id plus variant first, then by skill id.
- `pob_build::model::load_build` loads the *whole* build the way PoB's loaders do, for the calc
  engine (the GUI still edits through `BuildData`). A `LoadContext` holds the prepared game data
  (item data, skill data, tree graphs). The result, `model::Build`, has:
  - the `<Build>` attributes, spectres and timeless jewel search settings,
  - every tree spec, loaded like `PassiveSpec:Load`: allocation pruned with the socketed jewels
    taken into account (Intuitive Leap and the like), tattoo overrides checked against PoB's
    tattoo data (`tattoo_passives.json`), cluster jewel subgraphs built and their nodes allocated,
  - every item, fully parsed by `pob-items` with its saved variants and `<ModRange>` rolls (items
    with an unknown base are dropped), and every item set,
  - every skill set, each gem matched to game data like `SkillsTab:LoadSkill` and
    `ProcessSocketGroup` (`pob-skills`),
  - every config set: inputs (with PoB's fixes for old boss names), placeholders, custom mods,
  - the notes.

  Checked against PoB by the `build_load` fixture: PoB's state after loading every committed build
  file, taken just before its first calculation. Config sets start with every option's default
  (`config_options.json`, PoB's `NewConfigSet`), and the active set's options are run like PoB's
  `ConfigTab:BuildModList` (`pob_build::config_mods`): `Build::config_mods` holds the player and
  enemy mods, and boss presets update the placeholders. Every option is ported, map affixes included.
- `pob_build::save::save_build` writes a `model::Build` back the way PoB's savers do, and
  `xml::compose_pob` writes XML exactly like PoB's `xml.ComposeXML` (sorted attributes, tab
  indents, `<x/>` for an element without children). Items are rebuilt as text with their
  `<ModRange>` rolls, every item slot is written, specs get their tree link.
  - Checked by the `build_save` fixture: for every committed build, our saved XML equals PoB's
    byte for byte. Left out until later: `<PlayerStat>`-style calc results (M6), config inputs
    PoB adds from option presets and computed placeholders (config options task), and
    `<Calcs>`/`<Import>`/`<Party>`/`<TreeView>`, which are kept as they were in the file.
  - Trade search weights aren't loaded yet, so `<TradeSearchWeights/>` is always empty.
  - Old layouts load like PoB too (single-set skills, gems by name, top-level slots, config
    values straight under `<Config>`, 2.6 builds loaded as converted: `Build::converted_from`).
    Every tree version PoB supports loads: 3.28 to 3.30 as plain JSON, the other 40 from the
    `tree/old_trees.jsonl.xz` bundle on first use (versions before 3.10 converted to the current
    layout by the exporter).
  - XML stays the save format because PoB, build sites and share codes all use it. JSON output
    comes with the CLI (`pob inspect --json`).
- Limits (see [10](10-security.md) §2.1): input up to 16 MB, nesting up to 64 levels, DOCTYPE
  rejected.
- Entities like PoB's reader: only the five standard entities (`&lt;` `&gt;` `&amp;` `&apos;`
  `&quot;`) are decoded. Every other reference, `&#10;` included, is dropped. Line breaks inside
  attributes stay raw both when reading and when writing (quirk Q39).
- Tests in `crates/pob-build/tests/build_files.rs`: every corpus build and every PoB-saved fixture
  (`tests/fixtures/upstream_saved/`) loads. Save then reopen gives the same data. Unknown sections
  come back unchanged. The saved tree URL matches the saved nodes.

**Planned (M5):**
- Legacy formats: older `targetVersion` values, tree version migration, and PoB's gem rename tables.
  Today the GUI's tree version switch only drops nodes that no longer exist.
- Typed config options, generated from PoB's ConfigOptions definitions.
- Caps on element and attribute counts, and a fuzz target.

## 2. Build share codes — built

`code = base64url( zlib( xml_utf8 ) )`: standard base64 with `+`/`/` replaced by `-`/`_`.

- Compression uses `flate2`. Base64 is a small hand-written function, not a crate.
- Decoding accepts either alphabet, optional padding and surrounding whitespace.
- Decompression stops at 16 MB, so a tiny code can't expand into gigabytes (a "zip bomb").
- Tests check that codes made by standard zlib decode, and that our codes decode with standard zlib
  (which is what PoB uses).
- Try it: `cargo run -p pob-build --example decode -- code.txt` and
  `cargo run -p pob-build --example encode -- build.xml`.

## 3. Passive tree links — built

`pob_tree::spec` ports `PassiveSpec:EncodeURL` and `DecodeURL` from PoB:
- The link is base64url of: format version (u32, big-endian), class (u8), ascendancy byte (bits 0–1
  ascendancy, bits 2–3 bloodline), node count + u16 node ids, cluster node ids, mastery effect pairs.
- Decoding accepts formats 1–6 (a full link or just its last path segment). Encoding writes format 6.
- Tests: PoB's links decode to PoB's node sets and re-encode byte for byte.

**Planned:** other link forms PoB accepts (for example poeplanner).

## 4. Passive tree (`pob-tree`)

**Built:**
- `layout`: node positions and connections (lines and orbit arcs) as `PassiveTree.lua` computes
  them, checked against PoB's positions for every node (trees 3.28, 3.29, 3.30).
- `spec`: the node graph, shortest paths, allocate and deallocate (removing nodes that lose their
  connection), class/ascendancy/bloodline selection, point counts. Path distances from all 7 class
  starts match PoB. When two paths are equally short, we may pick a different one than PoB (see
  [upstream-quirks.md](upstream-quirks.md), Q7).
- PoB's load filters are applied: the legacy alternate ascendancies and the `root` node are dropped.

Jewel radii, Intuitive Leap, cluster jewel subgraphs, timeless jewels, tattoos and anointments
all count in the calculation. A Putrid Seed's passives are built like a cluster
jewel's ring, from hidden nodes of the tree data. Builds saved before PoB's
`clusterHashFormatVersion` 2 have other numbers for some sockets in the rings
(`PassiveSpec::convert_cluster_graphs`). **Planned:** choosing tattoos on the tree.

## 5. Items (`pob-items`)

**Built:** items are kept as PoB item text. The header parser reads rarity, name and base, and
understands PoB's `{tag}` prefixes and the game's Ctrl+C format. Slot rules decide which items fit
which of the 15 equipment slots. `ItemSet` maps slots to items.

**Planned (M4)**, ported from `Classes/Item.lua` and `Modules/ItemTools.lua`:
- Full parsing: `{range:..}`, `{variant:..}`, `{crafted}`, `Implicits: N`, `Prefix:`/`Suffix:`
  lines, unique variants, influences, corruption, catalysts, sockets, requirements.
- Item lines → ModParser → mod list, with local versus global mods and local weapon/armour stats.
- Write back to PoB item text exactly. Every unique must round-trip.
- Input size limits and a fuzz target.

## 6. Skills (`pob-skills`)

**Built:** the data model, with fields that mirror PoB's `<Skill>` and `<Gem>` elements:
- `SocketGroup { label, slot, enabled, include_in_full_dps, gems, main_active_skill }`
- `GemInstance { gem_id, skill_id, level, quality, quality_id, enabled, enable_global1/2, count, ... }`

**Built:** the rules in `pob_skills::rules`, checked against PoB by the `skills_gems` fixture:
- `SkillData::from_game_data`: gems and skills as PoB has them after loading. Names are cleaned
  like PoB's `sanitiseText`, and the Vaal `AltX`/`AltY` gems PoB makes at load are added.
- `can_support`: PoB's `canGrantedEffectSupportActiveSkill`. Skill type expressions
  (`requireSkillTypes` / `excludeSkillTypes`) are postfix with `AND`/`OR`/`NOT`
  (`type_expression_matches`); weapon types, trigger supports, item-granted supports and
  Varunastra are handled. The fixture checks all 302 supports × 1230 active skills.
- `process_gem`: PoB's `ProcessSocketGroup` for one gem. It finds the gem by gem id, skill id or
  name (`find_skill_gem`, with PoB's abbreviation patterns), fixes the level
  (`validateGemLevel`) and works out the level and attribute requirements
  (`gem_stat_requirement`).

**Planned (M6):** building active skills from socket groups (`CalcActiveSkill`), and skills and
supports granted by items.

## 7. Build site links (`pob-import`) — built, desktop only

- `parse_link` uses the same URL rules as PoB's `Modules/BuildSiteTools.lua`. It accepts
  `pobb.in/<id>`, `poe.ninja/pob/<id>`, `poe.ninja/poe1/pob/<id>`, and the `pob://pobbin/<id>` and
  `pob://poeninja/<id>` protocol links. PoB's other sites (for example pastebin) are not supported.
- `download_code` fetches the raw code with the network rules from [10](10-security.md) §2.2.
- The Import/Export tab takes either a code or a link and downloads off the UI thread.
- Live check: `cargo run -p pob-import --example import_link -- https://pobb.in/<id>`.
- Real pobb.in builds import. A real poe.ninja link has not been tested end to end yet.

## 8. Account import

**Built**, by account name, for public profiles (PoB's "Import By Account Name"):
- `pob_import::account` asks pathofexile.com for the character list and a character's tree or items.
  The error messages are PoB's. PoB also reads the profile page, for the exact case of the name; we
  don't: the site's bot check lets only browsers open it, and as of 2026-12-23 the case doesn't
  matter. Network rules and rate limits: [10](10-security.md) §2.2.
- `pob_build::character` puts the JSON into a build (PoB's `ImportItemsAndSkills` and
  `ImportPassiveTreeAndJewels`), checked against PoB by the `character_import` fixture.
- The GUI's section is `tabs/account_import.rs`. It imports into the open build. Public profiles
  don't have the bandit and pantheon choices, so the build's stay.
- Live check: `cargo run -p pob-import --example import_account -- "Name#1234"`.
- Not built: PoB's list of accounts used before (it needs the app's settings file).

**Planned:** a sign-in through the OAuth API (PoB's `PoEAPI.lua`), for private profiles.

## 9. Build library — planned

A builds folder with subfolders, like PoB's build list, in the OS documents folder (`directories`
crate). Today the GUI opens and saves files by path, and the "Back" button to the build list is
disabled.
