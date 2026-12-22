//! Data exports from the Lua Path of Building (PoB).
//!
//! Each [`Dataset`] in [`DATASETS`] loads PoB's raw Lua data file(s) in the booted VM, converts
//! the result to JSON, checks it against PoB's in-memory `data` tables, and returns files for
//! `data/poe1/` (or test fixtures under `crates/`). [`write_or_check`] writes them.
//!
//! We export the *raw* files (what PoB commits), not PoB's post-processed runtime state:
//! `Data.lua` changes loaded tables (links gems to skills, adds generated gems, installs
//! metatables). That post-processing is reimplemented in `pob-data`. The Lua code each export
//! runs sits in raw strings (`r#"..."#`), so it needs no escaping.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};
use serde_json::Value as Json;

use crate::normalize;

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

/// All datasets, in export order.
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
    Dataset { name: "modcache", export: export_modcache },
    Dataset { name: "tree_positions", export: export_tree_positions },
    Dataset { name: "tree_spec", export: export_tree_spec },
    Dataset { name: "modstore", export: export_modstore },
    Dataset { name: "jewelfuncs", export: export_jewelfuncs },
    Dataset { name: "tree_masteries", export: export_tree_masteries },
    Dataset { name: "tree_stats", export: export_tree_stats },
    Dataset { name: "tree_jewels", export: export_tree_jewels },
    Dataset { name: "apply_range", export: export_apply_range },
    Dataset { name: "items_parse", export: export_items_parse },
    Dataset { name: "items_game", export: export_items_game },
    Dataset { name: "items_mods", export: export_items_mods },
    Dataset { name: "item_db", export: export_item_db },
    Dataset { name: "item_craft", export: export_item_craft },
    Dataset { name: "item_edit", export: export_item_edit },
    Dataset { name: "item_added", export: export_item_added },
    Dataset { name: "item_enchant", export: export_item_enchant },
    Dataset { name: "tree_clusters", export: export_tree_clusters },
    Dataset { name: "skills_gems", export: export_skills_gems },
    Dataset { name: "build_load", export: export_build_load },
    Dataset { name: "build_save", export: export_build_save },
    Dataset { name: "config_apply", export: export_config_apply },
    Dataset { name: "calc_setup", export: export_calc_setup },
    Dataset { name: "skill_stats", export: export_skill_stats },
    Dataset { name: "active_skills", export: export_active_skills },
    Dataset { name: "offence_skills", export: export_offence_skills },
    Dataset { name: "offence_supports", export: export_offence_supports },
    Dataset { name: "offence_parts", export: export_offence_parts },
    Dataset { name: "calc_output", export: export_calc_output },
    Dataset { name: "calc_calculator", export: export_calc_calculator },
    Dataset { name: "node_power", export: export_node_power },
    Dataset { name: "gem_sort", export: export_gem_sort },
    Dataset { name: "item_sort", export: export_item_sort },
    Dataset { name: "item_compare", export: export_item_compare },
    Dataset { name: "node_compare", export: export_node_compare },
    Dataset { name: "change_compare", export: export_change_compare },
];

/// Where the ModParser conformance fixture goes (relative to the workspace root, not `data/`).
const MODCACHE_FIXTURE: &str = "crates/pob-modparser/tests/fixtures/modcache.json";

/// Where the mod store conformance fixture goes (relative to the workspace root).
const MODSTORE_FIXTURE: &str = "crates/pob-mods/tests/fixtures/modstore.json";

/// Passive tree versions to export, oldest first. Older versions are added when builds that
/// need them enter the parity corpus.
const TREE_VERSIONS: &[&str] = &["3_28", "3_29", "3_30"];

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
        if current.as_deref() != Some(text.as_str()) {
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
fn count_function_markers(v: &Json) -> usize {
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

/// `Data/ModCache.lua`: PoB's cache of parsed mod lines, `line -> { mods, leftover }`.
///
/// Exported as the ModParser conformance fixture: every line must parse to exactly these mods.
fn export_modcache(vm: &UpstreamVm) -> Result<ExportedFiles> {
    // Entries are `{ modList or nil, extra or nil }`; name the two slots so nil holes survive.
    let raw: Table = vm.eval(
        "load Data/ModCache",
        r#"local out = {}
        for line, entry in pairs(LoadModule("Data/ModCache")) do
            out[line] = { mods = entry[1], extra = entry[2] }
        end
        return __pobexport_strip(out)"#,
    )?;
    let mut cache = json::table_to_json(&raw)?;
    normalize::normalize_mods(&mut cache)?;
    let entries = cache.as_object_mut().context("ModCache is not a table")?;
    // `{ nil, nil }` entries (no mods, no leftover) become `[]` like any empty Lua table; write
    // them as `{}` so every entry has the same object shape.
    for entry in entries.values_mut() {
        if entry.as_array().is_some_and(Vec::is_empty) {
            *entry = Json::Object(Default::default());
        }
    }
    let n = entries.len();
    if count_function_markers(&cache) > 0 {
        bail!("ModCache contains Lua functions");
    }

    // Every file entry must be in PoB's runtime cache (which can hold more: lines parsed
    // during startup that weren't in the file).
    let missing: usize = vm.eval(
        "compare parseModCache",
        r#"local missing = 0
        for line in pairs(LoadModule("Data/ModCache")) do
            if modLib.parseModCache[line] == nil then missing = missing + 1 end
        end
        return missing"#,
    )?;
    if missing > 0 {
        bail!(
            "{missing} ModCache.lua lines are missing from upstream's runtime modLib.parseModCache"
        );
    }
    let parsed =
        cache.as_object().map_or(0, |m| m.values().filter(|e| e.get("mods").is_some()).count());
    eprintln!(
        "  modcache: {n} lines ({parsed} with mods), all present in upstream's runtime cache"
    );
    Ok(vec![(MODCACHE_FIXTURE.into(), cache)])
}

/// Where the radius jewel function fixture goes (relative to the workspace root).
const JEWELFUNCS_FIXTURE: &str = "crates/pob-modparser/tests/fixtures/jewelfuncs.json";

/// Radius jewel function behaviour, as a test fixture.
///
/// A radius jewel changes passive tree nodes near it, through a Lua function (`JewelFunc`).
/// PoB's ModCache leaves out `JewelFunc` lines (they hold closures), so this fixture records what
/// PoB's own functions do instead. PoB parses every unique item line and every exact
/// `jewelFuncList` key; each `JewelFunc` it yields runs on fixed synthetic nodes (the way
/// CalcSetup calls them), and the resulting mods are recorded.
fn export_jewelfuncs(vm: &UpstreamVm) -> Result<ExportedFiles> {
    crate::load_exposed_modparser(vm)?;
    let raw: Table = vm.eval("jewel function cases", JEWELFUNCS_LUA)?;
    let fixture = json::table_to_json(&raw)?;
    let cases = fixture["cases"].as_array().map_or(0, Vec::len);
    eprintln!("  jewelfuncs: {cases} jewel lines run on synthetic nodes");
    Ok(vec![(JEWELFUNCS_FIXTURE.into(), fixture)])
}

/// Lua code that builds the jewel function cases. `r##"..."##` is a raw string that may itself
/// contain `"#`.
const JEWELFUNCS_LUA: &str = r##"
local function newModList() local o = new("ModList"); return o:ModList() end
local M = modLib.createMod
local nodeSpecs = {
    { id = 1, type = "Normal", isTattoo = false, mods = {
        M("Str", "BASE", 10, "Tree:1"), M("Dex", "BASE", 20, "Tree:1"), M("Int", "BASE", 10, "Tree:1"),
        M("Life", "INC", 5, "Tree:1"), M("EnergyShield", "INC", 8, "Tree:1"), M("Evasion", "INC", 6, "Tree:1"),
        M("Armour", "INC", 4, "Tree:1"), M("PhysicalDamage", "INC", 10, "Tree:1"), M("ColdDamage", "INC", 4, "Tree:1"),
        M("LightningResist", "BASE", 12, "Tree:1"), M("ElementalResist", "BASE", 6, "Tree:1"), M("Mana", "INC", 5, "Tree:1"),
    } },
    { id = 2, type = "Notable", isTattoo = false, mods = {
        M("Int", "BASE", 30, "Tree:2"), M("Dex", "BASE", 20, "Tree:2"), M("FireResist", "BASE", 15, "Tree:2"),
        M("CritChance", "INC", 20, "Tree:2"), M("ColdResist", "BASE", 10, "Tree:2"),
        M("PhysicalDamage", "INC", 12, "Tree:2", ModFlag.Melee), M("Speed", "INC", 4, "Tree:2", ModFlag.Axe),
    } },
    { id = 3, type = "Keystone", isTattoo = false, mods = { M("Str", "BASE", 40, "Tree:3") } },
    { id = 4, type = "Normal", isTattoo = true, mods = { M("Str", "BASE", 30, "Tree:4"), M("Life", "INC", 6, "Tree:4") } },
}
local function mkNode(spec)
    local ml = newModList()
    for _, m in ipairs(spec.mods) do ml:AddMod(copyTable(m)) end
    return { id = spec.id, type = spec.type, modList = ml, isTattoo = spec.isTattoo }
end
local function modsOf(list)
    local out = {}
    for i, m in ipairs(list) do out[i] = m end
    return out
end
local function numbersOf(data)
    local out = {}
    for k, v in pairs(data) do if type(v) == "number" then out[k] = v end end
    return out
end
local function step(func, node, out, data)
    local ok, err = pcall(func, node, out, data)
    if ok then return { mods = modsOf(out) } end
    return { error = tostring(err) }
end

-- One line per lowercased text: parseMod lowercases, so a unique's line and its jewelFuncList
-- key reach the same function, and some functions keep state between calls (quirk Q17).
local lines, seen = {}, {}
local function add(l)
    if l and l ~= "" and not seen[l:lower()] then seen[l:lower()] = true; lines[#lines + 1] = l end
end
for _, list in pairs(data.uniques) do
    for _, text in ipairs(list) do
        for l in text:gmatch("[^\n]+") do add(l) end
    end
end
-- Pattern keys become sample lines (captures filled in); exact keys are lines already.
for k in pairs(__pobexport_modparser.jewelFuncList) do
    local l = k:gsub("%(%%d%+%)", "12"):gsub("%(%%w%+%)", "fire"):gsub("%(%[%%d%%%.%]%+%)", "0.4")
    l = l:gsub("%%(%p)", "%1"):gsub("(.)%?", "%1")
    add(l)
end
table.sort(lines)

local cases = {}
for _, line in ipairs(lines) do
    local list = modLib.parseMod(line)
    local jf = list and list[1] and list[1].name == "JewelFunc" and list[1].value
    if jf and type(jf.func) == "function" then
        local case = { line = line, type = jf.type, steps = {} }
        if jf.type == "Other" then
            for _, spec in ipairs(nodeSpecs) do
                local node = mkNode(spec)
                local out = newModList()
                out:AddList(node.modList)
                case.steps[#case.steps + 1] = step(jf.func, node, out, { modSource = "Item:1:Jewel" })
            end
        else
            local data = { modSource = "Item:1:Jewel" }
            for _, spec in ipairs(nodeSpecs) do
                local node = mkNode(spec)
                local out = newModList()
                out:AddList(node.modList)
                case.steps[#case.steps + 1] = step(jf.func, node, out, data)
            end
            case.steps[#case.steps + 1] = step(jf.func, nil, newModList(), data)
            case.data = numbersOf(data)
        end
        cases[#cases + 1] = case
    end
end
local specs = {}
for i, spec in ipairs(nodeSpecs) do
    specs[i] = { id = spec.id, type = spec.type, isTattoo = spec.isTattoo, mods = spec.mods }
end
return { nodes = specs, cases = cases }
"##;

/// Mod store conformance cases, as a test fixture.
///
/// Covers PoB's `MatchKeywordFlags` over many flag pairs, and sequences of `ModList`/`ModDB`
/// operations with the resulting contents, computed by PoB's own classes. `pob-mods` replays the
/// same operations and must get the same result.
fn export_modstore(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("modstore cases", MODSTORE_LUA)?;
    let fixture = json::table_to_json(&raw)?;
    let kw = fixture["keyword_flags"].as_array().map_or(0, Vec::len);
    let ops = fixture["store_ops"].as_array().map_or(0, Vec::len);
    let queries: usize = fixture["queries"]
        .as_array()
        .map_or(0, |q| q.iter().map(|l| l["results"].as_array().map_or(0, Vec::len)).sum());
    let eval = fixture["eval"].as_array().map_or(0, Vec::len);
    let scale = fixture["scale"].as_array().map_or(0, Vec::len);
    eprintln!(
        "  modstore: {kw} keyword flag cases, {ops} store operation cases, {queries} queries, \
         {eval} EvalMod cases, {scale} ScaleAddMod cases"
    );
    Ok(vec![(MODSTORE_FIXTURE.into(), fixture)])
}

/// Lua code that builds the mod store cases inside PoB's VM. Ops are data (see `pob-mods`
/// `tests/modstore.rs`), so the Rust side can replay them exactly.
const MODSTORE_LUA: &str = r##"
local band, bor = bit.band, bit.bor

-- Keyword flag pairs: none, each flag, adjacent pairs, and the same with MatchAll.
local singles = {}
for name, v in pairs(KeywordFlag) do
    if v ~= KeywordFlag.MatchAll and v ~= 0 then singles[#singles + 1] = v end
end
table.sort(singles)
local values = { 0, KeywordFlag.MatchAll }
for i, v in ipairs(singles) do
    values[#values + 1] = v
    values[#values + 1] = bor(v, KeywordFlag.MatchAll)
    if singles[i + 1] then
        local pair = bor(v, singles[i + 1])
        values[#values + 1] = pair
        values[#values + 1] = bor(pair, KeywordFlag.MatchAll)
    end
end
local kw = {}
for _, q in ipairs(values) do
    for _, m in ipairs(values) do
        kw[#kw + 1] = { q, m, MatchKeywordFlags(q, m) and 1 or 0 }
    end
end

-- Store operation cases.
local function M(name, type, value, source, extra)
    local m = { name = name, type = type, value = value, flags = 0, keywordFlags = 0, source = source }
    for k, v in pairs(extra or {}) do m[k] = v end
    return m
end
local cond = { type = "Condition", var = "LowLife" }
local cases = {
    { name = "db replace once, then again", kind = "ModDB", ops = {
        { op = "add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 20, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 30, "Tree:1") },
    } },
    { name = "list replace twice", kind = "ModList", ops = {
        { op = "add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 20, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 30, "Tree:1") },
    } },
    { name = "replace needs the same source and flags", kind = "ModDB", ops = {
        { op = "add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 20, "Tree:2") },
        { op = "replace", mod = M("Life", "BASE", 30, "Tree:1", { flags = ModFlag.Attack }) },
        { op = "replace", mod = M("Life", "INC", 40, "Tree:1") },
    } },
    { name = "db convert moves buckets", kind = "ModDB", ops = {
        { op = "add", mod = M("Mana", "BASE", 5, "Item:1:Ring") },
        { op = "add", mod = M("Mana", "BASE", 6, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 7, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 8, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 9, "Item:1:Ring") },
    } },
    { name = "list convert", kind = "ModList", ops = {
        { op = "add", mod = M("Mana", "BASE", 5, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 7, "Item:1:Ring") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 8, "Item:1:Ring") },
    } },
    { name = "list merge", kind = "ModList", ops = {
        { op = "add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "merge", mod = M("Life", "BASE", 5, "Tree:9") },
        { op = "merge", mod = M("Life", "INC", 3, "Tree:1") },
        { op = "merge", mod = M("Life", "INC", 4, "Tree:2") },
        { op = "merge", mod = M("Life", "BASE", 1, "Tree:1", { flags = ModFlag.Spell }) },
        { op = "merge", mod = M("Life", "FLAG", true, "Tree:1") },
        { op = "merge", mod = M("Life", "OVERRIDE", 1, "Tree:1"), skip = true },
        { op = "merge", mod = M("Life", "MORE", 10, "Tree:1", { [1] = cond }) },
        { op = "merge", mod = M("Life", "MORE", 5, "Tree:1", { [1] = cond }) },
        { op = "merge", mod = M("Life", "MORE", 5, "Tree:1") },
    } },
    { name = "replace falls through to the parent", kind = "ModDB", parent = "ModDB", ops = {
        { op = "parent_add", mod = M("Life", "BASE", 10, "Tree:1") },
        { op = "add", mod = M("Life", "BASE", 1, "Tree:2") },
        { op = "replace", mod = M("Life", "BASE", 20, "Tree:1") },
        { op = "replace", mod = M("Life", "BASE", 30, "Tree:3") },
    } },
    { name = "convert falls through to the parent", kind = "ModList", parent = "ModDB", ops = {
        { op = "parent_add", mod = M("Mana", "BASE", 10, "Tree:1") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 20, "Tree:1") },
        { op = "convert", old = "Mana", mod = M("Life", "BASE", 30, "Tree:1") },
    } },
}

local function dumpMod(m)
    return { name = m.name, type = m.type, value = m.value, flags = m.flags,
        keywordFlags = m.keywordFlags, source = m.source,
        replaced = m.replaced and true or false, converted = m.converted and true or false,
        tagCount = #m }
end
local function dumpStore(store)
    local out = {}
    if store._className == "ModDB" then
        local names = {}
        for name, list in pairs(store.mods) do
            if #list > 0 then names[#names + 1] = name end
        end
        table.sort(names)
        for _, name in ipairs(names) do
            for _, m in ipairs(store.mods[name]) do out[#out + 1] = dumpMod(m) end
        end
    else
        for _, m in ipairs(store) do out[#out + 1] = dumpMod(m) end
    end
    return out
end
local function copy(m)
    local c = {}
    for k, v in pairs(m) do c[k] = v end
    return c
end

for _, case in ipairs(cases) do
    local function make(kind, parentStore)
        local obj = new(kind)
        return obj[kind](obj, parentStore)
    end
    local parent = case.parent and make(case.parent) or nil
    local store = make(case.kind, parent)
    for _, op in ipairs(case.ops) do
        local m = op.mod and copy(op.mod)
        if op.op == "add" then store:AddMod(m)
        elseif op.op == "parent_add" then parent:AddMod(m)
        elseif op.op == "replace" then
            if not store:ReplaceModInternal(m) then store:AddMod(m) end
        elseif op.op == "convert" then
            if not store:ConvertModInternal(op.old, m) then store:AddMod(m) end
        elseif op.op == "merge" then store:MergeMod(m, op.skip)
        else error("unknown op " .. op.op) end
    end
    case.result = dumpStore(store)
    case.parentResult = parent and dumpStore(parent) or nil
end

-- Query cases (T2.4): untagged mods, every query type, a grid of cfgs.
local A, Me, H, Sp = ModFlag.Attack, ModFlag.Melee, ModFlag.Hit, ModFlag.Spell
local KH, KA, KS = KeywordFlag.Hit, KeywordFlag.Attack, KeywordFlag.Spell
local queryMods = {
    M("Life", "BASE", 10, "Tree:1"), M("Life", "BASE", 5.5, "Item:2:Ring"),
    M("Life", "INC", 12, "Tree:3"), M("Life", "MORE", 10, "Tree:4"),
    M("Life", "BASE", 7, "Tree:5", { flags = A }),
    M("Damage", "INC", 20, "Tree:6", { flags = A }),
    M("Damage", "INC", 15, "Item:1:Sword", { flags = bor(A, Me) }),
    M("Damage", "INC", 30, "Tree:7", { keywordFlags = KH }),
    M("Damage", "INC", 25, "Tree:8", { keywordFlags = bor(KA, KS) }),
    M("Damage", "INC", 40, "Tree:9", { keywordFlags = bor(KA, KS, KeywordFlag.MatchAll) }),
    M("Damage", "MORE", 33.333, "Tree:10"), M("Damage", "MORE", -7, "Item:3:Gloves"),
    M("Damage", "MORE", 10, "Tree:11", { flags = Sp }),
    M("SupportManaMultiplier", "MORE", 15.5, "Skill:Support1"),
    M("SupportManaMultiplier", "MORE", 23.33, "Skill:Support2"),
    M("CritChance", "BASE", 0.33, "Tree:12"),
    M("Condition:Onslaught", "FLAG", true, "Config"), M("Condition:Fortified", "FLAG", false, "Config"),
    M("Condition:Leeching", "FLAG", true, "Tree:13", { flags = A }),
    M("Multiplier:Rage", "BASE", 10, "Tree:14"), M("Multiplier:Rage", "BASE", 5, "Item:4:Belt"),
    M("Multiplier:Frenzy", "OVERRIDE", 0, "Config"),
    M("Speed", "OVERRIDE", 0, "Config", { flags = A }), M("Speed", "OVERRIDE", 50, "Tree:15"),
    M("Cap", "MAX", -5, "Tree:16"), M("Cap", "MAX", 0, "Tree:17"), M("Cap", "MAX", 3, "Tree:18"),
    M("Cap", "MAX", 7, "Tree:19", { flags = A }),
    M("NegCap", "MAX", -5, "Tree:20"), M("NegCap", "MAX", -1, "Tree:21"),
    M("Floor", "MIN", 4, "Tree:22"), M("Floor", "MIN", -2, "Tree:23", { flags = A }), M("Floor", "MIN", 9, "Tree:24"),
    M("Keystone", "LIST", "Resolute Technique", "Tree:25"), M("Keystone", "LIST", "Iron Reflexes", "Item:5:Armour"),
    M("Chance", "CHANCE", 0.25, "Tree:26"), M("Chance", "CHANCE", 0.5, "Tree:27", { flags = A }),
    M("Zero", "BASE", 0, "Tree:28"), M("Zero", "OVERRIDE", 0, "Tree:29"),
}
local cfgs = {
    false,
    { flags = A }, { flags = bor(A, Me, H) }, { flags = Sp },
    { keywordFlags = KH }, { keywordFlags = KA }, { keywordFlags = bor(KA, KS) },
    { flags = bor(A, Me), keywordFlags = bor(KH, KA) },
    { source = "Tree" }, { source = "Item" }, { source = "Skill" }, { flags = A, source = "Item" },
}
local calls = {
    { fn = "Sum", type = "BASE", names = { "Life" } }, { fn = "Sum", type = "INC", names = { "Life", "Damage" } },
    { fn = "Sum", type = "BASE", names = { "CritChance", "Zero", "Missing" } },
    { fn = "Sum", type = "CHANCE", names = { "Chance" } },
    { fn = "More", names = { "Damage" } }, { fn = "More", names = { "Life", "Damage" } },
    { fn = "More", names = { "SupportManaMultiplier" } },
    { fn = "More", names = { "SupportManaMultiplier", "Damage" } }, { fn = "More", names = { "Damage", "SupportManaMultiplier" } },
    { fn = "Flag", names = { "Condition:Onslaught" } }, { fn = "Flag", names = { "Condition:Fortified" } },
    { fn = "Flag", names = { "Condition:Leeching" } }, { fn = "Flag", names = { "Condition:Fortified", "Condition:Leeching" } },
    { fn = "Override", names = { "Speed" } }, { fn = "Override", names = { "Multiplier:Frenzy" } }, { fn = "Override", names = { "Missing" } },
    { fn = "List", names = { "Keystone" } },
    { fn = "Tabulate", type = "INC", names = { "Damage" } }, { fn = "Tabulate", names = { "Zero", "Life" } },
    { fn = "Max", names = { "Cap" } }, { fn = "Max", names = { "NegCap" } }, { fn = "Min", names = { "Floor" } },
    { fn = "HasMod", type = "BASE", names = { "Life" } }, { fn = "HasMod", type = "FLAG", names = { "Condition:Leeching" } },
    { fn = "GetCondition", var = "Onslaught" }, { fn = "GetCondition", var = "Fortified" }, { fn = "GetCondition", var = "Leeching" },
    { fn = "GetCondition", var = "SetOnStore" }, { fn = "GetCondition", var = "SetOnParent" },
    { fn = "GetMultiplier", var = "Rage" }, { fn = "GetMultiplier", var = "Frenzy" }, { fn = "GetMultiplier", var = "Stored" },
}
local layouts = {
    { name = "db", kind = "ModDB" },
    { name = "list", kind = "ModList" },
    { name = "db with db parent", kind = "ModDB", parent = "ModDB" },
    { name = "list with db parent", kind = "ModList", parent = "ModDB" },
}

local function tabRows(rows)
    local out = {}
    for _, r in ipairs(rows) do out[#out + 1] = { value = r.value, name = r.mod.name, source = r.mod.source } end
    return out
end
local queries = {}
for _, layout in ipairs(layouts) do
    local parent = layout.parent and (function() local o = new(layout.parent); return o[layout.parent](o) end)() or nil
    local store = new(layout.kind)
    store = store[layout.kind](store, parent)
    -- With a parent, odd mods go to the parent.
    for i, m in ipairs(queryMods) do
        if parent and i % 2 == 1 then parent:AddMod(copy(m)) else store:AddMod(copy(m)) end
    end
    store.conditions["SetOnStore"] = true
    store.multipliers["Stored"] = 3
    if parent then
        parent.conditions["SetOnParent"] = true
        parent.multipliers["Stored"] = 4
    end
    local results = {}
    for ci, cfg in ipairs(cfgs) do
        local c = cfg or nil
        for _, call in ipairs(calls) do
            local r
            local names = call.names and { unpack(call.names) }
            if call.fn == "Sum" then r = store:Sum(call.type, c, unpack(names))
            elseif call.fn == "More" then r = store:More(c, unpack(names))
            elseif call.fn == "Flag" then r = store:Flag(c, unpack(names)) or false
            elseif call.fn == "Override" then r = store:Override(c, unpack(names))
            elseif call.fn == "List" then r = store:List(c, unpack(names))
            elseif call.fn == "Tabulate" then r = tabRows(store:Tabulate(call.type, c, unpack(names)))
            elseif call.fn == "Max" then r = store:Max(c, unpack(names))
            elseif call.fn == "Min" then r = store:Min(c, unpack(names))
            elseif call.fn == "HasMod" then
                -- ModList has no HasModInternal upstream; only ask ModDB chains.
                if layout.kind == "ModDB" and (not parent or layout.parent == "ModDB") then
                    r = store:HasMod(call.type, c, unpack(names))
                else
                    r = "skip"
                end
            elseif call.fn == "GetCondition" then r = store:GetCondition(call.var, c) or false
            elseif call.fn == "GetMultiplier" then r = store:GetMultiplier(call.var, c)
            end
            results[#results + 1] = { cfg = ci, call = call, result = r == nil and "nil" or r }
        end
    end
    queries[#queries + 1] = { name = layout.name, kind = layout.kind, parent = layout.parent, results = results }
end

-- EvalMod cases (T2.5): one tagged mod (plus helpers) in a player ModDB, evaluated by
-- Tabulate(nil) or Sum under a cfg. `cfg` is a spec converted below so the Rust side can
-- rebuild it.
local function T(t) return t end
local evalCases = {
    -- Multiplier
    { name = "Multiplier var", mod = M("Damage", "INC", 5, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage" } }), multipliers = { Rage = 7 } },
    { name = "Multiplier var + mod", mod = M("Damage", "INC", 5, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage" } }), multipliers = { Rage = 3 }, extra = { M("Multiplier:Rage", "BASE", 4, "Tree:2") } },
    { name = "Multiplier div floor", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", div = 4 } }), multipliers = { Rage = 11 } },
    { name = "Multiplier noFloor", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", div = 4, noFloor = true } }), multipliers = { Rage = 11 } },
    { name = "Multiplier limit", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", limit = 5 } }), multipliers = { Rage = 11 } },
    { name = "Multiplier limitTotal", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", limit = 15, limitTotal = true } }), multipliers = { Rage = 11 } },
    { name = "Multiplier limitNegTotal", mod = M("Damage", "INC", -2, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", limit = -15, limitNegTotal = true } }), multipliers = { Rage = 11 } },
    { name = "Multiplier base and varList", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Multiplier", varList = { "Rage", "Frenzy" }, base = 10 } }), multipliers = { Rage = 2, Frenzy = 3 } },
    { name = "Multiplier divVar limitVar", mod = M("Damage", "INC", 1, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", divVar = "Div", limitVar = "Cap" } }), multipliers = { Rage = 20, Div = 3, Cap = 4 } },
    { name = "Multiplier limitStat", mod = M("Damage", "INC", 1, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", limitStat = "Cap" } }), multipliers = { Rage = 20 }, output = { Cap = 6 } },
    { name = "Multiplier invert", mod = M("Damage", "MORE", 12, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage", invert = true } }), multipliers = { Rage = 4 } },
    { name = "Multiplier enemy actor", mod = M("Damage", "INC", 3, "Tree:1", { [1] = T{ type = "Multiplier", var = "Debuff", actor = "enemy" } }), enemy = { multipliers = { Debuff = 5 } } },
    { name = "Multiplier missing actor", mod = M("Damage", "INC", 3, "Tree:1", { [1] = T{ type = "Multiplier", var = "Debuff", actor = "enemy" } }) },
    { name = "Multiplier nested mod value", mod = M("MinionModifier", "LIST", { mod = M("Damage", "INC", 4, "Tree:9") }, "Tree:1", { [1] = T{ type = "Multiplier", var = "Rage" } }), multipliers = { Rage = 3 }, list = true },
    -- MultiplierThreshold
    { name = "MultiplierThreshold below", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", var = "Rage", threshold = 5 } }), multipliers = { Rage = 4 } },
    { name = "MultiplierThreshold reached", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", var = "Rage", threshold = 5 } }), multipliers = { Rage = 5 } },
    { name = "MultiplierThreshold upper", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", var = "Rage", threshold = 5, upper = true } }), multipliers = { Rage = 6 } },
    { name = "MultiplierThreshold equals", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", var = "Rage", threshold = 5, equals = true } }), multipliers = { Rage = 7 } },
    { name = "MultiplierThreshold thresholdVar", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "MultiplierThreshold", varList = { "A", "B" }, thresholdVar = "Need" } }), multipliers = { A = 2, B = 2, Need = 4 } },
    -- PerStat / PercentStat / StatThreshold
    { name = "PerStat", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PerStat", stat = "Str", div = 10 } }), output = { Str = 127 } },
    { name = "PerStat statList limit", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PerStat", statList = { "Str", "Dex" }, div = 10, limit = 15 } }), output = { Str = 127, Dex = 88 } },
    { name = "PerStat skillStats fallback", mod = M("Life", "BASE", 2, "Tree:1", { [1] = T{ type = "PerStat", stat = "Charges" } }), cfg = { skillStats = { Charges = 3 } } },
    { name = "PerStat enemy", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PerStat", stat = "Armour", div = 100, actor = "enemy" } }), enemy = { output = { Armour = 1234 } } },
    { name = "PercentStat", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PercentStat", stat = "Mana", percent = 15 } }), output = { Mana = 1001 } },
    { name = "PercentStat floor limitTotal", mod = M("Life", "BASE", 1, "Tree:1", { [1] = T{ type = "PercentStat", stat = "Mana", percent = 15, floor = true, limit = 100, limitTotal = true } }), output = { Mana = 1001 } },
    { name = "StatThreshold met", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "StatThreshold", stat = "Str", threshold = 100 } }), output = { Str = 150 } },
    { name = "StatThreshold failed", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "StatThreshold", stat = "Str", threshold = 200 } }), output = { Str = 150 } },
    { name = "StatThreshold upper thresholdStat percent", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "StatThreshold", stat = "Str", thresholdStat = "Dex", thresholdPercent = 50, upper = true } }), output = { Str = 60, Dex = 100 } },
    -- Distance
    { name = "DistanceRamp near", mod = M("Damage", "MORE", 30, "Tree:1", { [1] = T{ type = "DistanceRamp", ramp = { { 10, 1 }, { 70, 0 } } } }), cfg = { skillDist = 5 } },
    { name = "DistanceRamp middle", mod = M("Damage", "MORE", 30, "Tree:1", { [1] = T{ type = "DistanceRamp", ramp = { { 10, 1 }, { 70, 0 } } } }), cfg = { skillDist = 25 } },
    { name = "DistanceRamp no distance", mod = M("Damage", "MORE", 30, "Tree:1", { [1] = T{ type = "DistanceRamp", ramp = { { 10, 1 }, { 70, 0 } } } }), cfg = {} },
    { name = "MeleeProximity close", mod = M("Damage", "MORE", 20, "Tree:1", { [1] = T{ type = "MeleeProximity", ramp = { 1, 0 } } }), cfg = { skillDist = 10 } },
    { name = "MeleeProximity mid", mod = M("Damage", "MORE", 20, "Tree:1", { [1] = T{ type = "MeleeProximity", ramp = { 1, 0 } } }), cfg = { skillDist = 25 } },
    { name = "MeleeProximity gap", mod = M("Damage", "MORE", 20, "Tree:1", { [1] = T{ type = "MeleeProximity", ramp = { 1, 0 } } }), cfg = { skillDist = 15.5 } },
    { name = "MeleeProximity far", mod = M("Damage", "MORE", 20, "Tree:1", { [1] = T{ type = "MeleeProximity", ramp = { 1, 0 } } }), cfg = { skillDist = 45 } },
    -- Limit
    { name = "Limit", mod = M("Damage", "INC", 50, "Tree:1", { [1] = T{ type = "Limit", limit = 30 } }) },
    { name = "Limit limitVar", mod = M("Damage", "INC", 50, "Tree:1", { [1] = T{ type = "Limit", limitVar = "Cap" } }), multipliers = { Cap = 12 } },
    -- Condition / ActorCondition
    { name = "Condition set", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "LowLife" } }), conditions = { LowLife = true } },
    { name = "Condition unset", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "LowLife" } }) },
    { name = "Condition neg", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "LowLife", neg = true } }) },
    { name = "Condition flag mod", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "Onslaught" } }), extra = { M("Condition:Onslaught", "FLAG", true, "Config") } },
    { name = "Condition skillCond", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "Channelling" } }), cfg = { skillCond = { Channelling = true } } },
    { name = "Condition varList", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", varList = { "A", "B" } } }), conditions = { B = true } },
    { name = "Condition Varunastra added", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "UsingSword", neg = true } }), weaponAdded = { UsingSword = true }, conditions = { UsingSword = true } },
    { name = "Condition Varunastra not added", mod = M("Life", "INC", 10, "Tree:1", { [1] = T{ type = "Condition", var = "UsingAxe", neg = true } }), weaponAdded = { UsingAxe = false } },
    { name = "ActorCondition enemy", mod = M("Damage", "INC", 20, "Tree:1", { [1] = T{ type = "ActorCondition", actor = "enemy", var = "Shocked" } }), enemy = { conditions = { Shocked = true } } },
    { name = "ActorCondition enemy unset", mod = M("Damage", "INC", 20, "Tree:1", { [1] = T{ type = "ActorCondition", actor = "enemy", var = "Shocked" } }), enemy = {} },
    { name = "ActorCondition no var, cfg actor", mod = M("Damage", "INC", 20, "Tree:1", { [1] = T{ type = "ActorCondition", actor = "enemy" } }), cfg = { actor = "enemy" } },
    { name = "ActorCondition missing actor neg", mod = M("Damage", "INC", 20, "Tree:1", { [1] = T{ type = "ActorCondition", actor = "minion", var = "X", neg = true } }) },
    -- ItemCondition
    { name = "ItemCondition rarity", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "body armour", rarityCond = "UNIQUE" } }), items = { ["Body Armour"] = { name = "Kaom's Heart", rarity = "UNIQUE", type = "Body Armour", lines = { "+500 to maximum life" } } } },
    { name = "ItemCondition search", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "helmet", searchCond = "fire" } }), items = { Helmet = { name = "X", rarity = "RARE", type = "Helmet", lines = { "+30% to fire resistance" } } } },
    { name = "ItemCondition corrupted neg", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "ring 1", corruptedCond = true, neg = true } }), items = { ["Ring 1"] = { name = "R", rarity = "RARE", type = "Ring", corrupted = false, lines = {} } } },
    { name = "ItemCondition empty slot", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "gloves", rarityCond = "RARE" } }), items = {} },
    { name = "ItemCondition bothSlots name", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "ItemCondition", itemSlot = "ring", bothSlots = true, nameCond = "Ventor's Gamble" } }), items = { ["Ring 1"] = { name = "Ventor's Gamble", rarity = "UNIQUE", type = "Ring", lines = {} }, ["Ring 2"] = { name = "Ventor's Gamble", rarity = "UNIQUE", type = "Ring", lines = {} } } },
    -- SocketedIn
    { name = "SocketedIn slot", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet" } }), cfg = { slotName = "Helmet" } },
    { name = "SocketedIn other slot", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet" } }), cfg = { slotName = "Gloves" } },
    { name = "SocketedIn keyword", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet", keyword = "aoe" } }), cfg = { slotName = "Helmet", skillGem = { name = "Fireball", tags = { "fire", "area", "spell" } } } },
    { name = "SocketedIn colour", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet", socketColor = "R" } }), cfg = { slotName = "Helmet", socketColor = "G" } },
    { name = "SocketedIn all red", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet", socketColor = "R", sockets = "all" } }), cfg = { slotName = "Helmet", strengthGems = 3, dexterityGems = 0, intelligenceGems = 0 } },
    { name = "SocketedIn socket list", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet", sockets = { 1, 2 } } }), cfg = { slotName = "Helmet", socketNum = 3 } },
    { name = "SocketedIn no cfg", mod = M("GemLevel", "BASE", 1, "Tree:1", { [1] = T{ type = "SocketedIn", slotName = "Helmet" } }) },
    -- Skill tags
    { name = "SkillName", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillName", skillName = "Fireball" } }), cfg = { skillName = "fireball" } },
    { name = "SkillName list neg", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillName", skillNameList = { "Frostbolt", "Arc" }, neg = true } }), cfg = { skillName = "Fireball" } },
    { name = "SkillName summon", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillName", skillName = "Raise Zombie", summonSkill = true } }), cfg = { skillName = "Slam", summonSkillName = "Raise Zombie" } },
    { name = "SkillId", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillId", skillId = "Fireball" } }), cfg = { skillId = "Fireball" } },
    { name = "SkillId other", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillId", skillId = "Fireball" } }), cfg = { skillId = "Arc" } },
    { name = "SkillPart", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillPart", skillPart = 2 } }), cfg = { skillPart = 2 } },
    { name = "SkillPart nil equals nil", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillPart", neg = true } }), cfg = {} },
    { name = "SkillType", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillType", skillType = SkillType.Spell } }), cfg = { skillTypes = { SkillType.Spell, SkillType.Area } } },
    { name = "SkillType list neg", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SkillType", skillTypeList = { SkillType.Attack, SkillType.Totem }, neg = true } }), cfg = { skillTypes = { SkillType.Spell } } },
    { name = "BaseFlag", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "BaseFlag", baseFlag = "spell" } }), cfg = { baseFlags = { "spell", "area" } } },
    { name = "SlotName", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SlotName", slotName = "Weapon 1" } }), cfg = { slotName = "Weapon 1" } },
    { name = "SlotName list neg", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "SlotName", slotNameList = { "Ring 1", "Ring 2" }, neg = true } }), cfg = { slotName = "Ring 1" } },
    { name = "ModFlagOr", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "ModFlagOr", modFlags = bor(ModFlag.Attack, ModFlag.Spell) } }), cfg = { flags = ModFlag.Spell } },
    { name = "ModFlagOr miss", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "ModFlagOr", modFlags = ModFlag.Attack } }), cfg = { flags = ModFlag.Spell } },
    { name = "KeywordFlagAnd", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "KeywordFlagAnd", keywordFlags = bor(KeywordFlag.Hit, KeywordFlag.Attack) } }), cfg = { keywordFlags = bor(KeywordFlag.Hit, KeywordFlag.Attack, KeywordFlag.Spell) } },
    { name = "KeywordFlagAnd partial", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "KeywordFlagAnd", keywordFlags = bor(KeywordFlag.Hit, KeywordFlag.Attack) } }), cfg = { keywordFlags = KeywordFlag.Hit } },
    { name = "MonsterTag", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "MonsterTag", monsterTag = "Undead" } }), monsterTags = { "undead", "skeleton" } },
    { name = "MonsterTag not minion", mod = M("Damage", "INC", 10, "Tree:1", { [1] = T{ type = "MonsterTag", monsterTag = "Undead" } }) },
    { name = "Global tag is ignored", mod = M("Life", "BASE", 10, "Tree:1", { [1] = T{ type = "Global" } }) },
    -- Global limits: ModDB Sum shares a running total per key.
    { name = "global limit shared", mod = M("Damage", "MORE", 60, "Tree:1", { [1] = T{ type = "Multiplier", var = "One", globalLimit = 100, globalLimitKey = "Cap" } }),
        extra = { M("Damage", "MORE", 70, "Tree:2", { [1] = T{ type = "Multiplier", var = "One", globalLimit = 100, globalLimitKey = "Cap" } }) }, multipliers = { One = 1 }, sum = "MORE" },
    { name = "global limit list store", mod = M("Damage", "INC", 60, "Tree:1", { [1] = T{ type = "Multiplier", var = "One", globalLimit = 100, globalLimitKey = "Cap" } }),
        extra = { M("Damage", "INC", 70, "Tree:2", { [1] = T{ type = "Multiplier", var = "One", globalLimit = 100, globalLimitKey = "Cap" } }) }, multipliers = { One = 1 }, sum = "INC", kind = "ModList" },
    -- Several tags: all must pass, scalings apply in order.
    { name = "two tags", mod = M("Damage", "INC", 2, "Tree:1", { [1] = T{ type = "Condition", var = "LowLife" }, [2] = T{ type = "Multiplier", var = "Rage", limit = 10 } }), conditions = { LowLife = true }, multipliers = { Rage = 25 } },
}

local function makeCfg(spec)
    if spec == nil then return nil end
    local c = {}
    for k, v in pairs(spec) do c[k] = v end
    if spec.skillTypes then
        c.skillTypes = {}
        for _, t in ipairs(spec.skillTypes) do c.skillTypes[t] = true end
    end
    if spec.skillId or spec.baseFlagsInEffect then
        c.skillGrantedEffect = { id = spec.skillId }
    end
    if spec.baseFlags then
        c.baseFlags = {}
        for _, f in ipairs(spec.baseFlags) do c.baseFlags[f] = true end
    end
    if spec.skillGem then
        c.skillGem = { name = spec.skillGem.name, tags = {} }
        for _, t in ipairs(spec.skillGem.tags) do c.skillGem.tags[t] = true end
    end
    return c
end

local function makeItem(spec)
    local item = { name = spec.name, rarity = spec.rarity, type = spec.type, corrupted = spec.corrupted, shaper = spec.shaper, elder = spec.elder }
    function item:FindModifierSubstring(sub, slot)
        for _, line in ipairs(spec.lines or {}) do
            if line:lower():find(sub, 1, true) then return true end
        end
        return false
    end
    return item
end

local evalResults = {}
for _, case in ipairs(evalCases) do
    local kind = case.kind or "ModDB"
    local store = new(kind)
    store = store[kind](store)
    local player = { output = case.output or {}, modDB = store }
    store.actor = player
    for k, v in pairs(case.conditions or {}) do store.conditions[k] = v end
    for k, v in pairs(case.multipliers or {}) do store.multipliers[k] = v end
    if case.enemy then
        local edb = new("ModDB"); edb = edb:ModDB()
        local enemy = { output = case.enemy.output or {}, modDB = edb, player = player }
        edb.actor = enemy
        for k, v in pairs(case.enemy.conditions or {}) do edb.conditions[k] = v end
        for k, v in pairs(case.enemy.multipliers or {}) do edb.multipliers[k] = v end
        player.enemy = enemy
    end
    if case.weaponAdded then
        player.weaponData1 = { countsAsAll1H = true }
        for k, v in pairs(case.weaponAdded) do player.weaponData1["Added" .. k] = v end
    end
    if case.items then
        player.itemList = {}
        for slot, spec in pairs(case.items) do player.itemList[slot] = makeItem(spec) end
    end
    if case.monsterTags then player.minionData = { monsterTags = case.monsterTags } end
    store:AddMod(copy(case.mod))
    for _, m in ipairs(case.extra or {}) do store:AddMod(copy(m)) end
    local cfg = makeCfg(case.cfg)
    local result
    if case.sum then
        result = case.sum == "MORE" and store:More(cfg, case.mod.name) or store:Sum(case.sum, cfg, case.mod.name)
    else
        result = {}
        for _, row in ipairs(store:Tabulate(nil, cfg, case.mod.name)) do
            local v = row.value
            if type(v) == "table" then v = v.mod and v.mod.value or v.value end
            result[#result + 1] = { value = v, source = row.mod.source }
        end
    end
    case.result = result
    evalResults[#evalResults + 1] = case
end

-- ScaleAddMod cases.
local scaleCases = {
    { name = "integer value halves and truncates", mod = M("Life", "BASE", 7, "Tree:1"), scale = 0.5 },
    { name = "non-integer keeps 1 digit", mod = M("Life", "BASE", 5.5, "Tree:1"), scale = 1.3 },
    { name = "high precision mod", mod = M("CritChance", "BASE", 0.5, "Tree:1"), scale = 1.37 },
    { name = "negative truncates toward zero", mod = M("Life", "BASE", -7, "Tree:1"), scale = 0.5 },
    { name = "scale 1 unchanged", mod = M("Life", "BASE", 7.77, "Tree:1"), scale = 1 },
    { name = "unscalable", mod = M("Life", "BASE", 7, "Tree:1", { [1] = T{ type = "GlobalEffect", effectType = "Buff", unscalable = true } }), scale = 2.5 },
    { name = "nested mod", mod = M("MinionModifier", "LIST", { mod = M("Damage", "INC", 15, "Tree:9") }, "Tree:1"), scale = 1.5 },
    { name = "keyOfScaledMod value", mod = M("GemProperty", "LIST", { keyword = "aura", key = "level", value = 3, keyOfScaledMod = "value" }, "Tree:1"), scale = 1.5 },
    { name = "replace drops when nothing matches", mod = M("Life", "BASE", 7, "Tree:1"), scale = 2, replace = true },
    { name = "replace matching", mod = M("Life", "BASE", 7, "Tree:1"), scale = 2, replace = true, existing = M("Life", "BASE", 100, "Tree:1") },
}
local function dumpValue(v)
    if type(v) == "table" then return v.mod and { modValue = v.mod.value } or { value = v.value } end
    return v
end
for _, case in ipairs(scaleCases) do
    local db = new("ModDB"); db = db:ModDB()
    if case.existing then db:AddMod(copy(case.existing)) end
    db:ScaleAddMod(copy(case.mod), case.scale, case.replace)
    local out = {}
    for _, m in ipairs(db.mods[case.mod.name] or {}) do out[#out + 1] = { value = dumpValue(m.value), source = m.source } end
    case.result = out
end

return { keyword_flags = kw, store_ops = cases, query_mods = queryMods, query_cfgs = cfgs, queries = queries,
    eval = evalResults, scale = scaleCases }
"##;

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

/// Test fixture for `pob-tree`'s layout: the node positions PoB's passive tree computes
/// (`node.x`, `node.y`, rounded to 1e-3), one file per exported tree version.
fn export_tree_positions(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let mut files = Vec::new();
    for ver in TREE_VERSIONS {
        let raw: Table = vm.eval(
            &format!("positions {ver}"),
            &format!(
                r#"local t = main:LoadTree("{ver}")
                local out = {{}}
                for id, node in pairs(t.nodes) do
                    if node.x and node.y then
                        out[tostring(id)] = {{ math.floor(node.x * 1000 + 0.5) / 1000, math.floor(node.y * 1000 + 0.5) / 1000 }}
                    end
                end
                return out"#
            ),
        )?;
        let v = json::table_to_json(&raw)?;
        eprintln!("  tree positions {ver}: {} nodes", v.as_object().map_or(0, |m| m.len()));
        files.push((format!("crates/pob-tree/tests/fixtures/node_positions_{ver}.json"), v));
    }
    Ok(files)
}

/// Test fixture for `pob-tree`'s allocation logic, computed by PoB's PassiveSpec on the tree a
/// new build uses (the latest).
///
/// It holds path distances from each class start, and scripted allocate/deallocate scenarios
/// with the resulting node sets, point counts and tree URL.
fn export_tree_spec(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval(
        "tree spec fixture",
        r#"
        newBuild()
        local spec = build.spec
        local function allocated()
            local ids = {}
            for id in pairs(spec.allocNodes) do ids[#ids + 1] = id end
            table.sort(ids)
            return ids
        end
        local out = { treeVersion = spec.treeVersion, pathDist = {}, scenarios = {} }
        for c = 0, 6 do
            spec:ResetNodes()
            spec:SelectClass(c)
            local d = {}
            for id, node in pairs(spec.nodes) do
                if node.pathDist and node.pathDist < 1000 then d[tostring(id)] = node.pathDist end
            end
            out.pathDist[tostring(c)] = d
        end
        for _, c in ipairs({ 1, 3, 5 }) do
            spec:ResetNodes()
            spec:SelectClass(c)
            spec:SelectAscendClass(1)
            -- Deterministic targets: main-tree notables 6..12 points away, by id.
            local cands = {}
            for id, node in pairs(spec.nodes) do
                if node.type == "Notable" and not node.ascendancyName and node.pathDist >= 6 and node.pathDist <= 12 then
                    cands[#cands + 1] = id
                end
            end
            table.sort(cands)
            local targets = { cands[1], cands[math.floor(#cands / 2)], cands[#cands] }
            local ascTarget
            for id, node in pairs(spec.nodes) do
                if node.ascendancyName == spec.curAscendClassBaseName and node.type == "Notable"
                    and node.pathDist < 1000 and (not ascTarget or id < ascTarget) then
                    ascTarget = id
                end
            end
            targets[#targets + 1] = ascTarget
            local steps = {}
            for _, id in ipairs(targets) do
                spec:AllocNode(spec.nodes[id])
                steps[#steps + 1] = { action = "alloc", node = id, allocated = allocated() }
            end
            spec:DeallocNode(spec.nodes[targets[1]])
            steps[#steps + 1] = { action = "dealloc", node = targets[1], allocated = allocated() }
            local used, ascUsed = spec:CountAllocNodes()
            out.scenarios[#out.scenarios + 1] = {
                class = c, ascend = 1, steps = steps, url = spec:EncodeURL(), used = used, ascUsed = ascUsed,
            }
        end
        newBuild()
        return out"#,
    )?;
    let v = json::table_to_json(&raw)?;
    let ver = v["treeVersion"].as_str().unwrap_or("?").to_string();
    eprintln!(
        "  tree spec fixture ({ver}): {} scenarios",
        v["scenarios"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![(format!("crates/pob-tree/tests/fixtures/spec_{ver}.json"), v)])
}

/// Mastery effects and the ways a tree gets loaded: for each exported tree version, the tree's
/// mastery effects, each mastery node's options, and PoB's resulting state after decoding an
/// official tree link, a PoE Planner link, and a saved node list (`ImportFromNodeList`).
fn export_tree_masteries(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("tree mastery fixture", TREE_MASTERIES_LUA)?;
    let v = json::table_to_json(&raw)?;
    let cases: usize = v["versions"]
        .as_object()
        .map_or(0, |o| o.values().map(|x| x["cases"].as_array().map_or(0, Vec::len)).sum());
    eprintln!("  tree mastery fixture: {cases} cases");
    Ok(vec![("crates/pob-tree/tests/fixtures/masteries.json".into(), v)])
}

const TREE_MASTERIES_LUA: &str = r##"
newBuild()
local function u16be(n) return string.char(math.floor(n / 256) % 256, n % 256) end
local function u16le(n) return string.char(n % 256, math.floor(n / 256) % 256) end
local function link(bytes) return (common.base64.encode(bytes):gsub("+", "-"):gsub("/", "_")) end
local out = { versions = {} }
for _, ver in ipairs({ "3_28", "3_29", "3_30" }) do
    local spec = new("PassiveSpec"):PassiveSpec(build, ver)
    local tree = spec.tree
    local v = { effects = {}, masteries = {}, cases = {} }
    for id, e in pairs(tree.masteryEffects) do v.effects[tostring(id)] = e.sd end
    local function options(id)
        local m = v.masteries[tostring(id)]
        return m and m.options or {}
    end
    for id, node in pairs(spec.nodes) do
        local tnode = tree.nodes[id]
        if node.type == "Mastery" and tnode and tnode.masteryEffects then
            local opts = {}
            for i, fx in ipairs(tnode.masteryEffects) do opts[i] = fx.effect end
            v.masteries[tostring(id)] = { name = node.name, options = opts }
        end
    end
    local function state(case)
        local ids = {}
        for id in pairs(spec.allocNodes) do ids[#ids + 1] = id end
        table.sort(ids)
        local sel = {}
        for id, e in pairs(spec.masterySelections) do sel[tostring(id)] = e end
        local types = {}
        for name, n in pairs(spec.allocatedMasteryTypes) do types[name] = n end
        local sub = {}
        for i, id in ipairs(spec.allocSubgraphNodes or {}) do sub[i] = id end
        case.result = {
            classId = spec.curClassId, ascendClassId = spec.curAscendClassId,
            secondaryAscendClassId = spec.curSecondaryAscendClassId or 0,
            allocated = ids, selections = sel, subgraphNodes = sub,
            masteryCount = spec.allocatedMasteryCount, masteryTypeCount = spec.allocatedMasteryTypeCount,
            masteryTypes = types, notableCount = spec.allocatedNotableCount,
            keystoneCount = spec.allocatedKeystoneCount,
        }
        v.cases[#v.cases + 1] = case
    end
    for _, c in ipairs({ 1, 4 }) do
        spec:ResetNodes()
        spec.allocSubgraphNodes = {}
        spec:SelectClass(c)
        spec:SelectAscendClass(1)
        spec:BuildAllDependsAndPaths()
        -- The three nearest main-tree masteries that have options, by distance then id.
        local ms = {}
        for id, node in pairs(spec.nodes) do
            if node.type == "Mastery" and not node.ascendancyName and node.pathDist and node.pathDist < 1000
                and #options(id) > 0 then
                ms[#ms + 1] = node
            end
        end
        table.sort(ms, function(a, b)
            if a.pathDist ~= b.pathDist then return a.pathDist < b.pathDist end
            return a.id < b.id
        end)
        local m1, m2, m3 = ms[1].id, ms[2].id, ms[3].id
        for _, id in ipairs({ m1, m2, m3 }) do spec:AllocNode(spec.nodes[id]) end
        spec.masterySelections[m1] = options(m1)[1]
        spec.masterySelections[m2] = options(m2)[#options(m2)]
        spec:BuildAllDependsAndPaths()
        -- m3 stays allocated without a selection.
        local allocated, starts = {}, {}
        for id, node in pairs(spec.allocNodes) do
            if node.type == "ClassStart" or node.type == "AscendClassStart" then
                starts[#starts + 1] = id
            else
                allocated[#allocated + 1] = id
            end
        end
        table.sort(allocated)
        local sel = { [m1] = spec.masterySelections[m1], [m2] = spec.masterySelections[m2] }
        local url = spec:EncodeURL()
        state({ kind = "built", class = c, url = url })

        -- An official link, as PoB writes it.
        spec:DecodeURL(url)
        spec:BuildAllDependsAndPaths()
        state({ kind = "url", url = url })

        -- An official link where m2 has an effect id the tree doesn't know, and m3 has m1's effect.
        local nodes, masteries = "", ""
        for _, id in ipairs(allocated) do nodes = nodes .. u16be(id) end
        masteries = u16be(sel[m1]) .. u16be(m1) .. u16be(65000) .. u16be(m2) .. u16be(sel[m1]) .. u16be(m3)
        local bad = link(string.char(0, 0, 0, 6, c, 1, #allocated) .. nodes .. string.char(0, 3) .. masteries)
        spec:DecodeURL(bad)
        spec:BuildAllDependsAndPaths()
        state({ kind = "url", url = bad })

        -- A PoE Planner link: little endian, masteries listed (and allocated) separately.
        for _, pv in ipairs({ 55, 51, 47 }) do
            local plain = {}
            for _, id in ipairs(allocated) do
                if id ~= m1 and id ~= m2 and id ~= m3 then plain[#plain + 1] = id end
            end
            local pn = ""
            for _, id in ipairs(plain) do pn = pn .. u16le(id) end
            local bytes = u16le(1) .. string.char(0, 0) .. u16le(1) .. u16le(pv) .. string.char(c, 1, 0)
                .. u16le(#plain) .. pn .. u16le(0) .. u16le(0)
                .. u16le(2) .. u16le(m1) .. u16le(sel[m1]) .. u16le(m2) .. u16le(65000)
                .. u16le(0) .. u16le(0)
            local purl = "https://poeplanner.com/" .. link(bytes)
            local version = spec:DecodePoePlannerURL(purl, true)
            spec:DecodePoePlannerURL(purl)
            spec:BuildAllDependsAndPaths()
            state({ kind = "planner", url = purl, version = version })
        end
        state({ kind = "planner_version", url = "https://poeplanner.com/" .. link(u16le(1) .. string.char(0, 0) .. u16le(1) .. u16le(9) .. string.rep("\0", 20)),
            version = spec:DecodePoePlannerURL("https://poeplanner.com/" .. link(u16le(1) .. string.char(0, 0) .. u16le(1) .. u16le(9) .. string.rep("\0", 20)), true) })
        state({ kind = "planner_version", url = "https://poeplanner.com/AAAA",
            version = spec:DecodePoePlannerURL("https://poeplanner.com/AAAA", true) })

        -- A saved node list: by ids, and by class / ascendancy name. It includes a mastery with no
        -- selection, an effect id of 65536 or more (ignored), and an id not in the tree.
        local list = {}
        for _, id in ipairs(starts) do list[#list + 1] = id end
        for _, id in ipairs(allocated) do list[#list + 1] = id end
        list[#list + 1] = 123456
        local effects = { [m1] = sel[m1], [m2] = 70000, [m3] = nil }
        local cls = tree.classes[c]
        for _, name in ipairs({ false, cls.name, cls.classes[1].name, cls.classes[1].id }) do
            -- PoB only empties this list when it builds cluster jewel graphs; start each case clean.
            spec.allocSubgraphNodes = {}
            spec:ImportFromNodeList(name or nil, c, 1, 0, list, {}, effects)
            local effs = {}
            for k, e in pairs(effects) do effs[tostring(k)] = e end
            state({ kind = "node_list", className = name or nil, classId = c, ascendClassId = 1, nodes = list, masteryEffects = effs })
        end
    end
    out.versions[ver] = v
end
newBuild()
return out
"##;

/// Node mods: for every exported tree version, each node's stat lines and the mods PoB's
/// `ProcessStats` made from them, plus the same for every mastery effect. Older versions only
/// list what differs from the latest tree.
fn export_tree_stats(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("tree stats fixture", TREE_STATS_LUA)?;
    let v = json::table_to_json(&raw)?;
    for (ver, t) in v["versions"].as_object().into_iter().flatten() {
        eprintln!(
            "  tree stats fixture {ver}: {} nodes, {} mastery effects",
            t["nodes"].as_object().map_or(0, |o| o.len()),
            t["masteryEffects"].as_object().map_or(0, |o| o.len())
        );
    }
    Ok(vec![("crates/pob-tree/tests/fixtures/node_stats.json".into(), v)])
}

const TREE_STATS_LUA: &str = r##"
newBuild()
local function record(node)
    local mods = {}
    for i, mod in ipairs(node.modList) do mods[i] = mod end
    return {
        sd = node.sd, mods = mods, unknown = node.unknown or false, extra = node.extra or false,
        keystone = node.keystoneMod,
    }
end
-- The latest tree is recorded in full. Older trees only record nodes and effects whose stat lines
-- differ from the latest tree's (same lines parse to the same mods); the test falls back to the
-- latest tree's entry for the rest.
local function sameLines(a, b)
    if not a or not b or #a.sd ~= #b.sd then return false end
    for i = 1, #a.sd do if a.sd[i] ~= b.sd[i] then return false end end
    return true
end
local out = { latest = "3_30", versions = {} }
local latest
for _, ver in ipairs({ "3_30", "3_29", "3_28" }) do
    local tree = new("PassiveSpec"):PassiveSpec(build, ver).tree
    local v = { nodes = {}, masteryEffects = {}, nodeIds = {}, effectIds = {} }
    for id, node in pairs(tree.nodes) do
        if node.sd and #node.sd > 0 then
            v.nodeIds[#v.nodeIds + 1] = id
            if not latest or not sameLines(node, latest.nodes[tostring(id)]) then
                v.nodes[tostring(id)] = record(node)
            end
        end
    end
    for id, effect in pairs(tree.masteryEffects) do
        v.effectIds[#v.effectIds + 1] = id
        if not latest or not sameLines(effect, latest.masteryEffects[tostring(id)]) then
            v.masteryEffects[tostring(id)] = record(effect)
        end
    end
    table.sort(v.nodeIds)
    table.sort(v.effectIds)
    out.versions[ver] = v
    latest = latest or v
end
newBuild()
return out
"##;

/// Jewel radius and jewel allocation rules on the latest tree: the nodes in every radius of every
/// jewel socket and keystone, and scenarios with Intuitive Leap, Thread of Hope, Impossible Escape
/// and Split Personality socketed (allocation, paths, deallocation, class start distances). Three
/// older trees add checksums of their sockets' radius sets.
fn export_tree_jewels(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("tree jewel fixture", TREE_JEWELS_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  tree jewel fixture: {} sockets, {} keystones, {} scenarios",
        v["sockets"].as_object().map_or(0, |o| o.len()),
        v["keystones"].as_object().map_or(0, |o| o.len()),
        v["scenarios"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-tree/tests/fixtures/jewels.json".into(), v)])
}

const TREE_JEWELS_LUA: &str = r##"
newBuild()
local spec = build.spec
local tree = spec.tree
local out = { treeVersion = spec.treeVersion, sockets = {}, keystones = {}, scenarios = {} }
local function idlist(set)
    local ids = {}
    for id in pairs(set or {}) do ids[#ids + 1] = id end
    table.sort(ids)
    return ids
end
local function radiusLists(sets)
    local r = {}
    for i, set in ipairs(sets) do r[i] = idlist(set) end
    return r
end
for id, socket in pairs(tree.sockets) do
    if socket.nodesInRadius then out.sockets[tostring(id)] = radiusLists(socket.nodesInRadius) end
end
for name, ks in pairs(tree.keystoneMap) do
    -- Skip the lower-case aliases and keystones that aren't tree nodes (timeless jewel ones).
    if name == ks.dn and tree.nodes[ks.id] == ks and ks.nodesInRadius then
        out.keystones[name] = { id = ks.id, radius = radiusLists(ks.nodesInRadius) }
    end
end

local function unique(name, variant)
    for _, list in pairs(data.uniques) do
        for _, text in ipairs(list) do
            if text:sub(1, #name + 1) == name .. "\n" then
                local raw = "Rarity: UNIQUE\n" .. text
                if variant then raw = raw .. "\nSelected Variant: " .. variant end
                local item = new("Item"):Item(raw)
                build.itemsTab:AddItem(item, true)
                return item
            end
        end
    end
    error("no unique " .. name)
end
local function jewelInfo(item)
    local jd = item.jewelData or {}
    return {
        name = item.name, radiusIndex = item.jewelRadiusIndex,
        intuitiveLeapLike = jd.intuitiveLeapLike or false,
        keystoneOnly = jd.intuitiveLeapKeystoneOnly or false,
        impossibleEscapeKeystones = idlist(jd.impossibleEscapeKeystones),
        splitPersonality = jd.jewelIncEffectFromClassStart and true or false,
    }
end
local function inRadius(socketId, item)
    local set = {}
    local socket = tree.nodes[socketId]
    for id in pairs(socket.nodesInRadius[item.jewelRadiusIndex] or {}) do set[id] = true end
    for name in pairs((item.jewelData or {}).impossibleEscapeKeystones or {}) do
        local ks = tree.keystoneMap[name]
        for id in pairs(ks and ks.nodesInRadius[item.jewelRadiusIndex] or {}) do set[id] = true end
    end
    return set
end

local jewels = {
    { item = unique("Intuitive Leap"), class = 3 },
    { item = unique("Thread of Hope", 2), class = 1 },
    { item = unique("Impossible Escape", 10), class = 5 },
    { item = unique("Split Personality", 1), class = 6, far = true },
}
for _, j in ipairs(jewels) do
    local c = j.class
    spec.jewels = {}
    spec:ResetNodes()
    spec:SelectClass(c)
    spec:BuildAllDependsAndPaths()
    local sockets = {}
    for id, node in pairs(spec.nodes) do
        if node.type == "Socket" and not node.expansionJewel and node.pathDist < 1000 then
            sockets[#sockets + 1] = node
        end
    end
    table.sort(sockets, function(a, b)
        if a.pathDist ~= b.pathDist then return a.pathDist < b.pathDist end
        return a.id < b.id
    end)
    local socket = j.far and sockets[#sockets] or sockets[1]
    local sc = { class = c, socket = socket.id, jewel = jewelInfo(j.item), steps = {} }
    local function state(label, withDist)
        local step = { label = label, allocated = idlist(spec.allocNodes),
            socketDistance = spec.nodes[socket.id].distanceToClassStart or 0,
            splitPath = idlist(spec:GetShortestPathToClassStart(socket.id)) }
        if withDist then
            local d = {}
            for id, node in pairs(spec.nodes) do
                if node.pathDist and node.pathDist < 1000 then d[tostring(id)] = node.pathDist end
            end
            step.pathDist = d
        end
        sc.steps[#sc.steps + 1] = step
    end
    local socketPath = {}
    for i, n in ipairs(socket.path) do socketPath[i] = n.id end
    spec:AllocNode(spec.nodes[socket.id])
    spec.jewels[socket.id] = j.item.id
    spec:BuildAllDependsAndPaths()
    state("socketed", true)
    -- The two unallocated, non-ascendancy, non-mastery nodes in the jewel's reach that are
    -- furthest away (by distance, then id).
    local targets = {}
    for id in pairs(inRadius(socket.id, j.item)) do
        local n = spec.nodes[id]
        if n and not n.alloc and not n.ascendancyName and n.type ~= "Mastery" and n.type ~= "Socket"
            and n.pathDist and n.pathDist < 1000 then
            targets[#targets + 1] = n
        end
    end
    table.sort(targets, function(a, b)
        if a.pathDist ~= b.pathDist then return a.pathDist > b.pathDist end
        return a.id < b.id
    end)
    local picked = {}
    for i = 1, math.min(2, #targets) do
        picked[i] = targets[i].id
        spec:AllocNode(spec.nodes[targets[i].id])
        state("alloc " .. targets[i].id, i == 2)
    end
    if picked[1] then
        spec:DeallocNode(spec.nodes[picked[1]])
        state("dealloc " .. picked[1])
    end
    -- Cut the socket off: deallocate the first node of its path from the class start.
    local cut = socketPath[#socketPath - 1] or socketPath[#socketPath]
    if cut and spec.nodes[cut].alloc then
        spec:DeallocNode(spec.nodes[cut])
        state("dealloc " .. cut)
    end
    out.scenarios[#out.scenarios + 1] = sc
end
spec.jewels = {}
-- Trees before 3.16 have other radius sizes. For the versions around the change: the number of
-- sizes, and the count and id sum of the nodes in each radius of each socket.
out.otherTrees = {}
for _, version in ipairs({ "3_6", "3_15", "3_16" }) do
    local sums = {}
    for id, socket in pairs(main:LoadTree(version).sockets) do
        local list = {}
        for i, set in ipairs(socket.nodesInRadius or {}) do
            local count, sum = 0, 0
            for nodeId in pairs(set) do count, sum = count + 1, sum + nodeId end
            list[i] = { count, sum }
        end
        sums[tostring(id)] = list
    end
    out.otherTrees[version] = { radii = #data.jewelRadius, sockets = sums }
end
newBuild()
return out
"##;

/// `itemLib.applyRange` results: every distinct unique mod line and a sample of affix lines, each
/// at several roll ranges and value scalars (catalyst/magnitude, and the "corrupted" base scalar).
fn export_apply_range(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("applyRange fixture", APPLY_RANGE_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  applyRange fixture: {} lines", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/apply_range.json".into(), v)])
}

const APPLY_RANGE_LUA: &str = r##"
-- Distinct lines with a number, sorted; then a deterministic sample (every 2nd unique line, every
-- 9th affix line) keeps the fixture small.
local function distinct(source)
    local lines, seen = {}, {}
    for _, l in ipairs(source) do
        l = l:gsub("{[^}]*}", "")
        if l:find("%d") and not seen[l] then
            seen[l] = true
            lines[#lines + 1] = l
        end
    end
    table.sort(lines)
    return lines
end
local uniqueLines, affixLines = {}, {}
for _, list in pairs(data.uniques) do
    for _, text in ipairs(list) do
        for l in text:gmatch("[^\n]+") do
            if not l:match("^[%a ]+: ") then uniqueLines[#uniqueLines + 1] = l end
        end
    end
end
for _, mod in pairs(data.itemMods.Item) do
    for _, l in ipairs(mod) do affixLines[#affixLines + 1] = l end
end
local lines, seen = {}, {}
for step, source in pairs({ [2] = distinct(uniqueLines), [9] = distinct(affixLines) }) do
    for i, l in ipairs(source) do
        if i % step == 0 and not seen[l] then
            seen[l] = true
            lines[#lines + 1] = l
        end
    end
end
table.sort(lines)
-- (range, valueScalar, baseValueScalar); a table range gives each "(min-max)" its own roll.
local combos = { { 0 }, { 1 }, { 0.37, 1.2 }, { 0.8, nil, 1.22 }, { { 0.2, 0.9 }, 1.5 } }
local cases = {}
for _, line in ipairs(lines) do
    local out = {}
    for i, c in ipairs(combos) do
        local ok, res = pcall(itemLib.applyRange, line, c[1], c[2], c[3])
        out[i] = ok and res or ("error: " .. tostring(res))
    end
    cases[#cases + 1] = { line = line, out = out }
end
local combosOut = {}
for i, c in ipairs(combos) do
    combosOut[i] = { range = c[1], valueScalar = c[2] or false, baseValueScalar = c[3] or false }
end
return { combos = combosOut, cases = cases }
"##;

/// Lua shared by the item fixtures: `dump(item, raw, rarity)` returns the fields `ParseRaw`
/// sets and every mod line.
const ITEM_DUMP_LUA: &str = r##"
-- Where PoB chooses between equal candidates by walking a table with `pairs` (affixes sharing
-- a name, base lines in BuildRaw, ...), the result changes from run to run. While the item
-- fixtures parse, `pairs` walks keys in sorted order instead: the same tie-breaking the Rust
-- port uses (see docs/upstream-quirks.md, Q20 and Q21).
local realPairs = pairs
local function sortedPairs(t)
    local keys = {}
    for k in realPairs(t) do keys[#keys + 1] = k end
    table.sort(keys, function(a, b)
        local ta, tb = type(a), type(b)
        if ta ~= tb then return ta < tb end
        if ta == "number" or ta == "string" then return a < b end
        return tostring(a) < tostring(b)
    end)
    local i = 0
    return function()
        i = i + 1
        local k = keys[i]
        if k ~= nil then return k, t[k] end
    end, t, nil
end
local SCALARS = {
    "name", "title", "baseName", "type", "rarity", "namePrefix", "nameSuffix", "quality", "itemLevel",
    "uniqueID", "league", "source", "note", "classRestriction", "corrupted", "mirrored", "split",
    "fractured", "synthesised", "veiled", "crafted", "scourge", "crucible", "implicit", "foilType",
    "jewelRadiusLabel", "limit", "variant", "hasAltVariant", "hasAltVariant2", "hasAltVariant3",
    "hasAltVariant4", "hasAltVariant5", "variantAlt", "variantAlt2", "variantAlt3", "variantAlt4",
    "variantAlt5", "selectedVersion", "usesVariantGroups", "allowDuplicateVariants", "talismanTier",
    "catalyst", "catalystQuality", "memoryStrands", "intangibility", "unreleased",
    "implicitsCannotBeChanged", "canBeAnointed", "canHaveTwoEnchants", "canHaveThreeEnchants",
    "canHaveFourEnchants", "HasElderShaperAndAllConquerorInfluences", "canHaveEldritchInfluence",
    "canHaveOnlySupportSkillsCrucibleTree", "canHaveShieldCrucibleTree",
    "canHaveTwoHandedSwordCrucibleTree", "restrictTag", "noCaster", "noAttack", "restrictDamageType",
    "onlyColdDamage", "onlyFireDamage", "onlyLightningDamage", "onlyChaosDamage",
    "onlyPhysicalDamage", "affixLimit", "clusterJewelSkill", "clusterJewelNodeCount", "hidden_specs",
    "foulborn", "vestigial", "advancedCopy", "isUnique", "corruptible", "canBeInfluenced",
    "defaultSocketColor", "abyssalSocketCount",
}
local LINE_FIELDS = {
    "line", "rangeFromValue", "valueScalar", "displayValueScalar", "modGroup", "corruptedRange",
    "extra", "order", "modId", "newModId", "addedFromBase", "crafted", "crucible", "custom",
    "disabled", "eater", "enchant", "exarch", "fractured", "implicit", "scourge", "synthesis",
    "mutated", "unscalable", "prefix", "suffix", "unveiled", "vestigial",
}
local function keys(t)
    local out = {}
    for k, v in pairs(t or {}) do if v then out[#out + 1] = k end end
    table.sort(out)
    return out
end
local function lines(list)
    local out = {}
    for i, ml in ipairs(list) do
        local o = {}
        for _, k in ipairs(LINE_FIELDS) do
            if ml[k] ~= nil then o[k] = ml[k] end
        end
        o.range = ml.range
        o.modTags = ml.modTags or {}
        if ml.variantList then o.variantList = keys(ml.variantList) end
        if ml.versionList then o.versionList = keys(ml.versionList) end
        if ml.variantGroupList then o.variantGroupList = keys(ml.variantGroupList) end
        local mods = {}
        for j, m in ipairs(ml.modList or {}) do mods[j] = m end
        o.modList = mods
        out[i] = o
    end
    return out
end
local function affixList(list)
    local out = { limit = list.limit, list = {} }
    for i, a in ipairs(list) do
        out.list[i] = { modId = a.modId, range = a.range, fractured = a.fractured or false }
    end
    return out
end
local function dump(item, raw, rarity)
    local o = { raw = raw, rarityArg = rarity }
    for _, k in ipairs(SCALARS) do
        if item[k] ~= nil then o[k] = item[k] end
    end
    -- A "Variable" radius is read from the jewel's mods in BuildModList (T4.6), not ParseRaw.
    if item.jewelRadiusLabel ~= "Variable" then o.jewelRadiusIndex = item.jewelRadiusIndex end
    local infl = {}
    for _, info in ipairs(itemLib.influenceInfo.all) do
        if item[info.key] then infl[#infl + 1] = info.key end
    end
    o.influences = infl
    o.variantList = item.variantList
    o.versionList = item.versionList
    local groups = {}
    for g, variants in pairs(item.variantGroups or {}) do
        local vs = {}
        for v, versions in pairs(variants) do vs[tostring(v)] = keys(versions) end
        groups[tostring(g)] = vs
    end
    o.variantGroups = groups
    local sel = {}
    for g, v in pairs(item.variantGroupSelections or {}) do sel[tostring(g)] = v end
    o.variantGroupSelections = sel
    o.requirements = { str = item.requirements.str, dex = item.requirements.dex,
        int = item.requirements.int, level = item.requirements.level }
    o.sockets = item.sockets
    o.upgradePaths = item.upgradePaths
    o.prefixes = affixList(item.prefixes)
    o.suffixes = affixList(item.suffixes)
    o.baseLines = keys(item.baseLines)
    o.modMagnitudeMods = item.modMagnitudeMods
    o.enchantModLines = lines(item.enchantModLines)
    o.scourgeModLines = lines(item.scourgeModLines)
    o.implicitModLines = lines(item.implicitModLines)
    o.explicitModLines = lines(item.explicitModLines)
    o.crucibleModLines = lines(item.crucibleModLines)
    o.classRequirementModLines = lines(item.classRequirementModLines)
    o.buffModLines = lines(item.buffModLines)
    if item.armourData then
        local ad = {}
        for k, v in pairs(item.armourData) do ad[k] = v end
        o.armourData = ad
    end
    local ok, built = pcall(function() return item:BuildRaw() end)
    o.buildRaw = ok and built or ("error: " .. tostring(built))
    return o
end

"##;

/// Lua shared by the game-text item fixtures: `recordSpecItems()` runs PoB's own item spec
/// files with stand-ins for the test framework and returns every `{ raw, rarity, highQuality }`
/// that `ParseRaw` saw, sorted.
const SPEC_ITEMS_LUA: &str = r##"
function recordSpecItems()
-- PoB loads its unique and rare lists in a coroutine that advances a bit each frame. Finish it
-- first, so the specs always see the full lists (and the recorded texts don't vary by timing).
while main.onFrameFuncs and main.onFrameFuncs["LoadItems"] do main.onFrameFuncs["LoadItems"]() end
new("Item")
local itemClass = common.classes.Item
local realParseRaw = itemClass.ParseRaw
local recorded, seen = {}, {}
itemClass.ParseRaw = function(self, raw, rarity, highQuality)
    local key = raw .. "\0" .. tostring(rarity) .. "\0" .. tostring(highQuality)
    if not seen[key] then
        seen[key] = true
        recorded[#recorded + 1] = { raw = raw, rarity = rarity, highQuality = highQuality or false }
    end
    return realParseRaw(self, raw, rarity, highQuality)
end

-- Stand-ins for the busted test framework: run every test, ignore every assertion.
local realAssert = assert
local function sink() return setmetatable({}, { __index = function() return sink() end,
    __call = function(_, v) return v end }) end
local tests, befores, afters = {}, {}, {}
local env = setmetatable({
    describe = function(_, fn) fn() end,
    it = function(_, fn) tests[#tests + 1] = { fn = fn, before = { unpack(befores) }, after = { unpack(afters) } } end,
    pending = function() end,
    before_each = function(fn) befores[#befores + 1] = fn end,
    after_each = function(fn) afters[#afters + 1] = fn end,
    setup = function(fn) pcall(fn) end, teardown = function() end,
    assert = sink(),
}, { __index = _G })
local specs = { "TestItemParse", "TestItemMods", "TestFoulborn", "TestCompareBuySimilar",
    "TestItemCorruption", "TestClusterJewelGraphs", "TestClusterJewelPreview",
    "TestRadiusJewelStatDiff", "TestItemTools", "TestFlasks" }
-- The specs run with sorted `pairs` too: some of them write an item back with BuildRaw and
-- parse it again, and that text holds PoB's (order-dependent) choices.
pairs = sortedPairs
for _, name in ipairs(specs) do
    tests, befores, afters = {}, {}, {}
    local chunk = realAssert(loadfile("../spec/System/" .. name .. "_spec.lua"))
    setfenv(chunk, env)
    pcall(chunk)
    for _, t in ipairs(tests) do
        for _, b in ipairs(t.before) do pcall(b) end
        pcall(t.fn)
        for _, a in ipairs(t.after) do pcall(a) end
    end
end
pairs = realPairs
itemClass.ParseRaw = realParseRaw
newBuild()
    table.sort(recorded, function(a, b)
        if a.raw ~= b.raw then return a.raw < b.raw end
        return tostring(a.rarity) .. tostring(a.highQuality) < tostring(b.rarity) .. tostring(b.highQuality)
    end)
    return recorded
end
"##;

/// `Item:ParseRaw` results for item texts in the game's clipboard and advanced copy formats:
/// every text PoB's own item specs parse (recorded by running the spec files with stand-ins for
/// the test framework), each parsed again afterwards in a clean state.
fn export_items_game(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{ITEM_DUMP_LUA}{SPEC_ITEMS_LUA}{ITEMS_GAME_LUA}");
    let raw: Table = vm.eval("game item fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  game item fixture: {} items", v["items"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/items_game.json.gz".into(), v)])
}

const ITEMS_GAME_LUA: &str = r##"
local recorded = recordSpecItems()
local itemClass = common.classes.Item
-- Parse each recorded text again, in a clean state, with BuildModList switched off.
local realBuildModList = itemClass.BuildModList
itemClass.BuildModList = function(self) self.jewelData = {} end
table.sort(recorded, function(a, b)
    if a.raw ~= b.raw then return a.raw < b.raw end
    return tostring(a.rarity) .. tostring(a.highQuality) < tostring(b.rarity) .. tostring(b.highQuality)
end)
local items = {}
pairs = sortedPairs
for _, r in ipairs(recorded) do
    local ok, item = pcall(function() return new("Item"):Item(r.raw, r.rarity, r.highQuality) end)
    if ok then
        local o = dump(item, r.raw, r.rarity)
        o.highQuality = r.highQuality
        items[#items + 1] = o
    end
end
pairs = realPairs
itemClass.BuildModList = realBuildModList
return { items = items }
"##;

/// `Item:BuildModList` results (with `ParseRaw` as PoB runs it) for every unique, rare template
/// and spec item text: the base mod list, each slot's mod list, weapon/armour/flask/tincture/
/// jewel data, buff mods, requirements, granted skills and socket changes. Written gzipped.
fn export_items_mods(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{ITEM_DUMP_LUA}{SPEC_ITEMS_LUA}{ITEMS_MODS_LUA}");
    let raw: Table = vm.eval("item mods fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item mods fixture: {} items", v["items"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/items_mods.json.gz".into(), v)])
}

/// The item browser (`ItemDBControl`): its lists, the rare templates' text after `Item:Craft`,
/// and which items each filter choice and some searches list, in order.
fn export_item_db(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("item browser fixture", ITEM_DB_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item browser fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_db.json.gz".into(), v)])
}

const ITEM_DB_LUA: &str = r##"
newBuild()
-- PoB loads its item lists over several frames.
local frames = 0
while main.uniqueDB.loading or main.rareDB.loading do
    runCallback("OnFrame")
    frames = frames + 1
    assert(frames < 5000, "the item lists didn't load")
end
local character = { level = 60, str = 100, dex = 120, int = 80 }
build.characterLevel = character.level
local output = build.calcsTab.mainOutput
output.Str, output.Dex, output.Int = character.str, character.dex, character.int
local out = { character = character, dbs = {}, cases = {} }
local searches = { "life", "of the", "Fire|cold", "(fire|cold) damage", "increased (attack|cast) speed",
    "+1 to level", "100%", "foulborn", "energyshield", "critical strike", "kaom", "(open", "a.b", "nothing has this" }
for _, name in ipairs({ "unique", "rare" }) do
    local control = build.itemsTab.controls[name .. "DB"]
    if not control.leaguesAndTypesLoaded then control:LoadLeaguesAndTypes() end
    local c = control.controls
    -- Each item's place in the list sorted by name, to write the cases as numbers.
    local names, place, raws = {}, {}, {}
    for itemName in pairs(control.db.list) do names[#names + 1] = itemName end
    table.sort(names)
    for i, itemName in ipairs(names) do
        place[itemName] = i
        if name == "rare" then raws[i] = control.db.list[itemName]:BuildRaw() end
    end
    out.dbs[name] = { names = names, raws = raws, types = control.typeList, leagues = control.leagueList,
        slots = control.slotList, sources = c.obtainable and c.obtainable.list,
        requirements = c.requirement and c.requirement.list, searchModes = c.searchMode.list }
    local function run(choices)
        for _, k in ipairs({ "slot", "type", "league", "requirement", "obtainable", "searchMode" }) do
            if c[k] then c[k].selIndex = choices[k] or 1 end
        end
        c.search.buf = choices.search or ""
        control:ListBuilder()
        local listed = {}
        for i, item in ipairs(control.list) do listed[i] = place[item.name] end
        out.cases[#out.cases + 1] = { db = name, choices = choices, listed = listed }
    end
    run({ slot = 1 })
    for _, k in ipairs({ "slot", "type", "league", "requirement", "obtainable" }) do
        for i = 2, c[k] and #c[k].list or 1 do run({ [k] = i }) end
    end
    for _, search in ipairs(searches) do
        for mode = 1, 3 do run({ search = search, searchMode = mode, obtainable = 2 }) end
    end
    run({ slot = 9, type = 3, requirement = 4, search = "resist" })
end
return out
"##;

/// Crafting (the "Craft item..." popup and the affix boxes, `ItemsTab:UpdateAffixControl`):
/// the new item for every base, what every affix place offers for each kind of base (also with
/// influences, for cluster jewel types and for uniques crafted like rares), and the item after
/// choosing affixes with the sliders at different places.
fn export_item_craft(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("item crafting fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_CRAFT_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item crafting fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_craft.json.gz".into(), v)])
}

/// What "Add modifier..." offers for every item type, and the item's text after adding some.
fn export_item_added(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("added modifiers fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_ADDED_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  added modifiers fixture: {} items", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_added.json.gz".into(), v)])
}

/// What the enchantment and anoint popups offer, and the item's text after using them.
fn export_item_enchant(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("enchantment fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_ENCHANT_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  enchantment fixture: {} items", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_enchant.json.gz".into(), v)])
}

/// Edits made with the shown item's controls. Apart from `item_craft`, which takes much longer.
fn export_item_edit(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table =
        vm.eval("item edit fixture", &[ITEM_CRAFT_SETUP_LUA, ITEM_EDIT_LUA].concat())?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item edit fixture: {} items", v["edits"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_edit.json.gz".into(), v)])
}

const ITEM_CRAFT_SETUP_LUA: &str = r##"
newBuild()
local tab = build.itemsTab
-- Only the screen needs the tooltip, and making it is slow.
tab.UpdateDisplayItemTooltip = function() end
local out = { types = data.itemBaseTypeList, bases = {}, groups = {}, lists = {}, cases = {} }
for ty, list in pairs(data.itemBaseLists) do
    out.bases[ty] = {}
    for i, b in ipairs(list) do out.bases[ty][i] = b.name end
end
-- Most lists and rows come back many times, so each is written once and used by its place.
local places = { groups = {}, lists = {} }
local function place(kind, key, value)
    if not places[kind][key] then
        table.insert(out[kind], value)
        places[kind][key] = #out[kind]
    end
    return places[kind][key]
end
local function listsNow()
    local lists = {}
    for i = 1, tab.displayItem.affixLimit do
        local rows = {}
        for r, g in ipairs(tab.controls["displayItemAffix" .. i].list) do
            if g ~= "None" then
                local mods = table.concat(g.modList, ",")
                local key = g.label .. "|" .. mods .. "|" .. tostring(g.haveRange ~= nil)
                rows[r - 1] = place("groups", key, { label = g.label, mods = mods, range = g.haveRange ~= nil })
            end
        end
        lists[i] = place("lists", table.concat(rows, ","), rows)
    end
    return lists
end
local n = 0
-- Chooses an affix in each of the first `count` places and records the item. With `label`, only
-- the row with that text is chosen, with the slider at `at`.
local function craft(case, count, label, at)
    n = n + 1
    local item = tab.displayItem
    case.raw = item:BuildRaw()
    case.lists = listsNow()
    case.picks = {}
    for i = 1, math.min(count, item.affixLimit) do
        local drop = tab.controls["displayItemAffix" .. i]
        local rows = #drop.list - 1
        if rows > 0 then
            local row = (n * 7 + i * 13) % rows + 1
            local value = ((n + i * 3) % 11) / 10
            if label then
                row, value = nil, at
                for r = 2, #drop.list do
                    if drop.list[r].label == label then row = r - 1 end
                end
            end
            if row then
                drop.slider.val = value
                drop.selIndex = row + 1
                drop.selFunc(drop.selIndex, drop.list[drop.selIndex])
                local affix = item[drop.outputTable][drop.outputIndex]
                case.picks[#case.picks + 1] = { place = i, row = row, value = value,
                    id = affix.modId, range = affix.range, slider = drop.slider.val }
            end
        end
    end
    case.crafted = item:BuildRaw()
    case.after = listsNow()
    out.cases[#out.cases + 1] = case
end
-- "Craft item..." with the popup's own controls.
local function create(ty, index, rarity)
    tab:CraftItem()
    local c = main.popups[1].controls
    c.rarity.selIndex = rarity
    c.title.buf = ""
    c.type.selIndex = ty
    c.base.list = data.itemBaseLists[data.itemBaseTypeList[ty]]
    c.base.selIndex = index
    c.save.onClick()
    return c.base.list[index].name
end
"##;

const ITEM_CRAFT_LUA: &str = r##"
out.new = {}
local seen = {}
for ty, typeName in ipairs(data.itemBaseTypeList) do
    for index, b in ipairs(data.itemBaseLists[typeName]) do
        out.new[#out.new + 1] = { base = create(ty, index, 1), raw = tab.displayItem:BuildRaw() }
        local tags = {}
        for tag, on in pairs(b.base.tags) do if on then tags[#tags + 1] = tag end end
        table.sort(tags)
        local key = typeName .. table.concat(tags, ",")
        if not seen[key] then
            seen[key] = true
            for rarity = 2, 3 do
                local base = create(ty, index, rarity)
                if tab.displayItem.crafted and not tab.displayItem.clusterJewel then
                    craft({ base = base, rarity = rarity }, 6)
                end
            end
        end
        if index == 1 and tab.displayItem.canBeInfluenced then
            for _, influence in ipairs(itemLib.influenceInfo.default) do
                local base = create(ty, index, 3)
                local item = tab.displayItem
                item[influence.key] = true
                item:Craft()
                tab:UpdateAffixControls()
                craft({ base = base, rarity = 3, influence = influence.key }, 3)
            end
        end
        if tab.displayItem.clusterJewel then
            local skills = {}
            for id in pairs(tab.displayItem.clusterJewel.skills) do skills[#skills + 1] = id end
            table.sort(skills)
            for _, id in ipairs(skills) do
                local base = create(ty, index, 3)
                tab.displayItem.clusterJewelSkill = id
                tab:CraftClusterJewel()
                craft({ base = base, rarity = 3, skill = id }, 4)
            end
        end
    end
end
-- The one mod with two tiers that PoB's slider doesn't turn around (quirk Q79).
local exposure = "Exposure you inflict applies an extra -#% to the affected Resistance"
for ty, typeName in ipairs(data.itemBaseTypeList) do
    if typeName == "Jewel: Charm" then
        for index in ipairs(data.itemBaseLists[typeName]) do
            for _, at in ipairs({ 0.2, 0.8 }) do
                craft({ base = create(ty, index, 2), rarity = 2 }, 6, exposure, at)
            end
        end
    end
end
-- Uniques crafted like rares.
for _, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do
        local title = raw:match("^%s*([^\n]+)")
        if title and data.rareLikeUniques[title:lower()] then seen[#seen + 1] = raw end
    end
end
table.sort(seen)
for _, raw in ipairs(seen) do
    local text = new("Item"):Item("Rarity: UNIQUE\n" .. raw):BuildRaw()
    tab:SetDisplayItem(new("Item"):Item(text))
    if tab.displayItem.crafted then
        tab:UpdateAffixControls()
        craft({ unique = tab.displayItem.title }, 6)
    end
end
return out
"##;

const ITEM_ENCHANT_LUA: &str = r##"
-- Opens both popups for one item of every type (and items that can be anointed), with none, one
-- and more enchantments, and uses them.
local tree = build.spec.tree
local notables = {}
for _, node in pairs(tree.nodes) do
    if node.recipe and #node.recipe >= 1 then table.insert(notables, node) end
end
table.sort(notables, function(a, b) return a.dn < b.dn end)
local cases, count, result = {}, 0, nil
local function shown(raw) tab:SetDisplayItem(new("Item"):Item(raw)) end
local setDisplayItem = tab.SetDisplayItem
local function captured(f)
    tab.SetDisplayItem = function(_, new) result = new end
    f()
    tab.SetDisplayItem = setDisplayItem
    return result:BuildRaw()
end
local function isShown(name)
    return tab.controls[name].shown() and true or false
end
local function rowsOf(list, field)
    local rows = {}
    for i, v in ipairs(list) do rows[i] = field and v[field] or v end
    return place("lists", table.concat(rows, "\n"), rows)
end
local function enchants(slot, case)
    tab:EnchantDisplayItem(slot)
    local c = main.popups[1].controls
    local skills = 1
    if c.skill then
        case.skills = rowsOf(c.skill.list)
        skills = 3
    end
    main:ClosePopup()
    for s = 1, skills do
        tab:EnchantDisplayItem(slot)
        c = main.popups[1].controls
        local sources = #c.enchantmentSource.list
        main:ClosePopup()
        for i = 1, sources do
            count = count + 1
            tab:EnchantDisplayItem(slot)
            c = main.popups[1].controls
            local use = { slot = slot - 1 }
            if c.skill then
                c.skill:SetSel((count * 37) % #c.skill.list + 1)
                use.skill = c.skill.list[c.skill.selIndex]
            end
            use.sources = rowsOf(c.enchantmentSource.list, "label")
            c.enchantmentSource:SetSel(i)
            use.source = c.enchantmentSource.selIndex - 1
            use.rows = rowsOf(c.enchantment.list, "label")
            c.enchantment:SetSel((count * 7) % #c.enchantment.list + 1)
            use.pick = c.enchantment.list[c.enchantment.selIndex].line
            use.raw = captured(c.save.onClick)
            table.insert(case.enchants, use)
        end
    end
    tab:EnchantDisplayItem(slot)
    table.insert(case.enchants, { slot = slot - 1, raw = captured(main.popups[1].controls.remove.onClick) })
end
local function anoints(slot, case)
    for i = 0, 1 do
        count = count + 1
        tab:AnointDisplayItem(slot)
        local c = main.popups[1].controls
        local node = i == 1 and notables[(count * 31) % #notables + 1] or nil
        c.notableDB.selValue = node
        table.insert(case.anoints, { slot = slot - 1, node = node and node.dn, label = c.save.label(),
            raw = captured(c.save.onClick) })
    end
end
local function open(raw)
    shown(raw)
    local item = tab.displayItem
    local case = { raw = item:BuildRaw(), enchants = {}, anoints = {},
        missing = tab:getMissingAnointCount(item) }
    for slot, name in ipairs({ "displayItemEnchant", "displayItemEnchant2" }) do
        if isShown(name) then enchants(slot, case) end
    end
    for slot, name in ipairs({ "displayItemAnoint", "displayItemAnoint2", "displayItemAnoint3", "displayItemAnoint4" }) do
        if isShown(name) then anoints(slot, case) end
    end
    if #case.enchants > 0 or #case.anoints > 0 or not cases[1] then cases[#cases + 1] = case end
end
local used = {}
local function variants(base, explicits)
    local head = "Rarity: RARE\nTest Item\n" .. base .. "\n"
    for enchantCount = 0, 4 do
        local lines = {}
        for i = 1, enchantCount do
            lines[i] = "{crafted}" .. (explicits == "" and "+" .. i .. " to Strength" or "Allocates " .. notables[i * 40].dn)
        end
        for _, more in ipairs({ "", "Can have a second Enchantment Modifier\n", "Can have 3 additional Enchantment Modifiers\n" }) do
            open(head .. "Implicits: " .. enchantCount .. "\n" .. table.concat(lines, "\n")
                .. (enchantCount > 0 and "\n" or "") .. explicits .. more)
        end
    end
end
for _, typeName in ipairs(data.itemBaseTypeList) do
    local base = data.itemBaseLists[typeName][1].name
    variants(base, "")
end
variants("Diamond Flask", "")
variants("Leather Belt", "Can be Anointed\n")
variants("Onyx Amulet", "+10 to Intelligence\n")
for name, base in pairs(data.itemBases) do
    if base.subType == "Blightcore" or base.cannotBeAnointed then table.insert(used, name) end
end
table.sort(used)
for _, name in ipairs(used) do variants(name, "+10 to Intelligence\n") end
-- A build with gems: only its skills' enchantments are listed at first.
local gems = {}
for id in pairs(data.gems) do table.insert(gems, id) end
table.sort(gems)
local byGems = {}
for _, step in ipairs({ 9, 60, 400 }) do
    local ids, list = {}, {}
    for i = 1, #gems, step do
        table.insert(ids, gems[i])
        table.insert(list, { gemData = data.gems[gems[i]] })
    end
    build.skillsTab.socketGroupList = { { gemList = list } }
    shown("Rarity: RARE\nTest Item\nIron Hat\nImplicits: 0\n")
    tab:EnchantDisplayItem(1)
    local c = main.popups[1].controls
    table.insert(byGems, { gems = ids, skills = rowsOf(c.skill.list), canChoose = c.allSkills.enabled ~= false })
    main:ClosePopup()
end
-- The list of notables, and searching it.
local searches = {}
shown("Rarity: RARE\nTest Item\nOnyx Amulet\nImplicits: 0\n")
tab:AnointDisplayItem(1)
local db = main.popups[1].controls.notableDB
for _, text in ipairs({ "", "  ", "life", "Life (leech|regen)", "10% increased", "(open", "(fire|cold) damage", "charm", "+" }) do
    for mode = 1, 3 do
        db.controls.search.buf = text
        db.controls.searchMode.selIndex = mode
        db:ListBuilder()
        table.insert(searches, { text = text, mode = mode - 1, rows = rowsOf(db.list, "dn") })
    end
end
main:ClosePopup()
return { cases = cases, lists = out.lists, byGems = byGems, searches = searches, tree = build.spec.treeVersion }
"##;

const ITEM_EDIT_LUA: &str = r##"
-- Each edit is done with PoB's control and the item's text after it is kept.
out.edits = {}
local function edits(case, steps)
    local c = tab.controls
    case.raw = tab.displayItem:BuildRaw()
    case.steps = {}
    for _, s in ipairs(steps) do
        local op, a, b = s[1], s[2], s[3]
        -- A control PoB doesn't show for this item is left out.
        local control = op == "colour" and c["displayItemSocket" .. a] or op == "link" and c["displayItemLink" .. a]
            or op == "addSocket" and c.displayItemAddSocket
        if control and not control.shown() then op = nil end
        if op == "influence" then
            c.displayItemInfluence:SetSel(a + 1, true)
            c.displayItemInfluence2:SetSel(b + 1, true)
            c.displayItemInfluence.selFunc(a + 1)
        elseif op == "quality" then c.displayItemQualityEdit:SetText(a, true)
        elseif op == "catalyst" then c.displayItemCatalyst:SetSel(a + 1)
        elseif op == "catalystQuality" then c.displayItemCatalystQualityEdit:SetText(a, true)
        elseif op == "colour" then c["displayItemSocket" .. a]:SetSel(b)
        elseif op == "link" then
            tab:UpdateSocketControls()
            c["displayItemLink" .. a].changeFunc(b)
        elseif op == "addSocket" then c.displayItemAddSocket.onClick()
        elseif op == "affix" then
            local drop = c["displayItemAffix" .. a]
            drop.slider.val = b
            drop.selIndex = math.min(#drop.list, s[4] + 1)
            drop.selFunc(drop.selIndex, drop.list[drop.selIndex])
        elseif op == "variant" then
            local list = { c.displayItemVersion, c.displayItemVariant }
            for i = 1, 5 do list[#list + 1] = c["displayItemAltVariant" .. (i > 1 and i or "")] end
            local shown = {}
            for _, v in ipairs(list) do if v.shown(v) then shown[#shown + 1] = v end end
            local v = shown[a]
            if v then
                s[3] = (b - 1) % #v.list + 1
                v.selIndex = s[3]
                v.selFunc(s[3], v.list[s[3]])
            else
                op = nil
            end
        elseif op == "range" then
            -- `a` counts the lines with a slider; the list also has lines with only a Foulborn box.
            local index, sliders = nil, 0
            for i, line in ipairs(tab.displayItem.rangeLineList) do
                if line.showSlider then
                    sliders = sliders + 1
                    if sliders == a then index = i end
                end
            end
            if index then
                c.displayItemRangeLine.selIndex = index
                c.displayItemRangeSlider.changeFunc(b)
            else
                op = nil
            end
        end
        if op then
            case.steps[#case.steps + 1] = { op = op, a = a, b = s[3], row = s[4], raw = tab.displayItem:BuildRaw() }
        end
    end
    out.edits[#out.edits + 1] = case
end
local function createNamed(name, rarity)
    for ty, typeName in ipairs(data.itemBaseTypeList) do
        for index, b in ipairs(data.itemBaseLists[typeName]) do
            if b.name == name then return create(ty, index, rarity) end
        end
    end
    error("no base " .. name)
end
local sockets = { { "colour", 1, 1 }, { "colour", 3, 4 }, { "link", 1, false }, { "link", 3, false },
    { "link", 1, true }, { "colour", 2, 2 } }
for _, name in ipairs({ "Vaal Regalia", "Titan Greaves", "Jewelled Foil", "Imperial Bow", "Titanium Spirit Shield" }) do
    local steps = { { "quality", 28 }, { "affix", 1, 0.35, 4 }, { "affix", 4, 0.8, 9 }, { "influence", 1, 2 },
        { "affix", 2, 0.1, 30 }, { "influence", 3, 0 }, { "quality", 0 }, { "influence", 0, 0 } }
    for _, s in ipairs(sockets) do steps[#steps + 1] = { s[1], s[2], s[3] } end
    edits({ base = createNamed(name, 3), rarity = 3 }, steps)
end
for _, name in ipairs({ "Amethyst Ring", "Onyx Amulet", "Leather Belt" }) do
    edits({ base = createNamed(name, 3), rarity = 3 }, { { "affix", 1, 0.5, 6 }, { "affix", 5, 0.95, 12 },
        { "catalyst", 4 }, { "catalystQuality", 13 }, { "catalyst", 9 }, { "affix", 2, 0, 3 }, { "influence", 6, 5 }, { "catalyst", 0 } })
end
-- Uniques with each kind of control, a few of each.
local raws, kinds = {}, { groups = 0, alternates = 0, variants = 0, ranges = 0, abyss = 0, sockets = 0 }
for _, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do raws[#raws + 1] = raw end
end
table.sort(raws)
for _, raw in ipairs(raws) do
    local item = new("Item"):Item("Rarity: UNIQUE\n" .. raw)
    if item.base and not data.rareLikeUniques[(item.title or ""):lower()] then
        local kind = item.usesVariantGroups and "groups" or item.hasAltVariant and "alternates"
            or item.abyssalSocketCount > 0 and "abyss"
            or #item.sockets > 0 and #item.sockets < item.selectableSocketCount and "sockets"
            or item.variantList and "variants" or #item.rangeLineList > 1 and "ranges"
        if kind and kinds[kind] < 8 then
            kinds[kind] = kinds[kind] + 1
            tab:SetDisplayItem(new("Item"):Item(item:BuildRaw()))
            local steps = { { "variant", 1, 2 }, { "range", 1, 0.25 }, { "variant", 2, 3 }, { "range", 2, 1 },
                { "variant", 3, 1 }, { "variant", 1, 1 }, { "range", 3, 0 } }
            if tab.displayItem.quality then steps[#steps + 1] = { "quality", 7 } end
            if #item.sockets - item.abyssalSocketCount > 1 then
                steps[#steps + 1] = { "link", 1, false }
                steps[#steps + 1] = { "colour", 2, 4 }
            end
            edits({ unique = item.title, kind = kind }, steps)
        end
    end
end
-- Items copied from the game can have fewer sockets than their base allows.
for _, colours in ipairs({ "R", "G-B", "R-R B", "W-W-W A" }) do
    tab:SetDisplayItem(new("Item"):Item("Rarity: RARE\nTest Shell\nAstral Plate\nSockets: " .. colours .. "\nImplicits: 0\n"))
    edits({ unique = "sockets " .. colours }, { { "addSocket" }, { "addSocket" }, { "link", 1, true } })
end
return { edits = out.edits }
"##;

const ITEM_ADDED_LUA: &str = r##"
-- Items to open "Add modifier..." for: per type a crafted rare, one with affixes, and a rare
-- that isn't crafted (which offers all prefixes and suffixes); also a unique that takes some.
local function shown(raw) tab:SetDisplayItem(new("Item"):Item(raw)) end
local cases, count = {}, 0
local function open(what)
    local item = tab.displayItem
    local case = { what = what, raw = item:BuildRaw(), sources = {} }
    local result
    local setDisplayItem = tab.SetDisplayItem
    tab.SetDisplayItem = function(_, new) result = new end
    tab:AddCustomModifierToDisplayItem()
    local c = main.popups[1].controls
    for i, source in ipairs(c.source.list) do
        count = count + 1
        c.source.selIndex = i
        c.source.selFunc(i, source)
        local rows = {}
        if source.sourceId == "CUSTOM" then
            c.custom.buf = "+10 to Strength"
        else
            -- PoB leaves mods with the same stats and level in a random order.
            if source.sourceId == "PREFIX" or source.sourceId == "SUFFIX" then
                table.sort(c.modSelect.list, function(a, b) return a.label < b.label end)
            end
            for r, m in ipairs(c.modSelect.list) do rows[r] = m.label end
            c.modSelect.selIndex = (count * 7) % #rows + 1
        end
        c.save.onClick()
        case.sources[i] = { name = source.label, pick = c.modSelect.selIndex, raw = result:BuildRaw(),
            rows = place("lists", table.concat(rows, "\n"), rows) }
    end
    tab.SetDisplayItem = setDisplayItem
    cases[#cases + 1] = case
end
for ty, typeName in ipairs(data.itemBaseTypeList) do
    local base = create(ty, 1, 3)
    local item = tab.displayItem
    if item.rarity == "RARE" or item.rarity == "MAGIC" then
        open(base .. ", crafted")
        if not item.clusterJewel then
            for _, i in ipairs({ 1, 4 }) do
                local drop = tab.controls["displayItemAffix" .. i]
                if drop.shown() and #drop.list > 1 then
                    drop.slider.val = 0.5
                    drop.selIndex = (ty * 5) % (#drop.list - 1) + 2
                    drop.selFunc(drop.selIndex, drop.list[drop.selIndex])
                end
            end
            open(base .. ", affixes")
        end
        shown("Rarity: RARE\nTest Item\n" .. base .. "\nWarlord Item\nImplicits: 0\n+5 to Strength\n")
        open(base .. ", plain")
    end
end
for _, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do
        local item = new("Item"):Item("Rarity: UNIQUE\n" .. raw)
        if item.rareLikeUnique and item.rareLikeUnique.supportsCustomModifiers then
            shown(item:BuildRaw())
            open(item.title)
        end
    end
end
return { cases = cases, lists = out.lists }
"##;

const ITEMS_MODS_LUA: &str = r##"
local inputs = recordSpecItems()
for _, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do inputs[#inputs + 1] = { raw = raw, rarity = "UNIQUE", highQuality = true } end
end
for _, raw in ipairs(data.rares) do inputs[#inputs + 1] = { raw = raw, rarity = "RARE", highQuality = true } end
local seenInput, unique = {}, {}
for _, r in ipairs(inputs) do
    local key = r.raw .. "\0" .. tostring(r.rarity) .. "\0" .. tostring(r.highQuality)
    if not seenInput[key] then seenInput[key] = true; unique[#unique + 1] = r end
end
table.sort(unique, function(a, b)
    if a.raw ~= b.raw then return a.raw < b.raw end
    return tostring(a.rarity) .. tostring(a.highQuality) < tostring(b.rarity) .. tostring(b.highQuality)
end)
local function modsOf(list)
    local out = {}
    for i, m in ipairs(list or {}) do out[i] = m end
    return out
end
local function scalars(t)
    if not t then return nil end
    local out = {}
    for k, v in pairs(t) do
        if type(v) ~= "table" and type(v) ~= "function" then out[k] = v end
    end
    return out
end
local items = {}
pairs = sortedPairs
for _, r in ipairs(unique) do
    local ok, item = pcall(function() return new("Item"):Item(r.raw, r.rarity, r.highQuality) end)
    if ok and item.base then
        local o = { raw = r.raw, rarityArg = r.rarity, highQuality = r.highQuality }
        o.baseModList = modsOf(item.baseModList)
        if item.slotModList then
            o.slotModList = {}
            for i, l in ipairs(item.slotModList) do o.slotModList[i] = modsOf(l) end
        else
            o.modList = modsOf(item.modList)
        end
        if item.weaponData then
            o.weaponData = {}
            for i = 1, 2 do o.weaponData[i] = scalars(item.weaponData[i]) or {} end
        end
        o.armourData = scalars(item.armourData)
        o.flaskData = scalars(item.flaskData)
        o.tinctureData = scalars(item.tinctureData)
        if item.jewelData then
            local jd = scalars(item.jewelData)
            jd.funcCount = item.jewelData.funcList and #item.jewelData.funcList or 0
            jd.clusterJewelNotables = item.jewelData.clusterJewelNotables
            jd.clusterJewelAddedMods = item.jewelData.clusterJewelAddedMods
            jd.impossibleEscapeKeystones = item.jewelData.impossibleEscapeKeystones
            jd.blightcoreNotables = item.jewelData.blightcoreNotables
            jd.conqueredBy = item.jewelData.conqueredBy
            o.jewelData = jd
        end
        o.buffModList = modsOf(item.buffModList)
        o.requirements = scalars(item.requirements)
        o.grantedSkills = item.grantedSkills
        local sockets = {}
        for i, sk in ipairs(item.sockets or {}) do sockets[i] = { color = sk.color, group = sk.group } end
        o.sockets = sockets
        o.socketsAlwaysMatch = item.sockets and item.sockets.colourAlwaysMatches or false
        for _, k in ipairs({ "abyssalSocketCount", "selectableSocketCount", "socketedJewelEffectModifier",
            "quality", "craftedQuality", "classRestriction", "jewelRadiusIndex", "clusterJewelSkill",
            "clusterJewelNodeCount", "corruptImplicitCount", "hasModTags", "name" }) do
            o[k] = item[k]
        end
        items[#items + 1] = o
    end
end
pairs = realPairs
return { items = items }
"##;

/// `Item:ParseRaw` results for every unique (as PoB's unique list loads them, plus once per
/// selected variant) and every rare template: the fields `ParseRaw` sets and every mod line.
/// Variant cases point at their item (1-based) instead of repeating its text. Written gzipped.
/// `BuildModList` is switched off while parsing, so this is `ParseRaw`'s own result.
fn export_items_parse(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("item parse fixture", &format!("{ITEM_DUMP_LUA}{ITEMS_PARSE_LUA}"))?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  item parse fixture: {} items, {} variant cases",
        v["items"].as_array().map_or(0, Vec::len),
        v["variants"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-items/tests/fixtures/items_parse.json.gz".into(), v)])
}

const ITEMS_PARSE_LUA: &str = r##"
-- Record ParseRaw on its own: BuildModList (ported separately) re-parses mod lines at their
-- rolls, sets sources and rewrites sockets, so it's swapped for a no-op while parsing.
new("Item")
local itemClass = common.classes.Item
local realBuildModList = itemClass.BuildModList
itemClass.BuildModList = function(self) self.jewelData = {} end

local raws = {}
for typeName, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do raws[#raws + 1] = { raw = raw, rarity = "UNIQUE" } end
end
for _, raw in ipairs(data.rares) do raws[#raws + 1] = { raw = raw, rarity = "RARE" } end
table.sort(raws, function(a, b) return a.raw < b.raw end)

local items, variants = {}, {}
pairs = sortedPairs
for _, r in ipairs(raws) do
    local ok, item = pcall(function() return new("Item"):Item(r.raw, r.rarity, true) end)
    if ok then
        items[#items + 1] = dump(item, r.raw, r.rarity)
        -- Each variant selected the way PoB saves it: "Selected Variant: N" after the last
        -- "Variant:" line.
        if item.variantList and not item.usesVariantGroups then
            for v = 1, #item.variantList do
                local text, done = {}, false
                local rawLines = {}
                for l in (r.raw .. "\n"):gmatch("([^\n]*)\n") do rawLines[#rawLines + 1] = l end
                local last = 0
                for i, l in ipairs(rawLines) do if l:match("^Variant:") then last = i end end
                for i, l in ipairs(rawLines) do
                    text[#text + 1] = l
                    if i == last then text[#text + 1] = "Selected Variant: " .. v end
                end
                local raw = table.concat(text, "\n")
                local vi = new("Item"):Item(raw, r.rarity, true)
                variants[#variants + 1] = { item = #items, selected = v, variant = vi.variant,
                    baseName = vi.baseName, name = vi.name, type = vi.type }
            end
        end
    else
        items[#items + 1] = { raw = r.raw, rarityArg = r.rarity, error = tostring(item) }
    end
end
pairs = realPairs
itemClass.BuildModList = realBuildModList
return { items = items, variants = variants }
"##;

/// Cluster jewel subgraphs on the latest tree: cluster jewels of every size with various node,
/// socket and notable counts (plus nested and keystone clusters), socketed and built by PoB's
/// `BuildClusterJewelGraphs`. Records every subgraph node and an allocation inside them.
fn export_tree_clusters(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{ITEM_DUMP_LUA}{TREE_CLUSTERS_LUA}");
    let raw: Table = vm.eval("cluster jewel fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  cluster jewel fixture: {} scenarios",
        v["scenarios"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-tree/tests/fixtures/clusters.json.gz".into(), v)])
}

const TREE_CLUSTERS_LUA: &str = r##"
newBuild()
local spec = build.spec
local tree = spec.tree
local cj = data.clusterJewels
pairs = sortedPairs

-- Item text for a cluster jewel, written with the enchant lines PoB parses.
local function clusterText(base, skillId, nodeCount, sockets, notables, extra)
    local skill = cj.jewels[base].skills[skillId]
    local lines = { "Rarity: RARE", "Test Cluster", base, "Item Level: 84" }
    local implicits = { }
    if nodeCount then implicits[#implicits + 1] = "{enchant}Adds " .. nodeCount .. " Passive Skills" end
    if sockets and sockets > 0 then
        implicits[#implicits + 1] = "{enchant}" .. sockets .. " Added Passive Skill" .. (sockets > 1 and "s are Jewel Sockets" or " is a Jewel Socket")
    end
    if skill then
        for _, l in ipairs(skill.enchant) do implicits[#implicits + 1] = "{enchant}" .. l end
    end
    lines[#lines + 1] = "Implicits: " .. #implicits
    for _, l in ipairs(implicits) do lines[#lines + 1] = l end
    for _, n in ipairs(notables or {}) do lines[#lines + 1] = "1 Added Passive Skill is " .. n end
    for _, l in ipairs(extra or {}) do lines[#lines + 1] = l end
    return table.concat(lines, "\n")
end
local function addItem(text)
    local item = new("Item"):Item(text)
    build.itemsTab:AddItem(item, true)
    return item
end
local function firstSkill(base) local ids = {} for id in pairs(cj.jewels[base].skills) do ids[#ids + 1] = id end table.sort(ids) return ids end
local sortedNotables = {}
for name in pairs(cj.notableSortOrder) do if tree.clusterNodeMap[name] then sortedNotables[#sortedNotables + 1] = name end end
table.sort(sortedNotables)
local function notables(from, n) local out = {} for i = 0, n - 1 do out[#out + 1] = sortedNotables[from + i] end return out end

-- The outer Large sockets, nearest the Witch start first.
local function largeSocket(class)
    spec.jewels = {}
    spec:ResetNodes()
    spec:SelectClass(class)
    spec:BuildClusterJewelGraphs()
    local best
    for id, node in pairs(spec.nodes) do
        if node.expansionJewel and node.expansionJewel.size == 2 and not node.expansionJewel.parent
            and node.pathDist < 1000 and (not best or node.pathDist < best.pathDist or (node.pathDist == best.pathDist and id < best.id)) then
            best = node
        end
    end
    return best
end

local function dumpSubgraphs()
    local out = {}
    for key, sg in pairs(spec.subGraphs) do
        local nodes = {}
        for i, n in ipairs(sg.nodes) do
            local linked = {}
            for _, o in ipairs(n.linked or {}) do linked[#linked + 1] = o.id end
            table.sort(linked)
            local mods = {}
            for j, m in ipairs(n.modList or {}) do mods[j] = m end
            nodes[i] = { id = n.id, type = n.type, dn = n.dn, sd = n.sd, icon = n.icon, o = n.o, oidx = n.oidx,
                x = n.x, y = n.y, linked = linked, mods = mods }
        end
        out[#out + 1] = { key = key, parentSocket = sg.parentSocket.id, entrance = sg.entranceNode.id,
            groupX = sg.group.x, groupY = sg.group.y, nodes = nodes }
    end
    return out
end
local function allocated()
    local ids = {}
    for id in pairs(spec.allocNodes) do ids[#ids + 1] = id end
    table.sort(ids)
    return ids
end

local scenarios = {}
local function scenario(label, class, items)
    local socket = largeSocket(class)
    spec:AllocNode(spec.nodes[socket.id])
    local jewelTexts = {}
    -- items[1] goes in the large socket; later items fill sub-sockets as they appear.
    local first = addItem(items[1])
    spec.jewels[socket.id] = first.id
    jewelTexts[tostring(socket.id)] = items[1]
    spec:BuildClusterJewelGraphs()
    local nextItem = 2
    for _ = 1, 4 do
        if not items[nextItem] then break end
        -- Allocate the first unfilled sub-socket of the subgraphs and socket the next jewel.
        local target
        for _, sg in pairs(spec.subGraphs) do
            for _, n in ipairs(sg.nodes) do
                if n.type == "Socket" and not spec.jewels[n.id] and (not target or n.id < target.id) then target = n end
            end
        end
        if not target then break end
        spec:AllocNode(spec.nodes[target.id])
        local item = addItem(items[nextItem])
        spec.jewels[target.id] = item.id
        jewelTexts[tostring(target.id)] = items[nextItem]
        nextItem = nextItem + 1
        spec:BuildClusterJewelGraphs()
    end
    local sc = { label = label, class = class, socket = socket.id, jewels = jewelTexts,
        subgraphs = dumpSubgraphs(), allocatedBefore = allocated() }
    -- Allocate the subgraph notable with the highest id (paths through the cluster).
    local target
    for _, sg in pairs(spec.subGraphs) do
        for _, n in ipairs(sg.nodes) do
            if n.type == "Notable" and (not target or n.id > target.id) then target = n end
        end
    end
    if target then
        spec:AllocNode(spec.nodes[target.id])
        sc.allocTarget = target.id
    end
    sc.allocatedAfter = allocated()
    sc.url = spec:EncodeURL()
    scenarios[#scenarios + 1] = sc
end

local L, M, S = "Large Cluster Jewel", "Medium Cluster Jewel", "Small Cluster Jewel"
local ls, ms, ss = firstSkill(L), firstSkill(M), firstSkill(S)
for i, nodeCount in ipairs({ 8, 10, 12 }) do
    for sockets = 0, 2 do
        scenario("large " .. nodeCount .. " nodes " .. sockets .. " sockets", 3,
            { clusterText(L, ls[i * 3], nodeCount, sockets, notables(i * 7, math.min(3, nodeCount - sockets - 3))) })
    end
end
scenario("large 1 socket", 3, { clusterText(L, ls[1], 8, 1, notables(40, 2)) })
for i, nodeCount in ipairs({ 4, 5, 6 }) do
    for sockets = 0, 1 do
        for nn = 0, 2 do
            scenario("medium " .. nodeCount .. "/" .. sockets .. "/" .. nn, 1,
                { clusterText(L, ls[2], 8, 2, {}), clusterText(M, ms[i * 2], nodeCount, sockets, notables(60 + i * 5 + nn, nn)) })
        end
    end
end
for _, nodeCount in ipairs({ 2, 3 }) do
    for nn = 0, 1 do
        scenario("small " .. nodeCount .. "/" .. nn, 5,
            { clusterText(L, ls[4], 8, 2, {}), clusterText(M, ms[1], 4, 1, {}), clusterText(S, ss[nodeCount + nn], nodeCount, 0, notables(120 + nn, nn)) })
    end
end
scenario("keystone", 6, { clusterText(L, ls[5], 8, 2, {}), clusterText(M, ms[3], 4, 1, {}),
    "Rarity: RARE\nTest Cluster\nSmall Cluster Jewel\nItem Level: 84\nImplicits: 0\nAdds " .. cj.keystones[1] })
scenario("added mods and effect", 4, { clusterText(L, ls[6], 10, 0, notables(150, 2),
    { "Added Small Passive Skills also grant: +5 to Strength", "Added Small Passive Skills have 25% increased Effect" }) })

pairs = realPairs
spec.jewels = {}
newBuild()
return { treeVersion = tree.treeVersion, scenarios = scenarios }
"##;

/// Skill and gem rules: the support × active compatibility matrix (PoB's
/// `canGrantedEffectSupportActiveSkill` with each active skill's own types), and
/// `ProcessSocketGroup` results for every gem (by id, at several levels), every skill (by skill
/// id) and a set of gem names.
fn export_skills_gems(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{ITEM_DUMP_LUA}{SKILLS_GEMS_LUA}");
    let raw: Table = vm.eval("skills fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  skills fixture: {} supports x {} actives, {} gem cases",
        v["supports"].as_array().map_or(0, Vec::len),
        v["actives"].as_array().map_or(0, Vec::len),
        v["gems"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-skills/tests/fixtures/skills_gems.json.gz".into(), v)])
}

const SKILLS_GEMS_LUA: &str = r##"
newBuild()
pairs = sortedPairs
local supports, actives = {}, {}
for id, ge in pairs(data.skills) do
    if ge.support then supports[#supports + 1] = id else actives[#actives + 1] = id end
end
table.sort(supports)
table.sort(actives)
local typeName = {}
for name, v in pairs(SkillType) do typeName[v] = name end
local gemFor = {}
for gemId, gem in pairs(data.gems) do
    if not gemFor[gem.grantedEffectId] then gemFor[gem.grantedEffectId] = gemId end
end
local actor = { weaponData1 = {}, weaponData2 = {} }
actor.enemy = { player = actor }
local matrix = {}
for i, sid in ipairs(supports) do
    local support = data.skills[sid]
    local bits = {}
    for j, aid in ipairs(actives) do
        local ge = data.skills[aid]
        local activeSkill = {
            activeEffect = { grantedEffect = ge, gemData = gemFor[aid] and data.gems[gemFor[aid]] },
            skillTypes = ge.skillTypes, minionSkillTypes = ge.minionSkillTypes, actor = actor,
        }
        local ok, res = pcall(calcLib.canGrantedEffectSupportActiveSkill, support, activeSkill)
        bits[j] = not ok and "e" or (res and "1" or "0")
    end
    matrix[i] = table.concat(bits)
end

local tab = build.skillsTab
local function process(gem)
    local group = { gemList = { gem } }
    local ok, err = pcall(function() tab:ProcessSocketGroup(group) end)
    local g = group.gemList[1]
    -- The two gems an "ambiguous" message names depend on hash order, which changes per run.
    local errMsg = g.errMsg and g.errMsg:gsub(": matches .*", "")
    return { nameSpec = g.nameSpec, gemId = g.gemId, skillId = g.skillId, level = g.level,
        reqLevel = g.reqLevel, reqStr = g.reqStr, reqDex = g.reqDex, reqInt = g.reqInt,
        errMsg = errMsg, color = g.color, naturalMaxLevel = g.naturalMaxLevel,
        hasGem = g.gemData ~= nil, hasEffect = g.grantedEffect ~= nil,
        error = not ok and tostring(err) or nil }
end
local cases = {}
local gemIds = {}
for id in pairs(data.gems) do gemIds[#gemIds + 1] = id end
table.sort(gemIds)
for _, id in ipairs(gemIds) do
    for _, level in ipairs({ 1, 20, 21, 40, 0 }) do
        local input = { gemId = id, level = level, quality = 0 }
        cases[#cases + 1] = { input = { gemId = id, level = level }, result = process(input) }
    end
end
for _, aid in ipairs(actives) do
    cases[#cases + 1] = { input = { skillId = aid, level = 20 }, result = process({ skillId = aid, level = 20, quality = 0 }) }
end
local names = { "Fireball", "fireball", "FIREBALL", "Vaal Fireball", "CtF", "CldFr", "CtoF", "ctof", "Added Fire",
    "Arc", "Herald", "Nothing Like This", "Molten Strike of the Zenith", "", " ", "Spark Support", "LMP" }
for i, gid in ipairs(gemIds) do
    if i % 37 == 0 then names[#names + 1] = data.gems[gid].name:lower() end
end
for _, n in ipairs(names) do
    cases[#cases + 1] = { input = { nameSpec = n, level = 20 }, result = process({ nameSpec = n, level = 20, quality = 0 }) }
end
pairs = realPairs
return { supports = supports, actives = actives, matrix = matrix, gems = cases }
"##;

/// Build files PoB loads for the `build_load` fixture: committed builds only (never local or
/// pasted ones), as paths relative to the workspace root.
const BUILD_LOAD_DIRS: &[&str] = &[
    "crates/pob-build/tests/fixtures/load",
    "crates/pob-build/tests/fixtures/upstream_saved",
    "tests/corpus/hand",
];

/// PoB's state after loading each committed build file: build attributes, tree specs, items
/// and item sets, skill sets (after gem processing), config sets and notes.
fn export_build_load(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files(vm)?;
    let raw: Table = vm.eval("build load fixture", BUILD_LOAD_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  build load fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/build_load.json.gz".into(), v)])
}

/// The committed build files as a Lua list of `{ name, xml }`, set as the global `BUILD_FILES`.
fn set_build_files(vm: &UpstreamVm) -> Result<()> {
    set_build_files_from(vm, BUILD_LOAD_DIRS)
}

/// Like [`set_build_files`], with the build files of the given folders (in order, each sorted).
fn set_build_files_from(vm: &UpstreamVm, dirs: &[&str]) -> Result<()> {
    let root = pob_upstream::workspace_root();
    let lua = vm.lua();
    let files = lua.create_table()?;
    for dir in dirs {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(root.join(dir))
            .with_context(|| format!("reading {dir}"))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "xml"))
            .collect();
        paths.sort();
        for path in paths {
            let rel = format!("{dir}/{}", path.file_name().unwrap().to_string_lossy());
            let entry = lua.create_table()?;
            entry.set("name", rel)?;
            entry.set("xml", std::fs::read_to_string(&path)?)?;
            files.push(entry)?;
        }
    }
    lua.globals().set("BUILD_FILES", files)?;
    Ok(())
}

/// What PoB writes when it saves each committed build file right after loading it.
fn export_build_save(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files(vm)?;
    // Calculations change what gets saved (minion choices, socket groups for item skills,
    // stats), so they are replaced by an empty result: this records load-then-save only.
    let lua = r#"
local CalcsTab = common.classes.CalcsTab
local buildOutput = CalcsTab.BuildOutput
CalcsTab.BuildOutput = function(self)
    self.mainEnv = { player = { mainSkill = { skillFlags = {} } } }
    self.mainOutput = { Minion = {}, SkillDPS = {} }
    self.calcsEnv = self.mainEnv
    self.calcsOutput = self.mainOutput
end
local out = {}
for _, file in ipairs(BUILD_FILES) do
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    out[#out + 1] = { file = file.name, xml = build:SaveDB("fixture") }
end
CalcsTab.BuildOutput = buildOutput
return { builds = out }
"#;
    let raw: Table = vm.eval("build save fixture", lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  build save fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/build_save.json.gz".into(), v)])
}

/// What each config option's `apply` function does, for sample values: the player and enemy
/// mods it adds, and the placeholders and inputs it changes. Run in a new build, with the
/// config set restored after each call.
fn export_config_apply(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("config apply fixture", CONFIG_APPLY_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  config apply fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/config_apply.json.gz".into(), v)])
}

const CONFIG_APPLY_LUA: &str = r##"
newBuild()
local tab = build.configTab
local set = tab.configSets[tab.activeConfigSetId]
local function snapshot(t)
    local c = {}
    for k, v in pairs(t) do c[k] = v end
    return c
end
local function restore(t, from)
    for k in pairs(t) do t[k] = nil end
    for k, v in pairs(from) do t[k] = v end
end
local function changes(before, after)
    local out = {}
    for k, v in pairs(after) do if before[k] ~= v then out[k] = v end end
    for k in pairs(before) do if after[k] == nil then out[k] = "<nil>" end end
    return out
end
local initialInput, initialPlaceholder = snapshot(set.input), snapshot(set.placeholder)
local cases = {}
for i, opt in ipairs(require("Modules.ConfigOptions")) do
    if type(opt.apply) == "function" and opt.var then
        local values = {}
        if opt.type == "check" then values = { true }
        elseif opt.type == "countAllowZero" then values = { 0, 3 }
        elseif opt.type == "count" or opt.type == "integer" then values = { 1, 7 }
        elseif opt.type == "float" then values = { 1, 2.5 }
        elseif opt.type == "list" then
            for _, item in ipairs(type(opt.list) == "table" and opt.list or {}) do
                values[#values + 1] = item.val
            end
        elseif opt.type == "text" then values = { "+5 to Strength" }
        end
        for _, val in ipairs(values) do
            local input, placeholder = snapshot(set.input), snapshot(set.placeholder)
            local enemyLevel = tab.enemyLevel
            set.input[opt.var] = val
            local modList, enemyModList = new("ModList"):ModList(), new("ModList"):ModList()
            local ok, err = pcall(opt.apply, val, modList, enemyModList, build)
            local mods, enemyMods = {}, {}
            for j, m in ipairs(modList) do mods[j] = m end
            for j, m in ipairs(enemyModList) do enemyMods[j] = m end
            -- Boss extra stats are added in `pairs` order, which changes per run (Q26):
            -- sort them by name in the places they took.
            local slots, extra = {}, {}
            for j, m in ipairs(enemyMods) do
                if m.source == "BossSkillAdditionalData" then slots[#slots + 1] = j; extra[#extra + 1] = m end
            end
            table.sort(extra, function(a, b) return a.name < b.name end)
            for k, j in ipairs(slots) do enemyMods[j] = extra[k] end
            local inputAfter = snapshot(set.input)
            inputAfter[opt.var] = input[opt.var]
            cases[#cases + 1] = { position = i, var = opt.var, value = val, mods = mods,
                enemyMods = enemyMods, placeholders = changes(placeholder, set.placeholder),
                inputs = changes(input, inputAfter), enemyLevel = tab.enemyLevel,
                error = not ok and tostring(err) or nil }
            restore(set.input, input)
            restore(set.placeholder, placeholder)
            tab.enemyLevel = enemyLevel
        end
    end
end
return { characterLevel = build.characterLevel, enemyLevel = tab.enemyLevel, input = initialInput,
    placeholder = initialPlaceholder, cases = cases }
"##;

/// The player and enemy mod databases after PoB's base setup in `calcs.initEnv` (base stats,
/// `initModDB`, level, bandit, Pantheon, config mods), for every committed build file.
fn export_calc_setup(vm: &UpstreamVm) -> Result<ExportedFiles> {
    // The committed builds, plus the calc test builds (passive trees made in PoB, config tab
    // modifiers).
    let mut dirs = BUILD_LOAD_DIRS.to_vec();
    dirs.push("crates/pob-calc/tests/fixtures/builds");
    set_build_files_from(vm, &dirs)?;
    let raw: Table = vm.eval("calc setup fixture", CALC_SETUP_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  calc setup fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/calc_setup.json.gz".into(), v)])
}

const CALC_SETUP_LUA: &str = r##"
-- Keep what the base setup adds: drop the mods of later stages (tree, items, skills).
local function baseSource(src)
    if type(src) ~= "string" then return true end
    return not (src:match("^Tree") or src:match("^Item") or src:match("^Skill")
        or src:match("^Jewel") or src:match("^Socket") or src:match("^Gem")
        or src == "Quality" or src == "Unlinked Item Sockets")
end
-- The tree's counts, which PoB adds without a source.
local TREE_COUNTS = { ["Multiplier:AllocatedNotable"] = true, ["Multiplier:AllocatedKeystone"] = true,
    ["Multiplier:AllocatedMastery"] = true, ["Multiplier:AllocatedMasteryType"] = true,
    ["Multiplier:AllocatedLifeMastery"] = true }
local function treeSource(src)
    return type(src) == "string" and src:match("^Tree") ~= nil
end
local function itemSource(src)
    return type(src) == "string" and (src:match("^Item") ~= nil or src == "Widowhail"
        or src == "Quality" or src == "Unlinked Item Sockets")
end
local function dumpDB(db)
    local names = {}
    for name, list in pairs(db.mods) do names[#names + 1] = name end
    table.sort(names)
    -- `mods`: the base setup's; `tree`: the passive tree's (nodes and counts); `items`: the
    -- equipped items'.
    local out, tree, items = {}, {}, {}
    for _, name in ipairs(names) do
        local list, treeList, itemList = {}, {}, {}
        for _, m in ipairs(db.mods[name]) do
            if TREE_COUNTS[name] or treeSource(m.source) then
                treeList[#treeList + 1] = m
            elseif itemSource(m.source) then
                itemList[#itemList + 1] = m
            elseif baseSource(m.source) then
                list[#list + 1] = m
            end
        end
        if #list > 0 then out[name] = list end
        if #treeList > 0 then tree[name] = treeList end
        if #itemList > 0 then items[name] = itemList end
    end
    -- Conditions can hold strings (an item's class restriction); keep whether they are set.
    local mult, cond = {}, {}
    for k, v in pairs(db.multipliers) do mult[k] = v end
    for k, v in pairs(db.conditions) do cond[k] = v and true or false end
    return { mods = out, tree = tree, items = items, multipliers = mult, conditions = cond }
end
-- The active skills setup made from the socket groups: each skill's effects (the active one
-- first, then the supports that apply), slot, flags, mod config and own mods, and which one is
-- the main skill; and the gems' attribute requirements.
local function ser(v)
    if type(v) ~= "table" then return tostring(v) end
    local ks = {}
    for k in pairs(v) do ks[#ks + 1] = k end
    table.sort(ks, function(a, b) return tostring(a) < tostring(b) end)
    local parts = {}
    for _, k in ipairs(ks) do parts[#parts + 1] = tostring(k) .. "=" .. ser(v[k]) end
    return "{" .. table.concat(parts, ",") .. "}"
end
-- Skill mods come in `pairs` order over stats (Q27): sort them by contents. Skills sharing
-- stat tables get a run-dependent source (Q30), so every skill source becomes "Skill".
local function sortedMods(list)
    local out = {}
    for i, m in ipairs(list) do
        local c = {}
        for k, v in pairs(m) do c[k] = v end
        if type(c.source) == "string" and c.source:match("^Skill:") then c.source = "Skill" end
        out[i] = c
    end
    table.sort(out, function(a, b) return ser(a) < ser(b) end)
    return out
end
local typeName = {}
for name, v in pairs(SkillType) do typeName[v] = name end
local function dumpSkills(env)
    local skills = {}
    for _, skill in ipairs(env.player.activeSkillList) do
        local effects = {}
        for i, e in ipairs(skill.effectList) do
            effects[i] = { id = e.grantedEffect.id, level = e.level, quality = e.quality }
        end
        local types, flags, data = {}, {}, {}
        for k, v in pairs(skill.skillTypes) do if v then types[#types + 1] = typeName[k] or tostring(k) end end
        table.sort(types)
        for k, v in pairs(skill.skillFlags) do if v then flags[#flags + 1] = k end end
        table.sort(flags)
        for k, v in pairs(skill.skillData) do if type(v) ~= "table" then data[k] = v end end
        skills[#skills + 1] = { effects = effects, slot = skill.slotName,
            main = skill == env.player.mainSkill, skillTypes = types, skillFlags = flags,
            cfgFlags = skill.skillCfg and skill.skillCfg.flags,
            cfgKeywordFlags = skill.skillCfg and skill.skillCfg.keywordFlags,
            skillData = data, mods = sortedMods(skill.skillModList or {}) }
    end
    local reqs = {}
    for i, r in ipairs(env.requirementsTableGems) do
        reqs[i] = { Str = r.Str, Dex = r.Dex, Int = r.Int,
            skill = r.sourceSkill and r.sourceSkill.activeEffect.grantedEffect.id }
    end
    return skills, reqs
end
local builds = {}
for _, file in ipairs(BUILD_FILES) do
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    local env = build.calcsTab.calcs.initEnv(build, "MAIN")
    local skills, gemReqs = dumpSkills(env)
    builds[#builds + 1] = { file = file.name, enemyLevel = env.enemyLevel,
        player = dumpDB(env.modDB), enemy = dumpDB(env.enemyDB), skills = skills,
        gemRequirements = gemReqs }
end
return { builds = builds }
"##;

/// Every skill's instance stats (`calcLib.buildSkillInstanceStats`) and merged skill mods
/// (`calcs.mergeSkillInstanceMods`) at level 1, level 20 and level 20 with 20% quality.
fn export_skill_stats(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("skill stats fixture", SKILL_STATS_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  skill stats fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/skill_stats.json.gz".into(), v)])
}

const SKILL_STATS_LUA: &str = r##"
newBuild()
local calcs = build.calcsTab.calcs
local ids = {}
for id in pairs(data.skills) do ids[#ids + 1] = id end
table.sort(ids)
-- Mods come in `pairs` order over the stats (Q27): sort them by a key of their contents.
-- A stable text form of a value (tables with sorted keys), for sort keys.
local function ser(v)
    if type(v) ~= "table" then return tostring(v) end
    local ks = {}
    for k in pairs(v) do ks[#ks + 1] = k end
    table.sort(ks, function(a, b) return tostring(a) < tostring(b) end)
    local parts = {}
    for _, k in ipairs(ks) do parts[#parts + 1] = tostring(k) .. "=" .. ser(v[k]) end
    return "{" .. table.concat(parts, ",") .. "}"
end
local function key(m)
    local tags = {}
    for i = 1, #m do tags[i] = ser(m[i]) end
    local vs = ser(m.value)
    return m.name .. "|" .. tostring(m.type) .. "|" .. vs .. "|" .. tostring(m.flags) .. "|" .. tostring(m.keywordFlags) .. "|" .. table.concat(tags, ";")
end
local cases = {}
for _, id in ipairs(ids) do
    local ge = data.skills[id]
    for _, c in ipairs({ { 1, 0 }, { 20, 0 }, { 20, 20 } }) do
        local inst = { grantedEffect = ge, level = c[1], quality = c[2] }
        local list = new("ModList"):ModList()
        local ok, err = pcall(calcs.mergeSkillInstanceMods, nil, list, inst)
        -- Skills that share a stat map or base mods with another (transfigured gems reuse the
        -- base gem's tables) get whichever skill PoB processed last as the source, which
        -- changes per run (Q30): name this skill instead.
        local mods = {}
        for i, m in ipairs(list) do
            local c = {}
            for k, v in pairs(m) do c[k] = v end
            if type(c.source) == "string" and c.source:match("^Skill:") then c.source = "Skill:" .. id end
            if type(c.value) == "table" and c.value.mod and type(c.value.mod.source) == "string" then
                local v = {}
                for k, x in pairs(c.value) do v[k] = x end
                local inner = {}
                for k, x in pairs(c.value.mod) do inner[k] = x end
                inner.source = "Skill:" .. id
                v.mod = inner
                c.value = v
            end
            mods[i] = c
        end
        table.sort(mods, function(a, b) return key(a) < key(b) end)
        local stats = ok and calcLib.buildSkillInstanceStats(inst, ge) or {}
        cases[#cases + 1] = { id = id, level = c[1], quality = c[2], finalLevel = inst.level,
            stats = stats, mods = mods, error = not ok and tostring(err) or nil }
    end
end
return { cases = cases }
"##;

/// Every active skill built by `calcs.createActiveSkill` and `calcs.buildActiveSkillModList`
/// at level 20 without supports, in a new build (unarmed Scion): skill types and flags, the
/// mod config, the skill's own mods, skill data, buffs and minion.
fn export_active_skills(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("active skills fixture", ACTIVE_SKILLS_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  active skills fixture: {} skills", v["skills"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/active_skills.json.gz".into(), v)])
}

const ACTIVE_SKILLS_LUA: &str = r##"
newBuild()
local calcs = build.calcsTab.calcs
local function ser(v)
    if type(v) ~= "table" then return tostring(v) end
    local ks = {}
    for k in pairs(v) do ks[#ks + 1] = k end
    table.sort(ks, function(a, b) return tostring(a) < tostring(b) end)
    local parts = {}
    for _, k in ipairs(ks) do parts[#parts + 1] = tostring(k) .. "=" .. ser(v[k]) end
    return "{" .. table.concat(parts, ",") .. "}"
end
-- Skill mods come in `pairs` order over stats (Q27); sort by contents, and give each mod the
-- skill's own source (Q30).
local function sortedMods(list, id)
    local out = {}
    for i, m in ipairs(list) do
        local c = {}
        for k, v in pairs(m) do c[k] = v end
        if type(c.source) == "string" and c.source:match("^Skill:") then c.source = "Skill:" .. id end
        out[i] = c
    end
    table.sort(out, function(a, b) return ser(a) < ser(b) end)
    return out
end
local typeName = {}
for name, v in pairs(SkillType) do typeName[v] = name end
local gemFor = {}
for gemId, gem in pairs(data.gems) do
    if not gemFor[gem.grantedEffectId] or gemId < gemFor[gem.grantedEffectId] then gemFor[gem.grantedEffectId] = gemId end
end
local ids = {}
for id, ge in pairs(data.skills) do
    if not ge.support and next(ge.levels) then ids[#ids + 1] = id end
end
table.sort(ids)
local skills = {}
for _, id in ipairs(ids) do
    local env = calcs.initEnv(build, "MAIN")
    local ge = data.skills[id]
    local gemData = gemFor[id] and data.gems[gemFor[id]]
    local src = { level = 20, quality = 0, enabled = true }
    local effect = { grantedEffect = ge, level = 20, quality = 0, srcInstance = src, gemData = gemData }
    local ok, err = pcall(function()
        local skill = calcs.createActiveSkill(effect, {}, env.player)
        calcs.buildActiveSkillModList(env, skill)
        local types, flags, data = {}, {}, {}
        for k, v in pairs(skill.skillTypes) do if v then types[#types + 1] = typeName[k] or tostring(k) end end
        table.sort(types)
        for k, v in pairs(skill.skillFlags) do if v then flags[#flags + 1] = k end end
        table.sort(flags)
        for k, v in pairs(skill.skillData) do if type(v) ~= "table" then data[k] = v end end
        local buffs = {}
        for i, b in ipairs(skill.buffList) do
            buffs[i] = { type = b.type, name = b.name, mods = sortedMods(b.modList, id) }
        end
        -- Buffs are made in mod order, which follows the run-dependent stat order (Q27).
        table.sort(buffs, function(a, b) return a.type .. "|" .. a.name < b.type .. "|" .. b.name end)
        skills[#skills + 1] = { id = id, skillTypes = types, skillFlags = flags,
            cfgFlags = skill.skillCfg and skill.skillCfg.flags, cfgKeywordFlags = skill.skillCfg and skill.skillCfg.keywordFlags,
            skillName = skill.skillCfg and skill.skillCfg.skillName, weapon1Flags = skill.weapon1Flags,
            weapon2Flags = skill.weapon2Flags, disableReason = skill.disableReason,
            level = effect.level, skillData = data, mods = sortedMods(skill.skillModList or {}, id), buffs = buffs,
            minion = skill.minion and { type = skill.minion.type, level = skill.minion.level } or nil }
    end)
    if not ok then skills[#skills + 1] = { id = id, error = tostring(err) } end
end
return { skills = skills }
"##;

/// Every active skill (level 20, no supports) as the main skill of a new build, calculated in
/// full: the outputs of the offence code ported so far, so its skill-type paths (projectiles,
/// area, totems, traps, mines, cooldowns) are checked across all skills.
fn export_offence_skills(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{OFFENCE_PRELUDE_LUA}{OFFENCE_SKILLS_LUA}");
    let raw: Table = vm.eval("offence skills fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  offence skills fixture: {} skills", v["skills"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/offence_skills.json.gz".into(), v)])
}

/// What `offence_skills` and `offence_supports` share: the outputs to keep, the Lua skill
/// functions to note, gem lookups, and `calcMain` (calculate a skill as the main skill).
const OFFENCE_PRELUDE_LUA: &str = r##"
newBuild()
local calcs = build.calcsTab.calcs
-- The outputs of the offence code ported so far (CalcOffence.lua up to "Skill duration").
local KEYS = {
    "ActiveTrapLimit", "ActiveMineLimit", "Repeats", "RepeatCount", "WeaponRange", "WeaponRangeMetre",
    "StrikeTargets", "ChainMax", "Chain", "ChainRemaining", "ProjectileCount", "BounceCount",
    "SplitCount", "ForkCountMax", "ForkedCount", "ForkRemaining", "PierceCount", "PiercedCount",
    "ProjectileSpeedMod", "ActiveTotemLimit", "AreaOfEffectMod", "AreaOfEffectRadius",
    "AreaOfEffectRadiusMetres", "AreaOfEffectModSecondary", "AreaOfEffectRadiusSecondary",
    "AreaOfEffectRadiusSecondaryMetres", "AreaOfEffectModTertiary", "AreaOfEffectRadiusTertiary",
    "AreaOfEffectRadiusTertiaryMetres", "SpeedModTertiary", "AuraEffectMod", "LifeReservedMod",
    "ManaReservedMod", "CurseEffectMod", "WarcryEffectMod", "LinkEffectMod", "HeraldBuffEffectMod",
    "TrapThrowingSpeed", "TrapThrowCount", "TrapThrowingTime", "TrapCooldown", "TrapTriggerRadius",
    "TrapTriggerRadiusMetre", "Cooldown", "StoredUses", "MineLayingSpeed", "MineThrowCount",
    "MineLayingTime", "MineDetonationRadius", "MineDetonationRadiusMetre", "MineAuraRadius",
    "MineAuraRadiusMetre", "TotemPlacementSpeed", "TotemPlacementTime", "TotemsSummoned",
    "TotemLife", "TotemLifeMod", "TotemEnergyShield", "TotemBlockChance", "TotemArmour",
    "WarcryCastTime", "CorpseLevel", "BaseCorpseLife", "CorpseLifeInc", "CorpseLife",
    "SealCooldown", "SealMax", "TimeMaxSeals",
    -- From "Skill duration" to the hands merged after the hit rate.
    "DurationMod", "Duration", "DurationSecondary", "DurationTertiary", "AuraDuration",
    "ReserveDuration", "SoulGainPreventionDuration", "TotemDurationMod", "TotemDuration",
    "ImpaleDurationMod", "ImpaleDuration", "DurationUptime", "DurationSecondaryUptime",
    "DurationTertiaryUptime", "AuraDurationUptime", "ManaCostRaw",
    "Accuracy", "AccuracyHitChance", "enemyBlockChance", "HitChance", "Time", "Speed",
    "TriggerTime", "CastRate", "TotemActionSpeed", "HitTime", "HitSpeed", "BrandTicks",
    "SustainableTrauma", "enemyHasSpellBlock",
    -- The damage passes: warcries, exerts, Pacts, Ruthless, Fist of War, crits, hit damage,
    -- leech instances, gain on hit and DPS.
    "QuantityMultiplier", "OffensiveWarcryEffect", "MaxOffensiveWarcryEffect",
    "TheoreticalOffensiveWarcryEffect", "TheoreticalMaxOffensiveWarcryEffect", "RallyingHitEffect",
    "AilmentWarcryEffect", "GlobalWarcryUptimeRatio", "ExertedAttackUptimeRatio",
    "CreateWarcryOffensiveCalcSection", "IntimidatingAvgDmg", "IntimidatingHitEffect",
    "IntimidatingMaxHitEffect", "RallyingAvgDmg", "RallyingMaxHitEffect", "ExertedAttackAvgDmg",
    "ExertedAttackHitEffect", "ExertedAttackMaxHitEffect", "ExertedAttackUptimeRatioCalculated",
    "CreatePactOffensiveCalcSection", "BeidatAdditionalProjectiles", "BeidatAdditionalBeamChains",
    "ChainMaxString", "BeidatAdditionalCascades", "KtashSoulRefundChance",
    "RuthlessBlowHitEffect", "RuthlessBlowAilmentEffect", "FistOfWarDamageEffect",
    "RuthlessBlowMaxCount", "RuthlessBlowChance", "RuthlessBlowHitMultiplier",
    "RuthlessBlowAilmentMultiplier", "FistOfWarCooldown", "FistOfWarDamageMultiplier",
    "FistOfWarUptimeRatio", "AvgFistOfWarDamage", "AvgFistOfWarDamageEffect",
    "MaxFistOfWarDamageEffect", "PreEffectiveCritChance", "CritChance", "CritMultiplier",
    "BonusCritDotMultiplier", "CritEffect", "PreBifurcateCritChance", "CritBifurcates",
    "ScaledDamageEffect", "TripleDamageChanceOnCrit", "TripleDamageChance", "TripleDamageEffect",
    "DoubleDamageChanceOnCrit", "DoubleDamageChance", "DoubleDamageEffect", "CullPercent",
    "CullMultiplier", "ReservationDpsMultiplier", "allMult", "DamageRolls", "CritDamageRolls",
    "impaleStoredHitAvg", "TotalMin", "TotalMax", "AverageHit", "AverageHitToMonsterLifePercentage",
    "AverageDamage", "AverageBurstHits", "AverageBurstDamage", "ShowBurst", "TotalDPS",
    "PvpAverageHit", "PvpAverageDamage", "PvpTotalDPS", "EnemyLifeRegen", "EnemyManaRegen",
    "EnemyEnergyShieldRegen",
}
for _, cry in ipairs({ "AncestralCry", "InfernalCry", "IntimidatingCry", "RallyingCry", "SeismicCry", "BattleMageCry" }) do
    for _, suffix in ipairs({ "Duration", "Cooldown", "CastTime", "Calculated" }) do
        KEYS[#KEYS + 1] = cry .. suffix
    end
end
for _, cry in ipairs({ "Ancestral", "Infernal", "Intimidating", "Rallying", "Seismic", "Battlemage" }) do
    KEYS[#KEYS + 1] = cry .. "UpTimeRatio"
end
for _, cry in ipairs({ "Ancestral", "Infernal", "Intimidating", "Rallying", "Seismic", "BattleCry" }) do
    KEYS[#KEYS + 1] = cry .. "ExertsCount"
end
for _, pact in ipairs({ "Beidat", "Ghorr", "Ktash", "Lycia" }) do
    for _, k in ipairs({ "PactOf" .. pact .. "Cooldown", "PactOf" .. pact .. "CastTime",
        "PactOf" .. pact .. "Calculated", pact .. "EmpoweredCount", pact .. "UpTimeRatio" }) do
        KEYS[#KEYS + 1] = k
    end
end
for _, t in ipairs({ "Physical", "Lightning", "Cold", "Fire", "Chaos" }) do
    for _, suffix in ipairs({ "MinBase", "MaxBase", "CritAverage", "HitAverage" }) do
        KEYS[#KEYS + 1] = t .. suffix
    end
end
for _, resource in ipairs({ "Life", "EnergyShield", "Mana" }) do
    for _, suffix in ipairs({ "Leech", "LeechInstant", "LeechInstantProportion", "LeechDuration",
        "LeechInstances", "LeechInstantRate", "OnHit", "OnHitRate", "OnKill",
        "LeechInstanceRate", "LeechRate", "LeechPerHit", "LeechGainRate", "LeechGainPerHit" }) do
        KEYS[#KEYS + 1] = resource .. suffix
    end
end
-- Ailments, knockback, stun and impale. Caustic and burning ground are left out: the skill
-- damage over time code after the ailments also sets them.
for _, ailment in ipairs({ "Bleed", "Poison", "Ignite", "Chill", "Freeze", "Shock", "Scorch", "Brittle", "Sap" }) do
    for _, suffix in ipairs({ "ChanceOnHit", "ChanceOnCrit", "Chance", "Duration", "EffectMod" }) do
        KEYS[#KEYS + 1] = ailment .. suffix
    end
end
for _, t in ipairs({ "Physical", "Lightning", "Cold", "Fire", "Chaos" }) do
    for _, ailment in ipairs({ "Bleed", "Poison", "Ignite" }) do
        KEYS[#KEYS + 1] = ailment .. t .. "Min"
        KEYS[#KEYS + 1] = ailment .. t .. "Max"
    end
end
for _, k in ipairs({
    "ChaosPoisonChance", "KnockbackChanceOnHit", "KnockbackChanceOnCrit", "KnockbackChance",
    "KnockbackDistance", "ImpaleChance", "ImpaleChanceOnCrit", "BleedStacksMax",
    "BleedStackPotential", "BleedRollAverage", "CritBleedDotMulti", "BleedDotMulti",
    "BleedEffMult", "BaseBleedDPS", "BleedDPS", "BleedStacks", "BleedDamage", "CritPoisonDotMulti",
    "PoisonDotMulti", "PoisonEffMult", "PoisonStacks", "PoisonDPS", "PoisonDamage",
    "TotalPoisonAverageDamage", "TotalPoisonDPS",
    "IgniteChancePerHit", "IgniteStacksMax", "IgniteStackPotential", "IgniteRollAverage",
    "CritIgniteDotMulti", "IgniteDotMulti", "IgniteTotalMin", "IgniteTotalMax", "IgniteEffMult",
    "IgniteDPS", "IgniteDamage", "TotalIgniteDPS",
    "ChillDurationMod", "ChillSourceEffect", "FreezeDurationMod", "EnemyStunThresholdMod",
    "EnemyStunDuration", "ImpaleStacksMax", "ImpaleStacks", "ImpaleStoredDamage", "ImpaleModifier",
}) do
    KEYS[#KEYS + 1] = k
end
-- Costs, upfront and per second. `ManaCostPayablePool` is left out until skills reserve mana
-- (perform's reservation).
for _, resource in ipairs({ "Mana", "Life", "ES", "Soul", "Rage", "ManaPercent", "LifePercent" }) do
    KEYS[#KEYS + 1] = resource .. "Cost"
    KEYS[#KEYS + 1] = resource .. "HasCost"
    KEYS[#KEYS + 1] = resource .. "PerSecondCost"
    KEYS[#KEYS + 1] = resource .. "PerSecondHasCost"
end
for _, resource in ipairs({ "ESPercent" }) do
    KEYS[#KEYS + 1] = resource .. "PerSecondCost"
    KEYS[#KEYS + 1] = resource .. "PerSecondHasCost"
end
-- The end of offence: decay, skill damage over time, ground effects, self hits, combined DPS.
for _, t in ipairs({ "Physical", "Lightning", "Cold", "Fire", "Chaos" }) do
    KEYS[#KEYS + 1] = t .. "Dot"
    KEYS[#KEYS + 1] = t .. "DotEffMult"
end
for _, k in ipairs({
    "DecayDPS", "DecayEffMult", "DecayDuration", "TotalDotInstance", "TotalDot",
    "TotalDotCalcSection", "BurningGroundDPS", "BurningGroundFromIgnite", "CausticGroundDPS",
    "CausticGroundFromPoison", "CorruptingBloodDPS", "SelfHitDamage", "CombinedDPS", "CombinedAvg",
    "CombinedAvgToMonsterLife", "WithDotDPS", "WithPoisonDPS", "WithIgniteDPS", "WithBleedDPS",
    "WithImpaleDPS", "ImpaleDPS", "TotalDotDPS", "showTotalDotDPS", "CullingDPS", "ReservationDPS",
    -- Set by Forbidden Rite's Lua function; kept to pin that it never reaches SelfHitDamage.
    "FRDamageTaken",
    -- Set by other skills' Lua functions.
    "OverlapChance", "SmallExplosionsPerTrap", "AverageActiveTraps", "WavePulseRate",
    "PulsesPerTrap", "NormalHitsPerCast", "SkillDPSMultiplier", "KineticFusilladeAvgMoreMult",
    "KineticFusilladeMaxEffectiveAPS", "MaxExplosiveArrowFuseCalculated", "ExplodeChance",
}) do
    KEYS[#KEYS + 1] = k
end
-- The skill functions written in Lua that offence runs (the port has each by hand).
local FUNCS = { "initialFunc", "preSkillTypeFunc", "preDamageFunc", "postCritFunc", "preDotFunc", "explosiveArrowFunc" }
local gemFor = {}
for gemId, gem in pairs(data.gems) do
    if not gemFor[gem.grantedEffectId] or gemId < gemFor[gem.grantedEffectId] then gemFor[gem.grantedEffectId] = gemId end
end
-- A level 20 skill effect for a skill id, from its gem when it has one.
local function effectFor(id)
    local gemData = gemFor[id] and data.gems[gemFor[id]]
    local src = { level = 20, quality = 0, enabled = true }
    return { grantedEffect = data.skills[id], level = 20, quality = 0, srcInstance = src, gemData = gemData }
end
-- The Lua skill functions a skill has.
local function funcsOf(ge)
    local funcs = {}
    for _, f in ipairs(FUNCS) do if ge[f] then funcs[#funcs + 1] = f end end
    return funcs
end
-- The recorded outputs of an output table: the keys above, and each hand's.
local function keep(output)
    local out = {}
    for _, k in ipairs(KEYS) do
        local v = output[k]
        if type(v) == "number" or type(v) == "boolean" then out[k] = v end
        -- Attacks keep each hand's values too, as "MainHand.<key>" and "OffHand.<key>".
        for _, hand in ipairs({ "MainHand", "OffHand" }) do
            local t = output[hand]
            local hv = t and t[k]
            if type(hv) == "number" or type(hv) == "boolean" then out[hand .. "." .. k] = hv end
        end
    end
    return out
end
-- Makes `skill` the main and only skill of `env`, runs `perform`, and returns the recorded
-- outputs, whether `calcs.triggers` changed the skill's trigger data, and the recorded outputs
-- of the skill's minion (if it has one).
local function calcMain(env, skill)
    env.player.mainSkill = skill
    env.player.activeSkillList = { skill }
    -- What `calcs.triggers` (run inside `perform`, not ported yet) may change.
    local TRIGGER_DATA = { "triggered", "triggerRate", "triggerTime", "hitTimeOverride", "hitTimeMultiplier" }
    local before = {}
    for _, k in ipairs(TRIGGER_DATA) do before[k] = skill.skillData[k] end
    local triggers = false
    local function compare()
        for _, k in ipairs(TRIGGER_DATA) do
            if skill.skillData[k] ~= before[k] then triggers = true end
        end
    end
    -- Compared when offence starts on the skill, after `calcs.triggers`: the skill's own Lua
    -- functions inside offence also set `hitTimeOverride` and the like.
    local offence, compared = calcs.offence, false
    calcs.offence = function(e, actor, activeSkill)
        if activeSkill == skill and not compared then
            compared = true
            compare()
        end
        return offence(e, actor, activeSkill)
    end
    local ok, err = pcall(calcs.perform, env)
    calcs.offence = offence
    if not ok then error(err, 0) end
    if not compared then compare() end
    return keep(env.player.output), triggers, env.minion and keep(env.minion.output) or nil
end
"##;

const OFFENCE_SKILLS_LUA: &str = r##"
local ids = {}
for id, ge in pairs(data.skills) do
    if not ge.support and next(ge.levels) then ids[#ids + 1] = id end
end
table.sort(ids)
local skills = {}
for _, id in ipairs(ids) do
    local ge = data.skills[id]
    local funcs = funcsOf(ge)
    local ok, err = pcall(function()
        local env = calcs.initEnv(build, "MAIN")
        local skill = calcs.createActiveSkill(effectFor(id), {}, env.player)
        calcs.buildActiveSkillModList(env, skill)
        local out, triggers, minionOut = calcMain(env, skill)
        skills[#skills + 1] = { id = id, funcs = funcs, disabled = skill.skillFlags.disable or nil,
            buffs = skill.buffList[1] ~= nil, triggers = triggers, minion = skill.minion ~= nil,
            output = out, minionOutput = minionOut }
    end)
    if not ok then skills[#skills + 1] = { id = id, funcs = funcs, error = tostring(err) } end
end
return { skills = skills }
"##;

/// Every support gem's skill (level 20) on an active skill it supports, as the main skill of a
/// new build, calculated in full: the same outputs as `offence_skills`. The active skill is the
/// first of a list of common skills that the support applies to, or else the first skill in id
/// order that it applies to.
fn export_offence_supports(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{OFFENCE_PRELUDE_LUA}{OFFENCE_SUPPORTS_LUA}");
    let raw: Table = vm.eval("offence supports fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  offence supports fixture: {} supports", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/offence_supports.json.gz".into(), v)])
}

const OFFENCE_SUPPORTS_LUA: &str = r##"
-- Common skills of each kind, tried first: spells, attacks (unarmed), channelling, damage over
-- time, traps, mines, totems, curses, warcries, auras and minions.
local REPRESENTATIVES = {
    "Fireball", "Arc", "FreezingPulse", "Firestorm", "Melee", "DoubleStrike", "Cyclone",
    "Blight", "Contagion", "BearTrap", "IceNova", "ColdSnap", "Vulnerability", "EnduringCry",
    "Clarity", "RaiseZombie",
}
local actives = {}
for id, ge in pairs(data.skills) do
    if not ge.support and next(ge.levels) then actives[#actives + 1] = id end
end
table.sort(actives)
local candidates = {}
for _, id in ipairs(REPRESENTATIVES) do
    if data.skills[id] then candidates[#candidates + 1] = id end
end
for _, id in ipairs(actives) do candidates[#candidates + 1] = id end
local supports = {}
for id, ge in pairs(data.skills) do
    if ge.support and next(ge.levels) then supports[#supports + 1] = id end
end
table.sort(supports)
local probeEnv = calcs.initEnv(build, "MAIN")
local cases = {}
for _, sid in ipairs(supports) do
    -- The first candidate whose active skill takes the support.
    local active
    for _, id in ipairs(candidates) do
        local ok, skill = pcall(calcs.createActiveSkill, effectFor(id), { effectFor(sid) }, probeEnv.player)
        if ok and skill.effectList[2] then
            active = id
            break
        end
    end
    if active then
        local funcs = funcsOf(data.skills[active])
        for _, f in ipairs(funcsOf(data.skills[sid])) do funcs[#funcs + 1] = "support " .. f end
        local ok, err = pcall(function()
            local env = calcs.initEnv(build, "MAIN")
            local skill = calcs.createActiveSkill(effectFor(active), { effectFor(sid) }, env.player)
            calcs.buildActiveSkillModList(env, skill)
            local out, triggers, minionOut = calcMain(env, skill)
            cases[#cases + 1] = { support = sid, active = active, funcs = funcs,
                disabled = skill.skillFlags.disable or nil, buffs = skill.buffList[1] ~= nil,
                triggers = triggers, minion = skill.minion ~= nil, output = out,
                minionOutput = minionOut }
        end)
        if not ok then cases[#cases + 1] = { support = sid, active = active, funcs = funcs, error = tostring(err) } end
    end
end
return { cases = cases }
"##;

/// Every active skill with a Lua skill function, once per skill part, as the main skill of a
/// new build holding a weapon the skill can use (the first of a few bases where the skill isn't
/// disabled): the same outputs as `offence_skills`. The bases' build XML goes into the fixture
/// too, so the test loads the same builds.
fn export_offence_parts(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{OFFENCE_PRELUDE_LUA}{OFFENCE_PARTS_LUA}");
    let raw: Table = vm.eval("offence parts fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  offence parts fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/offence_parts.json.gz".into(), v)])
}

const OFFENCE_PARTS_LUA: &str = r##"
local function weapon(base)
    return "Rarity: RARE\nTest Weapon\n" .. base .. "\nImplicits: 0\nAdds 10 to 25 Physical Damage"
end
local BASES = {
    { name = "Unarmed" },
    { name = "Bow", item = weapon("Crude Bow") },
    { name = "Wand", item = weapon("Driftwood Wand") },
    { name = "One Handed Sword", item = weapon("Rusted Sword") },
    { name = "Two Handed Axe", item = weapon("Stone Axe") },
}
local ids = {}
for id, ge in pairs(data.skills) do
    if not ge.support and next(ge.levels) and next(funcsOf(ge)) then ids[#ids + 1] = id end
end
table.sort(ids)
-- A level 20 skill effect with a skill part.
local function effectWithPart(id, part)
    local effect = effectFor(id)
    effect.srcInstance.skillPart = part
    return effect
end
local bases, cases, done = {}, {}, {}
for b, base in ipairs(BASES) do
    newBuild()
    if base.item then
        local item = new("Item"):Item(base.item)
        item:NormaliseQuality()
        build.itemsTab:AddItem(item, true)
        build.itemsTab.slots["Weapon 1"]:SetSelItemId(item.id)
        build.itemsTab:PopulateSlots()
    end
    build.buildFlag = true
    runCallback("OnFrame")
    bases[b] = { name = base.name, xml = build:SaveDB("x") }
    for _, id in ipairs(ids) do
        local ge = data.skills[id]
        local ok, disabled = pcall(function()
            local env = calcs.initEnv(build, "MAIN")
            local skill = calcs.createActiveSkill(effectWithPart(id, 1), {}, env.player)
            calcs.buildActiveSkillModList(env, skill)
            return skill.skillFlags.disable
        end)
        -- The first base where the skill works, or the last one.
        if not done[id] and ((ok and not disabled) or b == #BASES) then
            done[id] = true
            local parts = ge.parts and #ge.parts > 1 and #ge.parts or 1
            for part = 1, parts do
                local ok, err = pcall(function()
                    local env = calcs.initEnv(build, "MAIN")
                    local skill = calcs.createActiveSkill(effectWithPart(id, part), {}, env.player)
                    calcs.buildActiveSkillModList(env, skill)
                    local out, triggers = calcMain(env, skill)
                    cases[#cases + 1] = { id = id, part = part, base = b, funcs = funcsOf(ge),
                        disabled = skill.skillFlags.disable or nil, buffs = skill.buffList[1] ~= nil,
                        triggers = triggers, minion = skill.minion ~= nil, output = out }
                end)
                if not ok then
                    cases[#cases + 1] = { id = id, part = part, base = b, funcs = funcsOf(ge), error = tostring(err) }
                end
            end
        end
    end
end
return { bases = bases, cases = cases }
"##;

/// PoB's calculated output tables (player and enemy, `MAIN` mode) for every committed build
/// file and a new build, plus the player's conditions. The parity target of the calc engine.
fn export_calc_output(vm: &UpstreamVm) -> Result<ExportedFiles> {
    // The committed builds, plus small builds made for the calc tests (their config tab's
    // custom modifiers reach calc paths the empty builds don't).
    let mut dirs = BUILD_LOAD_DIRS.to_vec();
    dirs.push("crates/pob-calc/tests/fixtures/builds");
    set_build_files_from(vm, &dirs)?;
    let raw: Table = vm.eval("calc output fixture", CALC_OUTPUT_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  calc output fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/calc_output.json.gz".into(), v)])
}

/// PoB's misc calculator (`calcs.getMiscCalculator`, which node power and item comparisons
/// use) on some calc test builds: the player's outputs with no override, a condition, a node
/// added, a node removed and an amulet swapped in.
fn export_calc_calculator(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("calc calculator fixture", CALC_CALCULATOR_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  calc calculator fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/calc_calculator.json.gz".into(), v)])
}

/// PoB's "Sort gems by DPS" (`GemSelectControl`'s sort cache) for gem slots of calc test
/// builds: the gems the picker offers, which supports fit, each calculated gem's DPS and
/// colour, and the sorted list.
fn export_gem_sort(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("gem sort fixture", GEM_SORT_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  gem sort fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/gem_sort.json.gz".into(), v)])
}

/// The item browser's "Sort by" a stat (`ItemDBControl:ListBuilder`) on some calc test builds:
/// each listed unique's power and the sorted list.
fn export_item_sort(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("item sort fixture", ITEM_SORT_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item sort fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/item_sort.json.gz".into(), v)])
}

const ITEM_SORT_LUA: &str = r##"
-- (build file, stat, search, slot choice): filters keep the slower builds' lists short.
local wanted = {
    { "09-items-shadow.xml", "CombinedDPS", "", 1 },
    { "66-full-dps-witch.xml", "FullDPS", "", 8 },
    { "10-jewels-witch.xml", "Life", "", 11 },
    { "11-flasks-ranger.xml", "TotalEHP", "", 12 },
    { "23-rf-templar.xml", "FireTakenHit", "resist", 1 },
    { "31-zombies-flasks-witch.xml", "MinionLife", "minion", 1 },
}
local cases, stats = {}, {}
for _, case in ipairs(wanted) do
    local found = false
    for _, file in ipairs(BUILD_FILES) do
        if file.name:match("([^/]+)$") == case[1] then
            found = true
            __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
            runCallback("OnFrame")
            local frames = 0
            while main.uniqueDB.loading do
                runCallback("OnFrame")
                frames = frames + 1
                assert(frames < 5000, "the unique list didn't load")
            end
            local control = build.itemsTab.controls.uniqueDB
            control:SetSortMode(case[2])
            assert(control.sortDetail.stat == case[2], "no such stat: " .. case[2])
            control.controls.search.buf = case[3]
            control.controls.slot.selIndex = case[4]
            -- The Items tab does this on every draw: sockets that aren't allocated don't count.
            build.itemsTab:UpdateSockets()
            -- `ListBuilder` yields now and then, so it runs in a coroutine to the end.
            local co = coroutine.create(function() control:ListBuilder() end)
            while coroutine.status(co) ~= "dead" do
                local ok, err = coroutine.resume(co)
                if not ok then error(err) end
            end
            local list = {}
            for i, item in ipairs(control.list) do
                local power = item.measuredPower
                -- JSON has no infinity: an item that fits nowhere has no power.
                list[i] = { name = item.name, power = power ~= -math.huge and power or nil }
            end
            cases[#cases + 1] = { file = file.name, stat = case[2], search = case[3], slot = case[4], list = list }
            if #stats == 0 then
                for i, s in ipairs(control.sortDropList) do stats[i] = s.label end
            end
        end
    end
    assert(found, "no build file " .. case[1])
end
return { stats = stats, cases = cases }
"##;

/// The stat differences in PoB's item tooltips (`ItemsTab:AddItemStatDifferences`) for the
/// items of some calc test builds and a few new ones, and which display stats PoB compares
/// with a percentage or counts as better when lower.
fn export_item_compare(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("item compare fixture", ITEM_COMPARE_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item compare fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/item_compare.json.gz".into(), v)])
}

/// The stat differences in PoB's passive tooltips (`PassiveTreeView:AddNodeTooltip`): every
/// allocated or granted node of some calc test builds, those up to two points away, and some
/// further away.
fn export_node_compare(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("node compare fixture", NODE_COMPARE_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  node compare fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/node_compare.json.gz".into(), v)])
}

const NODE_COMPARE_LUA: &str = r##"
local wanted = { ["06-passives-witch.xml"] = true, ["07-passives-duelist.xml"] = true,
    ["10-jewels-witch.xml"] = true, ["12-granted-witch.xml"] = true,
    ["31-zombies-flasks-witch.xml"] = true, ["66-full-dps-witch.xml"] = true }
-- The builds, and one again with another anoint, a passive whose loss shows in the stats.
local files = {}
for _, file in ipairs(BUILD_FILES) do
    if wanted[file.name:match("([^/]+)$")] then
        files[#files + 1] = file
        if file.name:match("12%-granted") then
            local from, to = "Allocates Whispers of Doom", "Allocates Constitution"
            local at, last = file.xml:find(from, 1, true)
            files[#files + 1] = { name = file.name, xml = file.xml:sub(1, at - 1) .. to .. file.xml:sub(last + 1),
                swap = { from, to }, grantedOnly = true }
        end
    end
end
local cases = {}
for _, file in ipairs(files) do
    do
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        -- PoB can't save the build it leaves here and says so in a popup. An open popup makes
        -- the tooltip take an allocated mastery for one whose effect is being chosen again.
        while main.popups[1] do main:ClosePopup() end
        local view = build.treeTab.viewer
        view.showStatDifferences = true
        local granted = build.calcsTab.mainEnv.grantedPassives
        local ids = {}
        for id, node in pairs(build.spec.nodes) do
            local start = node.type == "ClassStart" or node.type == "AscendClassStart"
            local socket = node.type == "Socket" and node.alloc
            local dist = node.path and node.pathDist or 1000
            local near = not file.grantedOnly and (node.alloc or dist <= 2 or (dist <= 8 and id % 7 == 0))
            if not start and not socket and (granted[id] or near) then
                ids[#ids + 1] = id
            end
        end
        table.sort(ids)
        for _, id in ipairs(ids) do
            local node = build.spec.nodes[id]
            local tooltip = new("Tooltip"):Tooltip()
            view:AddNodeTooltip(tooltip, node, build)
            -- The differences are between the node's own text and the tip on how to hide them.
            local out, on = {}, false
            for _, line in ipairs(tooltip.lines) do
                local text = line.text or ""
                if text:match("^%^7Allocating this") or text:match("^%^7Unallocating this")
                    or text:match("^%^7This node is granted") or text:match("^%^7No changes from") then on = true end
                if text:match("Tip: Press Ctrl%+D") then on = false end
                if on then out[#out + 1] = text end
            end
            -- The path to the node, or the nodes that depend on it, as ids.
            local path = {}
            for _, n in ipairs(node.alloc and node.depends or node.path or {}) do path[#path + 1] = n.id end
            if node.alloc then table.sort(path) end
            cases[#cases + 1] = { file = file.name, swap = file.swap, id = id, alloc = node.alloc and true or false,
                granted = granted[id] and true or false, path = path, lines = out }
        end
    end
end
return { cases = cases }
"##;

/// The stat differences in the tooltips of PoB's controls that change the build: a gem's
/// enabled box and quality, gems in the picker, config options, custom modifier groups and
/// the tree list.
fn export_change_compare(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("change compare fixture", CHANGE_COMPARE_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  change compare fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/change_compare.json.gz".into(), v)])
}

const CHANGE_COMPARE_LUA: &str = r##"
-- What to compare on each build; `tree` adds the tree of another build to its tree list.
local wanted = {
    { "01-armour-es-mom.xml", config = true },
    { "04-ailments-leech.xml", config = true },
    { "07-passives-duelist.xml", tree = "06-passives-witch.xml" },
    { "10-jewels-witch.xml", tree = "07-passives-duelist.xml" },
    { "13-gems-ranger.xml", gems = true },
    { "16-auras-templar.xml", gems = true, config = true },
    { "18-curses-witch.xml", gems = true },
    { "19-states-marauder.xml", config = true },
    { "31-zombies-flasks-witch.xml", gems = true, config = true, tree = "06-passives-witch.xml" },
    { "44-cast-on-crit-duelist.xml", gems = true },
    { "66-full-dps-witch.xml", gems = true, config = true, tree = "06-passives-witch.xml" },
}
local files = {}
for _, file in ipairs(BUILD_FILES) do files[file.name:match("([^/]+)$")] = file end
-- The lines from the comparison's header on; a tooltip's own text comes first.
local function linesOf(tooltip)
    local out, on = {}, false
    for _, line in ipairs(tooltip.lines) do
        local text = line.text or ""
        if text:match("^%^7%a+ .*will give you:") then on = true end
        -- The tree list goes on with the cost of switching and the tree's version.
        if text:match("Gold %^7required") or text:match("^%^7Game Version") then on = false end
        if on and text ~= "" then out[#out + 1] = text end
    end
    return out
end
local function newTooltip() return new("Tooltip"):Tooltip() end
local gemIds = {}
for id in pairs(data.gems) do gemIds[#gemIds + 1] = id end
table.sort(gemIds)
local cases = {}
for _, want in ipairs(wanted) do
    local file = files[want[1]]
    local xml, from = file.xml, nil
    if want.tree then
        from = files[want.tree].name
        local spec = files[want.tree].xml:match("<Spec .-</Spec>")
        local at = xml:find("</Tree>", 1, true)
        xml = xml:sub(1, at - 1) .. spec .. xml:sub(at)
    end
    __mainObject__.main:SetMode("BUILD", false, file.name, xml, true)
    runCallback("OnFrame")
    while main.popups[1] do main:ClosePopup() end
    local function add(kind, case, lines)
        case.file, case.tree, case.kind, case.lines = file.name, from, kind, lines
        cases[#cases + 1] = case
    end
    if want.tree then
        local tooltip = newTooltip()
        build.treeTab.controls.specSelect.tooltipFunc(tooltip, "HOVER", 2)
        add("tree", { index = 1 }, linesOf(tooltip))
    end
    if want.gems then
        -- The builds are saved on the Tree tab, where PoB always counts the full DPS; on the
        -- Skills tab it does so for a picked gem only when the picker sorts by it.
        build.viewMode = "SKILLS"
        local tab = build.skillsTab
        local calcFunc, calcBase = build.calcsTab:GetMiscCalculator(build)
        local useFullDPS = tab.sortGemsByDPSField == "FullDPS"
        for g, group in ipairs(tab.socketGroupList) do
            if not group.source then
                tab:SetDisplayGroup(group)
                for i in ipairs(group.gemList) do
                    local tooltip = newTooltip()
                    tab.gemSlots[i].enabled.tooltipFunc(tooltip)
                    add("toggleGem", { group = g - 1, gem = i - 1 }, linesOf(tooltip))
                    tooltip = newTooltip()
                    tab.gemSlots[i].quality.tooltipFunc(tooltip)
                    add("gemQuality", { group = g - 1, gem = i - 1 }, linesOf(tooltip))
                end
                -- Some gems in the first slot and in the empty one after the last gem.
                for _, i in ipairs({ 1, #group.gemList + 1 }) do
                    local ctrl = tab.gemSlots[i].nameSpec
                    for n = g + i, #gemIds, 41 do
                        local output = ctrl:CalcOutputWithThisGem(calcFunc, data.gems[gemIds[n]], useFullDPS)
                        local tooltip = newTooltip()
                        build:AddStatComparesToTooltip(tooltip, calcBase, output, "^7Selecting this gem will give you:")
                        add("gem", { group = g - 1, gem = i - 1, gemId = gemIds[n], fullDps = useFullDPS }, linesOf(tooltip))
                    end
                end
            end
        end
    end
    if want.config then
        local tab = build.configTab
        local vars = {}
        for var, control in pairs(tab.varControls) do vars[#vars + 1] = var end
        table.sort(vars)
        for _, var in ipairs(vars) do
            local control = tab.varControls[var]
            local class = control._className
            local input = tab.configSets[tab.activeConfigSetId].input
            if class == "CheckBoxControl" then
                local value, tooltip = not input[var], newTooltip()
                control.tooltipFunc(tooltip)
                add("config", { var = var, value = value }, linesOf(tooltip))
            elseif class == "DropDownControl" then
                for i, choice in ipairs(control.list) do
                    local value = type(choice) == "table" and choice.val or choice
                    if value ~= input[var] then
                        local tooltip = newTooltip()
                        control.tooltipFunc(tooltip, "HOVER", i, choice)
                        add("config", { var = var, value = value }, linesOf(tooltip))
                    end
                end
            end
        end
        for i, block in ipairs(tab.customModsBlockControls) do
            local tooltip = newTooltip()
            block.controls.enableCheck.tooltipFunc(tooltip)
            add("toggleModGroup", { index = i - 1 }, linesOf(tooltip))
        end
    end
end
return { cases = cases }
"##;

const ITEM_COMPARE_LUA: &str = r##"
local wanted = { ["08-items-marauder.xml"] = true, ["09-items-shadow.xml"] = true,
    ["10-jewels-witch.xml"] = true, ["11-flasks-ranger.xml"] = true,
    ["31-zombies-flasks-witch.xml"] = true, ["63-block-suppress-duelist.xml"] = true,
    ["66-full-dps-witch.xml"] = true, ["71-old-tree-ring-ranger.xml"] = true,
    ["76-lethal-pride-marauder.xml"] = true, ["80-two-timeless-ranger.xml"] = true,
    ["85-abyss-zorath-shadow.xml"] = true, ["86-flask-mods-ranger.xml"] = true,
    ["87-low-life-flasks-scion.xml"] = true, ["88-weapon-swap-shadow.xml"] = true }
-- Copies of the limited uniques that build 88 wears.
local limited = {
    "Rarity: UNIQUE\nThe Test Stone\nPrismatic Jewel\nLimited to: 1\nImplicits: 0\n9% increased maximum Life",
    "Rarity: UNIQUE\nKaom's Way\nCoral Ring\nLimited to: 1\nImplicits: 0\n+60 to maximum Life",
}
-- Jewels that change the tree, for builds that have one.
local treeJewels = {
    "Rarity: UNIQUE\nElegant Hubris\nTimeless Jewel\nLimited to: 1 Historic\nRadius: Large\nImplicits: 0\nCommissioned 81000 coins to commemorate Caspiro\nPassives in radius are Conquered by the Eternal Empire\nHistoric",
    "Rarity: UNIQUE\nIntuitive Leap\nViridian Jewel\nRadius: Small\nImplicits: 0\nPassives in Radius can be Allocated without being connected to your tree",
}
-- Items that aren't in the build.
local newItems = {
    "Rarity: RARE\nTest Bow\nImperial Bow\nImplicits: 0\nAdds 20 to 60 Physical Damage",
    "Rarity: RARE\nTest Staff\nJudgement Staff\nImplicits: 0\n80% increased Spell Damage",
    "Rarity: RARE\nTest Wand\nImbued Wand\nImplicits: 0\n60% increased Spell Damage",
    "Rarity: RARE\nTest Shield\nTitanium Spirit Shield\nImplicits: 0\n+80 to maximum Life",
    "Rarity: RARE\nTest Loop\nRuby Ring\nImplicits: 0\n+50 to maximum Life\n+20% to Fire Resistance",
    "Rarity: RARE\nTest Charm\nLapis Amulet\nImplicits: 0\n+30 to Intelligence\n20% increased Spell Damage",
    "Rarity: RARE\nTest Eye\nMurderous Eye Jewel\nImplicits: 0\n+30 to maximum Life",
    "Rarity: RARE\nTest Gem\nCobalt Jewel\nImplicits: 0\n7% increased maximum Life",
    "Rarity: UNIQUE\nGoldrim\nLeather Cap\nImplicits: 0\n+35% to all Elemental Resistances",
    "Rarity: MAGIC\nChemist's Granite Flask of the Owl\nImplicits: 0",
    "Rarity: NORMAL\nAshbark Tincture\nImplicits: 0",
}
-- Flasks and tinctures for the "Effective flask stats" lines: life, mana, hybrid, utility and
-- iron flasks, instant and partly instant ones, more recovery afterwards, an effect that stays
-- at full life, local effect and charge mods.
local flasks = {
    "Rarity: MAGIC\nDivine Life Flask\nQuality: +20\nImplicits: 0",
    "Rarity: MAGIC\nDivine Life Flask\nImplicits: 0\nInstant Recovery\n66% reduced Amount Recovered",
    "Rarity: MAGIC\nDivine Life Flask\nImplicits: 0\n50% of Recovery applied Instantly\n25% increased Charge Recovery",
    "Rarity: MAGIC\nEternal Life Flask\nImplicits: 0\nRecover an additional 40% of Flask's Life Recovery Amount over 10 seconds if used while not on Full Life",
    "Rarity: MAGIC\nEternal Life Flask\nImplicits: 0\nInstant Recovery\nRecover an additional 40% of Flask's Life Recovery Amount over 10 seconds if used while not on Full Life",
    "Rarity: MAGIC\nEternal Life Flask\nImplicits: 0\n50% of Recovery applied Instantly\nRecover an additional 40% of Flask's Life Recovery Amount over 10 seconds if used while not on Full Life",
    "Rarity: MAGIC\nDivine Life Flask\nImplicits: 0\nEffect is not removed when Unreserved Life is Filled",
    "Rarity: MAGIC\nDivine Mana Flask\nImplicits: 0\n30% reduced Charges per use",
    "Rarity: MAGIC\nDivine Mana Flask\nImplicits: 0\nInstant Recovery",
    "Rarity: MAGIC\nEternal Mana Flask\nImplicits: 0\nEffect is not removed when Unreserved Mana is Filled\n20% increased Charge Recovery",
    "Rarity: MAGIC\nHallowed Hybrid Flask\nImplicits: 0\n20% increased Amount Recovered",
    "Rarity: MAGIC\nIron Flask\nImplicits: 0\n25% increased effect",
    "Rarity: MAGIC\nQuartz Flask\nQuality: +20\nImplicits: 0\n+30 to Maximum Charges",
    "Rarity: UNIQUE\nRumi's Concoction\nGranite Flask\nImplicits: 0\n+14% Chance to Block Attack Damage during Effect",
    "Rarity: MAGIC\nPrismatic Tincture\nQuality: +20\nImplicits: 0",
    "Rarity: MAGIC\nAshbark Tincture\nImplicits: 0\n20% increased effect\n25% reduced Mana Burn rate\n30% increased Cooldown Recovery Rate",
}
-- The stat differences for an item.
local function lines(tab, item, slot)
    local tooltip = new("Tooltip"):Tooltip()
    tab:AddItemStatDifferences(tooltip, item, item.base, slot)
    local out = {}
    for _, line in ipairs(tooltip.lines) do out[#out + 1] = line.text end
    return out
end
local cases = {}
for _, file in ipairs(BUILD_FILES) do
    if wanted[file.name:match("([^/]+)$")] then
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        local tab = build.itemsTab
        -- With two timeless jewels over their limit, a comparison changes what the next one
        -- shows (which jewel is left out is kept on the items), so each starts afresh.
        local function fresh()
            if file.name:match("two%-timeless") then
                __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
                runCallback("OnFrame")
                tab = build.itemsTab
            end
        end
        for _, id in ipairs(tab.itemOrderList) do
            fresh()
            cases[#cases + 1] = { file = file.name, id = id, lines = lines(tab, tab.items[id]) }
        end
        for _, raw in ipairs(newItems) do
            fresh()
            local item = new("Item"):Item(raw)
            item:NormaliseQuality()
            item:BuildModList()
            cases[#cases + 1] = { file = file.name, item = raw, lines = lines(tab, item) }
        end
        local number = tonumber(file.name:match("([^/]+)$"):match("^%d+"))
        for _, raw in ipairs(number >= 71 and number <= 85 and treeJewels or {}) do
            fresh()
            local item = new("Item"):Item(raw)
            item:NormaliseQuality()
            item:BuildModList()
            cases[#cases + 1] = { file = file.name, item = raw, lines = lines(tab, item) }
        end
        for _, raw in ipairs(file.name:match("flask") and flasks or number == 88 and limited or {}) do
            local item = new("Item"):Item(raw)
            assert(item.base, raw)
            item:NormaliseQuality()
            item:BuildModList()
            cases[#cases + 1] = { file = file.name, item = raw, lines = lines(tab, item) }
        end
        -- With the pointer on a slot, only that slot is compared.
        for _, slot in ipairs(tab.orderedSlots) do
            local item = tab.items[slot.selItemId]
            if item and not slot.inactive and slot.slotName:match("^Ring") then
                cases[#cases + 1] = { file = file.name, id = item.id, slot = slot.slotName, lines = lines(tab, item, slot) }
            end
        end
    end
end
local function flags(list)
    local out = {}
    for _, s in ipairs(list) do
        if s.stat then
            out[#out + 1] = { stat = s.stat, percent = s.compPercent == true, lower = s.lowerIsBetter == true }
        end
    end
    return out
end
return { cases = cases, player = flags(build.displayStats), minion = flags(build.minionDisplayStats) }
"##;

const GEM_SORT_LUA: &str = r##"
-- (build file, socket group, gem slot, DPS field); a slot past the group's gems is the empty
-- slot a new gem goes in.
local wanted = {
    { "66-full-dps-witch.xml", 1, 3, "CombinedDPS" },
    { "66-full-dps-witch.xml", 1, 2, "FullDPS" },
    { "31-zombies-flasks-witch.xml", 1, 3, "CombinedDPS" },
    { "44-cast-on-crit-duelist.xml", 1, 5, "TotalDPS" },
}
local function plainId(key) return (key:gsub("^Default:", "")) end
-- PoB marks a skill as having a global effect only once it has read such a stat for it, so the
-- gems it calculates depend on what ran before. Reading every gem's stats first settles that.
for _, gem in pairs(data.gems) do
    local skill = gem.grantedEffect
    for _, stat in ipairs(skill.stats or {}) do local _ = skill.statMap[stat] end
    for _, stat in ipairs(skill.constantStats or {}) do local _ = skill.statMap[stat[1]] end
end
local cases = {}
for _, case in ipairs(wanted) do
    for _, file in ipairs(BUILD_FILES) do
        if file.name:match("([^/]+)$") == case[1] then
            __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
            runCallback("OnFrame")
            local tab = build.skillsTab
            tab.sortGemsByDPSField = case[4]
            tab:SetDisplayGroup(tab.socketGroupList[case[2]])
            local ctrl = tab.gemSlots[case[3]].nameSpec
            ctrl.sortCache = nil
            ctrl:UpdateSortCache()
            -- PoB lists the gems before it calculates them; `DPSBuilder` sorts that list again.
            ctrl:BuildList("")
            -- `DPSBuilder` yields now and then, so it runs in a coroutine to the end.
            local co = coroutine.create(function() ctrl:DPSBuilder() end)
            while coroutine.status(co) ~= "dead" do
                local ok, err = coroutine.resume(co)
                if not ok then error(err) end
            end
            ctrl:BuildList("")
            local cache = ctrl.sortCache
            local gems, canSupport, calculated, list = {}, {}, {}, {}
            for key in pairs(ctrl.gems) do gems[#gems + 1] = plainId(key) end
            table.sort(gems)
            for key in pairs(cache.canSupport) do canSupport[#canSupport + 1] = plainId(key) end
            table.sort(canSupport)
            for key, colour in pairs(cache.dpsColor) do
                if colour ~= "" then
                    calculated[#calculated + 1] = { id = plainId(key), dps = cache.dps[key], colour = colour }
                end
            end
            table.sort(calculated, function(a, b) return a.id < b.id end)
            for _, key in ipairs(ctrl.list) do list[#list + 1] = plainId(key) end
            cases[#cases + 1] = { file = file.name, group = case[2], slot = case[3], field = case[4],
                defaultLevel = tab.defaultGemLevel, defaultQuality = tab.defaultGemQuality or 0,
                baseDPS = cache.baseDPS, gems = gems, canSupport = canSupport, calculated = calculated,
                list = list }
        end
    end
end
return { cases = cases }
"##;

/// PoB's node power (`CalcsTab:PowerBuilder`, the tree's heat map and power report) on the calc
/// test builds with passive trees: each node's power with PoB's default (offence and defence)
/// and with one stat (life), for nodes up to two points away (the tree tab's depth limit), and
/// with life the cluster jewel notables' power (by name, as PoB's `clusterNodeMap` keys them).
fn export_node_power(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("node power fixture", NODE_POWER_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  node power fixture: {} runs", v["runs"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/node_power.json.gz".into(), v)])
}

const NODE_POWER_LUA: &str = r##"
local wanted = { ["06-passives-witch.xml"] = true, ["07-passives-duelist.xml"] = true,
    ["10-jewels-witch.xml"] = true }
local lifeStat
for _, s in ipairs(data.powerStatList) do if s.stat == "Life" then lifeStat = s end end
local runs = {}
for _, file in ipairs(BUILD_FILES) do
    local short = file.name:match("([^/]+)$")
    if wanted[short] then
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        for _, stat in ipairs({ { name = "offDef" }, { name = "Life", stat = lifeStat } }) do
            build.calcsTab.powerStat = stat.stat
            -- The tree tab's depth limit, which keeps the fixture (and the test) small.
            build.calcsTab.nodePowerMaxDepth = 2
            build.calcsTab:PowerBuilder()
            local nodes = {}
            local ids = {}
            for id in pairs(build.spec.nodes) do ids[#ids + 1] = id end
            table.sort(ids)
            for _, id in ipairs(ids) do
                local p = build.spec.nodes[id].power
                if p and next(p) then
                    local effects
                    if p.masteryEffects and next(p.masteryEffects) then
                        effects = {}
                        for eid, e in pairs(p.masteryEffects) do
                            effects[#effects + 1] = { effect = eid, singleStat = e.singleStat, pathPower = e.pathPower,
                                offence = e.offence, defence = e.defence }
                        end
                        table.sort(effects, function(a, b) return a.effect < b.effect end)
                    end
                    nodes[#nodes + 1] = { id = id, singleStat = p.singleStat, pathPower = p.pathPower,
                        offence = p.offence, defence = p.defence, distance = p.distance, masteryEffects = effects }
                end
            end
            -- The cluster jewel notables' power (for the power report), with a chosen stat only.
            local clusters
            if stat.stat then
                clusters = {}
                for name, node in pairs(build.spec.tree.clusterNodeMap) do
                    clusters[#clusters + 1] = { name = name, singleStat = node.power and node.power.singleStat }
                end
                table.sort(clusters, function(a, b) return a.name < b.name end)
            end
            local max = build.calcsTab.powerMax
            -- The power report, for a stat, by node id (PoB's order of equal powers varies).
            local report
            if stat.stat then
                report = {}
                for i, e in ipairs(build.treeTab:BuildPowerReportList(stat.stat)) do
                    report[i] = { id = e.id, name = e.name, type = e.type, power = e.power, powerStr = e.powerStr,
                        pathPower = e.pathPower, pathPowerStr = e.pathPowerStr, pathDist = e.pathDist,
                        allocated = e.allocated and true or false }
                end
                table.sort(report, function(a, b)
                    if a.id ~= b.id then return a.id < b.id end
                    return a.name < b.name
                end)
            end
            runs[#runs + 1] = { file = file.name, stat = stat.name, nodes = nodes, clusters = clusters, report = report,
                max = { singleStat = max.singleStat, offence = max.offence, defence = max.defence,
                    offencePerPoint = max.offencePerPoint, defencePerPoint = max.defencePerPoint } }
        end
    end
end
-- The stats the heat map offers, in order.
local stats = {}
for _, s in ipairs(data.powerStatList) do
    if not s.ignoreForNodes then
        stats[#stats + 1] = { stat = s.stat, label = s.label, negate = s.transform ~= nil }
    end
end
return { runs = runs, stats = stats }
"##;

const CALC_CALCULATOR_LUA: &str = r##"
local wanted = { ["06-passives-witch.xml"] = true, ["07-passives-duelist.xml"] = true,
    ["10-jewels-witch.xml"] = true, ["12-granted-witch.xml"] = true, ["31-zombies-flasks-witch.xml"] = true,
    ["44-cast-on-crit-duelist.xml"] = true, ["49-kitavas-thirst-witch.xml"] = true,
    ["58-saviour-duelist.xml"] = true, ["66-full-dps-witch.xml"] = true,
    ["63-block-suppress-duelist.xml"] = true, ["89-avenging-flame-marauder.xml"] = true }
local bow = "Rarity: RARE\nTest Bow\nImperial Bow\nImplicits: 1\n+30% to Global Critical Strike Multiplier\n"
    .. "Adds 20 to 60 Physical Damage"
local amulet = "Rarity: RARE\nTest Charm\nLapis Amulet\nImplicits: 0\n+30 to Intelligence\n+50 to maximum Life\n"
    .. "20% increased Spell Damage\n+20% to Fire Resistance"
local function plain(t)
    local out = {}
    for k, v in pairs(t or {}) do
        if type(v) ~= "table" and type(v) ~= "function" then out[k] = v end
    end
    return out
end
local cases = {}
for _, file in ipairs(BUILD_FILES) do
    local short = file.name:match("([^/]+)$")
    if wanted[short] then
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        local calcFunc = build.calcsTab:GetMiscCalculator()
        local spec = build.spec
        -- A node to add: the lowest id next to an allocated node that is a normal or notable
        -- passive outside the ascendancies; a node to remove: the highest allocated such one.
        local addId, removeId
        local ids = {}
        for id in pairs(spec.allocNodes) do ids[#ids + 1] = id end
        table.sort(ids)
        local function plainNode(node)
            return node and (node.type == "Normal" or node.type == "Notable") and not node.ascendancyName
        end
        for _, id in ipairs(ids) do
            local node = spec.nodes[id]
            if plainNode(node) then removeId = id end
            for _, other in ipairs(node.linked or {}) do
                if plainNode(other) and not spec.allocNodes[other.id] and (not addId or other.id < addId) then
                    addId = other.id
                end
            end
        end
        local item = new("Item"):Item(amulet)
        item:NormaliseQuality()
        local list = {
            { name = "none", override = {} },
            { name = "conditions", override = { conditions = { "Onslaught" } }, conditions = { "Onslaught" } },
            { name = "amulet", override = { repSlotName = "Amulet", repItem = item }, item = amulet },
        }
        if addId then
            list[#list + 1] = { name = "addNode", override = { addNodes = { [spec.nodes[addId]] = true } }, addNode = addId }
        end
        if removeId then
            list[#list + 1] = { name = "removeNode", override = { removeNodes = { [spec.nodes[removeId]] = true } }, removeNode = removeId }
        end
        -- A passive an item grants, removed: PoB checks granted passives by node id against a
        -- table keyed by node, so it stays.
        local granted = spec.tree.notableMap["whispers of doom"]
        if short == "12-granted-witch.xml" and granted then
            list[#list + 1] = { name = "removeGranted", override = { removeNodes = { [granted] = true } }, removeNode = granted.id }
        end
        -- A bow in the main hand next to a shield: PoB's two-handed check for bows reads a
        -- variable that is still nil, so the shield stays.
        if short == "63-block-suppress-duelist.xml" then
            local b = new("Item"):Item(bow)
            b:NormaliseQuality()
            list[#list + 1] = { name = "bow", override = { repSlotName = "Weapon 1", repItem = b }, item = bow, slot = "Weapon 1" }
        end
        for _, c in ipairs(list) do
            local output = calcFunc(c.override)
            cases[#cases + 1] = { file = file.name, case = c.name, conditions = c.conditions, item = c.item,
                slot = c.item and (c.slot or "Amulet"), addNode = c.addNode, removeNode = c.removeNode,
                player = plain(output) }
        end
    end
end
return { cases = cases }
"##;

const CALC_OUTPUT_LUA: &str = r##"
local function plain(t)
    local out = {}
    for k, v in pairs(t or {}) do
        if type(v) ~= "table" and type(v) ~= "function" then out[k] = v end
    end
    return out
end
local builds = {}
local files = { { name = "<new build>" } }
for _, f in ipairs(BUILD_FILES) do files[#files + 1] = f end
for _, file in ipairs(files) do
    if file.xml then
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
    else
        newBuild()
    end
    local env = build.calcsTab.mainEnv
    -- The sidebar's stat lines (`statBox.list`: height, label and value text with colour
    -- codes, alignment) and the warnings under it.
    local sidebar = {}
    for i, line in ipairs(build.controls.statBox.list) do
        sidebar[i] = { height = line.height, align = line.align, label = line[1], value = line[2] }
    end
    -- PoB adds the "You do not have enough <pool> to use: ..." lines by `pairs` over small
    -- tables, whose order LuaJIT varies from run to run (it randomises string hashes). Each
    -- run of such lines is sorted, so the fixture stays the same; other lines keep their order.
    local warnings = {}
    local function isCost(w) return w:match("^You do not have enough .* to use: ") ~= nil end
    local lines = build.controls.warnings.lines
    local i = 1
    while lines[i] do
        if isCost(lines[i]) then
            local run = {}
            while lines[i] and isCost(lines[i]) do run[#run + 1] = lines[i]; i = i + 1 end
            table.sort(run)
            for _, w in ipairs(run) do warnings[#warnings + 1] = w end
        else
            warnings[#warnings + 1] = lines[i]
            i = i + 1
        end
    end
    -- The Configuration tab's relevant options, by position in PoB's option list.
    local visibility = require("Modules.ConfigVisibility")
    local configShown = {}
    for i, varData in ipairs(require("Modules.ConfigOptions")) do
        if varData.var and visibility.isRelevantForBuild(varData, build) then
            configShown[#configShown + 1] = i
        end
    end
    -- The Calcs tab, from its own calculation (`calcsEnv`): per section whether it shows, and
    -- per subsection its summary and the shown rows' cell texts (`nil` for a hidden cell).
    local calcsTab = build.calcsTab
    local actor = calcsTab.calcsEnv.player
    local calcs = {}
    for i, section in ipairs(LoadModule("Modules/CalcSections")) do
        local first = section[5][1].data
        local s = { id = section[2],
            shown = calcsTab:CheckFlag({ flag = first.flag, notFlag = first.notFlag }) and true or false,
            subs = {} }
        for j, sub in ipairs(section[5]) do
            local rows = {}
            for k, row in ipairs(sub.data) do
                if calcsTab:CheckFlag(row) then
                    local cells = {}
                    for c, col in ipairs(row) do
                        if col.format and calcsTab:CheckFlag(col) then
                            cells[c] = formatCalcStr(col.format, actor, col)
                        else
                            cells[c] = false
                        end
                    end
                    rows[#rows + 1] = { row = k, cells = cells }
                end
            end
            s.subs[j] = { extra = sub.data.extra and formatCalcStr(sub.data.extra, actor) or nil,
                rows = rows }
        end
        calcs[i] = s
    end
    builds[#builds + 1] = { file = file.name, player = plain(env.player.output),
        enemy = plain(env.enemy.output), conditions = plain(env.player.modDB.conditions),
        mainSkill = env.player.mainSkill.activeEffect.grantedEffect.id,
        sidebar = sidebar, warnings = warnings, configShown = configShown, calcs = calcs,
        -- The main skill's minion: its output table and conditions, and its main skill.
        minion = env.minion and { output = plain(env.minion.output),
            conditions = plain(env.minion.modDB.conditions),
            mainSkill = env.minion.mainSkill and env.minion.mainSkill.activeEffect.grantedEffect.id } or nil }
end
return { builds = builds }
"##;

const BUILD_LOAD_LUA: &str = r##"
local function keys(t)
    local out = {}
    for k in pairs(t or {}) do out[#out + 1] = k end
    table.sort(out, function(a, b)
        if type(a) == type(b) and type(a) ~= "table" then return a < b end
        return tostring(a) < tostring(b)
    end)
    return out
end
local function strMap(t, f)
    local out = {}
    for _, k in ipairs(keys(t)) do out[tostring(k)] = f(t[k], k) end
    return out
end
local builds = {}
-- Calc setup changes the loaded state (it syncs socket groups for item-granted skills), so the
-- state is captured at the first calc pass, right after the loaders and their post-load steps.
local CalcsTab = common.classes.CalcsTab
local buildOutput = CalcsTab.BuildOutput
local dump
CalcsTab.BuildOutput = function(self, ...)
    if dump then dump(); dump = nil end
    return buildOutput(self, ...)
end
for _, file in ipairs(BUILD_FILES) do
    local r = { file = file.name }
    dump = function()
    local b = build
    local td = b.timelessData or {}
    r.build = {
        level = b.characterLevel, levelAutoMode = b.characterLevelAutoMode, targetVersion = b.targetVersion,
        viewMode = b.viewMode, bandit = b.bandit, pantheonMajorGod = b.pantheonMajorGod,
        pantheonMinorGod = b.pantheonMinorGod, mainSocketGroup = b.mainSocketGroup, spectres = b.spectreList,
        timeless = {
            jewelTypeId = td.jewelType and td.jewelType.id, conquerorTypeId = td.conquerorType and td.conquerorType.id,
            devotionVariant1 = td.devotionVariant1, devotionVariant2 = td.devotionVariant2,
            jewelSocketId = td.jewelSocket and td.jewelSocket.id,
            fallbackWeightModeIdx = td.fallbackWeightMode and td.fallbackWeightMode.idx,
            socketFilter = td.socketFilter, socketAllocate = td.socketAllocate,
            socketFilterDistance = td.socketFilterDistance, searchList = td.searchList,
            searchListFallback = td.searchListFallback,
        },
    }
    local specs = {}
    for i, spec in ipairs(b.treeTab.specList) do
        specs[i] = {
            title = spec.title, treeVersion = spec.treeVersion, classId = spec.curClassId,
            ascendClassId = spec.curAscendClassId, secondaryAscendClassId = spec.curSecondaryAscendClassId,
            clusterHashFormatVersion = spec.clusterHashFormatVersion,
            nodes = keys(spec.allocNodes),
            masteryEffects = strMap(spec.masterySelections, function(v) return v end),
            jewels = strMap(spec.jewels, function(v) return v end),
            overrides = strMap(spec.hashOverrides, function(v) return v.dn end),
        }
    end
    r.tree = { activeSpec = b.treeTab.activeSpec, specs = specs }
    local items = {}
    for _, id in ipairs(b.itemsTab.itemOrderList) do
        local item = b.itemsTab.items[id]
        items[#items + 1] = { id = id, variant = item.variant, variantAlt = item.variantAlt,
            variantAlt2 = item.variantAlt2, variantAlt3 = item.variantAlt3, variantAlt4 = item.variantAlt4,
            variantAlt5 = item.variantAlt5, raw = item:BuildRaw() }
    end
    local sets = {}
    for _, id in ipairs(b.itemsTab.itemSetOrderList) do
        local set = b.itemsTab.itemSets[id]
        local slots, socketURLs = {}, {}
        for _, k in ipairs(keys(set)) do
            local v = set[k]
            if type(k) == "string" and type(v) == "table" then
                if (v.selItemId or 0) ~= 0 or v.active or (v.pbURL or "") ~= "" then
                    slots[k] = { selItemId = v.selItemId, active = v.active, pbURL = v.pbURL }
                end
            elseif type(k) == "number" then
                socketURLs[tostring(k)] = v.pbURL
            end
        end
        sets[#sets + 1] = { id = set.id, title = set.title, useSecondWeaponSet = set.useSecondWeaponSet,
            slots = slots, socketURLs = socketURLs }
    end
    r.items = { items = items, activeItemSet = b.itemsTab.activeItemSetId, itemSets = sets,
        showStatDifferences = b.itemsTab.showStatDifferences }
    local skillSets = {}
    for _, id in ipairs(b.skillsTab.skillSetOrderList) do
        local set = b.skillsTab.skillSets[id]
        local groups = {}
        for gi, g in ipairs(set.socketGroupList) do
            local gems = {}
            for _, gem in ipairs(g.gemList) do
                gems[#gems + 1] = { nameSpec = gem.nameSpec, gemId = gem.gemId, skillId = gem.skillId,
                    level = gem.level, quality = gem.quality, enabled = gem.enabled,
                    enableGlobal1 = gem.enableGlobal1, enableGlobal2 = gem.enableGlobal2, count = gem.count,
                    skillPart = gem.skillPart, skillPartCalcs = gem.skillPartCalcs,
                    skillStageCount = gem.skillStageCount, skillStageCountCalcs = gem.skillStageCountCalcs,
                    skillMineCount = gem.skillMineCount, skillMineCountCalcs = gem.skillMineCountCalcs,
                    skillMinion = gem.skillMinion, skillMinionCalcs = gem.skillMinionCalcs,
                    skillMinionItemSet = gem.skillMinionItemSet, skillMinionItemSetCalcs = gem.skillMinionItemSetCalcs,
                    skillMinionSkill = gem.skillMinionSkill, skillMinionSkillCalcs = gem.skillMinionSkillCalcs,
                    -- Which gems an "ambiguous" message names depends on hash order (Q23).
                    errMsg = gem.errMsg and (gem.errMsg:gsub(": matches .*", "")), color = gem.color,
                    reqLevel = gem.reqLevel, reqStr = gem.reqStr,
                    reqDex = gem.reqDex, reqInt = gem.reqInt }
            end
            groups[gi] = { enabled = g.enabled, includeInFullDPS = g.includeInFullDPS, groupCount = g.groupCount,
                label = g.label, slot = g.slot, source = g.source, mainActiveSkill = g.mainActiveSkill,
                mainActiveSkillCalcs = g.mainActiveSkillCalcs, imbuedSupport = g.imbuedSupport, gems = gems }
        end
        skillSets[#skillSets + 1] = { id = set.id, title = set.title, groups = groups }
    end
    r.skills = { activeSkillSet = b.skillsTab.activeSkillSetId, defaultGemLevel = b.skillsTab.defaultGemLevel,
        defaultGemQuality = b.skillsTab.defaultGemQuality, sortGemsByDPS = b.skillsTab.sortGemsByDPS,
        showSupportGemTypes = b.skillsTab.showSupportGemTypes, sortGemsByDPSField = b.skillsTab.sortGemsByDPSField,
        showLegacyGems = b.skillsTab.showLegacyGems, sets = skillSets }
    local configSets = {}
    local order = strMap(b.configTab.configSetOrderList, function(v) return v end)
    for _, id in ipairs(keys(b.configTab.configSets)) do
        local set = b.configTab.configSets[id]
        configSets[#configSets + 1] = { id = id, title = set.title,
            input = strMap(set.input, function(v) return v end),
            placeholder = strMap(set.placeholder, function(v) return v end),
            customMods = set.customModsList }
    end
    r.config = { activeConfigSet = b.configTab.activeConfigSetId, order = order, sets = configSets }
    -- The active set's mods (ConfigTab:BuildModList), with boss extra stats sorted (Q26).
    local function modsOf(list)
        local out = {}
        for j, m in ipairs(list or {}) do out[j] = m end
        local slots, extra = {}, {}
        for j, m in ipairs(out) do
            if m.source == "BossSkillAdditionalData" then slots[#slots + 1] = j; extra[#extra + 1] = m end
        end
        table.sort(extra, function(x, y) return x.name < y.name end)
        for k, j in ipairs(slots) do out[j] = extra[k] end
        return out
    end
    r.configMods = { mods = modsOf(b.configTab.modList), enemyMods = modsOf(b.configTab.enemyModList),
        enemyLevel = b.configTab.enemyLevel }
    r.notes = b.notesTab.controls.edit.buf
    end
    -- Old (2.6) builds ask whether to convert them; accept, like the Rust loader does.
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    if dump then error("no calc pass while loading " .. file.name) end
    builds[#builds + 1] = r
end
CalcsTab.BuildOutput = buildOutput
return { builds = builds }
"##;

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
