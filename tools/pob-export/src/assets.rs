//! Copies passive tree sprite sheets from Path of Building (PoB) into `assets/tree/<version>/`.
//!
//! `data/poe1/tree/<version>/sprites.json` names each sheet by its CDN URL. PoB loads the local
//! copy by file name, looking in `TreeData/` first and then `TreeData/<version>/` (in
//! `PassiveTreeClass:LoadImage`; PoB has downloading turned off). We use the same lookup. A sheet
//! PoB can't find is reported, not invented: PoB draws without it too.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};

/// Sheets the sprite metadata names but PoB doesn't ship, as `(tree version, file name)`.
///
/// PoB draws without them.
pub const KNOWN_MISSING: &[(&str, &str)] = &[("3_30", "jewel-3.png"), ("3_30", "jewel-radius.png")];

/// Copies (or in check mode verifies) every sprite sheet for the exported tree versions.
pub fn copy_tree_assets(check: bool) -> Result<()> {
    let root = pob_upstream::workspace_root();
    let tree_data = std::path::Path::new("TreeData"); // cwd is PoB's src/ (set by the VM boot)
    let tree_data = if tree_data.is_dir() {
        tree_data.to_path_buf()
    } else {
        pob_upstream::require_checkout()?.join("src/TreeData")
    };
    let mut missing = Vec::new();
    for ver in pob_data::raw::TREE_VERSIONS {
        let sprites = pob_data::raw::load_tree_sprites(&root.join("data/poe1"), ver)?;
        let mut files = BTreeSet::new();
        collect_filenames(&sprites, &mut files);
        let out_dir = root.join("assets/tree").join(ver);
        let mut copied = 0;
        for file in &files {
            let src = [tree_data.join(file), tree_data.join(ver).join(file)]
                .into_iter()
                .find(|p| p.is_file());
            let Some(src) = src else {
                missing.push(format!("{ver}/{file}"));
                continue;
            };
            let bytes =
                std::fs::read(&src).with_context(|| format!("reading {}", src.display()))?;
            let dst = out_dir.join(file);
            if check {
                if std::fs::read(&dst).ok().as_deref() != Some(bytes.as_slice()) {
                    bail!(
                        "{} is missing or out of date; run `cargo run -p pob-export -- assets`",
                        dst.display()
                    );
                }
            } else {
                std::fs::create_dir_all(&out_dir)?;
                std::fs::write(&dst, &bytes)
                    .with_context(|| format!("writing {}", dst.display()))?;
            }
            copied += 1;
        }
        eprintln!(
            "  tree {ver}: {copied} of {} sprite sheets {}",
            files.len(),
            if check { "checked" } else { "copied" }
        );
    }
    let unexpected: Vec<&String> = missing
        .iter()
        .filter(|m| !KNOWN_MISSING.iter().any(|(v, f)| **m == format!("{v}/{f}")))
        .collect();
    if !unexpected.is_empty() {
        bail!("sprite sheets not found in upstream: {unexpected:?}");
    }
    if !missing.is_empty() {
        eprintln!("  not in upstream either (known): {}", missing.join(", "));
    }
    Ok(())
}

/// File names of every `filename` URL in the sprite metadata (query string stripped).
fn collect_filenames(v: &serde_json::Value, out: &mut BTreeSet<String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, x) in m {
                if k == "filename" {
                    if let Some(url) = x.as_str() {
                        let name = url.split('?').next().unwrap_or(url);
                        out.insert(name.rsplit('/').next().unwrap_or(name).to_string());
                    }
                } else {
                    collect_filenames(x, out);
                }
            }
        }
        serde_json::Value::Array(a) => a.iter().for_each(|x| collect_filenames(x, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every sheet the committed sprite metadata references is in `assets/` (except the known
    /// gaps that PoB lacks too). Runs without the PoB checkout.
    #[test]
    fn committed_assets_cover_sprite_metadata() {
        let root = pob_upstream::workspace_root();
        for ver in pob_data::raw::TREE_VERSIONS {
            let sprites = pob_data::raw::load_tree_sprites(&root.join("data/poe1"), ver).unwrap();
            let mut files = BTreeSet::new();
            collect_filenames(&sprites, &mut files);
            assert!(!files.is_empty());
            for file in files {
                let known_missing = KNOWN_MISSING.contains(&(*ver, file.as_str()));
                let present = root.join("assets/tree").join(ver).join(&file).is_file();
                assert!(present || known_missing, "assets/tree/{ver}/{file} is missing");
            }
        }
    }
}
