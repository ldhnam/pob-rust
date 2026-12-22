//! `Item:ParseRaw` results for item texts in the game's clipboard and advanced copy formats:
//! every text PoB's own item specs parse (recorded by running the spec files with stand-ins for
//! the test framework), each parsed again afterwards in a clean state.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{ITEM_DUMP_LUA, SPEC_ITEMS_LUA};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let lua = format!("{ITEM_DUMP_LUA}{SPEC_ITEMS_LUA}{ITEMS_GAME_LUA}");
    let raw: Table = vm.eval("game item fixture", &lua)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  game item fixture: {} items", v["items"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-items/tests/fixtures/items_game.json.gz".into(), v)])
}

const ITEMS_GAME_LUA: &str = r##"
local recorded = recordSpecItems()
local itemClass = common.classes.Item
-- Parse each recorded text again, in a clean state, with BuildModList switched off.
local realBuildModList = itemClass.BuildModList
itemClass.BuildModList = function(self) self.jewelData = {} end
table.sort(recorded, function(a, b)
    if a.raw ~= b.raw then return a.raw < b.raw end
    return tostring(a.rarity) .. tostring(a.highQuality) < tostring(b.rarity) .. tostring(b.highQuality)
end)
local items = {}
pairs = sortedPairs
for _, r in ipairs(recorded) do
    local ok, item = pcall(function() return new("Item"):Item(r.raw, r.rarity, r.highQuality) end)
    if ok then
        local o = dump(item, r.raw, r.rarity)
        o.highQuality = r.highQuality
        items[#items + 1] = o
    end
end
pairs = realPairs
itemClass.BuildModList = realBuildModList
return { items = items }
"##;
