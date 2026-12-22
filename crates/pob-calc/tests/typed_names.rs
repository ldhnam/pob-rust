//! Skill flags, skill types and skill data keys are enums, so a misspelt one doesn't compile.
//!
//! This test keeps it that way: it reads the crate's sources and fails on text that names one of
//! them where the enum belongs. Two things count:
//! - a conversion from fixed text, such as `SkillFlag::from_name("hit")`. Names from data or
//!   built with `format!` are fine;
//! - a quoted name that can only be a flag or a data key, such as `"hitTimeOverride"`. Plain
//!   words (`"duration"`) and names in capitals (`"CritChance"`) are left out, because outputs,
//!   mods and items use them too. The types already reject those in the wrong place.

use std::path::{Path, PathBuf};

use pob_types::{SkillDataKey, SkillFlag};

/// Quoted names that mean something else.
const OTHER_MEANINGS: [&str; 3] = [
    // An output.
    "addsCastTime",
    // An output name PoB misspells (docs/upstream-quirks.md, Q41).
    "reserveDuration",
    // The field of a `SkillPart` tag.
    "skillPart",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `hitTimeOverride`: starts in lower case and has a capital later.
fn is_camel_case(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase()) && name.contains(|c: char| c.is_uppercase())
}

#[test]
fn no_text_names_where_an_enum_belongs() {
    let flags = SkillFlag::ALL.into_iter().map(SkillFlag::name);
    let keys = SkillDataKey::ALL.into_iter().map(SkillDataKey::name);
    let quoted: Vec<String> = flags
        .chain(keys)
        .filter(|n| is_camel_case(n) && !OTHER_MEANINGS.contains(n))
        .map(|n| format!("\"{n}\""))
        .collect();
    let conversions = ["SkillFlag", "SkillType", "SkillDataKey", "Key"]
        .map(|ty| format!("{ty}::from_name(\""))
        .into_iter()
        .chain(["contains_name(\"".to_string()]);
    let banned: Vec<String> = quoted.into_iter().chain(conversions).collect();

    let mut files = Vec::new();
    rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    assert!(files.len() > 20, "the sources weren't found");
    let mut found = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            if let Some(name) = banned.iter().find(|b| line.contains(b.as_str())) {
                found.push(format!("{}:{}: {name}", file.display(), i + 1));
            }
        }
    }
    assert!(found.is_empty(), "use the enum instead of text:\n{}", found.join("\n"));
}
