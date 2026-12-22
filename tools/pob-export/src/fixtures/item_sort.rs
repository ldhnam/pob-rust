//! The item browser's "Sort by" a stat (`ItemDBControl:ListBuilder`) on some calc test builds:
//! each listed unique's power and the sorted list.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("item sort fixture", ITEM_SORT_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item sort fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/item_sort.json.gz".into(), v)])
}

const ITEM_SORT_LUA: &str = r##"
-- (build file, stat, search, slot choice): filters keep the slower builds' lists short.
local wanted = {
    { "09-items-shadow.xml", "CombinedDPS", "", 1 },
    { "66-full-dps-witch.xml", "FullDPS", "", 8 },
    { "10-jewels-witch.xml", "Life", "", 11 },
    { "11-flasks-ranger.xml", "TotalEHP", "", 12 },
    { "23-rf-templar.xml", "FireTakenHit", "resist", 1 },
    { "31-zombies-flasks-witch.xml", "MinionLife", "minion", 1 },
}
local cases, stats = {}, {}
for _, case in ipairs(wanted) do
    local found = false
    for _, file in ipairs(BUILD_FILES) do
        if file.name:match("([^/]+)$") == case[1] then
            found = true
            __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
            runCallback("OnFrame")
            local frames = 0
            while main.uniqueDB.loading do
                runCallback("OnFrame")
                frames = frames + 1
                assert(frames < 5000, "the unique list didn't load")
            end
            local control = build.itemsTab.controls.uniqueDB
            control:SetSortMode(case[2])
            assert(control.sortDetail.stat == case[2], "no such stat: " .. case[2])
            control.controls.search.buf = case[3]
            control.controls.slot.selIndex = case[4]
            -- The Items tab does this on every draw: sockets that aren't allocated don't count.
            build.itemsTab:UpdateSockets()
            -- `ListBuilder` yields now and then, so it runs in a coroutine to the end.
            local co = coroutine.create(function() control:ListBuilder() end)
            while coroutine.status(co) ~= "dead" do
                local ok, err = coroutine.resume(co)
                if not ok then error(err) end
            end
            local list = {}
            for i, item in ipairs(control.list) do
                local power = item.measuredPower
                -- JSON has no infinity: an item that fits nowhere has no power.
                list[i] = { name = item.name, power = power ~= -math.huge and power or nil }
            end
            cases[#cases + 1] = { file = file.name, stat = case[2], search = case[3], slot = case[4], list = list }
            if #stats == 0 then
                for i, s in ipairs(control.sortDropList) do stats[i] = s.label end
            end
        end
    end
    assert(found, "no build file " .. case[1])
end
return { stats = stats, cases = cases }
"##;
