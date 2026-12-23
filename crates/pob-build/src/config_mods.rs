//! Config options turned into mods, like Path of Building's `ConfigTab:BuildModList`.
//!
//! Each config option may have an `apply` function that adds player mods (`modList`) and
//! enemy mods (`enemyModList`) for the option's value. Some also change other options: the
//! boss presets set the enemy's damage, resistances and speed as placeholders, and the damage
//! type as an input. The functions are transpiled from PoB's `ConfigOptions.lua` into
//! `pob_modparser::generated::config_apply` and run on the small Lua runtime
//! (`pob_modparser::lua_rt`).
//!
//! [`ConfigEnv`] builds the objects those functions expect (PoB's `build.configTab` with its
//! inputs, placeholders and option controls) from a [`ConfigSet`], runs them, and reads the
//! results back.

use std::collections::BTreeMap;

use pob_modparser::generated::config_apply::CONFIG_APPLY;
use pob_modparser::lua_rt::{self as rt, LV};
use pob_mods::Mod;

use crate::model::{ConfigSet, ConfigValue, LoadContext};

/// The objects config `apply` functions read and change, built from one config set.
pub struct ConfigEnv {
    /// The set's inputs and placeholders as Lua tables (shared with `config_tab`).
    input: LV,
    placeholder: LV,
    /// PoB's `build.configTab`: `input`, `varControls`, `enemyLevel`, `UpdateLevel`.
    config_tab: LV,
    /// PoB's `build`: `configTab`, `calcsTab` (empty: no calc results here), `characterLevel`.
    build: LV,
}

/// What the config tab's options add (PoB's `configTab.modList` and `enemyModList`).
#[derive(Debug, Clone, Default)]
pub struct ConfigMods {
    pub mods: Vec<Mod>,
    pub enemy_mods: Vec<Mod>,
    /// The enemy level the options used.
    pub enemy_level: f64,
}

fn to_lv(v: &ConfigValue) -> LV {
    match v {
        ConfigValue::Number(n) => LV::Num(*n),
        ConfigValue::String(s) => rt::s(s),
        ConfigValue::Bool(b) => LV::Bool(*b),
    }
}

fn from_lv(v: &LV) -> Option<ConfigValue> {
    match v {
        LV::Num(n) => Some(ConfigValue::Number(*n)),
        LV::Str(s) => Some(ConfigValue::String(s.to_string())),
        LV::Bool(b) => Some(ConfigValue::Bool(*b)),
        _ => None,
    }
}

/// A Lua table holding `values`.
fn table_of(values: &BTreeMap<String, ConfigValue>) -> LV {
    let t = rt::new_table();
    for (k, v) in values {
        // Setting a key on a fresh table can't fail.
        let _ = rt::setindex(&t, rt::s(k), to_lv(v));
    }
    t
}

/// The string-keyed values of a Lua table.
fn values_of(t: &LV) -> BTreeMap<String, ConfigValue> {
    let mut out = BTreeMap::new();
    if let LV::Table(tab) = t {
        for (k, v) in tab.borrow().hash.iter() {
            if let (rt::LKey::Str(k), Some(v)) = (k, from_lv(v)) {
                out.insert(k.to_string(), v);
            }
        }
    }
    out
}

/// One string-keyed value of a Lua table.
fn value_of(t: &LV, key: &str) -> Option<ConfigValue> {
    rt::index(t, &rt::s(key)).ok().as_ref().and_then(from_lv)
}

/// Lua's `tostring` on a value.
fn lua_tostring(v: &LV) -> LV {
    rt::builtin("tostring", std::slice::from_ref(v))
        .ok()
        .and_then(|r| r.into_iter().next())
        .unwrap_or(LV::Nil)
}

/// Lua's `tonumber` on a value.
fn lua_tonumber(v: &LV) -> LV {
    rt::builtin("tonumber", std::slice::from_ref(v))
        .ok()
        .and_then(|r| r.into_iter().next())
        .unwrap_or(LV::Nil)
}

impl ConfigEnv {
    /// The environment for `set`, for a character at `character_level`.
    pub fn new(set: &ConfigSet, character_level: u32, ctx: &LoadContext<'_>) -> ConfigEnv {
        ConfigEnv::with_shown(set, &set.input, character_level, ctx)
    }

    /// [`Self::new`] with dropdowns that show the choices of other inputs than the set's.
    fn with_shown(
        set: &ConfigSet,
        shown: &BTreeMap<String, ConfigValue>,
        character_level: u32,
        ctx: &LoadContext<'_>,
    ) -> ConfigEnv {
        let input = table_of(&set.input);
        let placeholder = table_of(&set.placeholder);
        let controls = rt::new_table();
        // The options' functions only use the controls of the enemy's options and of the map mod
        // tier. Making all of them took a third of the time to apply the config; a function that
        // looks for a missing one fails, which the fixture tests notice.
        let used = |var: &str| var.starts_with("enemy") || var == "multiplierMapModTier";
        for option in ctx.config_options.iter().filter(|o| used(&o.var)) {
            let control = rt::new_table();
            let set_field = |k: &str, v: LV| {
                let _ = rt::setindex(&control, rt::s(k), v);
            };
            set_field("enabled", LV::Bool(true));
            if let Some(p) = set.placeholder.get(&option.var) {
                set_field("placeholder", lua_tostring(&to_lv(p)));
            }
            if !option.list.is_empty() {
                // The dropdown's choices and its selection (the input, else the default).
                let list = rt::new_table();
                for (i, v) in option.list.iter().enumerate() {
                    let item = rt::new_table();
                    let _ = rt::setindex(&item, rt::s("val"), to_lv(v));
                    let _ = rt::setindex(&list, LV::Num((i + 1) as f64), item);
                }
                set_field("list", list);
                let current =
                    shown.get(&option.var).cloned().or_else(|| ctx.config_default(&option.var));
                let sel = current
                    .and_then(|c| option.list.iter().position(|v| *v == c))
                    .map_or(1, |i| i + 1);
                set_field("selIndex", LV::Num(sel as f64));
            }
            // `SetPlaceholder(text, notify)`: shows `text`; with `notify`, PoB's change handler
            // stores `tonumber(text)` as the set's placeholder (so "" removes it).
            let var = option.var.clone();
            let ph = placeholder.clone();
            set_field(
                "SetPlaceholder",
                rt::closure_from(move |args: &[LV]| {
                    let this = rt::arg(args, 0);
                    let text = lua_tostring(&rt::arg(args, 1));
                    rt::setindex(&this, rt::s("placeholder"), text.clone())?;
                    if rt::truthy(&rt::arg(args, 2)) {
                        rt::setindex(&ph, rt::s(&var), lua_tonumber(&text))?;
                    }
                    Ok(Vec::new())
                }),
            );
            // `SelByValue(value, key)`: selects the first choice whose `key` field equals `value`.
            set_field(
                "SelByValue",
                rt::closure_from(|args: &[LV]| {
                    let this = rt::arg(args, 0);
                    let (value, key) = (rt::arg(args, 1), rt::arg(args, 2));
                    let list = rt::index(&this, &rt::s("list"))?;
                    if let LV::Table(l) = &list {
                        let items = l.borrow().arr.clone();
                        for (i, item) in items.iter().enumerate() {
                            if rt::eq(&rt::index(item, &key)?, &value) {
                                rt::setindex(&this, rt::s("selIndex"), LV::Num((i + 1) as f64))?;
                                break;
                            }
                        }
                    }
                    Ok(Vec::new())
                }),
            );
            let _ = rt::setindex(&controls, rt::s(&option.var), control);
        }
        let config_tab = rt::new_table();
        let _ = rt::setindex(&config_tab, rt::s("input"), input.clone());
        let _ = rt::setindex(&config_tab, rt::s("placeholder"), placeholder.clone());
        let _ = rt::setindex(&config_tab, rt::s("varControls"), controls);
        let max_level = ctx
            .game
            .tables
            .get("data_misc.json")
            .and_then(|m| m.get("MaxEnemyLevel"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(100.0);
        let level = f64::from(character_level);
        // PoB's `ConfigTab:UpdateLevel`: the enemy level input, else its placeholder, else the
        // character's level, capped at the highest monster level.
        let update_level = move |args: &[LV]| {
            let this = rt::arg(args, 0);
            let input = rt::index(&this, &rt::s("input"))?;
            let placeholder = rt::index(&this, &rt::s("placeholder"))?;
            let positive = |t: &LV| match rt::index(t, &rt::s("enemyLevel")) {
                Ok(LV::Num(n)) if n > 0.0 => Some(n),
                _ => None,
            };
            let lvl = positive(&input).or_else(|| positive(&placeholder)).unwrap_or(level);
            rt::setindex(&this, rt::s("enemyLevel"), LV::Num(lvl.min(max_level)))?;
            Ok(Vec::new())
        };
        let _ = update_level(std::slice::from_ref(&config_tab));
        let _ = rt::setindex(&config_tab, rt::s("UpdateLevel"), rt::closure_from(update_level));
        let build = rt::new_table();
        let _ = rt::setindex(&build, rt::s("configTab"), config_tab.clone());
        let calcs = rt::new_table();
        let _ = rt::setindex(&calcs, rt::s("mainOutput"), rt::new_table());
        let _ = rt::setindex(&build, rt::s("calcsTab"), calcs);
        let _ = rt::setindex(&build, rt::s("characterLevel"), LV::Num(level));
        ConfigEnv { input, placeholder, config_tab, build }
    }

    /// Runs the `apply` function of the option at `position` (1-based, in PoB's option list)
    /// with `value`, adding its mods to `mods` and `enemy_mods`. An option without one does
    /// nothing; one whose function couldn't be transpiled is an error.
    pub fn apply(
        &self,
        position: usize,
        value: &ConfigValue,
        mods: &LV,
        enemy_mods: &LV,
    ) -> Result<(), String> {
        let Some(entry) = CONFIG_APPLY.iter().find(|e| e.position == position) else {
            return Ok(());
        };
        let Some(func) = entry.func else {
            return Err(format!(
                "config option `{}` isn't ported: {}",
                entry.var, entry.stub_reason
            ));
        };
        let up: Vec<LV> = entry.upvalues.iter().map(rt::up_value).collect();
        func(&up, &[to_lv(value), mods.clone(), enemy_mods.clone(), self.build.clone()])
            .map(|_| ())
            .map_err(|e| format!("config option `{}`: {e:?}", entry.var))
    }

    /// The inputs as the functions left them.
    pub fn input(&self) -> BTreeMap<String, ConfigValue> {
        values_of(&self.input)
    }

    /// The placeholders as the functions left them.
    pub fn placeholder(&self) -> BTreeMap<String, ConfigValue> {
        values_of(&self.placeholder)
    }

    /// The enemy level (`configTab.enemyLevel`).
    pub fn enemy_level(&self) -> f64 {
        match rt::index(&self.config_tab, &rt::s("enemyLevel")) {
            Ok(LV::Num(n)) => n,
            _ => 0.0,
        }
    }

    /// A fresh, empty PoB `ModList` object for [`ConfigEnv::apply`].
    pub fn new_mod_list() -> LV {
        rt::new_mod_list(Vec::new())
    }

    /// The mods in a mod list object.
    pub fn mods_in(list: &LV) -> Result<Vec<Mod>, String> {
        rt::mod_list_mods(list).map_err(|e| format!("{e:?}"))
    }
}

/// PoB's `StripEscapes`: removes colour codes (`^7`, `^xFF0000`).
fn strip_escapes(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'^' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            i += 2;
        } else if b[i] == b'^'
            && i + 7 < b.len()
            && b[i + 1] == b'x'
            && b[i + 2..i + 8].iter().all(u8::is_ascii_hexdigit)
        {
            i += 8;
        } else {
            let c = text[i..].chars().next().expect("in bounds");
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// Parses custom modifier lines (one mod line per text line) like PoB's config tab: lines
/// that don't fully parse are skipped. Each mod gets `source`.
fn custom_mods(text: &str, source: &str, out: &mut Vec<Mod>) {
    for line in text.split('\n') {
        for mut m in custom_line(line).into_iter().flatten() {
            m.set_source(pob_mods::ModSource::parse(source));
            out.push(m);
        }
    }
}

/// The mods of a custom modifier line, or `None` when it doesn't fully parse.
fn custom_line(line: &str) -> Option<Vec<Mod>> {
    let line = strip_escapes(line);
    let line = line.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}');
    match pob_modparser::parse_line(line, &mut pob_modparser::ParseStats::default()) {
        Ok(pob_modparser::Parsed { mods, extra: None }) => mods,
        _ => None,
    }
}

/// Whether a custom modifier line works. The Configuration tab shows the others in red.
pub fn custom_line_works(line: &str) -> bool {
    custom_line(line).is_some()
}

/// The result of [`build_mod_list`].
#[derive(Debug, Clone, Default)]
pub struct ConfigPass {
    pub mods: ConfigMods,
    /// The set's inputs and placeholders after the options changed them (boss presets).
    pub input: BTreeMap<String, ConfigValue>,
    pub placeholder: BTreeMap<String, ConfigValue>,
    /// Options whose `apply` function isn't ported yet but have a value set.
    pub unported: Vec<String>,
}

/// PoB's `ConfigTab:BuildModList` for one config set: every option's `apply` function, in
/// PoB's order, for the options that have a value (inputs; counts fall back to their
/// placeholder), then the custom modifier lines.
///
/// `shown` are the inputs the tab's dropdowns show, where they aren't the set's: PoB's Compare tab
/// changes an input without its dropdown, which the boss skills' option reads the boss from.
pub fn build_mod_list(
    set: &ConfigSet,
    shown: Option<&BTreeMap<String, ConfigValue>>,
    character_level: u32,
    ctx: &LoadContext<'_>,
) -> ConfigPass {
    let env = ConfigEnv::with_shown(set, shown.unwrap_or(&set.input), character_level, ctx);
    let (mods, enemy) = (ConfigEnv::new_mod_list(), ConfigEnv::new_mod_list());
    let mut unported = Vec::new();
    for option in &ctx.config_options {
        if !option.has_apply {
            continue;
        }
        // Read the current tables: earlier options may have changed them.
        let input = || value_of(&env.input, &option.var);
        let placeholder = || value_of(&env.placeholder, &option.var);
        let value = match option.kind.as_str() {
            "check" => input().filter(truthy).map(|_| ConfigValue::Bool(true)),
            "count" | "integer" | "countAllowZero" | "float" => {
                let allow_zero = option.kind == "countAllowZero";
                let usable = |v: &ConfigValue| allow_zero || *v != ConfigValue::Number(0.0);
                input().filter(usable).or_else(|| placeholder().filter(usable))
            }
            "list" | "text" => input(),
            _ => None,
        };
        let Some(value) = value else { continue };
        if let Err(e) = env.apply(option.position, &value, &mods, &enemy) {
            unported.push(e);
        }
    }
    let mut player = ConfigEnv::mods_in(&mods).unwrap_or_default();
    let mut has_text = false;
    for block in &set.custom_mods {
        if block.enabled && !block.text.is_empty() {
            has_text = true;
            custom_mods(&block.text, &format!("Custom:{}", block.title), &mut player);
        }
    }
    // Old builds (and PoB's tests) keep custom mods in the `customMods` input.
    if !has_text && let Some(ConfigValue::String(text)) = set.input.get("customMods") {
        custom_mods(text, "Custom", &mut player);
    }
    ConfigPass {
        mods: ConfigMods {
            mods: player,
            enemy_mods: ConfigEnv::mods_in(&enemy).unwrap_or_default(),
            enemy_level: env.enemy_level(),
        },
        input: env.input(),
        placeholder: env.placeholder(),
        unported,
    }
}

/// Lua truthiness of a config value (only `false` is false here; values are never nil).
fn truthy(v: &ConfigValue) -> bool {
    *v != ConfigValue::Bool(false)
}

#[cfg(test)]
mod tests {
    use super::strip_escapes;

    #[test]
    fn strips_colour_codes() {
        assert_eq!(strip_escapes("^7+10 to ^xFF0000Life"), "+10 to Life");
        assert_eq!(strip_escapes("no codes ^"), "no codes ^");
    }
}
