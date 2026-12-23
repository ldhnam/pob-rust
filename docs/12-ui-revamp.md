# 12 — UI revamp (T10.4)

> **Not carried out.** On 2026-12-23 the owner saw the new style on every tab, found it ugly next to
> the original, and decided to keep the original look and PoB's layout (see ADR-011 in
> [09](09-decisions-and-risks.md)). This plan stays only as a record.

Path of Building (PoB) is the Lua build planner we are rewriting. Until now `pob-gui` copied
PoB's screens pixel for pixel (milestone M9b). This document is the agreed plan for making the
GUI easier to use, cleaner and better looking. **Calculations and build files don't change**:
the sidebar, Configuration and Calcs tabs keep showing exactly PoB's numbers and texts (the
tests that check them stay).

Decided with the owner on 2026-12-04:

| Question | Decision |
|---|---|
| Navigation | A top tab bar under a header; file and sharing actions move to header buttons |
| Look | Modern but familiar to PoB players: rounded surfaces, cards, a clear type scale, icons; PoB's colours stay for stats, rarities and damage types |
| Sidebar | The same stat rows, grouped into cards with headings and a headline |
| Icons | Bundle the Lucide icon font (ISC licence) |
| Themes | Dark (default) and light |

## 1. Pain points today

Found by going through every screen with the debug screenshot hook.

**Everywhere**
- Navigation is a 3×3 grid of buttons in the sidebar that mixes the main tabs (Tree, Skills,
  Items, Calcs) with secondary ones (Import/Export, Notes, Configuration) and disabled ones
  (Party, Compare). It is hard to scan and the active tab barely stands out.
- The top bar puts Save next to a disabled "<< Back", leaves the middle empty, and always shows
  the bloodline and "No Loadouts" drop-downs. The points box ("0 / 111   0 / 8") doesn't say what
  the numbers are.
- Many disabled controls clutter the screens: Party, Compare, Manage..., Craft item..., Trade for
  these items, Share, Authorize with Path of Exile, Sort gems by DPS, Show Node Power.
- Pure black backgrounds, 1 px grey square borders and one text size everywhere: no hierarchy,
  nothing guides the eye.
- Layout is in fixed pixels from PoB. Wide windows leave large empty areas (Skills, Items,
  Import/Export, Notes); narrow ones overlap or cut text ("Movement Speed Modifier" loses its
  first letter in the sidebar).
- No light theme.

**Sidebar**: one long list of right-aligned labels with no headings; the warnings are a small red
"3 Warnings" at the very bottom, only readable by hovering.

**Tree**: the bottom bar crams spec, compare, reset, version, search, timeless jewel and node power
controls into two rows.

**Skills**: important actions are hidden behind "Usage Tips" text (Ctrl+click to enable a group,
Ctrl+right click for full DPS, right click for main skill). The group list and the gem editor are
far apart, and the gem options box sits under the list with a disabled sort.

**Items**: sixteen slot drop-downs stacked in one column, mostly "None"; three columns of mixed
content with a paragraph of instructions; the unique list dominates the screen.

**Import/Export**: the two largest boxes say "isn't available yet"; the things that work (paste a
code or link, copy a code, open or save a file) are at the bottom; the result message appears at
the far right.

**Notes**: three lines of instructions and a colour palette above a huge empty box.

**Configuration** and **Calcs** are dense but work well for players who know PoB; they need the new
style more than a new layout.

## 2. Design system

All colours, sizes and corner radii come from one set of tokens in `src/ui/style.rs`, one per
theme. Widgets never use raw colours.

| Token | Dark | Light | Use |
|---|---|---|---|
| `bg` | #121417 | #f4f5f7 | window background |
| `surface` | #1b1e23 | #ffffff | cards, panels, sidebar |
| `surface_raised` | #242830 | #eef0f3 | inputs, buttons, hovered rows |
| `border` | #2e333b | #d6d9de | card and input borders |
| `text` | #e6e8eb | #1c1f24 | body text |
| `text_muted` | #9aa1ab | #5d6570 | labels, hints, disabled |
| `accent` | #c8a44d | #9a7a24 | active tab, focus, primary buttons (PoB's gold) |
| `danger` / `warning` / `success` | #e5484d / #f0a020 / #3fb950 | #c62828 / #b26a00 / #1f883d | warnings, invalid, saved |

- **Type**: DejaVu Sans (already bundled): 12 px small, 13 px body (today's size), 15 px titles,
  20 px headline numbers; bold for headings.
- **Spacing**: a 4 px grid; 8 px inside controls, 12 px inside cards, 16 px between cards.
- **Shape**: 6 px corners on cards and buttons, 4 px on inputs; 1 px borders; no shadows except on
  popups.
- **Icons**: Lucide, as a font, at 14–16 px next to labels: tabs (git-branch-plus for Tree, gem,
  shirt, calculator, sliders, notebook), actions (folder-open, save, download, share-2, settings,
  plus, trash-2, star for the main skill, link for supports, alert-triangle for warnings).
- **PoB colour codes** (`^7`, `^xRRGGBB`) stay, so stats, rarities and damage types keep PoB's
  colours. In the light theme each code colour keeps its hue but is darkened until it reads on
  white (contrast ≥ 4.5:1); `^7` (white) maps to `text`.
- **Unavailable features are hidden**, not disabled. A "Not available yet" list in the settings
  popup names them (account import, party, compare, crafting, trade, node power, DPS sort).

## 3. App shell

```
┌──────────────────────────────────────────────────────────────────────────────────────────┐
│ ◆ 13-gems-ranger ✎  ● unsaved      Ranger ▾  Ascendancy ▾   Level 90 ▾   Points 0/111 · 0/8 │
│                                         [⌂ Builds] [📂 Open] [💾 Save ▾] [⇩ Import] [⇪ Share] [⚙] │
├──────────────────────────────────────────────────────────────────────────────────────────┤
│  ⑂ Tree   ◇ Skills   ▣ Items   ∑ Calcs   ☰ Config   ✎ Notes                               │
├───────────────────────┬──────────────────────────────────────────────────────────────────┤
│ sidebar (§4)          │ active tab                                                       │
│ 300 px, collapsible ◀ │                                                                  │
└───────────────────────┴──────────────────────────────────────────────────────────────────┘
```

- **Header**: build name (click to rename), an unsaved dot, class and ascendancy drop-downs (the
  bloodline drop-down only on trees that have bloodlines), level with the Auto/Manual choice inside
  its drop-down, and points with a tooltip ("Passive points used 0 of 111 · Ascendancy 0 of 8").
  Loadouts appear only when the build has some.
- **Header actions**: Builds (once T10.5's build list exists), Open, Save (with Save As in its
  menu), Import (a dialog: paste a code or pobb.in/poe.ninja link, new or this build), Share (a
  dialog: the code with Copy, later the pobb.in upload), Settings (theme, number format, the "not
  available yet" list). This replaces the Import/Export tab; every feature it has stays.
- **Tabs**: one row, icon and name, the active one underlined in `accent`. Party and Compare are
  added when they exist.
- Messages (opened, saved, imported, errors) appear as a toast at the bottom right for a few
  seconds.

## 4. Sidebar

```
┌─ MAIN SKILL ───────────────┐
│ ★ Split Arrow + Empower  ▾ │   group
│   Split Arrow            ▾ │   active skill (only when the group has more than one)
├────────────────────────────┤
│  23.6            1,185     │   headline: the first DPS row and Total Life, 20 px
│  Total DPS       Life      │
├────────────────────────────┤
│ ⚠ 3 warnings            ▸  │   click to expand the list in place
├─ OFFENCE ──────────────────┤
│ Average Damage       13.7  │   PoB's rows and texts, label left, value right
│ Attack Rate          1.65  │
│ ...                        │
├─ ATTRIBUTES ───────────────┤
│ Strength   14 / 111 req.   │
├─ DEFENCE ──── ─ ─ ─ ─ ─ ─ ─┤
│ ...                        │
└────────────────────────────┘
```

- The rows are `pob_calc::sidebar`'s, unchanged; the cards follow PoB's own groups (the gaps in its
  list): Offence, Attributes, Defence (hit pool and maximum hits), Life, Mana, Energy Shield, Ward,
  Rage, Recovery, Evasion, Armour, Block, Resistances, Movement, Full DPS. Empty cards are not shown.
- Labels align left and values right in two columns, so long labels no longer get cut.
- The sidebar can collapse to a thin strip with just the headline numbers.

## 5. Screens

**Tree**: the tree fills the tab. A floating toolbar at the top left holds search (with the match
count) and the spec drop-down; version, reset, compare and the jewel tools go into a "⋯" menu.
Hover tooltips get the card style.

**Skills**
```
┌─ SOCKET GROUPS ─────────── [+ New] ┐ ┌─ Split Arrow + Empower ... ─────────────────────────┐
│ ★ ☑ Split Arrow + 3   Weapon 1  Σ  │ │ Label [            ]  Slot [Weapon 1 ▾]  ☑ Enabled  │
│   ☑ Vaal Fireball + 2 Body         │ │ ☐ Count in full DPS                                   │
│   ☑ Ice Shot + Pierce              │ │                                                       │
│   ☐ Frostbolt                      │ │  Gem                       Level  Quality  On  Count  │
│                                    │ │  ◇ Split Arrow               20     20     ☑    1  🗑 │
│                                    │ │  ⛓ Empower                    3      0     ☑    1  🗑 │
│                                    │ │  + Add gem...                                        │
└────────────────────────────────────┘ └──────────────────────────────────────────────────────┘
                                        ▸ Gem options (default level, quality, support filter)
```
Each group row shows the main-skill star, an enabled tick box, the slot and the full DPS (Σ)
toggle, all clickable; right-click menus stay as shortcuts.

**Items**
```
┌─ EQUIPPED ── Set: Default ▾ ── Weapons: I | II ─┐ ┌─ [Build items] [Uniques] [Bases] ─────┐
│ Weapon 1   Storm Bow        │ Weapon 2   —      │ │ Search [       ]  Slot ▾  Type ▾        │
│ Helmet     —                │ Body       Hide C.│ │ Storm Bow                               │
│ Gloves     —                │ Boots      —      │ │ Hide Coat                               │
│ Amulet     —                │ Belt       —      │ │ ...                                     │
│ Ring 1     —                │ Ring 2     —      │ │                       [+ Paste item]    │
│ Flasks  1 — 2 — 3 — 4 — 5 —                     │ └─────────────────────────────────────────┘
└─────────────────────────────────────────────────┘   the hovered or selected item's tooltip →
```
Slots in two columns with rarity-coloured names and muted empty slots; the build's items and the
unique and base databases share one list with sub-tabs; the instructions become a hint line.

**Calcs**: PoB's sections and column layout stay (players rely on them), restyled as cards with the
section colour as a left accent bar; the socket group and buff mode pickers and a search box sit in
a toolbar at the top.

**Config**: PoB's sections and columns stay, as cards; the search box gets a "Changed only" filter
and a count of options set away from their defaults; an invalid option keeps its red label.

**Notes**: the editor fills the tab; the colour buttons become a compact toolbar row with a
"Colour codes" toggle; the instructions move into a tooltip.

## 6. How it is built

- Shell and sidebar use egui panels (`TopBottomPanel`, `SidePanel`) and layouts instead of fixed
  pixel positions, so they adapt to the window. The tabs keep their own layouts where PoB's are the
  point (Calcs, Config sections) but sit inside scrolling, padded areas.
- `src/ui/style.rs` holds the tokens and installs the egui `Visuals` for each theme; widgets in
  `src/ui/widgets.rs` read the tokens. The theme choice is saved with the app settings (native) or
  in local storage (web).
- The Lucide font file goes in `assets/fonts/` with its licence, embedded like DejaVu Sans.
- Each screen is checked with `POB_GUI_SCREENSHOT` and `POB_GUI_TAB` in both themes; a new
  `POB_GUI_THEME=light|dark` hook picks the theme.
