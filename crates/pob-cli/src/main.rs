//! The `pob` command-line tool.
//!
//! - `pob decode [CODE]`: a build share code to build XML.
//! - `pob encode [FILE]`: build XML to a share code.
//! - `pob inspect [FILE] [--json]`: load a build (XML or share code) like Path of Building and
//!   print a summary, or the whole loaded build as JSON.
//! - `pob calc [FILE] [--json]`: load a build and calculate it like Path of Building; print the
//!   main stats, or the main skill and the player and enemy output tables as JSON.
//! - `pob export-data OUT`: write the game data as one binary file (what the web app loads).
//!
//! Inputs come from a file, or from standard input when no file is given (or it is `-`).

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use pob_build::model::{Build, LoadContext, load_build};

#[derive(Parser)]
#[command(
    name = "pob",
    version,
    about = "Path of Building in Rust: build files from the command line"
)]
struct Cli {
    /// Game data folder (default: `data/poe1` in the current folder or next to the program).
    #[arg(long, global = true)]
    data: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Turn a share code into build XML.
    Decode {
        /// The code, or a file holding it (standard input when left out).
        input: Option<String>,
    },
    /// Turn build XML into a share code.
    Encode {
        /// The XML file (standard input when left out).
        file: Option<PathBuf>,
    },
    /// Load a build (XML or share code) and describe it.
    Inspect {
        /// The build file (standard input when left out).
        file: Option<PathBuf>,
        /// Print the whole loaded build as JSON (Path of Building's field names).
        #[arg(long)]
        json: bool,
    },
    /// Load a build (XML or share code) and calculate its stats like Path of Building.
    Calc {
        /// The build file (standard input when left out).
        file: Option<PathBuf>,
        /// Print every output as JSON: the main skill, and the player's and enemy's output
        /// tables by PoB's output names.
        #[arg(long)]
        json: bool,
    },
    /// Write the game data as one binary file (MessagePack).
    ExportData {
        /// Where to write it, e.g. `gamedata.msgpack`.
        out: PathBuf,
    },
}

/// Reads a file, or standard input for `None` or `-`.
fn read_input(file: Option<&Path>) -> Result<String> {
    match file {
        Some(p) if p != Path::new("-") => {
            std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))
        }
        _ => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).context("reading standard input")?;
            Ok(s)
        }
    }
}

/// The game data folder: `--data`, else `data/poe1` here or next to the program.
fn data_dir(flag: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(d) = flag {
        return Ok(d);
    }
    let mut candidates = vec![PathBuf::from("data/poe1")];
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1) {
            candidates.push(dir.join("data/poe1"));
        }
    }
    candidates
        .into_iter()
        .find(|d| d.join("manifest.json").exists())
        .context("game data not found; pass --data <folder with manifest.json>")
}

fn load_game(flag: Option<PathBuf>) -> Result<pob_data::GameData> {
    let dir = data_dir(flag)?;
    pob_data::GameData::load(&dir).map_err(|e| anyhow::anyhow!("loading {}: {e}", dir.display()))
}

/// Build XML from text that is either XML or a share code.
fn as_xml(text: &str) -> Result<String> {
    let t = text.trim();
    if t.starts_with('<') {
        Ok(t.to_string())
    } else {
        pob_build::code::decode(t).context("not build XML or a valid share code")
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Decode { input } => {
            // A short argument that isn't a file is the code itself.
            let text = match input.as_deref() {
                Some(s) if s != "-" && !Path::new(s).exists() => s.to_string(),
                other => read_input(other.map(Path::new))?,
            };
            print!("{}", pob_build::code::decode(text.trim()).context("invalid share code")?);
        }
        Command::Encode { file } => {
            let xml = read_input(file.as_deref())?;
            println!("{}", pob_build::code::encode(&xml));
        }
        Command::Inspect { file, json } => {
            let xml = as_xml(&read_input(file.as_deref())?)?;
            let game = load_game(cli.data)?;
            let ctx = LoadContext::new(&game);
            let build = load_build(&xml, &ctx).context("loading the build")?;
            if json {
                println!("{}", serde_json::to_string_pretty(&build.to_json())?);
            } else {
                print!("{}", summary(&build, &ctx));
            }
        }
        Command::Calc { file, json } => {
            let xml = as_xml(&read_input(file.as_deref())?)?;
            let game = load_game(cli.data)?;
            let ctx = LoadContext::new(&game);
            let build = load_build(&xml, &ctx).context("loading the build")?;
            let env = pob_calc::calculate(&build, &ctx);
            for ty in game.timeless_tables.take_wanted() {
                eprintln!(
                    "warning: the numbers don't include the {} jewel; its table isn't here \
                     (open the build in the app once, or run `cargo xtask fetch-upstream`)",
                    game.timeless.names.get(&ty).map_or("timeless", String::as_str)
                );
            }
            let main_skill = env.main_skill.as_ref().map(|s| s.effects[0].skill.name.clone());
            if json {
                let out = serde_json::json!({
                    "mainSkill": main_skill,
                    "player": pob_calc::output_json(&env.player),
                    "enemy": pob_calc::output_json(&env.enemy),
                });
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                print!("{}", calc_summary(main_skill.as_deref(), &env.player));
            }
        }
        Command::ExportData { out } => {
            let game = load_game(cli.data)?;
            let bytes = game.encode().map_err(|e| anyhow::anyhow!("{e}"))?;
            std::fs::write(&out, &bytes).with_context(|| format!("writing {}", out.display()))?;
            println!("wrote {} ({} bytes)", out.display(), bytes.len());
        }
    }
    Ok(())
}

/// The main numbers of a calculated build, like PoB's sidebar.
fn calc_summary(main_skill: Option<&str>, player: &pob_calc::Actor) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "Main skill: {}", main_skill.unwrap_or("(none)"));
    let rows: [(&str, &str); 16] = [
        ("Combined DPS", "CombinedDPS"),
        ("Total DPS", "TotalDPS"),
        ("Average hit", "AverageHit"),
        ("Hit rate", "Speed"),
        ("Crit chance %", "CritChance"),
        ("Life", "Life"),
        ("Unreserved life", "LifeUnreserved"),
        ("Energy shield", "EnergyShield"),
        ("Mana", "Mana"),
        ("Unreserved mana", "ManaUnreserved"),
        ("Armour", "Armour"),
        ("Evasion", "Evasion"),
        ("Fire resistance", "FireResist"),
        ("Cold resistance", "ColdResist"),
        ("Lightning resistance", "LightningResist"),
        ("Effective hit pool", "TotalEHP"),
    ];
    for (label, key) in rows {
        // Attacks keep some numbers per hand only; skip what the build doesn't have.
        if let Some(v) = player.get(key) {
            let shown = if v.fract() == 0.0 { format!("{v}") } else { format!("{v:.2}") };
            let _ = writeln!(s, "{label:<22} {shown}");
        }
    }
    s
}

/// A short, readable description of a loaded build.
fn summary(b: &Build, ctx: &LoadContext<'_>) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let spec = b.tree.specs.get(b.tree.active_spec.saturating_sub(1));
    let class = spec
        .and_then(|sp| {
            let tree = ctx.tree(&sp.tree_version)?;
            let g = &tree.graph;
            let class = g.class_names.get(sp.spec.class_id as usize)?.clone();
            let ascend = (sp.spec.ascend_id as usize)
                .checked_sub(1)
                .and_then(|a| g.class_ascendancy_names.get(sp.spec.class_id as usize)?.get(a));
            Some(match ascend {
                Some(a) => format!("{a} ({class})"),
                None => class,
            })
        })
        .unwrap_or_else(|| "?".into());
    let _ = writeln!(s, "Level {} {class}", b.level);
    if let Some(v) = &b.converted_from {
        let _ = writeln!(s, "(made for game version {v}, loaded as converted)");
    }
    let _ = writeln!(s, "\nTree specs ({}):", b.tree.specs.len());
    for (i, sp) in b.tree.specs.iter().enumerate() {
        let active = if i + 1 == b.tree.active_spec { "*" } else { " " };
        let _ = writeln!(
            s,
            " {active} {} [{}]: {} nodes, {} jewels",
            sp.title.as_deref().unwrap_or("(untitled)"),
            sp.tree_version,
            sp.spec.alloc.len(),
            sp.jewels.len()
        );
    }
    let _ = writeln!(s, "\nEquipped items (set {}):", b.items.active_item_set);
    if let Some(set) = b.items.item_sets.iter().find(|x| x.id == b.items.active_item_set) {
        for (slot, data) in set.slots.iter().filter(|(_, d)| d.item_id != 0) {
            if let Some(item) = b.items.items.get(&data.item_id) {
                let name = match &item.title {
                    Some(t) => format!("{t}, {}", item.base_name.as_deref().unwrap_or("?")),
                    None => item.name.clone(),
                };
                let _ = writeln!(s, "  {slot}: {name} ({})", item.rarity);
            }
        }
    }
    let _ = writeln!(s, "\nSkills (set {}):", b.skills.active_skill_set);
    if let Some(set) = b.skills.sets.iter().find(|x| x.id == b.skills.active_skill_set) {
        for (i, g) in set.groups.iter().enumerate() {
            let main = if i + 1 == b.main_socket_group { "*" } else { " " };
            let gems: Vec<String> = g
                .gems
                .iter()
                .map(|m| {
                    format!("{} {}{}", m.name_spec, m.level, if m.enabled { "" } else { " (off)" })
                })
                .collect();
            let label = g.label.as_deref().filter(|l| !l.is_empty()).unwrap_or("");
            let slot = g.slot.as_deref().map(|x| format!(" [{x}]")).unwrap_or_default();
            let _ = writeln!(s, " {main} {label}{slot} {}", gems.join(" + "));
        }
    }
    let _ = writeln!(
        s,
        "\nConfig sets: {} (active {})",
        b.config.sets.len(),
        b.config.active_config_set
    );
    s
}
