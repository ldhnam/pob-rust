//! Data exports from the Lua Path of Building (PoB).
//!
//! Each [`Dataset`] in [`DATASETS`] loads PoB's raw Lua data file(s) in the booted VM, converts
//! the result to JSON, checks it against PoB's in-memory `data` tables, and returns files for
//! `data/poe1/`. [`write_or_check`] writes them. The test fixtures are datasets too, one file each
//! in `fixtures/`, listed in `fixtures.rs`.
//!
//! We export the *raw* files (what PoB commits), not PoB's post-processed runtime state:
//! `Data.lua` changes loaded tables (links gems to skills, adds generated gems, installs
//! metatables). That post-processing is reimplemented in `pob-data`. The Lua code each export
//! runs sits in raw strings (`r#"..."#`), so it needs no escaping.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use mlua::Table;
use pob_data::raw::LEGION_ART;
use pob_lua_host::{UpstreamVm, json};
use serde_json::Value as Json;

use crate::normalize;

/// The game data and the timeless jewel tables, in export order. All datasets are these and
/// [`crate::fixtures::FIXTURES`].
pub const DATASETS: &[Dataset] = &[
    Dataset { name: "gems", export: export_gems },
    Dataset { name: "skills", export: export_skills },
    Dataset { name: "skill_stat_map", export: export_skill_stat_map },
    Dataset { name: "bases", export: export_bases },
    Dataset { name: "uniques", export: export_uniques },
    Dataset { name: "tables", export: export_tables },
    Dataset { name: "minions", export: export_minions },
    Dataset { name: "stat_descriptions", export: export_stat_descriptions },
    Dataset { name: "trees", export: export_trees },
    Dataset { name: "trees_old", export: export_old_trees },
    Dataset { name: "timeless", export: crate::timeless::export_timeless },
    Dataset { name: "timeless_nodes", export: crate::timeless::export_timeless_nodes },
];

/// Output directory for exported data, relative to the workspace root.
pub const DATA_DIR: &str = "data/poe1";

/// Files produced by an export: (path relative to `data/poe1`, content).
pub type ExportedFiles = Vec<(String, Json)>;

/// One exportable dataset.
pub struct Dataset {
    /// Name used with `--only`.
    pub name: &'static str,
    /// Loads the raw data and verifies it against PoB. Returns the files to write, as
    /// (path relative to `data/poe1`, content).
    ///
    /// `fn(...)` is a plain function pointer type, so each entry can name its export function.
    pub export: fn(&UpstreamVm) -> Result<ExportedFiles>,
}

/// Passive tree versions to export, oldest first. Older versions are added when builds that
/// need them enter the parity corpus.
pub const TREE_VERSIONS: &[&str] = &["3_28", "3_29", "3_30"];

/// How a simple data file is shaped and checked.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// Affix table: entries are mixed tables whose positional part is the mod lines.
    Affixes,
    /// Plain data, exported as-is.
    Plain,
}

/// A data file that PoB loads with a plain `LoadModule(path)` and stores in `data`.
struct SimpleTable {
    /// Output path relative to `data/poe1`.
    out: &'static str,
    /// Lua expression producing the fresh raw table.
    load: &'static str,
    /// Lua expression for PoB's runtime copy (top-level entry counts must match).
    runtime: &'static str,
    shape: Shape,
    /// Whether Lua functions are expected (exported as markers). Otherwise one is an error.
    allow_functions: bool,
}

/// Shorthand for an affix-table entry. `const fn` lets it run at compile time, inside a `const`.
const fn affixes(out: &'static str, load: &'static str, runtime: &'static str) -> SimpleTable {
    SimpleTable { out, load, runtime, shape: Shape::Affixes, allow_functions: false }
}

/// Shorthand for a plain-data entry.
const fn plain(out: &'static str, load: &'static str, runtime: &'static str) -> SimpleTable {
    SimpleTable { out, load, runtime, shape: Shape::Plain, allow_functions: false }
}

/// Affix tables, enchantments, essences, cluster jewels and misc tables.
///
/// An *affix* is a modifier an item can roll, such as a prefix or suffix.
const SIMPLE_TABLES: &[SimpleTable] = &[
    affixes("mods/explicit.json", r#"LoadModule("Data/ModExplicit")"#, "data.itemMods.Explicit"),
    affixes(
        "mods/item_exclusive.json",
        r#"LoadModule("Data/ModItemExclusive")"#,
        "data.itemMods.ItemExclusive",
    ),
    affixes("mods/corrupted.json", r#"LoadModule("Data/ModCorrupted")"#, "data.itemMods.Corrupted"),
    affixes("mods/delve.json", r#"LoadModule("Data/ModDelve")"#, "data.itemMods.Delve"),
    affixes("mods/synthesis.json", r#"LoadModule("Data/ModSynthesis")"#, "data.itemMods.Synthesis"),
    affixes("mods/scourge.json", r#"LoadModule("Data/ModScourge")"#, "data.itemMods.Scourge"),
    affixes("mods/eldritch.json", r#"LoadModule("Data/ModEldritch")"#, "data.itemMods.Eldritch"),
    affixes("mods/flask.json", r#"LoadModule("Data/ModFlask")"#, "data.itemMods.Flask"),
    affixes("mods/tincture.json", r#"LoadModule("Data/ModTincture")"#, "data.itemMods.Tincture"),
    affixes("mods/graft.json", r#"LoadModule("Data/ModGraft")"#, "data.itemMods.Graft"),
    affixes("mods/jewel.json", r#"LoadModule("Data/ModJewel")"#, "data.itemMods.Jewel"),
    affixes(
        "mods/jewel_abyss.json",
        r#"LoadModule("Data/ModJewelAbyss")"#,
        "data.itemMods.JewelAbyss",
    ),
    affixes(
        "mods/jewel_cluster.json",
        r#"LoadModule("Data/ModJewelCluster")"#,
        "data.itemMods.JewelCluster",
    ),
    affixes(
        "mods/jewel_charm.json",
        r#"LoadModule("Data/ModJewelCharm")"#,
        "data.itemMods.JewelCharm",
    ),
    affixes("mods/foulborn.json", r#"LoadModule("Data/ModFoulborn")"#, "data.itemMods.Foulborn"),
    affixes("mods/mercenary.json", r#"LoadModule("Data/ModMercenary")"#, "data.itemMods.Mercenary"),
    affixes("mods/master.json", r#"LoadModule("Data/ModMaster")"#, "data.masterMods"),
    affixes("mods/veiled.json", r#"LoadModule("Data/ModVeiled")"#, "data.veiledMods"),
    affixes("mods/necropolis.json", r#"LoadModule("Data/ModNecropolis")"#, "data.necropolisMods"),
    affixes("mods/beastcraft.json", r#"LoadModule("Data/BeastCraft")"#, "data.beastCraft"),
    affixes(
        "mods/watchers_eye.json",
        r#"LoadModule("Data/Uniques/Special/WatchersEye")"#,
        "data.itemMods.WatchersEye",
    ),
    // Map mods carry `apply` functions (they modify the enemy through code).
    SimpleTable {
        out: "mods/map.json",
        load: r#"LoadModule("Data/ModMap")"#,
        runtime: "data.mapMods",
        shape: Shape::Plain,
        allow_functions: true,
    },
    // Only the 7 source files; PoB derives per-weapon-type entries from "Weapon" at load.
    plain(
        "enchantments.json",
        r#"{ Helmet = LoadModule("Data/EnchantmentHelmet"), Boots = LoadModule("Data/EnchantmentBoots"),
            Gloves = LoadModule("Data/EnchantmentGloves"), Belt = LoadModule("Data/EnchantmentBelt"),
            ["Body Armour"] = LoadModule("Data/EnchantmentBody"), Weapon = LoadModule("Data/EnchantmentWeapon"),
            UtilityFlask = LoadModule("Data/EnchantmentFlask") }"#,
        r#"{ Helmet = data.enchantments.Helmet, Boots = data.enchantments.Boots, Gloves = data.enchantments.Gloves,
            Belt = data.enchantments.Belt, ["Body Armour"] = data.enchantments["Body Armour"],
            Weapon = data.enchantments.Weapon, UtilityFlask = data.enchantments.UtilityFlask }"#,
    ),
    plain("essences.json", r#"LoadModule("Data/Essence")"#, "data.essences"),
    // Mods that only drop (from delve and incursion), each with the item types that can have it.
    plain(
        "delve_drop_only.json",
        r#"LoadModule("Data/DelveDropOnly")"#,
        r#"require("Data.DelveDropOnly")"#,
    ),
    plain(
        "incursion_drop_only.json",
        r#"LoadModule("Data/IncursionDropOnly")"#,
        r#"require("Data.IncursionDropOnly")"#,
    ),
    plain("cluster_jewels.json", r#"LoadModule("Data/ClusterJewels")"#, "data.clusterJewels"),
    plain("pantheons.json", r#"LoadModule("Data/Pantheons")"#, "data.pantheons"),
    plain("costs.json", r#"LoadModule("Data/Costs")"#, "data.costs"),
    plain("bosses.json", r#"LoadModule("Data/Bosses")"#, "data.bosses"),
    plain("rares.json", r#"LoadModule("Data/Rares")"#, "data.rares"),
    // Which numbers in a mod line scale with catalysts and mod magnitude, and their formats.
    plain("mod_scalability.json", r#"LoadModule("Data/ModScalability")"#, "data.modScalability"),
    // Unique → { original mod id → Foulborn mod id }. Data.lua reads it from a .jsonc file.
    plain("foulborn_map.json", "data.foulbornMap", "data.foulbornMap"),
    // Uniques crafted like rares: affix limits, and each allowed mod id's affix name.
    plain("rare_like_uniques.json", RARE_LIKE_UNIQUES_LUA, RARE_LIKE_UNIQUES_LUA),
    // The config tab's options in PoB's order: name, type, label, defaults, list choices, the
    // conditions that make an option relevant (`ifCond`, `ifSkill`, ...) and string tooltips.
    // Their `apply` functions (which turn a value into mods) are ported separately; `hasApply`
    // marks the options that have one.
    plain("config_options.json", CONFIG_OPTIONS_LUA, CONFIG_OPTIONS_LUA),
    // `data.misc` (built in Data.lua): game constants such as `MaxEnemyLevel`.
    plain("data_misc.json", "data.misc", "data.misc"),
    // `data.cursePriority` (Data.lua): which curse wins a curse slot, by curse, gem socket, item
    // slot and source.
    plain("curse_priority.json", "data.cursePriority", "data.cursePriority"),
    // The Calcs tab's sections (`Modules/CalcSections.lua`): each section's width, id, group
    // and colour, its subsections, their rows and cells (formats like `{2:output:Life}`, and
    // the mod lookups a `{0:mod:1,2}` cell adds up).
    plain("calc_sections.json", CALC_SECTIONS_LUA, CALC_SECTIONS_LUA),
    // Tattoo passives by name (`dn`): what a tattoo turns a tree node into. Build files store
    // tattoos by name.
    plain(
        "tattoo_passives.json",
        r#"LoadModule("Data/TattooPassives").nodes"#,
        r#"main.tree[latestTreeVersion].tattoo.nodes"#,
    ),
    // The keystones of the timeless jewels' passives by name (`dn`): their id and stat lines.
    // PoB adds them to every tree's keystone map, so items can grant them too.
    plain("legion_keystones.json", LEGION_KEYSTONES_LUA, LEGION_KEYSTONES_LUA),
    // The mods of crucible trees, with only what adding them to an item needs.
    plain("crucible.json", CRUCIBLE_LUA, "data.crucible"),
    // Vestigial implicits: the unique each comes from, and the uniques that can have one.
    plain("vestigial.json", VESTIGIAL_LUA, VESTIGIAL_LUA),
    // The mods the trade site can search for (`Data/TradeSiteStats.lua`).
    plain("trade_stats.json", TRADE_STATS_LUA, TRADE_STATS_LUA),
    // Unique titles whose crucible trees also roll caster or minion weapon mods.
    plain(
        "crucible_tag_uniques.json",
        "{ caster = data.casterTagCrucibleUniques, minion = data.minionTagCrucibleUniques }",
        "{ caster = data.casterTagCrucibleUniques, minion = data.minionTagCrucibleUniques }",
    ),
    // Misc.lua's fields are copied into `data` itself, so compare against a table of those keys.
    plain(
        "misc.json",
        r#"LoadModule("Data/Misc")"#,
        r#"(function() local t = {} for k in pairs(LoadModule("Data/Misc")) do t[k] = data[k] end return t end)()"#,
    ),
];

/// `Data/Crucible.lua`, with each mod's text in `lines`.
const CRUCIBLE_LUA: &str = r#"(function()
    local out = {}
    for id, m in pairs(LoadModule("Data/Crucible")) do
        local lines = {}
        for i, line in ipairs(m) do lines[i] = line end
        out[id] = { type = m.type, tier = m.tier, lines = lines, nodeLocation = m.nodeLocation,
            weightKey = m.weightKey, weightVal = m.weightVal, modTags = m.modTags }
    end
    return out
end)()"#;

/// Vestigial implicits: mod id to unique title; the item types that can have them; and by title in
/// lower case each unique's type and whether it is in the core drop pool, as `AddImplicitPopup.lua`
/// sees it.
const VESTIGIAL_LUA: &str = r#"(function()
    local out = { mods = data.vestigialModMappings, types = data.vestigialUniqueBaseTypes, uniques = {} }
    for _, list in pairs(data.uniques) do
        for _, raw in pairs(list) do
            local item = new("Item"):Item(raw, "UNIQUE", true)
            if item.base then
                local title = item.title:lower()
                out.uniques[title] = { type = item.base.type,
                    core = not item.source or title == "stasis prison" }
            end
        end
    end
    return out
end)()"#;

/// The trade site's stats that an item's mods can be: the ids, and the ones that are a choice from
/// a list as (kind, text in lower case, id, choice). PoB also knows an older form of the choices,
/// with a "#" in the text and a list of its own; this version's file has none for items.
const TRADE_STATS_LUA: &str = r##"(function()
    local out = { ids = {}, options = {} }
    local kinds = { enchant = true, implicit = true, explicit = true, scourge = true }
    for _, kind in ipairs(LoadModule("Data/TradeSiteStats")) do
        for _, entry in ipairs(kinds[kind.id] and kind.entries or {}) do
            local id, choice = entry.id:match("^(.-)|(.+)$")
            if entry.option and kind.id ~= "scourge" then
                error("the trade site has a list for " .. entry.id .. ": port it")
            elseif id and kind.id ~= "scourge" then
                local text = entry.text:gsub(" Passage", ""):lower()
                table.insert(out.options, { kind.id, text, id, tonumber(choice) or choice })
            elseif entry.id:match("%.stat_%d+$") or entry.id:match("%.effect_%d+$") then
                table.insert(out.ids, entry.id)
            end
        end
    end
    return out
end)()"##;

/// The keystone nodes of `Data/TimelessJewelData/LegionPassives.lua`, by name.
const LEGION_KEYSTONES_LUA: &str = r#"(function()
    local out = {}
    for _, node in pairs(LoadModule("Data/TimelessJewelData/LegionPassives").nodes) do
        if node.ks then out[node.dn] = { id = node.id, sd = node.sd } end
    end
    return out
end)()"#;

/// `Modules/ConfigOptions.lua` without its functions.
const CONFIG_OPTIONS_LUA: &str = r#"(function()
    local out = {}
    for i, v in ipairs(require("Modules.ConfigOptions")) do
        local e = { var = v.var, type = v.type, label = v.label, section = v.section,
            defaultState = v.defaultState, defaultIndex = v.defaultIndex,
            defaultPlaceholderState = v.defaultPlaceholderState, hasApply = v.apply ~= nil }
        if type(v.list) == "table" then
            e.list = {}
            for j, item in ipairs(v.list) do e.list[j] = { val = item.val, label = item.label } end
        end
        -- What decides whether the Configuration tab shows the option (PoB's
        -- `ConfigVisibility`): each is a name or a list of names.
        for _, key in ipairs({ "ifCond", "ifMinionCond", "ifEnemyCond", "ifMult", "ifEnemyMult",
                "ifEnemyStat", "ifTagType", "ifMod", "ifNode", "ifOption", "ifCondTrue", "ifStat",
                "ifFlag", "ifSkill", "ifSkillFlag", "ifSkillData", "implyCond", "implyCondList",
                "implyMinionCond", "implyEnemyCond" }) do
            local x = v[key]
            if type(x) == "table" then
                local list = {}
                for j, name in ipairs(x) do list[j] = name end
                e[key] = list
            elseif x ~= nil then
                e[key] = { x }
            end
        end
        e.includeTransfigured = v.includeTransfigured
        e.legacy = v.legacy
        e.col = v.col
        e.inactiveText = v.inactiveText
        if type(v.tooltip) == "string" then e.tooltip = v.tooltip end
        out[i] = e
    end
    return out
end)()"#;

/// `Modules/CalcSections.lua` with its mixed tables split into named fields: a row's cells and
/// a cell's mod lookups are lists (`cols`, `entries`), a mod name is always a list.
const CALC_SECTIONS_LUA: &str = r#"(function()
    local function list(t)
        if t == nil then return nil end
        if type(t) ~= "table" then return { t } end
        local out = {}
        for i, v in ipairs(t) do out[i] = v end
        return out
    end
    local function flags(src, dst)
        dst.flag = src.flag
        dst.flagList = list(src.flagList)
        dst.playerFlag = src.playerFlag
        dst.notFlag = src.notFlag
        dst.notFlagList = list(src.notFlagList)
        dst.haveOutput = src.haveOutput
        return dst
    end
    local out = {}
    for i, section in ipairs(LoadModule("Modules/CalcSections")) do
        local subs = {}
        for j, sub in ipairs(section[5]) do
            local data = sub.data
            local rows = {}
            for k, row in ipairs(data) do
                local cols = {}
                for c, col in ipairs(row) do
                    local entries = {}
                    for e, entry in ipairs(col) do
                        entries[e] = { modName = list(entry.modName), modType = entry.modType,
                            cfg = entry.cfg, enemy = entry.enemy, actor = entry.actor,
                            modSource = entry.modSource, label = entry.label,
                            breakdown = entry.breakdown }
                    end
                    cols[c] = flags(col, { format = col.format, breakdown = col.breakdown,
                        entries = entries })
                end
                rows[k] = flags(row, { label = row.label, color = row.color, bgCol = row.bgCol,
                    textSize = row.textSize, cols = cols })
            end
            subs[j] = { label = sub.label, defaultCollapsed = sub.defaultCollapsed or false,
                extra = data.extra, colWidth = data.colWidth, flag = data.flag,
                notFlag = data.notFlag, rows = rows }
        end
        out[i] = { width = section[1], id = section[2], group = section[3], colour = section[4],
            subsections = subs }
    end
    return out
end)()"#;

/// `data.rareLikeUniques`. An affix table that is one of PoB's `data.itemMods` tables is
/// written as that table's name (`affixTable`); others are written out with what item parsing
/// and crafting need (affix name, type, level, group, lines, stat order, spawn weights, tags).
/// Valid bases are written as their tag lists.
const RARE_LIKE_UNIQUES_LUA: &str = r#"(function()
    local t = {}
    for title, d in pairs(data.rareLikeUniques) do
        local entry = { prefixLimit = d.prefixLimit, suffixLimit = d.suffixLimit,
            ignoreModType = d.ignoreModType or false,
            allowDuplicateGroups = d.allowDuplicateGroups or false,
            supportsCustomModifiers = d.supportsCustomModifiers }
        for name, tbl in pairs(data.itemMods) do
            if tbl == d.affixes then entry.affixTable = name end
        end
        if not entry.affixTable then
            local affixes = {}
            for id, mod in pairs(d.affixes) do
                local lines = {}
                for i, l in ipairs(mod) do lines[i] = l end
                affixes[id] = { affix = mod.affix or "", type = mod.type, lines = lines,
                    statOrder = mod.statOrder, weightKey = mod.weightKey, weightVal = mod.weightVal,
                    weightMultiplierKey = mod.weightMultiplierKey,
                    weightMultiplierVal = mod.weightMultiplierVal, modTags = mod.modTags,
                    level = mod.level, group = mod.group, tags = mod.tags }
            end
            entry.affixes = affixes
        end
        -- Some valid bases are copies of a base with extra tags; only the tags matter here.
        if d.validBases then
            local bases = {}
            for i, b in ipairs(d.validBases) do
                local tags = {}
                for tag, on in pairs(b.base.tags or {}) do if on then tags[#tags + 1] = tag end end
                table.sort(tags)
                bases[i] = tags
            end
            entry.validBaseTags = bases
        end
        t[title] = entry
    end
    return t
end)()"#;

/// Item type file names, in the order PoB's Data.lua loads them (its `itemTypes` list).
const ITEM_TYPES: &[&str] = &[
    "axe", "bow", "claw", "dagger", "fishing", "mace", "staff", "sword", "wand", "helmet", "body",
    "gloves", "boots", "shield", "quiver", "amulet", "ring", "belt", "jewel", "flask", "tincture",
    "graft",
];

/// Defines helpers in the VM that the exports use. Call once after boot.
pub fn install_helpers(vm: &UpstreamVm) -> Result<()> {
    vm.exec("export helpers", normalize::STRIP_FUNCTIONS_LUA)?;
    vm.exec("export helpers", MOD_CONSTRUCTORS_LUA)?;
    Ok(())
}

/// The mod constructors PoB's Data.lua passes to skill and stat map files.
///
/// These are `makeSkillMod`, `makeFlagMod` and `makeSkillDataMod`. They are local functions in
/// Data.lua, so we can't reach them and define copies here instead.
const MOD_CONSTRUCTORS_LUA: &str = r#"
function __pobexport_mod(modName, modType, modVal, flags, keywordFlags, ...)
    return { name = modName, type = modType, value = modVal, flags = flags or 0, keywordFlags = keywordFlags or 0, ... }
end
function __pobexport_flag(modName, ...)
    return __pobexport_mod(modName, "FLAG", true, 0, 0, ...)
end
function __pobexport_skill(dataKey, dataValue, ...)
    return __pobexport_mod("SkillData", "LIST", { key = dataKey, value = dataValue }, 0, 0, ...)
end
"#;

/// Writes `value` (keys sorted, compact-but-diffable layout) to `data/poe1/<rel>`, or in check
/// mode verifies the file already has exactly that content.
pub fn write_or_check(rel: &str, value: &Json, check: bool) -> Result<PathBuf> {
    let root = pob_upstream::workspace_root();
    // Paths under `crates/` are test fixtures, relative to the workspace root.
    let path =
        if rel.starts_with("crates/") { root.join(rel) } else { root.join(DATA_DIR).join(rel) };
    // A `.jsonl.xz` file holds an array as one compact JSON value per line, xz-compressed.
    if rel.ends_with(".jsonl.xz") {
        let items = value.as_array().context("a .jsonl file needs an array")?;
        let mut text = String::new();
        for item in items {
            text.push_str(&serde_json::to_string(item)?);
            text.push('\n');
        }
        if check {
            if unxz(&path).as_deref() != Some(text.as_str()) {
                bail!("{} is out of date; run `cargo run -p pob-export -- export`", path.display());
            }
        } else {
            std::fs::create_dir_all(path.parent().expect("has parent"))?;
            std::fs::write(&path, xz(text.as_bytes())?)
                .with_context(|| format!("writing {}", path.display()))?;
        }
        return Ok(path);
    }
    // A `.zip` file is copied from PoB as it is: the value is the file to copy.
    if rel.ends_with(".zip") {
        let source = value.as_str().context("a copied file needs its source path")?;
        let bytes = std::fs::read(source).with_context(|| format!("reading {source}"))?;
        if check {
            if std::fs::read(&path).ok().as_deref() != Some(bytes.as_slice()) {
                bail!("{} is out of date; run `cargo run -p pob-export -- export`", path.display());
            }
        } else {
            std::fs::create_dir_all(path.parent().expect("has parent"))?;
            std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
        }
        return Ok(path);
    }
    let text = normalize::to_diffable_string(value);
    // Large fixtures are stored gzipped (`.json.gz`); `--check` compares the decompressed text.
    let gzipped = rel.ends_with(".gz");
    if check {
        let current = if gzipped { gunzip(&path) } else { std::fs::read_to_string(&path).ok() };
        // Another system's math library can give another last digit. The tests that read a fixture
        // allow that too.
        let close = || {
            let current = current.as_deref().and_then(|c| serde_json::from_str(c).ok());
            rel.starts_with("crates/") && current.is_some_and(|c: Json| same_value(&c, value))
        };
        if current.as_deref() != Some(text.as_str()) && !close() {
            // Keep what was generated, so the difference can be inspected.
            let fresh = root.join("target/pob-export-check").join(rel.trim_end_matches(".gz"));
            std::fs::create_dir_all(fresh.parent().expect("has parent"))?;
            std::fs::write(&fresh, &text)?;
            bail!(
                "{} is out of date; run `cargo run -p pob-export -- export` (generated text: {})",
                path.display(),
                fresh.display()
            );
        }
    } else {
        std::fs::create_dir_all(path.parent().expect("has parent"))?;
        let bytes = if gzipped { gzip(text.as_bytes())? } else { text.into_bytes() };
        std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(path)
}

/// Whether two values are the same, with numbers compared at 14 significant digits.
fn same_value(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Number(a), Json::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() <= 1e-14 * a.abs().max(b.abs()).max(1.0),
            _ => a == b,
        },
        (Json::Array(a), Json::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b))
        }
        (Json::Object(a), Json::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| same_value(a, b)))
        }
        _ => a == b,
    }
}

/// Gzip with a fixed header (no file name, timestamp 0) and level, so the bytes only change
/// when the content does.
fn gzip(data: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut enc = flate2::GzBuilder::new().mtime(0).write(Vec::new(), flate2::Compression::best());
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

/// The text of a gzipped file, or `None` if it's missing or unreadable.
/// xz at the highest setting (deterministic: same input, same bytes).
fn xz(data: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut enc = xz2::write::XzEncoder::new(Vec::new(), 9 | 0x8000_0000);
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

fn unxz(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    xz2::read::XzDecoder::new(file).read_to_string(&mut text).ok()?;
    Some(text)
}

fn gunzip(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    flate2::read::GzDecoder::new(file).read_to_string(&mut text).ok()?;
    Some(text)
}

/// `Data/Gems.lua`: gem items keyed by gem id (metadata path).
fn export_gems(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("load Data/Gems", r#"return LoadModule("Data/Gems")"#)?;
    let gems = json::table_to_json(&raw)?;
    let exported = gems.as_object().context("Gems.lua did not return a table of gems")?;

    // PoB's runtime `data.gems` is the raw gems plus Vaal "AltX"/"AltY" variants generated in
    // Data.lua's setupGem loop. Every raw gem must be there, and nothing else may be added.
    let runtime: Table = vm.eval("data.gems", "return data.gems")?;
    let mut generated = 0;
    for pair in runtime.pairs::<String, Table>() {
        let (id, _) = pair?;
        if exported.contains_key(&id) {
            continue;
        }
        if id.ends_with("AltX") || id.ends_with("AltY") {
            generated += 1;
        } else {
            bail!(
                "upstream data.gems has `{id}`, which is neither in Gems.lua nor a generated Alt gem"
            );
        }
    }
    let runtime_len = runtime.pairs::<String, Table>().count();
    if runtime_len != exported.len() + generated {
        bail!(
            "gem count mismatch: Gems.lua has {}, upstream data.gems has {runtime_len} ({generated} generated)",
            exported.len()
        );
    }
    eprintln!(
        "  gems: {} (upstream adds {generated} generated Vaal variants at load)",
        exported.len()
    );
    Ok(vec![("gems.json".into(), gems)])
}

/// PoB's skill data files, in the order Data.lua loads them (its `skillTypes` list).
const SKILL_FILES: &[&str] = &[
    "act_str", "act_dex", "act_int", "other", "glove", "minion", "spectre", "sup_str", "sup_dex",
    "sup_int",
];

/// `Data/Skills/*.lua`: granted effects (active skills and supports) keyed by skill id.
/// One output file per Lua file: `skills/<file>.json`.
fn export_skills(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let skill_type_names = global_id_names(vm, "SkillType")?;
    let mut files = Vec::new();
    // Unique ids: a few skills are defined in two files (`minion` and `spectre`), and PoB keeps
    // the later one (see docs/upstream-quirks.md, Q40).
    let mut ids = std::collections::BTreeSet::new();
    for file in SKILL_FILES {
        // `{{` and `}}` are escaped braces in `format!`; the Lua code gets `{}`.
        let code = format!(
            r#"local skills = {{}}
            LoadModule("Data/Skills/{file}")(skills, __pobexport_mod, __pobexport_flag, __pobexport_skill)
            return __pobexport_strip(skills)"#
        );
        let raw: Table = vm.eval(&format!("load Data/Skills/{file}"), &code)?;
        let mut skills = json::table_to_json(&raw)?;
        let obj =
            skills.as_object_mut().with_context(|| format!("{file}: not a table of skills"))?;
        for (id, skill) in obj.iter_mut() {
            normalize_skill(skill, &skill_type_names)
                .with_context(|| format!("{file}: skill `{id}`"))?;
        }
        ids.extend(obj.keys().cloned());
        files.push((format!("skills/{file}.json"), skills));
    }
    let total = ids.len();

    // PoB's runtime `data.skills` holds exactly the skills from these files.
    let runtime: usize = vm.eval(
        "count data.skills",
        "local n = 0 for _ in pairs(data.skills) do n = n + 1 end return n",
    )?;
    if runtime != total {
        bail!("skill count mismatch: files have {total}, upstream data.skills has {runtime}");
    }
    eprintln!("  skills: {total} in {} files (matches upstream data.skills)", files.len());
    Ok(files)
}

/// Shapes one skill: skill type ids become names, and positional parts become explicit
/// `values`/`mods`/`tags` arrays.
fn normalize_skill(skill: &mut Json, skill_types: &BTreeMap<u64, String>) -> Result<()> {
    normalize::normalize_mods(skill)?;
    let obj = skill.as_object_mut().context("skill is not a table")?;
    for key in ["skillTypes", "minionSkillTypes"] {
        if let Some(v) = obj.get(key) {
            let names =
                normalize::id_set_to_names(v, skill_types).with_context(|| key.to_string())?;
            obj.insert(key.into(), names);
        }
    }
    for key in ["requireSkillTypes", "addSkillTypes", "excludeSkillTypes"] {
        if let Some(v) = obj.get(key) {
            let names =
                normalize::id_list_to_names(v, skill_types).with_context(|| key.to_string())?;
            obj.insert(key.into(), names);
        }
    }
    if let Some(levels) = obj.remove("levels") {
        obj.insert("levels".into(), normalize_levels(levels)?);
    }
    if let Some(Json::Object(stat_map)) = obj.get_mut("statMap") {
        for (stat, entry) in stat_map.iter_mut() {
            normalize_stat_map_entry(entry).with_context(|| format!("statMap.{stat}"))?;
        }
    }
    for key in ["baseMods", "levelMods"] {
        if let Some(Json::Array(list)) = obj.get_mut(key) {
            normalize_mod_list(list).with_context(|| key.to_string())?;
        }
    }
    Ok(())
}

/// A stat map entry `{ mod..., value=, mult=, div=, base=, skillFlag= }` becomes
/// `{ "mods": [...], ... }`, with groups normalized (see [`normalize_mod_list`]).
fn normalize_stat_map_entry(entry: &mut Json) -> Result<()> {
    let taken = std::mem::take(entry);
    *entry = normalize::positional_to_field(taken, "mods")?;
    if let Some(Json::Array(list)) = entry.get_mut("mods") {
        normalize_mod_list(list)?;
    }
    Ok(())
}

/// Normalizes the groups in a mod list.
///
/// Each element is a mod (has `name`) or a group of mods sharing one stat value, written in PoB
/// as `{ mod1, mod2, div = 60 }`. Groups become `{ "mods": [...], div... }`.
fn normalize_mod_list(list: &mut [Json]) -> Result<()> {
    for item in list.iter_mut() {
        let is_mod = item.as_object().is_some_and(|o| o.contains_key("name"));
        if !is_mod {
            let taken = std::mem::take(item);
            *item = normalize::positional_to_field(taken, "mods")?;
        }
    }
    Ok(())
}

/// Converts `levels` (keyed by gem level) to a list sorted by level.
///
/// Each item is `{ "level": N, "values": [...], named fields... }`.
fn normalize_levels(levels: Json) -> Result<Json> {
    let entries: Vec<(u64, Json)> = match levels {
        Json::Array(items) => {
            items.into_iter().enumerate().map(|(i, v)| (i as u64 + 1, v)).collect()
        }
        Json::Object(obj) => obj
            .into_iter()
            .map(|(k, v)| Ok((k.parse().with_context(|| format!("level key `{k}`"))?, v)))
            .collect::<Result<_>>()?,
        other => bail!("levels is not a table: {other}"),
    };
    let mut out = Vec::with_capacity(entries.len());
    for (level, entry) in entries {
        let mut entry = normalize::positional_to_field(entry, "values")?;
        let obj = entry.as_object_mut().with_context(|| format!("level {level} is not a table"))?;
        obj.insert("level".into(), Json::from(level));
        out.push(entry);
    }
    out.sort_by_key(|e| e["level"].as_u64());
    Ok(Json::Array(out))
}

/// `Data/SkillStatMap.lua`: default stat → mod mapping for skill stats.
fn export_skill_stat_map(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval(
        "load Data/SkillStatMap",
        r#"return __pobexport_strip(LoadModule("Data/SkillStatMap")(__pobexport_mod, __pobexport_flag, __pobexport_skill))"#,
    )?;
    let mut map = json::table_to_json(&raw)?;
    normalize::normalize_mods(&mut map)?;
    let obj = map.as_object_mut().context("SkillStatMap is not a table")?;
    for (stat, entry) in obj.iter_mut() {
        normalize_stat_map_entry(entry).with_context(|| stat.clone())?;
    }
    let runtime: usize = vm.eval(
        "count data.skillStatMap",
        "local n = 0 for _ in pairs(data.skillStatMap) do n = n + 1 end return n",
    )?;
    if runtime != obj.len() {
        bail!("stat map size mismatch: file has {}, upstream has {runtime}", obj.len());
    }
    eprintln!("  skill stat map: {} stats (matches upstream)", obj.len());
    Ok(vec![("skill_stat_map.json".into(), map)])
}

/// `Data/Bases/*.lua` (+ `wickerman`): item bases keyed by base name.
fn export_bases(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let files: Vec<String> =
        ITEM_TYPES.iter().map(|t| (*t).to_string()).chain(["wickerman".to_string()]).collect();
    let list = files.iter().map(|f| format!("{f:?}")).collect::<Vec<_>>().join(", ");
    let code = format!(
        r#"local bases = {{}}
        for _, f in ipairs({{ {list} }}) do LoadModule("Data/Bases/" .. f)(bases) end
        return __pobexport_strip(bases)"#
    );
    let raw: Table = vm.eval("load Data/Bases", &code)?;
    let mut bases = json::table_to_json(&raw)?;
    normalize::normalize_mods(&mut bases)?;
    let n = bases.as_object().context("bases is not a table")?.len();
    let runtime: usize = vm.eval(
        "count data.itemBases",
        "local n = 0 for _ in pairs(data.itemBases) do n = n + 1 end return n",
    )?;
    if runtime != n {
        bail!("base count mismatch: files have {n}, upstream data.itemBases has {runtime}");
    }
    eprintln!("  bases: {n} (matches upstream data.itemBases)");
    Ok(vec![("bases.json".into(), bases)])
}

/// Unique items as item text, grouped like PoB's runtime `data.uniques`.
///
/// There is one list per item type file, plus `race`, `generated` (built at load by
/// `Uniques/Special/Generated.lua`) and `new`.
fn export_uniques(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let runtime: Table = vm.eval("data.uniques", "return data.uniques")?;
    let uniques = json::table_to_json(&runtime)?;
    let groups = uniques.as_object().context("data.uniques is not a table")?;

    // Per-type lists must match PoB's raw files exactly (Data.lua doesn't change them).
    for t in ITEM_TYPES {
        let raw: Table = vm.eval(
            &format!("load Data/Uniques/{t}"),
            &format!(r#"return LoadModule("Data/Uniques/{t}")"#),
        )?;
        if json::table_to_json(&raw)? != groups[*t] {
            bail!("data.uniques.{t} differs from Data/Uniques/{t}.lua");
        }
    }
    let mut total = 0;
    for (group, list) in groups {
        let items = list.as_array().with_context(|| format!("uniques.{group} is not a list"))?;
        if !items.iter().all(Json::is_string) {
            bail!("uniques.{group} contains non-text entries");
        }
        total += items.len();
    }
    eprintln!("  uniques: {total} item texts in {} groups", groups.len());
    Ok(vec![("uniques.json".into(), uniques)])
}

/// Exports every [`SIMPLE_TABLES`] entry.
fn export_tables(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let mut files = Vec::new();
    for t in SIMPLE_TABLES {
        // A closure that builds Lua code counting a table's top-level entries.
        let count_expr =
            |expr: &str| format!("local n = 0 for _ in pairs({expr}) do n = n + 1 end return n");
        let raw: Table = vm.eval(t.out, &format!("return __pobexport_strip({})", t.load))?;
        let mut value = json::table_to_json(&raw)?;

        let functions = count_function_markers(&value);
        if functions > 0 && !t.allow_functions {
            bail!(
                "{}: {functions} Lua function(s) in a pure data file; needs a porting plan",
                t.out
            );
        }
        if t.shape == Shape::Affixes {
            normalize_affixes(&mut value).with_context(|| t.out)?;
        }

        let fresh: usize = vm.eval(t.out, &count_expr(t.load))?;
        let runtime: usize = vm.eval(t.out, &count_expr(t.runtime))?;
        if fresh != runtime {
            bail!(
                "{}: {fresh} entries in the file but {runtime} in upstream's {}",
                t.out,
                t.runtime
            );
        }
        let note =
            if functions > 0 { format!(", {functions} function markers") } else { String::new() };
        eprintln!("  {}: {fresh} entries (matches upstream){note}", t.out);
        files.push((t.out.to_string(), value));
    }
    Ok(files)
}

/// Affix entries `{ type=, affix=, "line 1", "line 2", statOrder=, ... }` get their positional
/// mod lines moved into `lines`. Works for tables keyed by mod id and for plain lists.
fn normalize_affixes(table: &mut Json) -> Result<()> {
    let entries: Vec<&mut Json> = match table {
        Json::Object(obj) => obj.values_mut().collect(),
        Json::Array(items) => items.iter_mut().collect(),
        other => bail!("affix table is not a table: {other}"),
    };
    for entry in entries {
        let taken = std::mem::take(entry);
        *entry = normalize::positional_to_field(taken, "lines")?;
    }
    Ok(())
}

/// Counts the function marker strings (see `normalize::STRIP_FUNCTIONS_LUA`) anywhere in `v`.
pub fn count_function_markers(v: &Json) -> usize {
    match v {
        Json::String(s) => usize::from(s.starts_with("<function ")),
        Json::Array(items) => items.iter().map(count_function_markers).sum(),
        Json::Object(obj) => obj.values().map(count_function_markers).sum(),
        _ => 0,
    }
}

/// `Data/Minions.lua` and `Data/Spectres.lua`: monster data keyed by monster id.
/// PoB merges spectres into `data.minions` at load (adding `limit`); we keep two files.
fn export_minions(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let mut files = Vec::new();
    let mut total = 0;
    for (file, out) in [("Minions", "minions.json"), ("Spectres", "spectres.json")] {
        let raw: Table = vm.eval(
            &format!("load Data/{file}"),
            &format!(
                r#"return __pobexport_strip(LoadModule("Data/{file}")(__pobexport_mod, __pobexport_flag))"#
            ),
        )?;
        let mut v = json::table_to_json(&raw)?;
        normalize::normalize_mods(&mut v)?;
        let functions = count_function_markers(&v);
        if functions > 0 {
            bail!("{out}: {functions} Lua function(s) in monster data; needs a porting plan");
        }
        total += v.as_object().with_context(|| format!("{file} is not a table"))?.len();
        files.push((out.to_string(), v));
    }
    let runtime: usize = vm.eval(
        "count data.minions",
        "local n = 0 for _ in pairs(data.minions) do n = n + 1 end return n",
    )?;
    if runtime != total {
        bail!("monster count mismatch: files have {total}, upstream data.minions has {runtime}");
    }
    eprintln!("  minions + spectres: {total} (matches upstream data.minions)");
    Ok(files)
}

/// `Data/StatDescriptions/*.lua`: stat description scopes, one output file per scope.
///
/// A *stat description* turns internal stat values into the text shown on items and skills.
/// PoB's table mixes three things: `scope[i]` = descriptor, `scope[statId]` = i, and
/// `scope.parent`. Each descriptor is `{ [1] = { variant, ... }, stats = { ... } }` and each
/// variant is `{ limit = ..., text = ..., [1..] = { k = formatter, v = stat index } }`. We export
/// `{ parent, descriptions: [{ stats, variants: [{ limit, text, special: [...] }] }], index }`.
fn export_stat_descriptions(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let dir = std::path::Path::new("Data/StatDescriptions");
    // The relative path works because the VM boot set the working directory to PoB's `src/`.
    // `filter_map` with `?` inside the closure skips any entry that fails a step.
    let mut scopes: Vec<String> = std::fs::read_dir(dir)
        .with_context(|| format!("listing {}", dir.display()))?
        .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".lua").map(str::to_string))
        .collect();
    scopes.sort();
    let mut files = Vec::new();
    let mut total = 0;
    for scope in &scopes {
        // Split integer keys (descriptors) from string keys (stat index) in Lua, where key types
        // are still distinct: one stat id is literally the string "0".
        let raw: Table = vm.eval(
            &format!("load Data/StatDescriptions/{scope}"),
            &format!(
                r#"local s = LoadModule("Data/StatDescriptions/{scope}")
                local d, idx = {{}}, {{}}
                for k, v in pairs(s) do
                    if type(k) == "number" then d[k] = v elseif k ~= "parent" then idx[k] = v end
                end
                return {{ parent = s.parent, descriptions = d, index = idx }}"#
            ),
        )?;
        let v = json::table_to_json(&raw)?;
        let shaped = shape_stat_scope(v).with_context(|| format!("scope {scope}"))?;
        total += shaped["descriptions"].as_array().map_or(0, Vec::len);
        files.push((format!("stat_descriptions/{scope}.json"), shaped));
    }
    eprintln!("  stat descriptions: {total} descriptors in {} scopes", files.len());
    Ok(files)
}

/// Turns one exported scope `{ parent, descriptions, index }` into the output shape: the
/// descriptors as a list in index order, and a checked stat-id -> descriptor index map.
fn shape_stat_scope(v: Json) -> Result<Json> {
    let mut obj = match v {
        Json::Object(obj) => obj,
        other => bail!("not a table: {other}"),
    };
    let parent = obj.remove("parent").unwrap_or(Json::Null);
    let index = match obj.remove("index") {
        Some(Json::Object(m)) => m,
        Some(Json::Array(a)) if a.is_empty() => serde_json::Map::new(),
        other => bail!("stat index is not a map: {other:?}"),
    };
    let descriptors: BTreeMap<usize, Json> = match obj.remove("descriptions") {
        Some(Json::Array(items)) => {
            items.into_iter().enumerate().map(|(i, d)| (i + 1, d)).collect()
        }
        Some(Json::Object(m)) => m
            .into_iter()
            .map(|(k, d)| Ok((k.parse().with_context(|| format!("descriptor key `{k}`"))?, d)))
            .collect::<Result<_>>()?,
        other => bail!("descriptors are not a table: {other:?}"),
    };
    let max = descriptors.keys().next_back().copied().unwrap_or(0);
    let mut list = vec![Json::Null; max];
    for (i, d) in descriptors {
        list[i - 1] = shape_descriptor(d).with_context(|| format!("descriptor {i}"))?;
    }
    // Every index entry must point at an existing descriptor.
    for (stat, i) in &index {
        let i = i.as_u64().with_context(|| format!("index for `{stat}` is not a number"))? as usize;
        if i == 0 || i > list.len() || list[i - 1].is_null() {
            bail!("index for `{stat}` points at missing descriptor {i}");
        }
    }
    let mut out = serde_json::Map::new();
    if !parent.is_null() {
        out.insert("parent".into(), parent);
    }
    out.insert("descriptions".into(), Json::Array(list));
    out.insert("index".into(), Json::Object(index));
    Ok(Json::Object(out))
}

/// Shapes one descriptor: its positional variant list becomes `variants`, and each variant's
/// positional formatter list becomes `special`.
fn shape_descriptor(d: Json) -> Result<Json> {
    let mut d = normalize::positional_to_field(d, "langs")?;
    let obj = d.as_object_mut().context("descriptor is not a table")?;
    let langs = obj.remove("langs").unwrap_or(Json::Array(vec![]));
    let langs = langs.as_array().context("descriptor languages")?;
    if langs.len() > 1 {
        bail!("descriptor has {} language lists; only one is expected", langs.len());
    }
    let variants = match langs.first() {
        Some(Json::Array(vs)) => vs.clone(),
        Some(Json::Object(o)) if o.is_empty() => vec![],
        Some(other) => bail!("variant list is not a list: {other}"),
        None => vec![],
    };
    let variants = variants
        .into_iter()
        .map(|v| normalize::positional_to_field(v, "special"))
        .collect::<Result<Vec<_>>>()?;
    obj.insert("variants".into(), Json::Array(variants));
    Ok(d)
}

/// The sheets with the pictures of the passives timeless jewels put on the tree, in the layout of a
/// tree version's `sprites.json`. PoB's frames (for the abyss jewels) become the "frame" sheet;
/// the pictures of connections are left out, since we draw those as plain lines.
const LEGION_SPRITES_LUA: &str = r#"
local out = { sprites = {} }
for kind, sheets in pairs(require("TreeData.legion.tree-legion")) do
    local sheet = sheets[#sheets]
    if kind == "treeAssets" then
        kind, sheet = "frame", nil
        for _, s in ipairs(sheets) do
            if s.filename == "legion-art.png" then sheet = s end
        end
    end
    out.sprites[kind] = { filename = sheet.filename, coords = sheet.coords }
end
return out
"#;

/// `TreeData/<version>/tree.lua` and `sprites.lua` → `tree/<version>/{tree,sprites}.json`.
fn export_trees(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let mut files = Vec::new();
    for ver in TREE_VERSIONS {
        let tree = load_tree_json(vm, ver)?;
        files.push((format!("tree/{ver}/tree.json"), tree));

        let sprites: Table = vm.eval(
            &format!("load TreeData/{ver}/sprites.lua"),
            &format!(
                r#"local f = assert(io.open("TreeData/{ver}/sprites.lua", "rb"))
                local s = assert(loadstring(f:read("*a"), "@TreeData/{ver}/sprites.lua"))()
                f:close()
                return s"#
            ),
        )?;
        files.push((format!("tree/{ver}/sprites.json"), json::table_to_json(&sprites)?));
    }
    let legion: Table = vm.eval("load the timeless jewels' sprites", LEGION_SPRITES_LUA)?;
    files.push((format!("tree/{LEGION_ART}/sprites.json"), json::table_to_json(&legion)?));
    Ok(files)
}

/// Every other tree version PoB supports (`treeVersionList`), in one xz-compressed file with one
/// `{ "version", "tree" }` JSON object per line. About 1 MB for 40 versions, because versions
/// differ little and xz finds the repeats across them.
fn export_old_trees(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let all: Vec<String> = vm.eval("treeVersionList", "return treeVersionList")?;
    let mut entries = Vec::new();
    for ver in all.iter().filter(|v| !TREE_VERSIONS.contains(&v.as_str())) {
        let mut tree = load_tree_json(vm, ver)?;
        convert_legacy_tree(&mut tree);
        // Keep what the tree loader reads; art lists (`assets`, `extraImages`, `skillSprites`,
        // ...) aren't used for old versions.
        if let Some(o) = tree.as_object_mut() {
            o.retain(|k, _| OLD_TREE_KEYS.contains(&k.as_str()));
        }
        entries.push(serde_json::json!({ "version": ver, "tree": tree }));
    }
    Ok(vec![("tree/old_trees.jsonl.xz".into(), Json::Array(entries))])
}

/// Rewrites a tree from before game version 3.10 in the current layout, the way PoB's
/// `PassiveTree` reads both: classes keyed by number with base attributes in `characterData`,
/// groups with `n`/`oo`, and nodes with short field names (`dn`, `sd`, `g`, `o`, `oidx`,
/// `spc`, `ks`, `not`, `m`, `sa`, `da`, `ia`). PoB also adds a "Grants N Passive Skill
/// Point(s)" line to nodes that grant points in these versions.
fn convert_legacy_tree(tree: &mut Json) {
    let Some(obj) = tree.as_object_mut() else { return };
    if !obj.get("classes").is_some_and(Json::is_object) {
        return;
    }
    let num_key = |k: &String| k.parse::<i64>().unwrap_or(i64::MAX);
    // Classes: a list in index order, with base attributes and ascendancies.
    let classes = obj.remove("classes").unwrap_or_default();
    let character = obj.remove("characterData").unwrap_or_default();
    let mut keys: Vec<String> =
        classes.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    keys.sort_by_key(num_key);
    let list: Vec<Json> = keys
        .iter()
        .map(|k| {
            let c = &classes[k];
            let stats = &character[k];
            let ascendancies: Vec<Json> = c["classes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| {
                    let name = a["name"].as_str().unwrap_or_default();
                    serde_json::json!({
                        "id": name,
                        "name": a["displayName"].as_str().unwrap_or(name),
                        "flavourText": a["flavourText"],
                        "flavourTextColour": a["flavourTextColour"],
                    })
                })
                .collect();
            serde_json::json!({
                "name": c["name"],
                "base_str": stats["base_str"],
                "base_dex": stats["base_dex"],
                "base_int": stats["base_int"],
                "ascendancies": ascendancies,
            })
        })
        .collect();
    obj.insert("classes".into(), Json::Array(list));
    // Groups: `n` and `oo` become `nodes` and `orbits`.
    if let Some(groups) = obj.get_mut("groups").and_then(Json::as_object_mut) {
        for g in groups.values_mut() {
            let Some(go) = g.as_object_mut() else { continue };
            let nodes: Vec<Json> = go
                .remove("n")
                .and_then(|n| n.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .map(|id| Json::String(id.to_string().trim_matches('"').to_string()))
                .collect();
            let mut orbits: Vec<i64> = go
                .remove("oo")
                .and_then(|o| {
                    o.as_object().map(|m| m.keys().filter_map(|k| k.parse().ok()).collect())
                })
                .unwrap_or_default();
            orbits.sort_unstable();
            go.insert("nodes".into(), Json::Array(nodes));
            go.insert("orbits".into(), serde_json::json!(orbits));
        }
    }
    // Nodes: the current field names.
    if let Some(nodes) = obj.get_mut("nodes").and_then(Json::as_object_mut) {
        for n in nodes.values_mut() {
            let Some(old) = n.as_object() else { continue };
            let ids = |v: Option<&Json>| -> Vec<Json> {
                let items: Vec<&Json> = match v {
                    Some(Json::Array(a)) => a.iter().collect(),
                    Some(Json::Object(o)) => o.values().collect(),
                    _ => Vec::new(),
                };
                items
                    .iter()
                    .map(|x| Json::String(x.to_string().trim_matches('"').to_string()))
                    .collect()
            };
            let points = old.get("passivePointsGranted").and_then(Json::as_u64).unwrap_or(0);
            let mut stats: Vec<Json> =
                old.get("sd").and_then(Json::as_array).cloned().unwrap_or_default();
            if points > 0 {
                let s = if points > 1 { "s" } else { "" };
                stats.push(Json::String(format!("Grants {points} Passive Skill Point{s}")));
            }
            let class_start = match old.get("spc") {
                Some(Json::Array(a)) => a.first().cloned(),
                Some(Json::Object(o)) => o.get("0").cloned().or_else(|| o.values().next().cloned()),
                _ => None,
            };
            let truthy =
                |k: &str| old.get(k).and_then(Json::as_bool).filter(|b| *b).map(Json::Bool);
            let mut new = serde_json::Map::new();
            let mut put = |k: &str, v: Option<Json>| {
                if let Some(v) = v.filter(|v| !v.is_null()) {
                    new.insert(k.into(), v);
                }
            };
            put("skill", old.get("id").cloned());
            put("name", old.get("dn").cloned());
            put("icon", old.get("icon").cloned());
            put("group", old.get("g").cloned());
            put("orbit", old.get("o").cloned());
            put("orbitIndex", old.get("oidx").cloned());
            put("stats", Some(Json::Array(stats)));
            put("reminderText", old.get("reminderText").cloned());
            put("flavourText", old.get("flavourText").cloned());
            put("out", Some(Json::Array(ids(old.get("out")))));
            put("in", Some(Json::Array(ids(old.get("in")))));
            put("isNotable", truthy("not"));
            put("isKeystone", truthy("ks"));
            put("isMastery", truthy("m"));
            put("isJewelSocket", truthy("isJewelSocket"));
            put("isAscendancyStart", truthy("isAscendancyStart"));
            put("isMultipleChoice", truthy("isMultipleChoice"));
            put("isMultipleChoiceOption", truthy("isMultipleChoiceOption"));
            put("ascendancyName", old.get("ascendancyName").cloned());
            put("classStartIndex", class_start);
            put("grantedStrength", old.get("sa").cloned().filter(|v| v.as_u64() != Some(0)));
            put("grantedDexterity", old.get("da").cloned().filter(|v| v.as_u64() != Some(0)));
            put("grantedIntelligence", old.get("ia").cloned().filter(|v| v.as_u64() != Some(0)));
            put("grantedPassivePoints", (points > 0).then(|| serde_json::json!(points)));
            *n = Json::Object(new);
        }
    }
    obj.entry("jewelSlots").or_insert_with(|| Json::Array(Vec::new()));
}

/// Top-level tree keys kept for old versions (what `pob_data::raw::RawTree` reads).
const OLD_TREE_KEYS: &[&str] = &[
    "tree",
    "ruthless",
    "classes",
    "alternate_ascendancies",
    "constants",
    "groups",
    "nodes",
    "jewelSlots",
    "points",
    "min_x",
    "min_y",
    "max_x",
    "max_y",
];

/// One tree version's `tree.lua` as JSON, checked against PoB's own tree loader.
fn load_tree_json(vm: &UpstreamVm, ver: &str) -> Result<Json> {
    {
        // PoB reads tree.lua as plain data with io.open + loadstring (in PassiveTree.lua), so
        // we do the same. Node and group tables are keyed by integer id: stringify the keys so
        // they stay id-keyed maps in JSON even when the ids happen to be 1..n.
        let raw: Table = vm.eval(
            &format!("load TreeData/{ver}/tree.lua"),
            &format!(
                r#"local f = assert(io.open("TreeData/{ver}/tree.lua", "rb"))
                local tree = assert(loadstring(f:read("*a"), "@TreeData/{ver}/tree.lua"))()
                f:close()
                local function byId(t)
                    local r = {{}}
                    for k, v in pairs(t) do r[tostring(k)] = v end
                    return r
                end
                local out = {{}}
                for k, v in pairs(tree) do out[k] = v end
                out.nodes = byId(tree.nodes)
                out.groups = byId(tree.groups)
                return __pobexport_strip(out)"#
            ),
        )?;
        let tree = json::table_to_json(&raw)?;
        if count_function_markers(&tree) > 0 {
            bail!("tree {ver}: Lua functions in tree data");
        }
        let (nodes, groups) = expected_runtime_tree_counts(&tree)?;

        // Compare with PoB's own loader.
        let (rt_nodes, rt_groups): (usize, usize) = vm
            .eval(
                &format!("LoadTree {ver}"),
                &format!(
                    r#"local t = main:LoadTree("{ver}")
                local n, g = 0, 0
                for _ in pairs(t.nodes) do n = n + 1 end
                for _ in pairs(t.groups) do g = g + 1 end
                return {{ n, g }}"#
                ),
            )
            .map(|t: Table| (t.get::<usize>(1).unwrap_or(0), t.get::<usize>(2).unwrap_or(0)))?;
        if (nodes, groups) != (rt_nodes, rt_groups) {
            bail!(
                "tree {ver}: expected {nodes} nodes / {groups} groups after upstream's load filters, \
                 upstream loaded {rt_nodes} / {rt_groups}"
            );
        }
        let raw_nodes = tree["nodes"].as_object().map_or(0, |m| m.len());
        eprintln!(
            "  tree {ver}: {raw_nodes} nodes in file, {nodes} nodes / {groups} groups after upstream's \
             load filters (matches upstream PassiveTree)"
        );
        Ok(tree)
    }
}

/// Node and group counts PoB's passive tree ends up with after loading (PassiveTree.lua):
/// - when the tree has `alternate_ascendancies`, nodes of the legacy alternate ascendancies
///   Warden, Warlock and Primalist are removed, along with every group containing such a node;
/// - the `root` node is removed.
///
/// The raw export keeps everything; the Rust tree loader must apply the same filters.
fn expected_runtime_tree_counts(tree: &Json) -> Result<(usize, usize)> {
    const LEGACY_ALTERNATE_ASCENDANCIES: &[&str] = &["Warden", "Warlock", "Primalist"];
    let nodes = tree["nodes"].as_object().context("tree.nodes")?;
    let groups = tree["groups"].as_object().context("tree.groups")?;
    let filter_legacy = tree.get("alternate_ascendancies").is_some_and(|a| !a.is_null());
    let mut removed_groups = std::collections::BTreeSet::new();
    let mut kept_nodes = 0;
    for (id, node) in nodes {
        let legacy = filter_legacy
            && node["ascendancyName"]
                .as_str()
                .is_some_and(|a| LEGACY_ALTERNATE_ASCENDANCIES.contains(&a));
        if legacy {
            if let Some(g) = node.get("group") {
                removed_groups.insert(g.to_string());
            }
        } else if id != "root" {
            kept_nodes += 1;
        }
    }
    let kept_groups = groups.keys().filter(|g| !removed_groups.contains(*g)).count();
    Ok((kept_nodes, kept_groups))
}

/// Bump when the export format changes (it's recorded in the manifest).
pub const EXPORT_FORMAT_VERSION: u32 = 1;

/// Builds `data/poe1/manifest.json` from the files currently in `data/poe1`.
///
/// It records the pinned PoB version, the export format version, and a SHA-256 hash and size per
/// file. `GameData` loading checks the files against it.
pub fn build_manifest(tag: &str, commit: &str) -> Result<Json> {
    // A `use` inside a function only applies within that function.
    use sha2::{Digest, Sha256};
    let dir = pob_upstream::workspace_root().join(DATA_DIR);
    let mut files = serde_json::Map::new();
    let mut stack = vec![dir.clone()];
    let mut paths = Vec::new();
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).with_context(|| format!("listing {}", d.display()))? {
            let p = entry?.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e == "json")
                && p.file_name() != Some("manifest.json".as_ref())
            {
                paths.push(p);
            }
        }
    }
    paths.sort();
    for p in paths {
        let bytes = std::fs::read(&p)?;
        let rel =
            p.strip_prefix(&dir).expect("under data dir").to_string_lossy().replace('\\', "/");
        let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        files.insert(rel, serde_json::json!({ "sha256": hash, "bytes": bytes.len() }));
    }
    Ok(serde_json::json!({
        "game": "poe1",
        "upstream": { "tag": tag, "commit": commit },
        "exportFormat": EXPORT_FORMAT_VERSION,
        "files": files,
    }))
}

/// Reverse lookup (value → name) for a global id table such as `SkillType`.
fn global_id_names(vm: &UpstreamVm, table: &str) -> Result<BTreeMap<u64, String>> {
    let t: Table = vm.lua().globals().get(table).with_context(|| format!("global `{table}`"))?;
    let mut names = BTreeMap::new();
    for pair in t.pairs::<String, u64>() {
        let (name, id) = pair?;
        if names.insert(id, name.clone()).is_some() {
            bail!("{table}: duplicate id {id}");
        }
    }
    Ok(names)
}
