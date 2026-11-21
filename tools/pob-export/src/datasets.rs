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
    let path = pob_upstream::workspace_root().join(DATA_DIR).join(rel);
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
