//! Node mods: for every exported tree version, each node's stat lines and the mods PoB's
//! `ProcessStats` made from them, plus the same for every mastery effect. Older versions only
//! list what differs from the latest tree.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::ExportedFiles;

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let raw: Table = vm.eval("tree stats fixture", TREE_STATS_LUA)?;
    let v = json::table_to_json(&raw)?;
    for (ver, t) in v["versions"].as_object().into_iter().flatten() {
        eprintln!(
            "  tree stats fixture {ver}: {} nodes, {} mastery effects",
            t["nodes"].as_object().map_or(0, |o| o.len()),
            t["masteryEffects"].as_object().map_or(0, |o| o.len())
        );
    }
    Ok(vec![("crates/pob-tree/tests/fixtures/node_stats.json".into(), v)])
}

const TREE_STATS_LUA: &str = r##"
newBuild()
local function record(node)
    local mods = {}
    for i, mod in ipairs(node.modList) do mods[i] = mod end
    return {
        sd = node.sd, mods = mods, unknown = node.unknown or false, extra = node.extra or false,
        keystone = node.keystoneMod,
    }
end
-- The latest tree is recorded in full. Older trees only record nodes and effects whose stat lines
-- differ from the latest tree's (same lines parse to the same mods); the test falls back to the
-- latest tree's entry for the rest.
local function sameLines(a, b)
    if not a or not b or #a.sd ~= #b.sd then return false end
    for i = 1, #a.sd do if a.sd[i] ~= b.sd[i] then return false end end
    return true
end
local out = { latest = "3_30", versions = {} }
local latest
for _, ver in ipairs({ "3_30", "3_29", "3_28" }) do
    local tree = new("PassiveSpec"):PassiveSpec(build, ver).tree
    local v = { nodes = {}, masteryEffects = {}, nodeIds = {}, effectIds = {} }
    for id, node in pairs(tree.nodes) do
        if node.sd and #node.sd > 0 then
            v.nodeIds[#v.nodeIds + 1] = id
            if not latest or not sameLines(node, latest.nodes[tostring(id)]) then
                v.nodes[tostring(id)] = record(node)
            end
        end
    end
    for id, effect in pairs(tree.masteryEffects) do
        v.effectIds[#v.effectIds + 1] = id
        if not latest or not sameLines(effect, latest.masteryEffects[tostring(id)]) then
            v.masteryEffects[tostring(id)] = record(effect)
        end
    end
    table.sort(v.nodeIds)
    table.sort(v.effectIds)
    out.versions[ver] = v
    latest = latest or v
end
newBuild()
return out
"##;
