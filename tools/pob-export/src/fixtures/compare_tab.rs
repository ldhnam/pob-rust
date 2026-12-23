//! PoB's Compare tab: what its Summary, Skills, Items, Calcs and Config views show for pairs of
//! committed builds.
//!
//! The tab has no texts of its own to ask for, so its `Draw...` functions are run with `DrawString`
//! replaced by one that notes each text and where it goes.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let dirs = ["crates/pob-build/tests/fixtures/load", "crates/pob-calc/tests/fixtures/builds"];
    set_build_files_from(vm, &dirs)?;
    let raw: Table = vm.eval("compare tab fixture", COMPARE_TAB_LUA)?;
    let v = json::table_to_json(&raw)?;
    let pairs = v["pairs"].as_array().map_or(0, Vec::len);
    eprintln!("  compare tab fixture: {pairs} pairs of builds");
    eprintln!("  rows that differ only in their breakdown: {}", v["breakdownOnly"]);
    Ok(vec![("crates/pob-calc/tests/fixtures/compare_tab.json.gz".into(), v)])
}

const COMPARE_TAB_LUA: &str = r##"
local helpers = require("Classes.CompareCalcsHelpers")
local files = {}
for _, file in ipairs(BUILD_FILES) do
    files[file.name:match("([^/]+)%.xml$")] = file
end

-- Runs `f` and returns the texts it draws. Every text is 1 pixel wide, so none is cut short.
local function drawn(f)
    local texts = {}
    local draw, width = DrawString, DrawStringWidth
    DrawString = function(x, y, align, size, font, text)
        texts[#texts + 1] = { x = x, y = y, align = align, size = size, font = font, text = text }
    end
    DrawStringWidth = function() return 1 end
    local ok, err = pcall(f)
    DrawString, DrawStringWidth = draw, width
    if not ok then error(err, 0) end
    return texts
end
local view = { x = 0, y = 0, width = 1200, height = 1000000 }

-- { y, label, primary, compare, difference } for each row of the stat list.
local function summary(tab, entry)
    local rows = {}
    local list = tab.DrawStatList
    tab.DrawStatList = function(self, drawY, ...)
        local args = { ... }
        local last = drawY
        for _, t in ipairs(drawn(function() last = list(self, drawY, unpack(args)) end)) do
            if t.x == args[6] then rows[#rows + 1] = { y = t.y - drawY } end
            table.insert(rows[#rows], t.text)
        end
        return last
    end
    tab:DrawSummary(view, entry)
    tab.DrawStatList = nil
    local out = {}
    for i, r in ipairs(rows) do
        out[i] = { y = r.y, label = r[1], primary = r[2], compare = r[3], difference = r[4] }
    end
    return out
end

-- Each text of the socket groups, with its side and height.
local function skills(tab, entry)
    local out = {}
    for i, t in ipairs(drawn(function() tab:DrawSkills(view, entry) end)) do
        -- The first two are the builds' names.
        if i > 2 then
            out[#out + 1] = { side = t.x == 28 and "primary" or "compare", y = t.y, text = t.text }
        end
    end
    return out
end

local BUTTONS = { ["^7Buy"] = true, ["^7Copy"] = true, ["^7Equip"] = true }
local function items(tab, entry, expanded)
    tab.itemsExpandedMode = expanded
    local rows = {}
    -- The sockets only get their numbers when the Items tab is drawn.
    tab.primaryBuild.itemsTab:UpdateSockets()
    for _, t in ipairs(drawn(function() tab:DrawItems(view, entry) end)) do
        if t.x == 10 then
            rows[#rows + 1] = { label = t.text, texts = {}, compare = {} }
        elseif t.text == "^xBBBBBBMissing slot" then
            rows[#rows].missing = true
        elseif not BUTTONS[t.text] then
            local row = rows[#rows]
            -- In the expanded view the second build's lines have a column of their own.
            local list = expanded and t.x >= tab.itemsColWidth and row.compare or row.texts
            list[#list + 1] = t.text
        end
    end
    return rows
end

local function calcs(tab, entry, different)
    tab.calcsShowOnlyDifferences = different
    local subs = {}
    for _, t in ipairs(drawn(function() tab:DrawCalcs(view, entry) end)) do
        local sub = subs[#subs]
        if t.font == "VAR BOLD" then
            subs[#subs + 1] = { label = t.text, rows = {} }
        elseif t.align == "RIGHT_X" then
            table.insert(sub.rows, { t.text })
        elseif #sub.rows == 0 then
            sub.extra = t.text
        else
            table.insert(sub.rows[#sub.rows], t.text)
        end
    end
    return subs
end

local function config(tab, entry, all, search)
    tab.compareViewMode = "CONFIG"
    tab.configToggle = all
    tab.controls.configSearchEdit.buf = search
    tab:LayoutConfigView(view, entry)
    local out = {}
    for _, section in ipairs(tab.configSectionLayout) do
        local rows = {}
        for i, row in ipairs(section.rows) do
            rows[i] = { var = row.ctrlInfo.varData.var, differs = row.isDiff }
        end
        out[#out + 1] = { name = section.name, differences = section.diffCount, rows = rows }
    end
    return out
end

local function countRows(subs)
    local n = 0
    for _, sub in ipairs(subs) do n = n + #sub.rows end
    return n
end

local PAIRS = {
    { "13-gems-ranger", "67-full-dps-ranger" },
    { "14-gems-templar", "23-rf-templar" },
    { "30-zombies-auras-witch", "37-spectres-witch" },
    { "22-dot-witch", "30-zombies-auras-witch" },
    { "30-zombies-auras-witch", "66-full-dps-witch" },
    { "08-items-marauder", "09-items-shadow" },
    { "09-items-shadow", "08-items-marauder" },
    { "10-jewels-witch", "12-granted-witch" },
    { "15-granted-witch", "18-curses-witch" },
    { "07-kitchen-sink", "15-granted-witch" },
    { "07-kitchen-sink", "08-legacy-layout" },
    { "24-impale-duelist", "24-impale-duelist" },
    { "16-auras-templar", "64-ward-ghost-reaver-templar" },
    { "88-weapon-swap-shadow", "72-item-conditions-shadow" },
    { "61-ci-zealots-oath-witch", "26-bane-witch" },
    { "11-flasks-ranger", "86-flask-mods-ranger" },
    { "69-party-links-duelist", "68-party-auras-witch" },
    { "55-mirage-archer-ranger", "58-saviour-duelist" },
    { "06-passives-witch", "10-jewels-witch" },
    { "17-buffs-marauder", "19-states-marauder" },
}
local out = { pairs = {}, breakdownOnly = 0 }
for _, names in ipairs(PAIRS) do
    local primary, compare = files[names[1]], files[names[2]]
    __mainObject__.main:SetMode("BUILD", false, primary.name, primary.xml, true)
    runCallback("OnFrame")
    local tab = build.compareTab
    if not tab:ImportBuild(compare.xml, "Other") then error("can't compare " .. compare.name) end
    local entry = tab:GetActiveCompare()
    -- We have no breakdown texts to compare: this is what the view shows without them.
    local breakdownLines = helpers.GetBreakdownLines
    local withBreakdowns = countRows(calcs(tab, entry, true))
    helpers.GetBreakdownLines = function() return nil end
    local different = calcs(tab, entry, true)
    helpers.GetBreakdownLines = breakdownLines
    out.breakdownOnly = out.breakdownOnly + withBreakdowns - countRows(different)
    out.pairs[#out.pairs + 1] = {
        primary = primary.name,
        compare = compare.name,
        summary = summary(tab, entry),
        skills = skills(tab, entry),
        items = items(tab, entry, false),
        itemLines = items(tab, entry, true),
        calcs = calcs(tab, entry, false),
        calcsDifferent = different,
        config = config(tab, entry, false, ""),
        configAll = config(tab, entry, true, ""),
        configSearch = config(tab, entry, true, "enemy"),
    }
end
return out
"##;
