//! PoB's "Compare Power Report" for pairs of committed builds: what `ComparePowerBuilder` finds for
//! a stat or two each. The pairs are those of the `compare_tab` fixture.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let dirs = ["crates/pob-build/tests/fixtures/load", "crates/pob-calc/tests/fixtures/builds"];
    set_build_files_from(vm, &dirs)?;
    let raw: Table = vm.eval("compare power fixture", COMPARE_POWER_LUA)?;
    let v = json::table_to_json(&raw)?;
    let rows: usize = v["reports"].as_array().map_or(0, |reports| {
        reports.iter().map(|r| r["rows"].as_array().map_or(0, Vec::len)).sum()
    });
    eprintln!("  compare power fixture: {rows} rows");
    Ok(vec![("crates/pob-calc/tests/fixtures/compare_power.json.gz".into(), v)])
}

const COMPARE_POWER_LUA: &str = r##"
local files = {}
for _, file in ipairs(BUILD_FILES) do
    files[file.name:match("([^/]+)%.xml$")] = file
end

local function report(tab, entry, stat)
    local selected
    for _, s in ipairs(data.powerStatList) do
        if s.stat == stat then selected = s end
    end
    local all = { treeNodes = true, items = true, skillGems = true, supportGems = true, config = true }
    -- The sockets only get their numbers when the Items tab is drawn.
    tab.primaryBuild.itemsTab:UpdateSockets()
    tab:ComparePowerBuilder(entry, selected, all)
    local passives, rows = {}, {}
    for _, r in ipairs(tab.comparePowerResults) do
        local row = {
            node = r.nodeId,
            category = r.categoryColor .. r.category,
            name = r.nameColor .. r.name,
            impact = r.impact,
            text = r.combinedImpactStr,
            points = r.pathDist,
            perPoint = r.perPoint,
            perPointText = r.perPointStr,
        }
        table.insert(r.nodeId and passives or rows, row)
    end
    -- PoB finds the passives in no fixed order.
    table.sort(passives, function(a, b) return a.node < b.node end)
    for i, row in ipairs(passives) do table.insert(rows, i, row) end
    return rows
end

local PAIRS = {
    { "13-gems-ranger", "67-full-dps-ranger", "CombinedDPS", "FullDPS" },
    { "14-gems-templar", "23-rf-templar", "CombinedDPS", "Life" },
    { "30-zombies-auras-witch", "37-spectres-witch", "CombinedDPS", "MinionLife" },
    { "22-dot-witch", "30-zombies-auras-witch", "CombinedDPS", "Mana" },
    { "30-zombies-auras-witch", "66-full-dps-witch", "FullDPS", "TotalEHP" },
    { "08-items-marauder", "09-items-shadow", "CombinedDPS", "Armour" },
    { "09-items-shadow", "08-items-marauder", "CombinedDPS", "CritChance" },
    { "10-jewels-witch", "12-granted-witch", "CombinedDPS", "EnergyShield" },
    { "15-granted-witch", "18-curses-witch", "CombinedDPS", "Life" },
    { "07-kitchen-sink", "15-granted-witch", "CombinedDPS", "EffectiveMovementSpeedMod" },
    { "07-kitchen-sink", "08-legacy-layout", "CombinedDPS", "TotalEHP" },
    { "24-impale-duelist", "24-impale-duelist", "CombinedDPS" },
    { "16-auras-templar", "64-ward-ghost-reaver-templar", "Ward", "ManaRegen" },
    { "88-weapon-swap-shadow", "72-item-conditions-shadow", "CombinedDPS", "Speed" },
    { "61-ci-zealots-oath-witch", "26-bane-witch", "CombinedDPS", "EnergyShieldRegen" },
    { "11-flasks-ranger", "86-flask-mods-ranger", "Evasion", "PhysicalTakenHit" },
    { "69-party-links-duelist", "68-party-auras-witch", "CombinedDPS", "Str" },
    { "55-mirage-archer-ranger", "58-saviour-duelist", "CombinedDPS", "SpellSuppressionChance" },
    { "06-passives-witch", "10-jewels-witch", "CombinedDPS", "Life" },
    { "17-buffs-marauder", "19-states-marauder", "CombinedDPS", "ChaosTakenHit" },
}
local out = { reports = {} }
for _, names in ipairs(PAIRS) do
    local primary, compare = files[names[1]], files[names[2]]
    __mainObject__.main:SetMode("BUILD", false, primary.name, primary.xml, true)
    runCallback("OnFrame")
    local tab = build.compareTab
    if not tab:ImportBuild(compare.xml, "Other") then error("can't compare " .. compare.name) end
    for i = 3, #names do
        table.insert(out.reports, {
            primary = primary.name,
            compare = compare.name,
            stat = names[i],
            rows = report(tab, tab:GetActiveCompare(), names[i]),
        })
    end
end
return out
"##;
