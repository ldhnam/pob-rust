//! PoB's state after loading each committed build file: build attributes, tree specs, items
//! and item sets, skill sets (after gem processing), config sets and notes.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{BUILD_STATE_LUA, set_build_files};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files(vm)?;
    let raw: Table =
        vm.eval("build load fixture", &format!("{BUILD_STATE_LUA}{BUILD_LOAD_LUA}"))?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  build load fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/build_load.json.gz".into(), v)])
}

const BUILD_LOAD_LUA: &str = r##"
local builds = {}
-- Calc setup changes the loaded state (it syncs socket groups for item-granted skills), so the
-- state is captured at the first calc pass, right after the loaders and their post-load steps.
local CalcsTab = common.classes.CalcsTab
local buildOutput = CalcsTab.BuildOutput
local dump
CalcsTab.BuildOutput = function(self, ...)
    if dump then dump(); dump = nil end
    return buildOutput(self, ...)
end
for _, file in ipairs(BUILD_FILES) do
    local r = { file = file.name }
    dump = function()
        buildState(build, r)
    end
    -- Old (2.6) builds ask whether to convert them; accept, like the Rust loader does.
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    if dump then error("no calc pass while loading " .. file.name) end
    builds[#builds + 1] = r
end
CalcsTab.BuildOutput = buildOutput
return { builds = builds }
"##;
