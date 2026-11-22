//! Dev-tool helper: boots the original Lua Path of Building (PoB) headless in an embedded LuaJIT.
//!
//! [`UpstreamVm::boot`] runs three Lua stages from `driver.rs` plus the Rust host functions from
//! `host.rs`, leaving PoB fully initialised with all game data loaded. [`json`] turns Lua tables
//! into JSON. Used by `tools/parity` (to compute reference outputs) and `tools/pob-export` (to load
//! PoB's data files exactly the way PoB does). Never used by the shipped app.

mod driver;
mod host;
pub mod json;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use mlua::{FromLuaMulti, IntoLuaMulti, Lua, LuaOptions, StdLib};

/// A running PoB instance, after `Launch.lua` and `Main` have initialised, so all game data is
/// loaded.
pub struct UpstreamVm {
    lua: Lua,
}

impl UpstreamVm {
    /// Boots PoB from its checkout root (the directory containing `src/` and `runtime/`).
    ///
    /// Changes the process working directory to `<checkout>/src`, because PoB loads all of its
    /// files by relative path. Resolve any user-supplied paths (see [`absolute`]) before calling
    /// this.
    pub fn boot(upstream_root: &Path, verbose: bool) -> Result<Self> {
        let src = upstream_root.join("src");
        if !src.join("Launch.lua").is_file() {
            bail!("{} does not look like an upstream PoB checkout", upstream_root.display());
        }
        std::env::set_current_dir(&src)
            .with_context(|| format!("changing directory to {}", src.display()))?;

        // SAFETY: we need Lua's `debug` library (PoB calls `debug.traceback`, and we use it for
        // error reports). mlua only loads `debug` through the unsafe constructor because Lua code
        // can use it to break memory safety. We only run PoB's own code from the pinned commit.
        #[allow(unsafe_code)]
        let lua =
            unsafe { Lua::unsafe_new_with(StdLib::ALL_SAFE | StdLib::DEBUG, LuaOptions::new()) };

        // A closure that borrows `lua`, so each stage below is one short call.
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

    /// The underlying Lua state, for reading PoB's globals or running extra code.
    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    /// Calls a global Lua function by name, with readable errors.
    ///
    /// `R: FromLuaMulti` is the Rust type to convert the Lua return values into, and
    /// `impl IntoLuaMulti` accepts any argument value mlua can pass in (a tuple for several).
    pub fn call_global<R: FromLuaMulti>(&self, name: &str, args: impl IntoLuaMulti) -> Result<R> {
        let f: mlua::Function =
            self.lua.globals().get(name).map_err(|e| anyhow!("global `{name}`: {e}"))?;
        f.call(args).map_err(|e| anyhow!("{name} failed:\n{e}"))
    }

    /// Runs a Lua chunk for its side effects, with readable errors.
    pub fn exec(&self, name: &str, code: &str) -> Result<()> {
        self.lua.load(code).set_name(name).exec().map_err(|e| anyhow!("{name} failed:\n{e}"))
    }

    /// Evaluates a Lua chunk and returns its result, with readable errors.
    pub fn eval<R: mlua::FromLua>(&self, name: &str, code: &str) -> Result<R> {
        self.lua.load(code).set_name(name).eval().map_err(|e| anyhow!("{name} failed:\n{e}"))
    }
}

/// Resolves `p` against the current directory (call before [`UpstreamVm::boot`] changes it).
pub fn absolute(p: &Path) -> Result<PathBuf> {
    std::path::absolute(p).with_context(|| format!("resolving {}", p.display()))
}
