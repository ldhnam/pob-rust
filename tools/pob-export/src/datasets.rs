//! Data exports: each dataset loads upstream's raw Lua data file(s) in the booted VM, converts the
//! result to JSON, checks it against upstream's in-memory `data` tables, and writes
//! `data/poe1/<name>.json`.
//!
//! We export the *raw* files (what upstream commits), not upstream's post-processed runtime state:
//! `Data.lua` mutates loaded tables (links gems to skills, adds generated gems, installs
//! metatables). That post-processing is reimplemented in `pob-data`.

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
    /// Loads the raw data and verifies it against upstream. Returns the files to write, as
    /// (path relative to `data/poe1`, content).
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
    Dataset { name: "modcache", export: export_modcache },
    Dataset { name: "tree_positions", export: export_tree_positions },
    Dataset { name: "tree_spec", export: export_tree_spec },
    Dataset { name: "modstore", export: export_modstore },
];

/// Where the ModParser conformance fixture goes (relative to the workspace root, not `data/`).
const MODCACHE_FIXTURE: &str = "crates/pob-modparser/tests/fixtures/modcache.json";

/// Where the mod store conformance fixture goes (relative to the workspace root).
const MODSTORE_FIXTURE: &str = "crates/pob-mods/tests/fixtures/modstore.json";

/// Passive tree versions to export: the latest and the previous one (T1.8). Older versions are
/// added when builds that need them enter the parity corpus.
const TREE_VERSIONS: &[&str] = &["3_28", "3_29", "3_30"];

/// How a simple data file is shaped and checked.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// Affix table: entries are mixed tables whose positional part is the mod lines.
    Affixes,
    /// Plain data, exported as-is.
    Plain,
}

/// A data file that upstream loads with a plain `LoadModule(path)` and stores in `data`.
struct SimpleTable {
    /// Output path relative to `data/poe1`.
    out: &'static str,
    /// Lua expression producing the fresh raw table.
    load: &'static str,
    /// Lua expression for upstream's runtime copy (top-level entry counts must match).
    runtime: &'static str,
    shape: Shape,
    /// Whether Lua functions are expected (exported as markers). Otherwise one is an error.
    allow_functions: bool,
}

const fn affixes(out: &'static str, load: &'static str, runtime: &'static str) -> SimpleTable {
    SimpleTable { out, load, runtime, shape: Shape::Affixes, allow_functions: false }
}

const fn plain(out: &'static str, load: &'static str, runtime: &'static str) -> SimpleTable {
    SimpleTable { out, load, runtime, shape: Shape::Plain, allow_functions: false }
}

/// Affix tables, enchantments, essences, cluster jewels and misc tables (T1.6).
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
    // Only the 7 source files; upstream derives per-weapon-type entries from "Weapon" at load.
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
    plain("cluster_jewels.json", r#"LoadModule("Data/ClusterJewels")"#, "data.clusterJewels"),
    plain("pantheons.json", r#"LoadModule("Data/Pantheons")"#, "data.pantheons"),
    plain("costs.json", r#"LoadModule("Data/Costs")"#, "data.costs"),
    plain("bosses.json", r#"LoadModule("Data/Bosses")"#, "data.bosses"),
    plain("rares.json", r#"LoadModule("Data/Rares")"#, "data.rares"),
    // Misc.lua's fields are copied into `data` itself, so compare against a table of those keys.
    plain(
        "misc.json",
        r#"LoadModule("Data/Misc")"#,
        r#"(function() local t = {} for k in pairs(LoadModule("Data/Misc")) do t[k] = data[k] end return t end)()"#,
    ),
];

/// Item type file names, in the order upstream's Data.lua loads them (`itemTypes` list there).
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

/// Same mod constructors upstream's Data.lua passes to skill and stat map files
/// (`makeSkillMod`, `makeFlagMod`, `makeSkillDataMod`; local functions there, so copied here).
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
    let text = normalize::to_diffable_string(value);
    if check {
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        if current != text {
            bail!("{} is out of date; run `cargo run -p pob-export -- export`", path.display());
        }
    } else {
        std::fs::create_dir_all(path.parent().expect("has parent"))?;
        std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(path)
}

/// `Data/Gems.lua`: gem items keyed by gem id (metadata path).
fn export_gems(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("load Data/Gems", r#"return LoadModule("Data/Gems")"#)?;
    let gems = json::table_to_json(&raw)?;
    let exported = gems.as_object().context("Gems.lua did not return a table of gems")?;

    // Upstream's runtime data.gems = the raw gems + Vaal "AltX"/"AltY" variants generated in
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

/// Upstream's skill data files, in the order Data.lua loads them (`skillTypes` list there).
const SKILL_FILES: &[&str] = &[
    "act_str", "act_dex", "act_int", "other", "glove", "minion", "spectre", "sup_str", "sup_dex",
    "sup_int",
];

/// `Data/Skills/*.lua`: granted effects (active skills and supports) keyed by skill id.
/// One output file per upstream file: `skills/<file>.json`.
fn export_skills(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let skill_type_names = global_id_names(vm, "SkillType")?;
    let mut files = Vec::new();
    let mut total = 0;
    for file in SKILL_FILES {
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
        total += obj.len();
        files.push((format!("skills/{file}.json"), skills));
    }

    // Upstream's runtime data.skills holds exactly the skills from these files.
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

/// Shapes one skill: skill type ids to names, explicit `values`/`mods`/`tags` arrays.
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

/// In a mod list, each element is a mod (has `name`) or a group of mods sharing one stat value,
/// written upstream as `{ mod1, mod2, div = 60 }`. Groups become `{ "mods": [...], div... }`.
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

/// `levels` (keyed by gem level) to a list of `{ "level": N, "values": [...], named fields... }`,
/// sorted by level.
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

/// Unique items as item text, grouped like upstream's runtime `data.uniques`: one list per item
/// type file, plus `race`, `generated` (built at load by `Uniques/Special/Generated.lua`) and `new`.
fn export_uniques(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let runtime: Table = vm.eval("data.uniques", "return data.uniques")?;
    let uniques = json::table_to_json(&runtime)?;
    let groups = uniques.as_object().context("data.uniques is not a table")?;

    // Per-type lists must be exactly upstream's raw files (Data.lua doesn't modify them).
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

fn count_function_markers(v: &Json) -> usize {
    match v {
        Json::String(s) => usize::from(s.starts_with("<function ")),
        Json::Array(items) => items.iter().map(count_function_markers).sum(),
        Json::Object(obj) => obj.values().map(count_function_markers).sum(),
        _ => 0,
    }
}

/// `Data/Minions.lua` and `Data/Spectres.lua`: monster data keyed by monster id.
/// Upstream merges spectres into `data.minions` at load (adding `limit`); we keep two files.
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
/// Upstream's table mixes three things: `scope[i]` = descriptor, `scope[statId]` = i, and
/// `scope.parent`. Each descriptor is `{ [1] = { variant, ... }, stats = { ... } }` and each variant
/// is `{ limit = ..., text = ..., [1..] = { k = formatter, v = stat index } }`. We export
/// `{ parent, descriptions: [{ stats, variants: [{ limit, text, special: [...] }] }], index }`.
fn export_stat_descriptions(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let dir = std::path::Path::new("Data/StatDescriptions");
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
        // tree.lua is plain data read with io.open + loadstring upstream (PassiveTree.lua).
        // Node and group tables are keyed by integer id: stringify the keys so they stay id-keyed
        // maps in JSON even when the ids happen to be 1..n.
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

        // Compare with upstream's own loader.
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

/// Node and group counts upstream's PassiveTree ends up with (PassiveTree.lua):
/// - when the tree has `alternate_ascendancies`, nodes of the legacy alternate ascendancies
///   Warden, Warlock and Primalist are removed, along with every group containing such a node;
/// - the `root` node is removed.
///
/// The raw export keeps everything; the Rust tree loader must apply the same filters (T4.1).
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

/// `Data/ModCache.lua`: upstream's cache of parsed mod lines, `line -> { mods, leftover }`.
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

    // Every file entry must be in upstream's runtime cache (which can hold more: lines parsed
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

/// Mod store conformance cases (T2.3–T2.5): upstream's `MatchKeywordFlags` over many flag pairs,
/// and sequences of `ModList`/`ModDB` operations with the resulting contents, computed by
/// upstream's own classes. `pob-mods` replays the same operations and must get the same result.
fn export_modstore(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("modstore cases", MODSTORE_LUA)?;
    let fixture = json::table_to_json(&raw)?;
    let kw = fixture["keyword_flags"].as_array().map_or(0, Vec::len);
    let ops = fixture["store_ops"].as_array().map_or(0, Vec::len);
    let queries: usize = fixture["queries"]
        .as_array()
        .map_or(0, |q| q.iter().map(|l| l["results"].as_array().map_or(0, Vec::len)).sum());
    eprintln!(
        "  modstore: {kw} keyword flag cases, {ops} store operation cases, {queries} queries"
    );
    Ok(vec![(MODSTORE_FIXTURE.into(), fixture)])
}

/// Builds the mod store cases inside upstream's VM. Ops are data (see `pob-mods`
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

return { keyword_flags = kw, store_ops = cases, query_mods = queryMods, query_cfgs = cfgs, queries = queries }
"##;

/// Bump when the export format changes (it's recorded in the manifest).
pub const EXPORT_FORMAT_VERSION: u32 = 1;

/// Builds `data/poe1/manifest.json` from the files currently in `data/poe1`: the upstream pin, the
/// export format version, and a SHA-256 + size per file. `GameData` loading checks against it.
pub fn build_manifest(tag: &str, commit: &str) -> Result<Json> {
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

/// Test fixture for `pob-tree`'s layout: upstream PassiveTree's computed node positions
/// (`node.x`, `node.y`, rounded to 1e-3) per exported tree version.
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

/// Test fixture for `pob-tree`'s allocation logic, computed by upstream's PassiveSpec on the
/// latest tree: path distances from each class start, and scripted allocate/deallocate scenarios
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
