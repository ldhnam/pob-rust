//! What PoB writes when it saves each committed build file right after loading it.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files(vm)?;
    // Calculations change what gets saved (minion choices, socket groups for item skills,
    // stats), so they are replaced by an empty result: this records load-then-save only.
    let lua = r#"
local CalcsTab = common.classes.CalcsTab
local buildOutput = CalcsTab.BuildOutput
CalcsTab.BuildOutput = function(self)
    self.mainEnv = { player = { mainSkill = { skillFlags = {} } } }
    self.mainOutput = { Minion = {}, SkillDPS = {} }
    self.calcsEnv = self.mainEnv
    self.calcsOutput = self.mainOutput
end
local out = {}
for _, file in ipairs(BUILD_FILES) do
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    out[#out + 1] = { file = file.name, xml = build:SaveDB("fixture") }
end
CalcsTab.BuildOutput = buildOutput
return { builds = out }
"#;
    let raw: Table = vm.eval("build save fixture", lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  build save fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/build_save.json.gz".into(), v)])
}
