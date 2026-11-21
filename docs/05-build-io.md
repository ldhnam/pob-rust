# 05 — Build I/O (`pob-build`, `pob-tree`, `pob-items`, `pob-import`)

Compatibility rule: **any build that upstream PoB can open, we can open. Anything we save, upstream can
open.** Round-trip fidelity is tested against upstream (see [07](07-testing-and-parity.md)).

## 1. Build XML

Upstream saves `PathOfBuilding` root XML with children such as:

```xml
<PathOfBuilding>
  <Build level="95" className="Witch" ascendClassName="Elementalist" mainSocketGroup="1" targetVersion="3_0" ...>
    <PlayerStat stat="TotalDPS" value="..."/> ...      <!-- cached sidebar stats (informational) -->
  </Build>
  <Import .../>
  <Calcs> <Input name="..." .../> <Section .../> </Calcs>
  <Skills activeSkillSet="1" ...> <SkillSet id="1"> <Skill slot="..." enabled="true" ...> <Gem skillId="..." level="20" quality="20" .../> </Skill> </SkillSet> </Skills>
  <Tree activeSpec="1"> <Spec treeVersion="3_27" classId="3" ascendClassId="2" nodes="..." masteryEffects="{..}"> <URL>...</URL> <Sockets> <Socket nodeId="..." itemId="..."/> </Sockets> <Overrides/> </Spec> </Tree>
  <Notes>...</Notes>
  <Items activeItemSet="1"> <Item id="1">raw item text</Item> <ItemSet id="1"> <Slot name="Weapon 1" itemId="1"/> </ItemSet> </Items>
  <Config activeConfigSet="1"> <ConfigSet id="1"> <Input name="enemyIsBoss" string="Pinnacle"/> </ConfigSet> </Config>
  <Party .../>
  <TreeView .../>
</PathOfBuilding>
```

Implementation:
- `quick-xml` with hand-written (de)serializers per section, ported from each tab's `Load`/`Save`
  (`Build.lua`, `SkillsTab.lua`, `ItemsTab.lua`, `TreeTab.lua`, `ConfigTab.lua`, `CalcsTab.lua`,
  `NotesTab.lua`, `PartyTab.lua`, `ImportTab.lua`).
- **Preserve unknown elements and attributes** (store as raw XML fragments) so saving a build from a newer
  upstream doesn't drop data.
- Handle legacy formats: older `targetVersion` values, tree version migration
  (`PassiveSpec` conversion when the tree version changes), and legacy gem names (upstream has rename tables).

## 2. Build share codes

`code = base64url( zlib_deflate( xml_utf8 ) )`, with `+`/`/` replaced by `-`/`_`. Decoding accepts either alphabet
and optional padding. Crates: `flate2` + `base64`. Also accept pobb.in / pastebin / poe.ninja links
(fetching needs `pob-import`, feature `net`).

## 3. Passive tree URL / spec encoding

Port `PassiveSpec:EncodeURL` / `DecodeURL`:
- base64url of: version (u32 BE), class (u8), ascendancy (u8, incl. bloodline bits in newer versions),
  node count + u16 node ids, cluster node ids, mastery effect pairs.
- Support every historical URL format version upstream's `DecodeURL` accepts (list them from upstream source in M4).
- Also the official `pathofexile.com/passive-skill-tree/` and poeplanner forms that upstream imports.

## 4. Passive tree (`pob-tree`)

Port from `PassiveTree.lua` + `PassiveSpec.lua`:
- Graph build: nodes, groups, orbits → positions (needed for jewel radius and the GUI).
- Allocation rules, **path finding** (BFS from allocated set), dependency removal when deallocating,
  ascendancy start nodes, multiple-ascendancy/bloodline handling (3.25+ "alternate" trees).
- Masteries (effect selection), jewel sockets, **cluster jewel subgraph generation**
  (`PassiveSpec:BuildClusterJewelGraphs`), and **timeless jewel** node replacement (LUT lookup).
- Radius jewels: node-in-radius computation per radius index (`data.jewelRadius`).
- Tattoos, anointments (`Data/...` enchant tables), and "override" nodes.

## 5. Items (`pob-items`)

Port `Classes/Item.lua` + `Modules/ItemTools.lua`:
- Parse in-game copied item text (Ctrl+C) and PoB's own item text (with `{range:..}`, `{tags:..}`,
  `{crafted}`, `{variant:..}` prefixes, `Implicits: N`, `Selected Variant`, `Prefix:`/`Suffix:` lines).
- Unique variants, influence flags, corruptions, catalysts/quality scaling of jewellery mods,
  veiled/eldritch mods, synthesized implicits, foulborn/vestigial, sockets/links string, requirements.
- `build_mod_list()`: item lines → ModParser → mod list, with local vs global mod resolution and weapon/armour
  local stat computation (`Item:BuildModListForSlotNum`).
- Serialize back to PoB item text exactly. Round-trip tests run over all uniques in `Data/Uniques`.

## 6. Skills (`pob-skills`)

- Socket groups: `{ slot, label, enabled, include_in_full_dps, gems: [GemInstance] }`.
- `GemInstance { gem_id/skill_id, level, quality, quality_id (alt quality legacy), enabled, count, enable_global1/2 }`.
- Support compatibility: `skillTypes` expression evaluation (`requireSkillTypes` / `excludeSkillTypes`
  with upstream's RPN-style `AND`/`OR`/`NOT` encoding). Port exactly from `CalcTools`/`CalcActiveSkill`.
- Item-granted skills and supports (`ExtraSkill` / `ExtraSupport` LIST mods).

## 7. Account import (`pob-import`, native, feature `net`)

- Legacy public character endpoints (`character-window/get-items`, `get-passive-skills`) as
  upstream's `ImportTab` uses, plus the OAuth PoE API (`PoEAPI.lua`) when available.
- Convert character JSON → Build (`ImportTab:ImportItemsAndSkills`, `ImportPassiveTreeAndJewels`).
- Respect GGG API rate limit headers. Never store credentials in the build file.

## 8. Build library

- Builds folder with nested folders, as upstream's `BuildList`. Default path is the OS docs dir
  (`directories` crate). The GUI uses the same folder as upstream if the user wants to share builds between both apps.
