//! PoB's "Buy Similar" window for the items of the committed builds and some of its unique items:
//! the rows it shows, and the trade search it makes with nothing ticked and with everything ticked.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let dirs = ["crates/pob-build/tests/fixtures/load", "crates/pob-calc/tests/fixtures/builds"];
    set_build_files_from(vm, &dirs)?;
    let raw: Table = vm.eval("buy similar fixture", BUY_SIMILAR_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  buy similar fixture: {} items", v.as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-build/tests/fixtures/buy_similar.json.gz".into(), v)])
}

const BUY_SIMILAR_LUA: &str = r##"
local buySimilar = require("Classes.CompareBuySimilar")
local tradeHelpers = require("Classes.TradeHelpers")

-- What the window is made of, and the search as plain JSON.
local window, link
main.OpenPopup = function(self, width, height, title, controls) window = controls end
tradeHelpers.B64GzipEncode = function(text) return text end
Copy = function() end
OpenURL = function(url) link = url end
local leagues = { FetchLeagues = function(self, realm, callback) callback({ "Standard", "Mirage" }) end }
-- PoB compares each line with every stat text of the game, which is slow: do each line once.
local findTradeHash, known = tradeHelpers.findTradeHash, {}
tradeHelpers.findTradeHash = function(line)
    known[line] = known[line] or { findTradeHash(line) }
    return copyTable(known[line][1]), known[line][2], known[line][3], known[line][4]
end
local fakeBuild = { itemsTab = { tradeQuery = { tradeQueryRequests = leagues } } }

local function search(listed)
    window.listedDrop.selIndex = listed
    window.listedDrop.selFunc(listed)
    window.search.onClick()
    return link
end

local function rows(prefix)
    local out = {}
    for i = 1, 100 do
        local label = window[prefix .. i .. "Label"]
        if not label then break end
        local min = window[prefix .. i .. "Min"]
        table.insert(out, { label = label.label, min = min and min.buf })
    end
    return out
end

-- An item's text with the bases of its variants in a fixed order; PoB writes them in any order.
local function rawText(item)
    local anyOrder = pairs
    pairs = function(list)
        local keys, i = {}, 0
        for key in anyOrder(list) do table.insert(keys, key) end
        table.sort(keys, function(a, b) return tostring(a) < tostring(b) end)
        return function()
            i = i + 1
            if keys[i] ~= nil then return keys[i], list[keys[i]] end
        end
    end
    local text = item:BuildRaw()
    pairs = anyOrder
    return text
end

local out, seen = {}, {}
local function add(item, slot)
    local text = rawText(item)
    if seen[text .. slot] then return end
    seen[text .. slot] = true
    buySimilar.openPopup(item, slot, fakeBuild)
    local case = {
        text = text,
        slot = slot,
        heading = (window.nameLabel or window.categoryLabel).label,
        defences = rows("def"),
        mods = rows("mod"),
    }
    case.plain = search(1)
    for name, control in pairs(window) do
        if name:match("Check$") and (not control.enabled or type(control.enabled) ~= "function" or control.enabled()) then
            control.state = true
        end
    end
    if window.ilvlMin then
        window.ilvlMin.buf = "80"
        window.def1Max = window.def1Max and (function() window.def1Max.buf = "2000" return window.def1Max end)()
    end
    if window.mod1Max then window.mod1Max.buf = "150.5" end
    case.ticked = search(3)
    table.insert(out, case)
end

-- A unique item's name is looked up in PoB's list, which loads while frames pass.
while main.uniqueDB.loading do
    runCallback("OnFrame")
end

-- PoB goes through them in an order that differs from run to run (docs/upstream-quirks.md, Q114).
-- By name, the fixture stays the same.
local anyOrder, uniques = pairs, {}
for key, item in pairs(main.uniqueDB.list) do table.insert(uniques, { key, item }) end
table.sort(uniques, function(a, b) return a[2].name < b[2].name end)
pairs = function(list)
    if list ~= main.uniqueDB.list then return anyOrder(list) end
    local i = 0
    return function()
        i = i + 1
        if uniques[i] then return uniques[i][1], uniques[i][2] end
    end
end

-- Builds with many kinds of items: the others would only cost time.
local wanted = { ["10"] = true, ["11"] = true, ["12"] = true, ["52"] = true, ["64"] = true, ["72"] = true,
    ["76"] = true, ["79"] = true, ["81"] = true, ["84"] = true, ["86"] = true, ["92"] = true }
for _, file in ipairs(BUILD_FILES) do
    local short = file.name:match("([^/]+)%.xml$")
    wanted[file] = wanted[short:sub(1, 2)] or short:find("items") or short:find("sink") or short:find("legacy")
end
for _, file in ipairs(BUILD_FILES) do if wanted[file] then
    __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
    runCallback("OnFrame")
    local tab = build.itemsTab
    for _, slot in ipairs(tab.orderedSlots) do
        local item = tab.items[slot.selItemId]
        if item then add(item, slot.slotName) end
    end
end end


-- Some of the unique items, and those with lines of a special kind.
local special = { "Replica", "Foulborn", "Watcher's Eye", "Forbidden Fl", "Glorious Vanity", "Lethal Pride",
    "Brutal Restraint", "Militant Faith", "Elegant Hubris", "Heroic Tragedy", "Thread of Hope",
    "Impossible Escape", "Megalomaniac", "Voices", "Grants Level", "reduced" }
local n = 0
for _, kind in ipairs({ "amulet", "belt", "body", "boots", "bow", "claw", "flask", "gloves", "helmet",
    "jewel", "ring", "shield", "staff", "wand" }) do
    for _, raw in ipairs(data.uniques[kind]) do
        n = n + 1
        local wanted = n % 30 == 0
        for i, word in ipairs(special) do
            wanted = wanted or raw:find(word, 1, true) and ((i > 1 and i < 15) or n % 8 == 0)
        end
        if wanted then
            local item = new("Item"):Item(raw, "UNIQUE", true)
            if item.base then
                add(new("Item"):Item(rawText(item)), item:GetPrimarySlot())
            end
        end
    end
end
pairs = anyOrder
return out
"##;
