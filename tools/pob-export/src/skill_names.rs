//! Collects the names PoB uses for skill flags and for skill data, and renders each set as a
//! Rust enum (`crates/pob-types/src/generated/skill_names.rs`).
//!
//! PoB has no list of either: they are keys of `activeSkill.skillFlags` and
//! `activeSkill.skillData` that its data and its code set. So the names come from both:
//! - the booted game data. For flags: skills' `baseFlags`, supports' `addFlags`, the switches of
//!   skill parts, stat maps' `skillFlag`, and the flags the Calcs tab's sections ask for. For
//!   skill data: the `SkillData` mods of skills and stat maps;
//! - PoB's Lua source, which is searched for `skillFlags.<name>`, `skillData.<name>` and mods
//!   that set skill data.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use pob_lua_host::UpstreamVm;

use crate::codegen::format_rust_pub;

/// Where the generated enum lives, relative to the workspace root.
pub const PATH: &str = "crates/pob-types/src/generated/skill_names.rs";

/// The folders of PoB's `src` whose code sets or reads the names.
const SOURCE_DIRS: [&str; 3] = ["Modules", "Classes", "Data/Skills"];

/// Flag names in the game data, plus those PoB's code builds from an ailment's name
/// (`skillFlags["inflict"..ailment]` and `skillFlags[string.lower(ailment)]`).
const FLAGS_LUA: &str = r#"
local seen, out = {}, {}
local function add(name)
    if type(name) == "string" and not seen[name] then
        seen[name] = true
        out[#out + 1] = name
    end
end
local function addKeys(t)
    for name, on in pairs(t or {}) do
        if type(on) == "boolean" then add(name) end
    end
end
local function addStatMap(map)
    for _, entry in pairs(map or {}) do
        if type(entry) == "table" then add(entry.skillFlag) end
    end
end
for _, skill in pairs(data.skills) do
    addKeys(skill.baseFlags)
    addKeys(skill.addFlags)
    for _, part in ipairs(skill.parts or {}) do addKeys(part) end
    addStatMap(skill.statMap)
end
addStatMap(data.skillStatMap)
-- The Calcs tab's sections: `flag`, `flagList` and the like at any depth.
local visited = {}
local function walk(t)
    if visited[t] then return end
    visited[t] = true
    for _, key in ipairs({ "flag", "notFlag", "playerFlag" }) do add(rawget(t, key)) end
    for _, key in ipairs({ "flagList", "notFlagList" }) do
        for _, name in ipairs(rawget(t, key) or {}) do add(name) end
    end
    for _, v in pairs(t) do
        if type(v) == "table" then walk(v) end
    end
end
walk(LoadModule("Modules/CalcSections"))
for _, ailment in ipairs(data.ailmentTypeList) do
    add(ailment:lower())
end
for _, ailment in ipairs(data.elementalAilmentTypeList) do
    add("inflict" .. ailment)
end
return out
"#;

/// Skill data keys in the game data (`SkillData` mods of skills and stat maps), plus those PoB's
/// code builds from a damage type or a resource.
const DATA_KEYS_LUA: &str = r#"
local seen, out = {}, {}
local function add(name)
    if type(name) == "string" and not seen[name] then
        seen[name] = true
        out[#out + 1] = name
    end
end
local visited = {}
local function walk(t)
    if visited[t] then return end
    visited[t] = true
    if rawget(t, "name") == "SkillData" and type(rawget(t, "value")) == "table" then
        add(t.value.key)
    end
    for _, v in pairs(t) do
        if type(v) == "table" then walk(v) end
    end
end
walk(data.skills)
walk(data.skillStatMap)
for _, ty in ipairs({ "Physical", "Lightning", "Cold", "Fire", "Chaos" }) do
    for _, key in ipairs({ "Min", "Max", "BonusMin", "BonusMax", "Dot", "EffectiveExplodePercentage" }) do
        add(ty .. key)
    end
end
for _, ty in ipairs({ "Physical", "Fire", "Cold" }) do
    add("setOffHand" .. ty .. "Min")
    add("setOffHand" .. ty .. "Max")
end
for _, pool in ipairs({ "Life", "Mana" }) do
    for _, key in ipairs({ "ReservedBase", "ReservedPercent", "ReservationFlatForced",
        "ReservationPercentForced" }) do
        add(pool .. key)
    end
end
return out
"#;

/// How PoB's code names a skill data key: reading or setting a field, a `SkillData` mod, and the
/// skill data files' `skill(...)` shorthand for one.
const DATA_KEY_PREFIXES: [&str; 4] =
    ["skillData.", "skillData[\"", "\"SkillData\", \"LIST\", { key = \"", "skill(\""];

/// Renders the generated file.
pub fn render(vm: &UpstreamVm, tag: &str, commit: &str) -> Result<String> {
    let from_data: Vec<String> = vm.eval("skill flag names", FLAGS_LUA)?;
    let mut flags: BTreeSet<String> = from_data.into_iter().collect();
    let from_data: Vec<String> = vm.eval("skill data keys", DATA_KEYS_LUA)?;
    let mut keys: BTreeSet<String> = from_data.into_iter().collect();
    let src = pob_upstream::checkout_dir().join("src");
    for dir in SOURCE_DIRS {
        for text in lua_files(&src.join(dir))? {
            flags.extend(fields_of(&text, "skillFlags."));
            for prefix in DATA_KEY_PREFIXES {
                keys.extend(fields_of(&text, prefix));
            }
        }
    }
    let mut s = format!(
        "// @generated by `cargo run -p pob-export -- codegen`. DO NOT EDIT.\n\
         // Source: Path of Building {tag} ({commit}), its skill data and calc code\n\n"
    );
    render_enum(
        &mut s,
        "SkillFlag",
        "SKILL_FLAG_COUNT",
        "PoB's skill flags (`activeSkill.skillFlags`), ordered by PoB's name.",
        &flags,
    )?;
    render_enum(
        &mut s,
        "SkillDataKey",
        "SKILL_DATA_KEY_COUNT",
        "The keys of PoB's skill data (`activeSkill.skillData`), ordered by PoB's name.",
        &keys,
    )?;
    format_rust_pub(&s)
}

/// The text of every Lua file directly in `dir`, by file name.
fn lua_files(dir: &Path) -> Result<Vec<String>> {
    let entries = std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?;
    let mut paths: Vec<_> = entries.collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by_key(std::fs::DirEntry::file_name);
    paths
        .iter()
        .map(std::fs::DirEntry::path)
        .filter(|p| p.extension().is_some_and(|e| e == "lua"))
        .map(|p| std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display())))
        .collect()
}

/// The names that follow `prefix` in `text`: `skillFlags.hit` gives `hit`.
fn fields_of(text: &str, prefix: &str) -> BTreeSet<String> {
    text.match_indices(prefix)
        .map(|(at, _)| {
            text[at + prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>()
        })
        .filter(|name| name.starts_with(|c: char| c.is_ascii_alphabetic()))
        .collect()
}

/// PoB's name as a Rust variant: the first letter in upper case (`weapon1Attack` ->
/// `Weapon1Attack`).
fn variant(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |c| c.to_ascii_uppercase().to_string() + chars.as_str())
}

/// Appends an enum with a variant per name, the list of all variants, and the conversions
/// between a variant and PoB's name.
fn render_enum(
    s: &mut String,
    ty: &str,
    count: &str,
    doc: &str,
    names: &BTreeSet<String>,
) -> Result<()> {
    // Two names that differ only in the first letter's case would clash.
    let mut variants: BTreeMap<String, &str> = BTreeMap::new();
    for name in names {
        if let Some(other) = variants.insert(variant(name), name) {
            bail!("{ty}: `{name}` and `{other}` give the same variant");
        }
    }
    let mut line = |text: &str| {
        s.push_str(text);
        s.push('\n');
    };
    line(&format!("/// {doc}"));
    line("#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]");
    line(if names.len() <= 256 { "#[repr(u8)]" } else { "#[repr(u16)]" });
    line(&format!("pub enum {ty} {{"));
    for name in names {
        line(&format!("    /// `{name}`"));
        line(&format!("    {},", variant(name)));
    }
    line("}\n");
    line(&format!("/// How many variants [`{ty}`] has."));
    line(&format!("pub const {count}: usize = {};\n", names.len()));
    line(&format!("impl {ty} {{"));
    line("    /// Every variant, in order.");
    line(&format!("    pub const ALL: [{ty}; {count}] = ["));
    for name in names {
        line(&format!("        {ty}::{},", variant(name)));
    }
    line("    ];\n");
    line("    /// PoB's name.");
    line("    pub const fn name(self) -> &'static str {\n        match self {");
    for name in names {
        line(&format!("            {ty}::{} => \"{name}\",", variant(name)));
    }
    line("        }\n    }\n");
    line("    /// The variant with PoB's name `name`, if there is one.");
    line(&format!("    pub fn from_name(name: &str) -> Option<{ty}> {{"));
    line("        Some(match name {");
    for name in names {
        line(&format!("            \"{name}\" => {ty}::{},", variant(name)));
    }
    line("            _ => return None,\n        })\n    }\n}\n");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_field_names() {
        let lua = "skillFlags.hit = true\nif a.skillFlags.weapon1Attack then skillFlags[k] end";
        let names: Vec<String> = fields_of(lua, "skillFlags.").into_iter().collect();
        assert_eq!(names, ["hit", "weapon1Attack"]);
        assert_eq!(variant("weapon1Attack"), "Weapon1Attack");
    }

    #[test]
    fn clashing_names_are_an_error() {
        let names = BTreeSet::from(["hit".to_string(), "Hit".to_string()]);
        assert!(render_enum(&mut String::new(), "T", "N", "", &names).is_err());
    }
}
