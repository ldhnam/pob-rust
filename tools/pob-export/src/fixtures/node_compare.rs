//! The stat differences in PoB's passive tooltips (`PassiveTreeView:AddNodeTooltip`): every
//! allocated or granted node of some calc test builds, those up to two points away, and some
//! further away.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;
use crate::fixture_shared::set_build_files_from;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    set_build_files_from(vm, &["crates/pob-calc/tests/fixtures/builds"])?;
    let raw: Table = vm.eval("node compare fixture", NODE_COMPARE_LUA)?;
    let v = json::table_to_json(&raw)?;
    eprintln!("  node compare fixture: {} cases", v["cases"].as_array().map_or(0, Vec::len));
    Ok(vec![("crates/pob-calc/tests/fixtures/node_compare.json.gz".into(), v)])
}

const NODE_COMPARE_LUA: &str = r##"
local wanted = { ["06-passives-witch.xml"] = true, ["07-passives-duelist.xml"] = true,
    ["10-jewels-witch.xml"] = true, ["12-granted-witch.xml"] = true, ["93-putrid-seed-witch.xml"] = true,
    ["31-zombies-flasks-witch.xml"] = true, ["66-full-dps-witch.xml"] = true }
-- The builds, and one again with another anoint, a passive whose loss shows in the stats.
local files = {}
for _, file in ipairs(BUILD_FILES) do
    if wanted[file.name:match("([^/]+)$")] then
        files[#files + 1] = file
        if file.name:match("12%-granted") then
            local from, to = "Allocates Whispers of Doom", "Allocates Constitution"
            local at, last = file.xml:find(from, 1, true)
            files[#files + 1] = { name = file.name, xml = file.xml:sub(1, at - 1) .. to .. file.xml:sub(last + 1),
                swap = { from, to }, grantedOnly = true }
        end
    end
end
local cases = {}
for _, file in ipairs(files) do
    do
        __mainObject__.main:SetMode("BUILD", false, file.name, file.xml, true)
        runCallback("OnFrame")
        -- PoB can't save the build it leaves here and says so in a popup. An open popup makes
        -- the tooltip take an allocated mastery for one whose effect is being chosen again.
        while main.popups[1] do main:ClosePopup() end
        local view = build.treeTab.viewer
        view.showStatDifferences = true
        local granted = build.calcsTab.mainEnv.grantedPassives
        local ids = {}
        for id, node in pairs(build.spec.nodes) do
            local start = node.type == "ClassStart" or node.type == "AscendClassStart"
            local socket = node.type == "Socket" and node.alloc
            local dist = node.path and node.pathDist or 1000
            local near = not file.grantedOnly and (node.alloc or dist <= 2 or (dist <= 8 and id % 7 == 0))
            if not start and not socket and (granted[id] or near) then
                ids[#ids + 1] = id
            end
        end
        table.sort(ids)
        for _, id in ipairs(ids) do
            local node = build.spec.nodes[id]
            local tooltip = new("Tooltip"):Tooltip()
            view:AddNodeTooltip(tooltip, node, build)
            -- The differences are between the node's own text and the tip on how to hide them.
            local out, on = {}, false
            for _, line in ipairs(tooltip.lines) do
                local text = line.text or ""
                if text:match("^%^7Allocating this") or text:match("^%^7Unallocating this")
                    or text:match("^%^7This node is granted") or text:match("^%^7No changes from") then on = true end
                if text:match("Tip: Press Ctrl%+D") then on = false end
                if on then out[#out + 1] = text end
            end
            -- The path to the node, or the nodes that depend on it, as ids.
            local path = {}
            for _, n in ipairs(node.alloc and node.depends or node.path or {}) do path[#path + 1] = n.id end
            if node.alloc then table.sort(path) end
            cases[#cases + 1] = { file = file.name, swap = file.swap, id = id, alloc = node.alloc and true or false,
                granted = granted[id] and true or false, path = path, lines = out }
        end
    end
end
return { cases = cases }
"##;
