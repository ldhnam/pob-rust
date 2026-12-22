//! PoB's timeless jewel search (`TreeTab:FindTimelessJewel`), driven through the popup's own
//! controls: for every jewel type, the lists it offers and the results of searches with weights,
//! minimums, the allocated filter, protected passives, all sockets and generated fallback weights.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("timeless search fixture", TIMELESS_SEARCH_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!(
        "  timeless search fixture: {} searches",
        v["searches"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![("crates/pob-calc/tests/fixtures/timeless_search.json.gz".into(), v)])
}

const TIMELESS_SEARCH_LUA: &str = r##"
local out = { searches = {}, lists = {}, sockets = {}, fallback = {} }
local function load(name)
    for _, file in ipairs(BUILD_FILES) do
        if file.name:match(name) then
            __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
            runCallback("OnFrame")
            while main.popups[1] do main:ClosePopup() end
            -- Without a list of leagues the popup would fetch one.
            build.treeTab.tradeLeaguesList = { pc = { "Standard" } }
            build.treeTab:FindTimelessJewel()
            local c = main.popups[1].controls
            local labels = {}
            for i, s in ipairs(c.socketSelect.list) do labels[i] = { id = s.id, label = s.label, keystone = s.keystone } end
            out.sockets[file.name] = labels
            return c, file.name
        end
    end
    error("no build " .. name)
end
local function setBox(control, state)
    if (control.state or false) ~= state then
        control.state = state
        control.changeFunc(state)
    end
end
local function setSocket(c, id)
    for i, s in ipairs(c.socketSelect.list) do
        if s.id == id then c.socketSelect:SetSel(i) return end
    end
    error("no socket " .. id)
end
local function sorted(names)
    local copy = {}
    for i, n in ipairs(names) do copy[i] = n end
    table.sort(copy)
    return copy
end
-- PoB adds weights and lists names in the order of `pairs`, which depends on what ran before. These
-- take that out: the last digits of sums, and the order of the names below a tooltip's line.
local function round(n)
    return tonumber(string.format("%.12g", n))
end
local function steady(text)
    text = text:gsub("%d+%.%d+", function(n) return #n > 12 and string.format("%.12g", tonumber(n)) or nil end)
    local head, names = text:match("^(.-\n%^8)(.*)$")
    if not head then return text end
    local list = {}
    for name in (names .. "\n"):gmatch("(.-)\n") do list[#list + 1] = name end
    table.sort(list)
    return head .. table.concat(list, "\n")
end
-- A tooltip that keeps its lines.
local function recorder()
    local lines = {}
    return {
        CheckForUpdate = function() return true end, Clear = function() end,
        AddLine = function(_, _, text) lines[#lines + 1] = text end,
    }, lines
end
-- Runs a search. `o`: type, socket, list, fallback, filter, distance, minimum, protect (names),
-- conqueror, devotion, allocate.
local function search(c, file, o)
    local td = build.timelessData
    c.jewelSelect:SetSel(o.type)
    c.conquerorSelect:SetSel(o.conqueror or 1)
    c.devotionSelect1:SetSel(o.devotion and o.devotion[1] or 1)
    c.devotionSelect2:SetSel(o.devotion and o.devotion[2] or 1)
    setSocket(c, o.socket)
    setBox(c.socketFilter, false)
    setBox(c.socketFilter, o.filter or false)
    setBox(c.socketAllocate, o.allocate or false)
    c.socketFilterAdditionalDistance:SetVal((o.distance or 0) / 10)
    c.searchList:SetText(o.list or "", true)
    c.searchListFallback:SetText(o.fallback or "", true)
    c.totalMinimumWeight:SetText(o.minimum and tostring(o.minimum) or "", true)
    local offered, protected = {}, {}
    local i = 1
    while c["protectAllocatedBox" .. i] do
        local box = c["protectAllocatedBox" .. i]
        offered[i] = box.label
        if o.protect and o.protect[i] then
            protected[#protected + 1] = box.label
            box.state = true
            box.changeFunc(true)
        end
        i = i + 1
    end
    c.searchButton.onClick()
    local sum, step = 0, o.socket == -1 and 2503 or 211
    local results, totals = {}, {}
    local ids = {}
    for id, d in pairs(td.sharedResults.desiredNodes or {}) do
        ids[#ids + 1] = { id = id, index = d.desiredIdx, name = d.displayName, weight = d.nodeWeight, weight2 = d.nodeWeight2 }
    end
    table.sort(ids, function(a, b) return a.index < b.index end)
    -- Of equally good results, the one with the lowest seed (and socket).
    local best
    for n, r in ipairs(td.searchResults) do
        if round(r.total) ~= round(td.searchResults[1].total) then break end
        local b = td.searchResults[best or n]
        if not best or r.seed < b.seed or (r.seed == b.seed and (r.socketId or 0) < (b.socketId or 0)) then best = n end
    end
    for n, r in ipairs(td.searchResults) do
        sum = sum + r.total
        if n <= 20 then totals[n] = round(r.total) end
        if n == best or r.seed % step == 0 then
            local nodes = {}
            for _, d in ipairs(ids) do
                if r[d.id] then nodes[d.id] = sorted(r[d.id].targetNodeNames) end
            end
            results[#results + 1] = { seed = r.seed, socket = r.socketId, total = round(r.total), label = r.label, nodes = nodes }
        end
    end
    table.sort(results, function(a, b)
        if a.seed ~= b.seed then return a.seed < b.seed end
        return (a.socket or 0) < (b.socket or 0)
    end)
    local case = { build = file, type = o.type, socket = o.socket, list = o.list, fallback = o.fallback,
        filter = o.filter, distance = o.distance, minimum = o.minimum, protected = protected, offered = offered,
        conqueror = o.conqueror, devotion = o.devotion, desired = ids, count = #td.searchResults, sum = round(sum),
        totals = totals, results = results }
    local first = td.searchResults[best]
    if first and (o.type ~= 4 or o.devotion) then
        local list = c.searchResults
        case.first = { seed = first.seed, item = steady(list:GetJewelItem(first).raw) }
        td.socketAllocate = o.allocate or false
        local keep = build.itemsTab.AddItemStatDifferences
        build.itemsTab.AddItemStatDifferences = function() end
        local tooltip, lines = recorder()
        list:AddValueTooltip(tooltip, best, first)
        build.itemsTab.AddItemStatDifferences = keep
        -- The wanted passives' lines, sorted, in the places they had: equal weights have no order.
        local places, wanted = {}, {}
        for i, line in ipairs(lines) do
            lines[i] = steady(line)
            if line:find("\n^8", 1, true) then
                places[#places + 1] = i
                wanted[#wanted + 1] = lines[i]
            end
        end
        table.sort(wanted)
        for n, i in ipairs(places) do lines[i] = wanted[n] end
        case.first.tooltip = lines
    end
    -- The controls start the next search from scratch.
    wipeTable(td.searchResults)
    out.searches[#out.searches + 1] = case
end
-- Some of the passives the popup offers for a jewel type, spread over the list.
local function pick(c, ty, count)
    c.jewelSelect:SetSel(ty)
    local list, ids = c.nodeSelect.list, {}
    for i = 1, count do ids[i] = list[2 + math.floor((#list - 2) * (i - 1) / count)].id end
    return ids
end
local function lines(ids, weights)
    local text = {}
    for i, id in ipairs(ids) do text[i] = id .. ", " .. weights[(i - 1) % #weights + 1] end
    return table.concat(text, "\n")
end

local c, file = load("/07%-passives")
for ty = 1, 11 do
    c.jewelSelect:SetSel(ty == 1 and 2 or 1)
    c.jewelSelect:SetSel(ty)
    local mods, conquerors, ascendancy = {}, {}, {}
    for i, m in ipairs(c.nodeSelect.list) do mods[i] = { id = m.id, label = m.label, descriptions = m.descriptions } end
    for i, m in ipairs(c.conquerorSelect.list) do conquerors[i] = m.label end
    for i, m in ipairs(c.abyssAscendancySelect.list) do ascendancy[i] = { id = m.id, label = m.label } end
    out.lists[ty] = { type = c.jewelSelect.list[ty].label, mods = mods, conquerors = conquerors,
        ascendancy = ty == 11 and ascendancy or nil }
    -- What choosing passives writes in the list, one after the other.
    local picked = {}
    for i, id in ipairs(pick(c, ty, 6)) do
        for j, m in ipairs(c.nodeSelect.list) do
            if m.id == id then c.nodeSelect:SetSel(j) picked[i] = id break end
        end
    end
    out.lists[ty].picked = picked
    out.lists[ty].pickedText = c.searchList.buf
    c.nodeSelect:SetSel(1)
end
-- The Duelist's socket: weights, minimums, the filter.
for ty = 1, 10 do
    local some, many = pick(c, ty, 4), pick(c, ty, 10)
    search(c, file, { type = ty, socket = 54127, list = lines(some, { "1, 1, 0", "2.5, 0.35, 0", "0.123" }), conqueror = ty < 7 and 2 or nil,
        allocate = true, devotion = ty == 4 and { 3, 7 } or nil })
    search(c, file, { type = ty, socket = 54127, list = lines(many, { "1, 1, 0", "3, 2, 0", "0.5, 0.25" }),
        devotion = ty == 4 and { 15, 15 } or nil, minimum = 3 })
    search(c, file, { type = ty, socket = 54127, list = lines({ some[1], some[2], "nothing" }, { "1, 0.5, 1", "2, 1, 0" }),
        fallback = lines({ some[2], some[3] }, { "7, 7, 0", "0.5, 0.5, 0" }) })
    search(c, file, { type = ty, socket = 54127, list = lines({ some[1] }, { "2, 1, required" }), filter = true, distance = 4 })
    search(c, file, { type = ty, socket = 54127, list = lines(many, { "1, 1, 0" }), filter = true })
end
search(c, file, { type = 2, socket = -1, list = lines(pick(c, 2, 4), { "1, 1, 0", "2, 0, 0" }), minimum = 60 })
search(c, file, { type = 5, socket = -1, list = lines(pick(c, 5, 4), { "1, 1, 0", "2, 0, 0" }), minimum = 4, conqueror = 4 })
search(c, file, { type = 8, socket = -1, list = lines(pick(c, 8, 6), { "1, 1, 0", "2, 0, 0" }), minimum = 12 })
-- Zorath's jewel needs an allocated socket.
search(c, file, { type = 11, socket = 6230, list = lines(pick(c, 11, 3), { "1, 1, 0" }) })

-- The generated fallback weights, with the stats of the builds.
local function fallback(c, file, types, labels)
    for i, label in ipairs(labels) do
        local ty = types[(i - 1) % #types + 1]
        c.jewelSelect:SetSel(ty == 1 and 2 or 1)
        c.jewelSelect:SetSel(ty)
        for j, s in ipairs(c.fallbackWeightsList.list) do
            if s.label == "Sort by " .. label then c.fallbackWeightsList:SetSel(j) end
        end
        -- PoB keeps the parsed mods of extra stats but not their divisor, so weights generated
        -- again are 100 times as large.
        for _, addition in ipairs(build.spec.tree.legion.additions) do addition.modListGenerated = nil end
        c.fallbackWeightsButton.onClick()
        if ty == 7 and not out.again then
            local text = c.searchListFallback.buf
            c.fallbackWeightsButton.onClick()
            out.again = { type = ty, text = c.searchListFallback.buf }
            c.searchListFallback:SetText(text, true)
        end
        out.fallback[#out.fallback + 1] = { build = file, type = ty, stat = label, text = c.searchListFallback.buf }
    end
end
local all = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11 }
fallback(c, file, all, { "Life", "Life", "Life", "Life", "Life", "Armour", "Life", "Evasion", "Life", "Life", "Life" })
c, file = load("/66%-full%-dps")
fallback(c, file, all, { "Full DPS", "Combined DPS", "Hit DPS", "Full DPS", "Full DPS", "Ward", "Full DPS", "Hit DPS", "Full DPS", "Taken Fire dmg", "Full DPS" })

-- Militant Faith's protected passives.
c, file = load("/77%-militant")
for _, protect in ipairs({ { true }, { false, true, true }, { true, true, true, true, true, true, true, true, true, true } }) do
    for _, list in ipairs({ "templar_notable_devotion, 1", "total_devotion, 1, 0, 0", lines(pick(c, 4, 4), { "1, 1, 0" }), "templar_notable_arcane_surge, 1" }) do
        search(c, file, { type = 4, socket = 33631, list = list, filter = true, distance = 2, protect = protect,
            devotion = { 17, 2 } })
    end
end

-- Zorath: the path to the start, a wanted passive of the ascendancy, and a protected one.
c, file = load("/85%-abyss%-zorath")
local wanted = c.abyssAscendancySelect.list
c.jewelSelect:SetSel(1)
c.jewelSelect:SetSel(11)
c.searchList:SetText("abyss_special_notable_1, 2, 1, 0", true)
c.abyssAscendancySelect:SetSel(3)
out.ascendancyText = c.searchList.buf
local some, asc = pick(c, 11, 8), {}
for i = 2, #wanted do asc[#asc + 1] = wanted[i].id end
search(c, file, { type = 11, socket = 60735, list = lines(some, { "1, 1, 0", "0.5, 2, 0" }), allocate = true })
search(c, file, { type = 11, socket = 60735, list = lines(some, { "1, 1, 0" }) .. "\n" .. asc[1] .. ", 1, 0, 1", filter = true })
search(c, file, { type = 11, socket = 60735, list = lines(asc, { "1, 0, 0" }), filter = true, protect = { true, true } })
search(c, file, { type = 11, socket = -1, list = lines(some, { "1, 1, 0" }), minimum = 5 })
search(c, file, { type = 7, socket = 60735, list = lines(pick(c, 7, 8), { "1, 1, 0", "0.5, 2, 0" }), filter = true })

-- The sockets of builds with cluster jewels, or why the popup can't open.
for _, name in ipairs({ "/10%-jewels", "/93%-putrid" }) do
    local ok, err = pcall(load, name)
    if not ok then out.sockets[name] = tostring(err):gsub("^.-:%d+: ", "") end
end
while main.popups[1] do main:ClosePopup() end
return out
"##;
