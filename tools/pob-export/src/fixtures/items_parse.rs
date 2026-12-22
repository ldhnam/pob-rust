//! `Item:ParseRaw` results for every unique (as PoB's unique list loads them, plus once per
//! selected variant) and every rare template: the fields `ParseRaw` sets and every mod line.
//! Variant cases point at their item (1-based) instead of repeating its text. Written gzipped.
//! `BuildModList` is switched off while parsing, so this is `ParseRaw`'s own result.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::ITEM_DUMP_LUA;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("item parse fixture", &format!("{ITEM_DUMP_LUA}{ITEMS_PARSE_LUA}"))?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  item parse fixture: {} items, {} variant cases",
        v["items"].as_array().map_or(0, Vec::len),
        v["variants"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-items/tests/fixtures/items_parse.json.gz".into(), v)])
}

const ITEMS_PARSE_LUA: &str = r##"
-- Record ParseRaw on its own: BuildModList (ported separately) re-parses mod lines at their
-- rolls, sets sources and rewrites sockets, so it's swapped for a no-op while parsing.
new("Item")
local itemClass = common.classes.Item
local realBuildModList = itemClass.BuildModList
itemClass.BuildModList = function(self) self.jewelData = {} end

local raws = {}
for typeName, list in pairs(data.uniques) do
    for _, raw in ipairs(list) do raws[#raws + 1] = { raw = raw, rarity = "UNIQUE" } end
end
for _, raw in ipairs(data.rares) do raws[#raws + 1] = { raw = raw, rarity = "RARE" } end
table.sort(raws, function(a, b) return a.raw < b.raw end)

local items, variants = {}, {}
pairs = sortedPairs
for _, r in ipairs(raws) do
    local ok, item = pcall(function() return new("Item"):Item(r.raw, r.rarity, true) end)
    if ok then
        items[#items + 1] = dump(item, r.raw, r.rarity)
        -- Each variant selected the way PoB saves it: "Selected Variant: N" after the last
        -- "Variant:" line.
        if item.variantList and not item.usesVariantGroups then
            for v = 1, #item.variantList do
                local text, done = {}, false
                local rawLines = {}
                for l in (r.raw .. "\n"):gmatch("([^\n]*)\n") do rawLines[#rawLines + 1] = l end
                local last = 0
                for i, l in ipairs(rawLines) do if l:match("^Variant:") then last = i end end
                for i, l in ipairs(rawLines) do
                    text[#text + 1] = l
                    if i == last then text[#text + 1] = "Selected Variant: " .. v end
                end
                local raw = table.concat(text, "\n")
                local vi = new("Item"):Item(raw, r.rarity, true)
                variants[#variants + 1] = { item = #items, selected = v, variant = vi.variant,
                    baseName = vi.baseName, name = vi.name, type = vi.type }
            end
        end
    else
        items[#items + 1] = { raw = r.raw, rarityArg = r.rarity, error = tostring(item) }
    end
end
pairs = realPairs
itemClass.BuildModList = realBuildModList
return { items = items, variants = variants }
"##;
