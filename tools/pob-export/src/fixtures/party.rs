//! PoB's party tab: what each committed build exports to its party ("Export Support"), and what the
//! tab holds, shows and changes after members' codes are imported into some builds.
//!
//! The members get more curse slots than they have: PoB picks the curses that count in the order of a
//! Lua table, which changes from run to run (see docs/upstream-quirks.md, Q104).

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::{BUILD_LOAD_DIRS, set_build_files_from};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let mut dirs = BUILD_LOAD_DIRS.to_vec();
    dirs.push("crates/pob-calc/tests/fixtures/builds");
    dirs.push("crates/pob-calc/tests/fixtures/party");
    set_build_files_from(vm, &dirs)?;
    let raw: Table = vm.eval("party fixture", PARTY_LUA)?;
    let v = json::table_to_json(&raw)?;
    let count = |key: &str| v[key].as_array().map_or(0, Vec::len);
    eprintln!("  party fixture: {} exports, {} imports", count("exports"), count("imports"));
    Ok(vec![("crates/pob-calc/tests/fixtures/party.json.gz".into(), v)])
}

const PARTY_LUA: &str = r##"
local function load(file, export)
    local xml = file.xml
    if export then
        xml = xml:gsub("<Import[^>]*/>", ""):gsub("</PathOfBuilding>", '<Import exportParty="true"/></PathOfBuilding>')
    end
    __mainObject__.main:SetMode("BUILD", false, file.name, xml, true)
    runCallback("OnFrame")
end
local function party()
    local xml = build:SaveDB("fixture")
    return xml:match("<Party.-</Party>") or xml:match("<Party[^>]*/>")
end
-- A buff's mods come in the order of a Lua table, which changes from run to run: each run of mod
-- lines (they have a `|`) is sorted, so the fixture stays the same.
local PartyTab = common.classes.PartyTab
local exportBuffs = PartyTab.exportBuffs
PartyTab.exportBuffs = function(self, kind)
    local out, run = {}, {}
    local function flush()
        table.sort(run)
        for _, line in ipairs(run) do out[#out + 1] = line end
        run = {}
    end
    for line in (exportBuffs(self, kind) .. "\n"):gmatch("([^\n]*)\n") do
        if line:find("|", 1, true) then run[#run + 1] = line else flush(); out[#out + 1] = line end
    end
    flush()
    return table.concat(out, "\n")
end

-- What each build gives to its party. The members of the second part keep their whole section.
local exports, members = {}, {}
local files = {}
for _, file in ipairs(BUILD_FILES) do
    files[file.name:match("([^/]+)%.xml$")] = file
    load(file, true)
    local tab = build.partyTab
    local texts = {}
    for name, kind in pairs({ PartyMemberStats = "PlayerMods", Aura = "Aura", Curse = "Curse",
        ["Warcry Skills"] = "Warcry", ["Link Skills"] = "Link", EnemyConditions = "EnemyConditions",
        EnemyMods = "EnemyMods" }) do
        texts[name] = tab:exportBuffs(kind)
    end
    exports[#exports + 1] = { file = file.name, texts = texts }
    if file.name:match("16%-auras") or file.name:match("fixtures/party/") then
        -- Slots for all its curses; see the top of the file.
        local text = party():gsub("(Curse Limit %-%-%-%s+)%d+", function(before) return before .. "9" end)
        members[file.name:match("([^/]+)%.xml$")] = "<PathOfBuilding>" .. text .. "</PathOfBuilding>"
    end
end
members.plain = "<PathOfBuilding><Build/></PathOfBuilding>"

local function numbers(t)
    local out = {}
    for k, v in pairs(t or {}) do
        if type(v) == "number" or type(v) == "boolean" then out[k] = v end
    end
    return out
end
-- { destination, append, member } imports; without a member it is "Clear".
local steps = {
    { "All", false, "01-party-support" },
    { "All", true, "16-auras-templar" },
    { "All", true, "02-party-miner" },
    { "Aura", false },
    { "Aura", true, "01-party-support" },
    { "Curse", true, "02-party-miner" },
    { "Warcry Skills", false },
    { "Link Skills", false, "03-party-minions" },
    { "EnemyMods", false, "02-party-miner" },
    { "EnemyConditions", false },
    { "Party Member Stats", true, "01-party-support" },
    { "All", true, "plain" },
    { "All", false, "03-party-minions" },
    { "All", false },
}
local imports = {}
for _, name in ipairs({ "01-armour-es-mom", "30-zombies-auras-witch", "66-full-dps-witch" }) do
    load(files[name], false)
    for i, s in ipairs(steps) do
        local tab = build.partyTab
        local controls = tab.controls
        controls.importCodeDestination:SelByValue(s[1])
        controls.appendNotReplace.state = s[2]
        if s[3] then
            tab.importCodeSite = nil
            tab.importCodeXML = members[s[3]]
            tab.importCodeValid = true
            controls.importCodeGo.onClick()
        else
            controls.clear.onClick()
        end
        -- PoB keeps a member's old stats, and the label of links it lost, until the build is loaded
        -- again; this reads them anew.
        controls.rebuild.onClick()
        local labels = {}
        for name, control in pairs({ Aura = controls.simpleAuras, Curse = controls.simpleCurses,
            ["Warcry Skills"] = controls.simpleWarcries, ["Link Skills"] = controls.simpleLinks,
            EnemyMods = controls.simpleEnemyMods }) do
            -- In the order of a Lua table, like the mods above.
            local lines = {}
            for line in (control.label or ""):gmatch("[^\n]+") do lines[#lines + 1] = line end
            table.sort(lines)
            labels[name] = lines
        end
        runCallback("OnFrame")
        local env = build.calcsTab.mainEnv
        imports[#imports + 1] = { file = files[name].name, destination = s[1], append = s[2], member = s[3],
            party = party(), labels = labels, player = numbers(env.player.output), enemy = numbers(env.enemy.output),
            minion = env.minion and numbers(env.minion.output) or nil }
    end
end
PartyTab.exportBuffs = exportBuffs
return { exports = exports, imports = imports, members = members }
"##;
