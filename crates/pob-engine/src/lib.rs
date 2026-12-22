//! The public API: a Path of Building share code or build XML in, the calculated stats out.
//!
//! This is the crate to depend on from other programs. The crates below it (`pob-calc`,
//! `pob-build`, ...) are internal and change whenever the port needs it; the types here stay
//! compatible within a version series (semver). [`GameData`] is the one internal type it shows:
//! only [`GameData::load`] and [`GameData::decode`] are part of the promise.
//!
//! ```
//! use pob_engine::{Engine, GameData};
//!
//! # let data_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/poe1");
//! # let xml = "<PathOfBuilding><Build level=\"90\" className=\"Witch\"/></PathOfBuilding>";
//! // `data_dir` is the repository's `data/poe1` folder. Loading it takes a moment, so load it
//! // once and use the engine for every build.
//! let game = GameData::load(data_dir.as_ref())?;
//! let engine = Engine::new(&game);
//!
//! // `xml` is a build file's text. A share code works too.
//! let result = engine.calc(xml)?;
//! let life = result.player.num("Life").unwrap_or(0.0);
//! assert!(life > 0.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Stats have PoB's own output names (`Life`, `FireResist`, `CombinedDPS`, ...).

use pob_build::model::{LoadContext, load_build};
pub use pob_data::GameData;

mod stats;

pub use stats::{StatValue, Stats};

/// Why a build couldn't be calculated.
// `non_exhaustive` makes other crates' `match`es handle unknown variants, so adding one later
// doesn't break them.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The text isn't XML, and isn't a valid share code either.
    #[error("not build XML or a valid share code: {0}")]
    BadCode(String),
    /// The XML isn't a build that can be loaded.
    #[error("loading the build: {0}")]
    BadBuild(String),
    /// A timeless jewel table that can't be read.
    #[error("{0}")]
    BadTable(String),
}

/// Calculates builds. It keeps what builds have in common (the passive trees, parsed item
/// data), so use one engine for many builds. Threads can share it.
///
/// `'a` is a *lifetime*: the engine borrows the game data, which has to live at least as long.
pub struct Engine<'a> {
    ctx: LoadContext<'a>,
}

impl<'a> Engine<'a> {
    pub fn new(game: &'a GameData) -> Engine<'a> {
        Engine { ctx: LoadContext::new(game) }
    }

    /// Calculates a build from its share code or its XML.
    pub fn calc(&self, code_or_xml: &str) -> Result<CalcResult, Error> {
        let xml = to_xml(code_or_xml)?;
        let build = load_build(&xml, &self.ctx).map_err(|e| Error::BadBuild(e.to_string()))?;
        let game = self.ctx.game;
        let env = pob_calc::calculate(&build, &self.ctx);
        let minion = env.minion.as_ref().map(|m| MinionResult {
            name: m.data.name.clone(),
            main_skill: m.main_skill.as_ref().map(|s| s.effects[0].skill.name.clone()),
            stats: Stats::from_output(&m.actor.output),
        });
        let missing_tables = game
            .timeless_tables
            .take_wanted()
            .into_iter()
            .map(|jewel_type| MissingTable {
                jewel_type,
                name: game.timeless.names.get(&jewel_type).cloned().unwrap_or_default(),
                files: game
                    .timeless
                    .files
                    .get(&jewel_type)
                    .into_iter()
                    .flatten()
                    .map(|f| f.file.clone())
                    .collect(),
            })
            .collect();
        Ok(CalcResult {
            main_skill: env.main_skill.as_ref().map(|s| s.effects[0].skill.name.clone()),
            player: Stats::from_output(&env.player.output),
            enemy: Stats::from_output(&env.enemy.output),
            minion,
            missing_tables,
        })
    }

    /// Adds the table of a timeless jewel, for programs that can't read it from the data folder
    /// (a web page). `bytes` are the contents of [`MissingTable::files`], joined in that order.
    pub fn add_timeless_table(&self, jewel_type: u8, bytes: &[u8]) -> Result<(), Error> {
        let game = self.ctx.game;
        game.timeless_tables
            .insert(&game.timeless, jewel_type, bytes)
            .map_err(|e| Error::BadTable(e.to_string()))
    }
}

/// Build XML from text that is either XML already or a share code.
pub fn to_xml(code_or_xml: &str) -> Result<String, Error> {
    let text = code_or_xml.trim();
    if text.starts_with('<') {
        return Ok(text.to_string());
    }
    pob_build::code::decode(text).map_err(|e| Error::BadCode(e.to_string()))
}

/// A calculated build. As JSON its fields are in camel case (`mainSkill`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CalcResult {
    /// The name of the skill the damage numbers are for.
    pub main_skill: Option<String>,
    pub player: Stats,
    pub enemy: Stats,
    /// The main skill's minion, if it has one.
    pub minion: Option<MinionResult>,
    /// Timeless jewels the numbers leave out, because their tables weren't found.
    pub missing_tables: Vec<MissingTable>,
}

/// The main skill's minion.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MinionResult {
    pub name: String,
    pub main_skill: Option<String>,
    pub stats: Stats,
}

/// A timeless jewel whose table is needed (see [`Engine::add_timeless_table`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MissingTable {
    /// PoB's number for the jewel.
    pub jewel_type: u8,
    /// PoB's name for it, such as `GloriousVanity`.
    pub name: String,
    /// The files in PoB's `src/Data/TimelessJewelData` that make up the table.
    pub files: Vec<String>,
}
