//! The item browser (`ItemDBControl`): its lists, the rare templates' text after `Item:Craft`,
//! and which items each filter choice and some searches list, in order.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("item browser fixture", ITEM_DB_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  item browser fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/item_db.json.gz".into(), v)])
}

const ITEM_DB_LUA: &str = r##"
newBuild()
-- PoB loads its item lists over several frames.
local frames = 0
while main.uniqueDB.loading or main.rareDB.loading do
    runCallback("OnFrame")
    frames = frames + 1
    assert(frames < 5000, "the item lists didn't load")
end
local character = { level = 60, str = 100, dex = 120, int = 80 }
build.characterLevel = character.level
local output = build.calcsTab.mainOutput
output.Str, output.Dex, output.Int = character.str, character.dex, character.int
local out = { character = character, dbs = {}, cases = {} }
local searches = { "life", "of the", "Fire|cold", "(fire|cold) damage", "increased (attack|cast) speed",
    "+1 to level", "100%", "foulborn", "energyshield", "critical strike", "kaom", "(open", "a.b", "nothing has this" }
for _, name in ipairs({ "unique", "rare" }) do
    local control = build.itemsTab.controls[name .. "DB"]
    if not control.leaguesAndTypesLoaded then control:LoadLeaguesAndTypes() end
    local c = control.controls
    -- Each item's place in the list sorted by name, to write the cases as numbers.
    local names, place, raws = {}, {}, {}
    for itemName in pairs(control.db.list) do names[#names + 1] = itemName end
    table.sort(names)
    for i, itemName in ipairs(names) do
        place[itemName] = i
        if name == "rare" then raws[i] = control.db.list[itemName]:BuildRaw() end
    end
    out.dbs[name] = { names = names, raws = raws, types = control.typeList, leagues = control.leagueList,
        slots = control.slotList, sources = c.obtainable and c.obtainable.list,
        requirements = c.requirement and c.requirement.list, searchModes = c.searchMode.list }
    local function run(choices)
        for _, k in ipairs({ "slot", "type", "league", "requirement", "obtainable", "searchMode" }) do
            if c[k] then c[k].selIndex = choices[k] or 1 end
        end
        c.search.buf = choices.search or ""
        control:ListBuilder()
        local listed = {}
        for i, item in ipairs(control.list) do listed[i] = place[item.name] end
        out.cases[#out.cases + 1] = { db = name, choices = choices, listed = listed }
    end
    run({ slot = 1 })
    for _, k in ipairs({ "slot", "type", "league", "requirement", "obtainable" }) do
        for i = 2, c[k] and #c[k].list or 1 do run({ [k] = i }) end
    end
    for _, search in ipairs(searches) do
        for mode = 1, 3 do run({ search = search, searchMode = mode, obtainable = 2 }) end
    end
    run({ slot = 9, type = 3, requirement = 4, search = "resist" })
end
return out
"##;
