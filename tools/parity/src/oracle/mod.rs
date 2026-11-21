//! Runs upstream Path of Building headless inside an embedded LuaJIT VM.

mod driver;
mod host;
pub mod json;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use mlua::{Lua, LuaOptions, StdLib, Table, Value};
use serde_json::{Map, Value as Json};

/// One running upstream PoB instance.
pub struct Oracle {
    lua: Lua,
}

impl Oracle {
    /// Boots upstream from its clone root (the directory containing `src/` and `runtime/`).
    ///
    /// Changes the process working directory to `<upstream>/src`, because upstream loads all of its
    /// files by relative path. Resolve any user-supplied paths before calling this.
    pub fn boot(upstream_root: &Path, verbose: bool) -> Result<Self> {
        let src = upstream_root.join("src");
        if !src.join("Launch.lua").is_file() {
            bail!("{} does not look like an upstream PoB checkout", upstream_root.display());
        }
        std::env::set_current_dir(&src)
            .with_context(|| format!("changing directory to {}", src.display()))?;

        // SAFETY: we need Lua's `debug` library (upstream calls debug.traceback, and we use it for
        // error reports). mlua only loads `debug` through the unsafe constructor because Lua code can
        // use it to break memory safety. We only run upstream PoB's own code from the pinned commit.
        #[allow(unsafe_code)]
        let lua =
            unsafe { Lua::unsafe_new_with(StdLib::ALL_SAFE | StdLib::DEBUG, LuaOptions::new()) };

        let run = |name: &str, code: &str| -> Result<()> {
            lua.load(code)
                .set_name(name)
                .exec()
                .map_err(|e| anyhow!("upstream boot ({name}) failed:\n{e}"))
        };
        run("stage1_stubs", driver::STAGE1_STUBS)?;
        host::install(&lua, verbose).map_err(|e| anyhow!("installing host functions: {e}"))?;
        run("stage2_shims", driver::STAGE2_SHIMS)?;
        run("stage3_launch", driver::STAGE3_LAUNCH)?;
        Ok(Self { lua })
    }

    /// Opens a fresh "new build" (level 1 Scion-equivalent default character).
    pub fn new_build(&self) -> Result<()> {
        self.call0("newBuild").context("newBuild()")
    }

    /// Loads a build from its XML text.
    pub fn load_xml(&self, xml: &str, name: &str) -> Result<()> {
        let f: mlua::Function = self.lua.globals().get("loadBuildFromXML")?;
        f.call::<()>((xml, name)).map_err(|e| anyhow!("loadBuildFromXML failed:\n{e}"))?;
        self.check_build_loaded()
    }

    /// Snapshot of the currently loaded build's computed outputs.
    pub fn outputs(&self) -> Result<Json> {
        let build: Table = self.lua.globals().get("build")?;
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

    fn call0(&self, name: &str) -> Result<()> {
        let f: mlua::Function = self.lua.globals().get(name)?;
        f.call::<()>(()).map_err(|e| anyhow!("{name} failed:\n{e}"))?;
        self.check_build_loaded()
    }

    /// Upstream reports load/calc errors through `main.promptMsg` instead of raising.
    fn check_build_loaded(&self) -> Result<()> {
        let main_obj: Table = self.lua.globals().get("__mainObject__")?;
        let main: Table = main_obj.get("main")?;
        if let Value::String(msg) = main.get::<Value>("promptMsg")? {
            bail!("upstream reported an error:\n{}", msg.to_string_lossy());
        }
        Ok(())
    }
}

/// Resolves `p` against the current directory (call before [`Oracle::boot`] changes it).
pub fn absolute(p: &Path) -> Result<PathBuf> {
    std::path::absolute(p).with_context(|| format!("resolving {}", p.display()))
}
