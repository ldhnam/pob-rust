//! Test fixture for `pob-tree`'s allocation logic, computed by PoB's PassiveSpec on the tree a
//! new build uses (the latest).
//!
//! It holds path distances from each class start, and scripted allocate/deallocate scenarios
//! with the resulting node sets, point counts and tree URL.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval(
        "tree spec fixture",
        r#"
        newBuild()
        local spec = build.spec
        local function allocated()
            local ids = {}
            for id in pairs(spec.allocNodes) do ids[#ids + 1] = id end
            table.sort(ids)
            return ids
        end
        local out = { treeVersion = spec.treeVersion, pathDist = {}, scenarios = {} }
        for c = 0, 6 do
            spec:ResetNodes()
            spec:SelectClass(c)
            local d = {}
            for id, node in pairs(spec.nodes) do
                if node.pathDist and node.pathDist < 1000 then d[tostring(id)] = node.pathDist end
            end
            out.pathDist[tostring(c)] = d
        end
        for _, c in ipairs({ 1, 3, 5 }) do
            spec:ResetNodes()
            spec:SelectClass(c)
            spec:SelectAscendClass(1)
            -- Deterministic targets: main-tree notables 6..12 points away, by id.
            local cands = {}
            for id, node in pairs(spec.nodes) do
                if node.type == "Notable" and not node.ascendancyName and node.pathDist >= 6 and node.pathDist <= 12 then
                    cands[#cands + 1] = id
                end
            end
            table.sort(cands)
            local targets = { cands[1], cands[math.floor(#cands / 2)], cands[#cands] }
            local ascTarget
            for id, node in pairs(spec.nodes) do
                if node.ascendancyName == spec.curAscendClassBaseName and node.type == "Notable"
                    and node.pathDist < 1000 and (not ascTarget or id < ascTarget) then
                    ascTarget = id
                end
            end
            targets[#targets + 1] = ascTarget
            local steps = {}
            for _, id in ipairs(targets) do
                spec:AllocNode(spec.nodes[id])
                steps[#steps + 1] = { action = "alloc", node = id, allocated = allocated() }
            end
            spec:DeallocNode(spec.nodes[targets[1]])
            steps[#steps + 1] = { action = "dealloc", node = targets[1], allocated = allocated() }
            local used, ascUsed = spec:CountAllocNodes()
            out.scenarios[#out.scenarios + 1] = {
                class = c, ascend = 1, steps = steps, url = spec:EncodeURL(), used = used, ascUsed = ascUsed,
            }
        end
        newBuild()
        return out"#,
    )?;
    let v = json::table_to_json(&raw)?;
    let ver = v["treeVersion"].as_str().unwrap_or("?").to_string();
    eprintln!(
        "  tree spec fixture ({ver}): {} scenarios",
        v["scenarios"].as_array().map_or(0, Vec::len)
    );
    Ok(vec![(format!("crates/pob-tree/tests/fixtures/spec_{ver}.json"), v)])
}
