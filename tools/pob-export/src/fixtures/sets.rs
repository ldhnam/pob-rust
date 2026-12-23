//! What PoB saves after its lists of passive trees, skill sets, item sets and config sets are used:
//! sets made, copied, renamed, deleted, moved and chosen with the controls of the "Manage..."
//! popups.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files(vm)?;
    let raw: Table = vm.eval("sets fixture", SETS_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  sets fixture: {} builds", v["builds"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/sets.json.gz".into(), v)])
}

const SETS_LUA: &str = r##"
-- As in the `build_save` fixture: calculations change what gets saved, so they give nothing.
local CalcsTab = common.classes.CalcsTab
local buildOutput = CalcsTab.BuildOutput
CalcsTab.BuildOutput = function(self)
    self.mainEnv = { player = { mainSkill = { skillFlags = {} } } }
    self.mainOutput = { Minion = {}, SkillDPS = {} }
    self.calcsEnv = self.mainEnv
    self.calcsOutput = self.mainOutput
end
local main = __mainObject__.main

-- The lists in the "Manage..." popups.
local function setList(kind)
    local rect = { 0, 0, 350, 200 }
    if kind == "tree" then return new("PassiveSpecListControl"):PassiveSpecListControl(nil, rect, build.treeTab) end
    if kind == "skills" then return new("SkillSetListControl"):SkillSetListControl(nil, rect, build.skillsTab) end
    if kind == "items" then return new("ItemSetListControl"):ItemSetListControl(nil, rect, build.itemsTab) end
    return new("ConfigSetListControl"):ConfigSetListControl(nil, rect, build.configTab)
end
-- Types a name into the popup that opened, and saves it.
local function name(title)
    local controls = main.popups[1].controls
    controls.edit:SetText(title, true)
    controls.save.onClick()
end
-- Places count from 0, as in our `SetChange`.
local function change(kind, op, a, b)
    local list = setList(kind)
    if op == "new" then
        list.controls.new.onClick()
        name(a)
        return
    end
    list.selIndex, list.selValue = a + 1, list.list[a + 1]
    if op == "select" then
        list:OnSelClick(a + 1, list.selValue, true)
    elseif op == "copy" then
        list.controls.copy.onClick()
        name(b)
    elseif op == "rename" then
        list.controls.rename.onClick()
        name(b)
    elseif op == "delete" then
        list:OnSelDelete(a + 1, list.selValue)
        if main.popups[1] then main.popups[1].controls.confirm.onClick() end
    elseif op == "move" then
        table.remove(list.list, a + 1)
        table.insert(list.list, b + 1, list.selValue)
        list:OnOrderChange()
    end
end

local steps = {
    { "tree", "copy", 0, "Copied tree" }, { "tree", "select", 1 }, { "tree", "new", "New tree" },
    { "tree", "rename", 1, "Renamed & <moved>" }, { "tree", "move", 1, 0 }, { "tree", "delete", 0 },
    { "tree", "select", 1 }, { "tree", "delete", 0 },
    { "skills", "new", "New skills" }, { "skills", "copy", 0, "Copied skills" }, { "skills", "move", 2, 0 },
    { "skills", "delete", 0 }, { "skills", "rename", 0, "First skills" }, { "skills", "select", 1 },
    { "skills", "select", 0 },
    { "items", "new", "New items" }, { "items", "copy", 0, "Copied items" }, { "items", "select", 1 },
    { "items", "delete", 1 }, { "items", "rename", 1, "Renamed items" }, { "items", "move", 0, 1 },
    { "config", "new", "New config" }, { "config", "copy", 0, "Copied config" }, { "config", "delete", 2 },
    { "config", "select", 0 }, { "config", "rename", 0, "First config" }, { "config", "move", 1, 0 },
}
local out = {}
for _, file in ipairs(BUILD_FILES) do
    -- One with several sets of each kind, one with the layouts of old versions, one with jewels.
    if file.name:match("07%-kitchen%-sink") or file.name:match("08%-legacy%-layout") or file.name:match("09%-legacy%-sets") then
        main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        local done = {}
        for i, s in ipairs(steps) do
            local ok, err = pcall(change, s[1], s[2], s[3], s[4])
            if not ok then error(file.name .. ", step " .. i .. ": " .. tostring(err)) end
            done[i] = { kind = s[1], op = s[2], a = s[3], b = s[4], xml = build:SaveDB("fixture") }
        end
        out[#out + 1] = { file = file.name, steps = done }
    end
end
CalcsTab.BuildOutput = buildOutput
return { builds = out }
"##;
