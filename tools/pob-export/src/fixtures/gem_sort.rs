//! PoB's "Sort gems by DPS" (`GemSelectControl`'s sort cache) for gem slots of calc test
//! builds: the gems the picker offers, which supports fit, each calculated gem's DPS and
//! colour, and the sorted list.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("gem sort fixture", GEM_SORT_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  gem sort fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/gem_sort.json.gz".into(), v)])
}

const GEM_SORT_LUA: &str = r##"
-- (build file, socket group, gem slot, DPS field); a slot past the group's gems is the empty
-- slot a new gem goes in.
local wanted = {
    { "66-full-dps-witch.xml", 1, 3, "CombinedDPS" },
    { "66-full-dps-witch.xml", 1, 2, "FullDPS" },
    { "31-zombies-flasks-witch.xml", 1, 3, "CombinedDPS" },
    { "44-cast-on-crit-duelist.xml", 1, 5, "TotalDPS" },
}
local function plainId(key) return (key:gsub("^Default:", "")) end
-- PoB marks a skill as having a global effect only once it has read such a stat for it, so the
-- gems it calculates depend on what ran before. Reading every gem's stats first settles that.
for _, gem in pairs(data.gems) do
    local skill = gem.grantedEffect
    for _, stat in ipairs(skill.stats or {}) do local _ = skill.statMap[stat] end
    for _, stat in ipairs(skill.constantStats or {}) do local _ = skill.statMap[stat[1]] end
end
local cases = {}
for _, case in ipairs(wanted) do
    for _, file in ipairs(BUILD_FILES) do
        if file.name:match("([^/]+)$") == case[1] then
            __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
            runCallback("OnFrame")
            local tab = build.skillsTab
            tab.sortGemsByDPSField = case[4]
            tab:SetDisplayGroup(tab.socketGroupList[case[2]])
            local ctrl = tab.gemSlots[case[3]].nameSpec
            ctrl.sortCache = nil
            ctrl:UpdateSortCache()
            -- PoB lists the gems before it calculates them; `DPSBuilder` sorts that list again.
            ctrl:BuildList("")
            -- `DPSBuilder` yields now and then, so it runs in a coroutine to the end.
            local co = coroutine.create(function() ctrl:DPSBuilder() end)
            while coroutine.status(co) ~= "dead" do
                local ok, err = coroutine.resume(co)
                if not ok then error(err) end
            end
            ctrl:BuildList("")
            local cache = ctrl.sortCache
            local gems, canSupport, calculated, list = {}, {}, {}, {}
            for key in pairs(ctrl.gems) do gems[#gems + 1] = plainId(key) end
            table.sort(gems)
            for key in pairs(cache.canSupport) do canSupport[#canSupport + 1] = plainId(key) end
            table.sort(canSupport)
            for key, colour in pairs(cache.dpsColor) do
                if colour ~= "" then
                    calculated[#calculated + 1] = { id = plainId(key), dps = cache.dps[key], colour = colour }
                end
            end
            table.sort(calculated, function(a, b) return a.id < b.id end)
            for _, key in ipairs(ctrl.list) do list[#list + 1] = plainId(key) end
            cases[#cases + 1] = { file = file.name, group = case[2], slot = case[3], field = case[4],
                defaultLevel = tab.defaultGemLevel, defaultQuality = tab.defaultGemQuality or 0,
                baseDPS = cache.baseDPS, gems = gems, canSupport = canSupport, calculated = calculated,
                list = list }
        end
    end
end
return { cases = cases }
"##;
