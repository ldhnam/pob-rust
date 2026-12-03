//! The oracle: the original Lua Path of Building (PoB) computing outputs for builds.
//!
//! [`Oracle`] wraps a booted Lua VM. Load a build with [`Oracle::new_build`] or
//! [`Oracle::load_xml`], then read its computed stats as JSON with [`Oracle::outputs`].

use std::path::Path;

use anyhow::{Context, Result, bail};
use mlua::{Table, Value};
use pob_lua_host::UpstreamVm;
use serde_json::{Map, Value as Json};

pub use pob_lua_host::absolute;

/// The Lua PoB, booted and ready to load builds.
pub struct Oracle {
    vm: UpstreamVm,
}

impl Oracle {
    /// Boots PoB from its checkout root. This takes about two seconds.
    pub fn boot(upstream_root: &Path, verbose: bool) -> Result<Self> {
        Ok(Self { vm: UpstreamVm::boot(upstream_root, verbose)? })
    }

    /// Opens a fresh "new build" (level 1 default character).
    pub fn new_build(&self) -> Result<()> {
        self.vm.call_global::<()>("newBuild", ())?;
        self.check_build_loaded()
    }

    /// Loads a build from its XML text.
    ///
    /// A build for another game version (one with no `targetVersion` is for 2.6) makes PoB
    /// open its "convert this build" popup and stop loading, which would leave the previous
    /// build's state in place. Then we press the popup's convert button, as a user would; our
    /// loader converts such builds too.
    pub fn load_xml(&self, xml: &str, name: &str) -> Result<()> {
        self.vm.call_global::<()>("loadBuildFromXML", (xml, name))?;
        let build: Table = self.vm.lua().globals().get("build")?;
        if build.get::<Value>("targetVersion")?.is_nil() {
            // The last argument of `SetMode` reaches `Build:Init` as `convertBuild`.
            let convert = r#"
                local xml, name = ...
                __mainObject__.main:ClosePopup()
                __mainObject__.main:SetMode("BUILD", false, name, xml, true)
                runCallback("OnFrame")
            "#;
            self.vm.lua().load(convert).call::<()>((xml, name))?;
        }
        self.check_build_loaded()
    }

    /// Snapshot of the currently loaded build's computed outputs.
    ///
    /// Returns `{"player": ..., "minion": ...}`, copied from PoB's `build.calcsTab.mainEnv`.
    /// `minion` is `null` when the build has no minion. Only plain values (numbers, flags, text)
    /// and the per-hand tables of attacks are kept (see [`output_to_json`]).
    pub fn outputs(&self) -> Result<Json> {
        let build: Table = self.vm.lua().globals().get("build")?;
        let calcs_tab: Table = build.get("calcsTab").context("build.calcsTab missing")?;
        let main_env: Table = calcs_tab.get("mainEnv").context("calcsTab.mainEnv missing")?;

        let mut out = Map::new();
        let player: Table = main_env.get("player")?;
        out.insert("player".into(), output_to_json(&player.get::<Table>("output")?)?);
        let minion = match main_env.get::<Value>("minion")? {
            Value::Table(m) => match m.get::<Value>("output")? {
                Value::Table(o) => output_to_json(&o)?,
                _ => Json::Null,
            },
            _ => Json::Null,
        };
        out.insert("minion".into(), minion);
        Ok(Json::Object(out))
    }

    /// Turns a PoB error message into a Rust error.
    ///
    /// PoB reports load and calculation errors by setting `main.promptMsg` (a message box)
    /// instead of raising a Lua error, so we check that field after each load.
    fn check_build_loaded(&self) -> Result<()> {
        let main_obj: Table = self.vm.lua().globals().get("__mainObject__")?;
        let main: Table = main_obj.get("main")?;
        if let Value::String(msg) = main.get::<Value>("promptMsg")? {
            bail!("upstream reported an error:\n{}", msg.to_string_lossy());
        }
        Ok(())
    }
}

/// An output table as JSON: its plain values, and the `MainHand` and `OffHand` tables' plain
/// values. Other tables are left out: some outputs hold PoB objects (`ReqStrItem` is the item
/// or gem with the requirement), whose links reach most of PoB's data, and copying those blew
/// up to gigabytes for a build with an unmet requirement.
fn output_to_json(output: &Table) -> Result<Json> {
    fn plain(v: &Value) -> Option<Json> {
        match v {
            Value::Boolean(b) => Some(Json::Bool(*b)),
            Value::Integer(i) => Some(Json::from(*i)),
            Value::Number(n) if n.is_infinite() => {
                Some(Json::String(if *n > 0.0 { "inf" } else { "-inf" }.into()))
            }
            Value::Number(n) => serde_json::Number::from_f64(*n).map(Json::Number),
            Value::String(s) => Some(Json::String(s.to_string_lossy())),
            _ => None,
        }
    }
    let mut out = Map::new();
    for pair in output.pairs::<Value, Value>() {
        let (k, v) = pair?;
        let Value::String(key) = k else { continue };
        let key = key.to_string_lossy();
        if let Value::Table(t) = &v {
            if key == "MainHand" || key == "OffHand" {
                let mut hand = Map::new();
                for pair in t.pairs::<Value, Value>() {
                    let (hk, hv) = pair?;
                    if let (Value::String(hk), Some(j)) = (hk, plain(&hv)) {
                        hand.insert(hk.to_string_lossy(), j);
                    }
                }
                out.insert(key, Json::Object(hand));
            }
        } else if let Some(j) = plain(&v) {
            out.insert(key, j);
        }
    }
    Ok(Json::Object(out))
}
