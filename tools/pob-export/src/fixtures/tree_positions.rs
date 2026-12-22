//! Test fixture for `pob-tree`'s layout: the node positions PoB's passive tree computes
//! (`node.x`, `node.y`, rounded to 1e-3), one file per exported tree version.

use anyhow::Result;
use mlua::Table;
use pob_lua_host::{UpstreamVm, json};

use crate::datasets::{ExportedFiles, TREE_VERSIONS};

pub fn export(vm: &UpstreamVm) -> Result<ExportedFiles> {
    let mut files = Vec::new();
    for ver in TREE_VERSIONS {
        let raw: Table = vm.eval(
            &format!("positions {ver}"),
            &format!(
                r#"local t = main:LoadTree("{ver}")
                local out = {{}}
                for id, node in pairs(t.nodes) do
                    if node.x and node.y then
                        out[tostring(id)] = {{ math.floor(node.x * 1000 + 0.5) / 1000, math.floor(node.y * 1000 + 0.5) / 1000 }}
                    end
                end
                return out"#
            ),
        )?;
        let v = json::table_to_json(&raw)?;
        eprintln!("  tree positions {ver}: {} nodes", v.as_object().map_or(0, |m| m.len()));
        files.push((format!("crates/pob-tree/tests/fixtures/node_positions_{ver}.json"), v));
    }
    Ok(files)
}
