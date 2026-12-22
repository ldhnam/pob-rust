//! The JavaScript package: `pob-engine` for web pages and Node.
//!
//! `cargo xtask wasm` builds it into `target/wasm/`, with the game data next to it:
//!
//! ```js
//! import init, { loadGameData, calc } from "./pob_wasm.js";
//! await init();
//! const data = await fetch("gamedata.msgpack");
//! loadGameData(new Uint8Array(await data.arrayBuffer())); // once
//! const result = JSON.parse(calc(shareCodeOrXml));
//! console.log(result.mainSkill, result.player.Life);
//! ```
//!
//! The JSON is `pob_engine::CalcResult`, the same as `pob calc --json` prints. Errors are thrown
//! as text.

use std::sync::OnceLock;

use pob_engine::{Engine, GameData};
use wasm_bindgen::prelude::wasm_bindgen;

// A `OnceLock` is a global that is set once and then only read. The engine borrows the game
// data, which works here because a `static` lives as long as the program.
static GAME: OnceLock<GameData> = OnceLock::new();
static ENGINE: OnceLock<Engine<'static>> = OnceLock::new();

fn engine() -> Result<&'static Engine<'static>, String> {
    ENGINE.get().ok_or_else(|| "call loadGameData first".to_string())
}

/// Loads the game data (the bytes of `gamedata.msgpack`). Call it once, before anything else;
/// a second call throws.
#[wasm_bindgen(js_name = loadGameData)]
pub fn load_game_data(bytes: &[u8]) -> Result<(), String> {
    if GAME.get().is_some() {
        return Err("the game data is already loaded".into());
    }
    let data = GameData::decode(bytes).map_err(|e| e.to_string())?;
    let game = GAME.get_or_init(|| data);
    ENGINE.get_or_init(|| Engine::new(game));
    Ok(())
}

/// Calculates a build from its share code or XML, and returns the result as JSON text.
#[wasm_bindgen]
pub fn calc(code_or_xml: &str) -> Result<String, String> {
    let result = engine()?.calc(code_or_xml).map_err(|e| e.to_string())?;
    serde_json::to_string(&result).map_err(|e| e.to_string())
}

/// Adds a timeless jewel's table. When a build needs one, the result lists it in
/// `missingTables`; fetch its `files`, join them in order, pass them here and calculate again.
#[wasm_bindgen(js_name = addTimelessTable)]
pub fn add_timeless_table(jewel_type: u8, bytes: &[u8]) -> Result<(), String> {
    engine()?.add_timeless_table(jewel_type, bytes).map_err(|e| e.to_string())
}
