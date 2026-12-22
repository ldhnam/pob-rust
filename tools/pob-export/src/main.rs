//! Converts the Lua Path of Building (PoB) data into `data/poe1/*.json` and generated Rust code.
//!
//! PoB is booted headless (see `pob-lua-host`), so data files are evaluated in exactly the
//! environment PoB uses: the same globals (`ModFlag`, `KeywordFlag`, `SkillType`, ...) and the
//! same mod constructor functions. Subcommands: `export` (datasets in [`datasets`]), `assets`
//! (tree sprites, [`assets`]), `codegen` (Rust tables in [`codegen`], ModParser functions in
//! [`transpile`]) and `globals`. See docs/03-data-pipeline.md.

mod assets;
mod codegen;
mod datasets;
mod fixture_shared;
mod fixtures;
mod normalize;
mod skill_names;
mod timeless;
mod transpile;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};
use serde_json::{Map, Value as Json};

#[derive(Parser)]
#[command(about = "Export upstream PoB data for pob-rust")]
struct Cli {
    /// Print PoB's console output to stderr.
    #[arg(long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print PoB's global enum tables (ModFlag, KeywordFlag, SkillType) as JSON.
    Globals,
    /// Export PoB's data files to data/poe1/*.json.
    Export {
        /// Only export these datasets (comma-separated), e.g. `--only gems`.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Don't write; fail if the exported files are out of date (for CI).
        #[arg(long)]
        check: bool,
    },
    /// Copy passive tree sprite sheets into `assets/tree/<version>/` (for the GUI).
    Assets {
        /// Don't write; fail if assets are missing or differ (for CI).
        #[arg(long)]
        check: bool,
    },
    /// Run a Lua file in the booted PoB and print what it returns as JSON (for looking into
    /// PoB's state while porting). The script can call `newBuild()` and `loadBuildFromXML(xml)`.
    Lua {
        /// The Lua file to run.
        file: std::path::PathBuf,
    },
    /// Generate Rust code from PoB's data (the crates' src/generated/ directories).
    Codegen {
        /// Don't write; fail if the generated files are out of date (for CI).
        #[arg(long)]
        check: bool,
    },
}

/// Global enum tables defined in PoB's `src/Data/Global.lua`.
const GLOBAL_ENUMS: &[&str] = &["ModFlag", "KeywordFlag", "SkillType"];

/// The game data, then the test fixtures.
fn all_datasets() -> impl Iterator<Item = &'static datasets::Dataset> {
    datasets::DATASETS.iter().chain(fixtures::FIXTURES)
}

/// The datasets that are quicker with LuaJIT's compiler off (its interpreter runs them, with the
/// same results). The time each takes is printed, so this can be measured again.
const WITHOUT_COMPILER: [&str; 6] =
    ["calc_setup", "calc_output", "tree_jewels", "item_enchant", "item_compare", "calc_calculator"];

fn main() -> Result<()> {
    let cli = Cli::parse();
    let pin = pob_upstream::read_pin()?;
    let upstream = pob_upstream::require_checkout()?;
    let start = std::time::Instant::now();
    let vm = UpstreamVm::boot(&upstream, cli.verbose)?;
    eprintln!("  PoB started in {:.1} s", start.elapsed().as_secs_f64());
    match cli.command {
        Command::Globals => {
            println!("{}", serde_json::to_string_pretty(&global_enums(&vm)?)?);
        }
        Command::Lua { file } => {
            let code = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let value: mlua::Value = vm.eval("lua script", &code)?;
            let json = match value {
                mlua::Value::Table(t) => json::table_to_json(&t)?,
                mlua::Value::String(s) => serde_json::Value::String(s.to_str()?.to_string()),
                mlua::Value::Number(n) => serde_json::json!(n),
                mlua::Value::Integer(i) => serde_json::json!(i),
                mlua::Value::Boolean(b) => serde_json::json!(b),
                _ => serde_json::Value::Null,
            };
            println!("{}", serde_json::to_string_pretty(&json)?);
        }
        Command::Export { only, check } => {
            for name in &only {
                if !all_datasets().any(|d| d.name == name) {
                    anyhow::bail!("unknown dataset `{name}`");
                }
            }
            datasets::install_helpers(&vm)?;
            for ds in all_datasets() {
                if !only.is_empty() && !only.iter().any(|n| n == ds.name) {
                    continue;
                }
                // Compiling PoB's code takes longer than it saves where PoB sets up whole builds.
                let compile = !WITHOUT_COMPILER.contains(&ds.name);
                vm.exec("jit", if compile { "jit.on()" } else { "jit.off() jit.flush()" })?;
                let start = std::time::Instant::now();
                let files = (ds.export)(&vm).with_context(|| format!("exporting {}", ds.name))?;
                for (rel, value) in files {
                    let path = datasets::write_or_check(&rel, &value, check)?;
                    eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
                }
                eprintln!("  {} took {:.1} s", ds.name, start.elapsed().as_secs_f64());
            }
            // The manifest covers every data file, so rebuild it after any export.
            let manifest = datasets::build_manifest(&pin.tag, &pin.commit)?;
            let path = datasets::write_or_check("manifest.json", &manifest, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
        }
        Command::Assets { check } => assets::copy_tree_assets(check)?,
        Command::Codegen { check } => {
            let flags = codegen::render_flags(&global_enums(&vm)?, &pin.tag, &pin.commit)?;
            let path = codegen::write_or_check(codegen::FLAGS_PATH, &flags, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
            let names = skill_names::render(&vm, &pin.tag, &pin.commit)?;
            let path = codegen::write_or_check(skill_names::PATH, &names, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
            let data: Table = vm.lua().globals().get("data").context("global table `data`")?;
            let table: Table = data.get("highPrecisionMods").context("data.highPrecisionMods")?;
            let default: u64 =
                data.get("defaultHighPrecision").context("data.defaultHighPrecision")?;
            let precision = codegen::render_precision(
                &json::table_to_json(&table)?,
                default,
                &pin.tag,
                &pin.commit,
            )?;
            let path = codegen::write_or_check(codegen::PRECISION_PATH, &precision, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
            let special: Table = data.get("itemTagSpecial").context("data.itemTagSpecial")?;
            let excluded: Table = data
                .get("itemTagSpecialExclusionPattern")
                .context("data.itemTagSpecialExclusionPattern")?;
            let item_tags = codegen::render_item_tags(
                &json::table_to_json(&special)?,
                &json::table_to_json(&excluded)?,
                &pin.tag,
                &pin.commit,
            )?;
            let path = codegen::write_or_check(codegen::ITEM_TAGS_PATH, &item_tags, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
            let (tables, arrays) = modparser_tables(&vm)?;
            let modparser = codegen::render_modparser(&tables, &arrays, &pin.tag, &pin.commit)?;
            let path = codegen::write_or_check(codegen::MODPARSER_PATH, &modparser, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
            let src_path = pob_upstream::workspace_root()
                .join("upstream/PathOfBuilding/src/Modules/ModParser.lua");
            let src = std::fs::read_to_string(&src_path)
                .with_context(|| format!("reading {}", src_path.display()))?;
            let (functions, summary) = transpile::render(&vm, &src, &pin.tag, &pin.commit)?;
            eprintln!("{summary}");
            let functions = codegen::format_rust_pub(&functions)?;
            let path = codegen::write_or_check(transpile::FUNCTIONS_PATH, &functions, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
            let config_path = pob_upstream::workspace_root()
                .join("upstream/PathOfBuilding/src/Modules/ConfigOptions.lua");
            let config_src = std::fs::read_to_string(&config_path)
                .with_context(|| format!("reading {}", config_path.display()))?;
            let (config, summary) =
                transpile::render_config(&vm, &config_src, &pin.tag, &pin.commit)?;
            eprintln!("{summary}");
            let config = codegen::format_rust_pub(&config)?;
            let path = codegen::write_or_check(transpile::CONFIG_APPLY_PATH, &config, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
        }
    }
    Ok(())
}

/// Loads `Modules/ModParser.lua` again with its lookup tables exposed.
///
/// The tables are locals of the file, so we patch in one line before the final `return` that
/// copies them into the global `__pobexport_modparser`.
pub fn load_exposed_modparser(vm: &UpstreamVm) -> Result<()> {
    let path =
        pob_upstream::workspace_root().join("upstream/PathOfBuilding/src/Modules/ModParser.lua");
    let src =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let marker = "\nreturn {\n\tparseMod";
    let at = src.rfind(marker).context("ModParser.lua: final `return { parseMod` not found")?;
    let mut expose = String::from("\n__pobexport_modparser = {");
    for name in codegen::MODPARSER_TABLES.iter().chain(codegen::MODPARSER_ARRAYS) {
        if !codegen::MODPARSER_COMPUTED.contains(name) {
            expose.push_str(&format!(" {name} = {name},"));
        }
    }
    expose.push_str(" }");
    let patched = format!("{}{}{}", &src[..at], expose, &src[at..]);
    vm.lua()
        .load(patched)
        .set_name("@Modules/ModParser.lua")
        .exec()
        .context("loading the patched ModParser.lua")?;
    Ok(())
}

/// Reads ModParser's lookup tables for codegen.
///
/// Returns two JSON values: each table split into plain-data entries and the keys of entries
/// that hold functions, and the array-shaped tables.
fn modparser_tables(vm: &UpstreamVm) -> Result<(Json, Json)> {
    load_exposed_modparser(vm)?;
    // Two cluster jewel skills share an enchant line (see docs/upstream-quirks.md, Q15), so which
    // one PoB's `clusterJewelSkills` keeps depends on `pairs` order and changes between runs.
    // Rebuild those entries deterministically: sorted order, and a current skill wins over a
    // legacy (`old_do_not_use`) one.
    vm.exec(
        "deterministic clusterJewelSkills",
        r#"local function sortedKeys(t)
            local keys = {}
            for k in pairs(t) do keys[#keys + 1] = k end
            table.sort(keys)
            return keys
        end
        local chosen = {}
        for _, baseName in ipairs(sortedKeys(data.clusterJewels.jewels)) do
            local jewel = data.clusterJewels.jewels[baseName]
            for _, skillId in ipairs(sortedKeys(jewel.skills)) do
                local skill = jewel.skills[skillId]
                local key = table.concat(skill.enchant, " "):lower()
                local legacy = skill.tag and skill.tag:find("^old_do_not_use") ~= nil
                local prev = chosen[key]
                if not prev or (prev.legacy and not legacy) then
                    chosen[key] = { id = skillId, legacy = legacy }
                end
            end
        end
        for key, c in pairs(chosen) do
            __pobexport_modparser.clusterJewelSkills[key] =
                { modLib.createMod("JewelData", "LIST", { key = "clusterJewelSkill", value = c.id }) }
        end"#,
    )?;
    // The Lua helper `extraSupport(name, ...)` looks up the support gem named "<skill> Support"
    // and its granted effects. Precompute that per skill id, so the Rust port needs no gem data.
    vm.exec(
        "supportGemInfo",
        r#"local info = {}
        for _, skillId in pairs(__pobexport_modparser.gemIdLookup) do
            local skill = data.skills[skillId]
            local gemId = skill and data.gemForBaseName[(skill.name .. " Support"):lower()]
            if gemId then
                local gem = data.gems[gemId]
                info[skillId] = {
                    grantedEffectId = gem.grantedEffectId,
                    secondaryGrantedEffectId = gem.secondaryGrantedEffect and gem.secondaryGrantedEffectId or nil,
                    secondaryIsSupport = gem.secondaryGrantedEffect and gem.secondaryGrantedEffect.support and true or false,
                }
            end
        end
        __pobexport_modparser.supportGemInfo = info"#,
    )?;
    // Split each table: entries containing a function (anywhere inside) go to `functions`,
    // the rest to `data`.
    let tables: Table = vm.eval(
        "split ModParser tables",
        r#"local function hasFunction(v, depth)
            if type(v) == "function" then return true end
            if type(v) == "table" and depth < 20 then
                for _, x in pairs(v) do
                    if hasFunction(x, depth + 1) then return true end
                end
            end
            return false
        end
        local out = {}
        for name, t in pairs(__pobexport_modparser) do
            local data, functions, count = {}, {}, 0
            for k, v in pairs(t) do
                count = count + 1
                if hasFunction(v, 0) then functions[#functions + 1] = k else data[k] = v end
            end
            out[name] = { data = data, functions = functions, count = count }
        end
        return out"#,
    )?;
    let arrays: Table = vm.eval("ModParser arrays", "return __pobexport_modparser")?;
    let mut array_json = Map::new();
    for name in codegen::MODPARSER_ARRAYS {
        let t: Table = arrays.get(*name).with_context(|| format!("ModParser `{name}`"))?;
        array_json.insert((*name).to_string(), json::table_to_json(&t)?);
    }
    Ok((json::table_to_json(&tables)?, Json::Object(array_json)))
}

/// Reads the global enum tables from a booted PoB VM.
fn global_enums(vm: &UpstreamVm) -> Result<Json> {
    let globals = vm.lua().globals();
    let mut out = Map::new();
    for name in GLOBAL_ENUMS {
        let t: Table = globals.get(*name).with_context(|| format!("global table `{name}`"))?;
        out.insert((*name).to_string(), json::table_to_json(&t)?);
    }
    Ok(Json::Object(out))
}
