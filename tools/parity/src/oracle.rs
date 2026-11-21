//! The oracle: upstream PoB computing outputs for builds.

use std::path::Path;

use anyhow::{Context, Result, bail};
use mlua::{Table, Value};
use pob_lua_host::{UpstreamVm, json};
use serde_json::{Map, Value as Json};

pub use pob_lua_host::absolute;

/// Upstream PoB, booted and ready to load builds.
pub struct Oracle {
    vm: UpstreamVm,
}

impl Oracle {
    pub fn boot(upstream_root: &Path, verbose: bool) -> Result<Self> {
        Ok(Self { vm: UpstreamVm::boot(upstream_root, verbose)? })
    }

    /// Opens a fresh "new build" (level 1 default character).
    pub fn new_build(&self) -> Result<()> {
        self.vm.call_global::<()>("newBuild", ())?;
        self.check_build_loaded()
    }

    /// Loads a build from its XML text.
    pub fn load_xml(&self, xml: &str, name: &str) -> Result<()> {
        self.vm.call_global::<()>("loadBuildFromXML", (xml, name))?;
        self.check_build_loaded()
    }

    /// Snapshot of the currently loaded build's computed outputs.
    pub fn outputs(&self) -> Result<Json> {
        let build: Table = self.vm.lua().globals().get("build")?;
        let calcs_tab: Table = build.get("calcsTab").context("build.calcsTab missing")?;
        let main_env: Table = calcs_tab.get("mainEnv").context("calcsTab.mainEnv missing")?;

        let mut out = Map::new();
        let player: Table = main_env.get("player")?;
        out.insert("player".into(), json::table_to_json(&player.get::<Table>("output")?)?);
        let minion = match main_env.get::<Value>("minion")? {
            Value::Table(m) => match m.get::<Value>("output")? {
                Value::Table(o) => json::table_to_json(&o)?,
                _ => Json::Null,
            },
            _ => Json::Null,
        };
        out.insert("minion".into(), minion);
        Ok(Json::Object(out))
    }

    /// Upstream reports load/calc errors through `main.promptMsg` instead of raising.
    fn check_build_loaded(&self) -> Result<()> {
        let main_obj: Table = self.vm.lua().globals().get("__mainObject__")?;
        let main: Table = main_obj.get("main")?;
        if let Value::String(msg) = main.get::<Value>("promptMsg")? {
            bail!("upstream reported an error:\n{}", msg.to_string_lossy());
        }
        Ok(())
    }
}
