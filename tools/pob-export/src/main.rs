//! Converts upstream PoB's Lua data into `data/poe1/*.json` (and generated Rust code).
//!
//! Upstream is booted headless (see `pob-lua-host`) so data files are evaluated in exactly the
//! environment upstream uses: the same globals (`ModFlag`, `KeywordFlag`, `SkillType`, ...) and the
//! same mod constructor functions. See docs/03-data-pipeline.md.

mod codegen;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};
use serde_json::{Map, Value as Json};

#[derive(Parser)]
#[command(about = "Export upstream PoB data for pob-rust")]
struct Cli {
    /// Print upstream's console output to stderr.
    #[arg(long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print upstream's global enum tables (ModFlag, KeywordFlag, SkillType) as JSON.
    Globals,
    /// Generate Rust code from upstream data (crates/pob-types/src/generated/).
    Codegen {
        /// Don't write; fail if the generated files are out of date (for CI).
        #[arg(long)]
        check: bool,
    },
}

/// Global enum tables defined in upstream `src/Data/Global.lua`.
const GLOBAL_ENUMS: &[&str] = &["ModFlag", "KeywordFlag", "SkillType"];

fn main() -> Result<()> {
    let cli = Cli::parse();
    let pin = pob_upstream::read_pin()?;
    let upstream = pob_upstream::require_checkout()?;
    let vm = UpstreamVm::boot(&upstream, cli.verbose)?;
    match cli.command {
        Command::Globals => {
            println!("{}", serde_json::to_string_pretty(&global_enums(&vm)?)?);
        }
        Command::Codegen { check } => {
            let flags = codegen::render_flags(&global_enums(&vm)?, &pin.tag, &pin.commit)?;
            let path = codegen::write_or_check(codegen::FLAGS_PATH, &flags, check)?;
            eprintln!("{} {}", if check { "up to date:" } else { "wrote" }, path.display());
        }
    }
    Ok(())
}

/// Reads the global enum tables from a booted upstream VM.
fn global_enums(vm: &UpstreamVm) -> Result<Json> {
    let globals = vm.lua().globals();
    let mut out = Map::new();
    for name in GLOBAL_ENUMS {
        let t: Table = globals.get(*name).with_context(|| format!("global table `{name}`"))?;
        out.insert((*name).to_string(), json::table_to_json(&t)?);
    }
    Ok(Json::Object(out))
}
