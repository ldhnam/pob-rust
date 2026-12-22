//! PoB's node power (`CalcsTab:PowerBuilder`, the tree's heat map and power report) on the calc
//! test builds with passive trees: each node's power with PoB's default (offence and defence)
//! and with one stat (life), for nodes up to two points away (the tree tab's depth limit), and
//! with life the cluster jewel notables' power (by name, as PoB's `clusterNodeMap` keys them).

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("node power fixture", NODE_POWER_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  node power fixture: {} runs", v["runs"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/node_power.json.gz".into(), v)])
}

const NODE_POWER_LUA: &str = r##"
local wanted = { ["06-passives-witch.xml"] = true, ["07-passives-duelist.xml"] = true,
    ["10-jewels-witch.xml"] = true }
local lifeStat
for _, s in ipairs(data.powerStatList) do if s.stat == "Life" then lifeStat = s end end
local runs = {}
for _, file in ipairs(BUILD_FILES) do
    local short = file.name:match("([^/]+)$")
    if wanted[short] then
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        for _, stat in ipairs({ { name = "offDef" }, { name = "Life", stat = lifeStat } }) do
            build.calcsTab.powerStat = stat.stat
            -- The tree tab's depth limit, which keeps the fixture (and the test) small.
            build.calcsTab.nodePowerMaxDepth = 2
            build.calcsTab:PowerBuilder()
            local nodes = {}
            local ids = {}
            for id in pairs(build.spec.nodes) do ids[#ids + 1] = id end
            table.sort(ids)
            for _, id in ipairs(ids) do
                local p = build.spec.nodes[id].power
                if p and next(p) then
                    local effects
                    if p.masteryEffects and next(p.masteryEffects) then
                        effects = {}
                        for eid, e in pairs(p.masteryEffects) do
                            effects[#effects + 1] = { effect = eid, singleStat = e.singleStat, pathPower = e.pathPower,
                                offence = e.offence, defence = e.defence }
                        end
                        table.sort(effects, function(a, b) return a.effect < b.effect end)
                    end
                    nodes[#nodes + 1] = { id = id, singleStat = p.singleStat, pathPower = p.pathPower,
                        offence = p.offence, defence = p.defence, distance = p.distance, masteryEffects = effects }
                end
            end
            -- The cluster jewel notables' power (for the power report), with a chosen stat only.
            local clusters
            if stat.stat then
                clusters = {}
                for name, node in pairs(build.spec.tree.clusterNodeMap) do
                    clusters[#clusters + 1] = { name = name, singleStat = node.power and node.power.singleStat }
                end
                table.sort(clusters, function(a, b) return a.name < b.name end)
            end
            local max = build.calcsTab.powerMax
            -- The power report, for a stat, by node id (PoB's order of equal powers varies).
            local report
            if stat.stat then
                report = {}
                for i, e in ipairs(build.treeTab:BuildPowerReportList(stat.stat)) do
                    report[i] = { id = e.id, name = e.name, type = e.type, power = e.power, powerStr = e.powerStr,
                        pathPower = e.pathPower, pathPowerStr = e.pathPowerStr, pathDist = e.pathDist,
                        allocated = e.allocated and true or false }
                end
                table.sort(report, function(a, b)
                    if a.id ~= b.id then return a.id < b.id end
                    return a.name < b.name
                end)
            end
            runs[#runs + 1] = { file = file.name, stat = stat.name, nodes = nodes, clusters = clusters, report = report,
                max = { singleStat = max.singleStat, offence = max.offence, defence = max.defence,
                    offencePerPoint = max.offencePerPoint, defencePerPoint = max.defencePerPoint } }
        end
    end
end
-- The stats the heat map offers, in order.
local stats = {}
for _, s in ipairs(data.powerStatList) do
    if not s.ignoreForNodes then
        stats[#stats + 1] = { stat = s.stat, label = s.label, negate = s.transform ~= nil }
    end
end
return { runs = runs, stats = stats }
"##;
