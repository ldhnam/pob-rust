//! What a build gives to its party ("Export Support"): a port of the parts of PoB's `calcs.perform`
//! that fill `buffExports`, and of `PartyTab:exportBuffs` (`Classes/PartyTab.lua`), which writes them
//! as text.
//!
//! While the buffs are collected (`buffs.rs`), each one that reaches other players is noted here with
//! its effect and unscaled mods ([`BuffExports`]). At the end of `perform`, [`finish`] adds what the
//! party needs to know about the enemy (its conditions and debuffs) and about the player (outputs that
//! links and auras copy), and writes the texts that another build's party tab reads
//! (see `party.rs`).
//!
//! PoB runs this in its main and Calcs tab calculations and keeps the later one, the Calcs tab's.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::{Build, LoadContext};
use pob_build::party::{PartyBlock, PartyTexts};
use pob_modparser::lua_rt::fmt_num;
use pob_mods::{ListValue, Mod, ModValue, Tag};
use pob_types::ModName;
use serde_json::{Map, Value};

use crate::env::{CalcMode, Env, OutputValue};
use crate::tools::Q;

/// One buff, aura, curse, warcry or link other players get (PoB's `{ effectMult, modList }`).
#[derive(Debug, Clone, Default)]
pub(crate) struct BuffExport {
    /// The effect as a multiplier (1 is 100%); the mods aren't scaled by it.
    pub effect_mult: f64,
    pub is_mark: bool,
    pub mods: Vec<Mod>,
}

/// What the buff loop has noted so far (PoB's `buffExports`).
#[derive(Debug, Clone, Default)]
pub struct BuffExports {
    pub(crate) auras: BTreeMap<String, BuffExport>,
    /// Buffs that aren't auras (PoB's `Aura.otherEffects`).
    pub(crate) other_effects: BTreeMap<String, BuffExport>,
    /// `ExtraAura` mods that reach allies.
    pub(crate) extra_auras: Vec<Mod>,
    pub(crate) curses: BTreeMap<String, BuffExport>,
    pub(crate) curse_limit: f64,
    pub(crate) warcries: BTreeMap<String, BuffExport>,
    pub(crate) links: BTreeMap<String, BuffExport>,
}

impl BuffExports {
    /// Adds an aura. One of the same name that is there already is kept as its debuff
    /// (`<name>_Debuff`).
    pub(crate) fn aura(&mut self, name: &str, export: BuffExport) {
        if let Some(old) = self.auras.insert(name.to_string(), export) {
            self.auras.insert(format!("{name}_Debuff"), old);
        }
    }

    /// Adds an aura's debuff on enemies: under `<name>_Debuff` when the name is taken.
    pub(crate) fn aura_debuff(&mut self, name: &str, export: BuffExport) {
        let taken = self.auras.contains_key(name);
        let key = if taken { format!("{name}_Debuff") } else { name.to_string() };
        self.auras.insert(key, export);
    }
}

/// What the build gives to its party, as the texts of a member's code. A calculation of its own (the
/// Calcs tab's), so only for saving and sharing builds with "Export Support" ticked.
pub fn exported_buffs(build: &Build, ctx: &LoadContext<'_>) -> PartyTexts {
    let mut env = crate::setup::init_env_mode(build, ctx, CalcMode::Calcs);
    env.buff_exports = Some(BuffExports::default());
    crate::perform::perform(&mut env, &ctx.game.tables);
    env.party_texts.unwrap_or_default()
}

/// At the end of `perform`: adds the enemy's mods and the player's outputs, and writes the texts.
pub(crate) fn finish(env: &mut Env<'_>) {
    let Some(mut exports) = env.buff_exports.take() else { return };
    let mut enemy_mods = enemy_mods(env);
    stack_mines(&mut exports.auras, &mut enemy_mods);
    let mut texts = PartyTexts::default();
    texts[PartyBlock::MemberStats] = lines(member_stats(env, &exports));
    texts[PartyBlock::Auras] = aura_text(&exports);
    let mut curses = format!("--- Curse Limit ---\n{}", fmt_num(exports.curse_limit));
    for (name, curse) in &exports.curses {
        curses.push_str(&format!("\n{name}\n{}\n{}", percent(curse), curse.is_mark));
        push_mods(&mut curses, &curse.mods);
    }
    texts[PartyBlock::Curses] = curses;
    texts[PartyBlock::Warcries] = buff_text(&exports.warcries);
    texts[PartyBlock::Links] = buff_text(&exports.links);
    texts[PartyBlock::EnemyConditions] = lines(enemy_conditions(env));
    texts[PartyBlock::EnemyMods] = lines(enemy_mods.into_iter().map(|(name, mods)| {
        let mods = mods.iter().map(format_source_mod);
        lines(std::iter::once(name).chain(mods))
    }));
    env.party_texts = Some(texts);
}

fn lines(items: impl IntoIterator<Item = String>) -> String {
    items.into_iter().collect::<Vec<_>>().join("\n")
}

fn percent(buff: &BuffExport) -> String {
    fmt_num(buff.effect_mult * 100.0)
}

/// A buff's mods, each on a line, and the `---` that ends it.
fn push_mods(out: &mut String, mods: &[Mod]) {
    for m in mods {
        out.push('\n');
        out.push_str(&format_source_mod(m));
    }
    out.push_str("\n---");
}

fn one_buff(name: &str, buff: &BuffExport) -> String {
    let mut out = format!("{name}\n{}", percent(buff));
    push_mods(&mut out, &buff.mods);
    out
}

fn buff_text(buffs: &BTreeMap<String, BuffExport>) -> String {
    lines(buffs.iter().map(|(name, b)| one_buff(name, b)))
}

/// The aura text: the auras, with the extra auras and the other effects sorted in between by their
/// PoB names.
fn aura_text(exports: &BuffExports) -> String {
    let mut parts: BTreeMap<&str, String> =
        exports.auras.iter().map(|(name, b)| (name.as_str(), one_buff(name, b))).collect();
    if !exports.extra_auras.is_empty() {
        let mut text = "extraAura".to_string();
        push_mods(&mut text, &exports.extra_auras);
        parts.insert("extraAura", text);
    }
    if !exports.other_effects.is_empty() {
        let mut text = "otherEffects".to_string();
        for (name, buff) in &exports.other_effects {
            for m in &buff.mods {
                text.push_str(&format!("\n{name}|{}|{}", percent(buff), format_source_mod(m)));
            }
        }
        text.push_str("\n---");
        parts.insert("otherEffects", text);
    }
    lines(parts.into_values())
}

/// The names of the enemy's mods that are conditions, but not the party's own.
fn enemy_conditions(env: &Env<'_>) -> BTreeSet<String> {
    let db = &env.enemy.mod_db.mods;
    db.iter()
        .filter(|(_, mods)| !mods.is_empty())
        .map(|(name, _)| name.as_str())
        .filter(|name| name.contains("Condition") && !name.contains("Party"))
        .map(str::to_string)
        .collect()
}

/// The enemy's resistance, damage, action speed, crit and multiplier mods that this build puts on
/// it: not those every enemy has, the party's, or those of curses and aura debuffs (which are
/// exported with their effect).
fn enemy_mods(env: &Env<'_>) -> BTreeMap<String, Vec<Mod>> {
    let db = &env.enemy.mod_db;
    let wanted = |k: &str| {
        !k.contains("Condition")
            && (k.contains("Resist") && !k.contains("Totem") && !k.contains("Max")
                || k.contains("Damage")
                || k.contains("ActionSpeed")
                || k.contains("SelfCrit")
                || k.contains("Multiplier") && !k.contains("Max") && !k.contains("Impale"))
    };
    // Whether the enemy has a mod of this name whose first value isn't false.
    let has = |name: String| {
        let first = db.mods_named(ModName::new(&name)).first();
        first.is_some_and(|m| m.value != ModValue::Bool(false))
    };
    // PoB looks at the first tag only.
    let holds = |m: &Mod| match m.tags.first().map(tag_fields) {
        None => true,
        Some(tag) => {
            // The name of a condition or multiplier: `var`, or the first of `varList`.
            let text = |key: &str| tag.get(key).and_then(Value::as_str);
            match text("type") {
                Some("Condition") => {
                    let list = tag.get("varList").and_then(|l| l.get(0)).and_then(Value::as_str);
                    text("var").or(list).is_some_and(|v| has(format!("Condition:{v}")))
                }
                Some("Multiplier") => text("var").is_some_and(|v| has(format!("Multiplier:{v}"))),
                _ => true,
            }
        }
    };
    let exported = |m: &&Mod| {
        let source = m.source.to_string();
        m.value != ModValue::Number(0.0)
            && source != "EnemyConfig"
            && source != "Base"
            && !source.contains("Delirious")
            && !source.starts_with("Party")
            && !m.tags.iter().any(|t| {
                matches!(t, Tag::GlobalEffect { effect_type, .. }
                    if effect_type == "Curse" || effect_type == "AuraDebuff")
            })
            && holds(m)
    };
    let mut out = BTreeMap::new();
    for (name, mods) in db.mods.iter().filter(|(name, _)| wanted(name.as_str())) {
        let mods: Vec<Mod> = mods.iter().filter(exported).cloned().collect();
        if !mods.is_empty() {
            out.insert(name.as_str().to_string(), mods);
        }
    }
    out
}

/// Mines' auras count each mine: their mods are multiplied by the mines the enemy has on it, and
/// that count leaves the enemy's mods. An aura without a count isn't exported.
fn stack_mines(
    auras: &mut BTreeMap<String, BuffExport>,
    enemy_mods: &mut BTreeMap<String, Vec<Mod>>,
) {
    let names: Vec<String> =
        auras.keys().filter(|n| n.contains("Mine") && !n.contains(" Limit")).cloned().collect();
    for name in names {
        let stacks = match enemy_mods.remove(&format!("Multiplier:{name}Stack")).as_deref() {
            Some([one]) => one.value.as_number().unwrap_or(0.0),
            _ => 0.0,
        };
        for key in [format!("{name} Limit"), name] {
            if stacks == 0.0 {
                auras.remove(&key);
                continue;
            }
            for m in auras.get_mut(&key).into_iter().flat_map(|a| &mut a.mods) {
                for tag in &mut m.tags {
                    if let Tag::GlobalEffect { effect_stack_var, .. } = tag
                        && effect_stack_var.is_some_and(|v| v.as_str() == "ActiveMineCount")
                    {
                        *effect_stack_var = None;
                        if let ModValue::Number(v) = &mut m.value {
                            *v *= stacks;
                        }
                        break;
                    }
                }
            }
        }
    }
}

/// What the party needs to know about the player: its movement speed, and the outputs its auras and
/// links copy to others.
fn member_stats(env: &Env<'_>, exports: &BuffExports) -> BTreeSet<String> {
    let player = Q::player(env);
    let output = &env.player.output;
    let mut out = BTreeSet::new();
    let mut stat = |name: &str| {
        out.insert(format!("{name}={}", output_text(output.get(name))));
    };
    let mut flags = Vec::new();
    for ty in ["Physical", "Lightning", "Cold", "Fire", "Chaos"] {
        let flag = format!("Enemy{ty}ResistEqualToYours");
        let resist = format!("{ty}Resist");
        if player.flag(&flag) && output.contains_key(&resist) {
            stat(&resist);
            flags.push(flag);
        }
    }
    let endurance = "PartyMemberMaximumEnduranceChargesEqualToYours";
    if player.flag(endurance) && output.contains_key("EnduranceChargesMax") {
        stat("EnduranceChargesMax");
        flags.push(endurance.into());
    }
    let links = exports.links.values().flat_map(|l| &l.mods);
    let has_link = |name: &str| links.clone().any(|m| m.name.as_str() == name);
    if exports.links.contains_key("Flame Link") {
        stat("Life");
    }
    for (link, name) in [
        ("MaximumBlockAttackChanceIsEqualToParent", "BlockChanceMax"),
        ("BlockAttackChanceIsEqualToParent", "BlockChance"),
        ("TakenFromParentESBeforeYou", "EnergyShieldRecoveryCap"),
    ] {
        if has_link(link) {
            stat(name);
        }
    }
    if has_link("MainHandCritIsEqualToParent") {
        let hand = &env.player.hands[0];
        let crit = if hand.is_empty() {
            env.weapons.weapon_data1.values.get("CritChance").map_or("nil".into(), |v| fmt_num(*v))
        } else {
            output_text(hand.get("CritChance"))
        };
        out.insert(format!("MainHand.CritChance={crit}"));
    }
    if exports.extra_auras.iter().any(|m| m.name.as_str() == "YourFortifyEqualToParent") {
        flags.push("PartyMemberFortifyEqualToYours".into());
        out.insert(format!(
            "FortificationStacks={}",
            fmt_num(env.player.out("FortificationStacks"))
        ));
    }
    let speed = env.player.out("MovementSpeedMod") * 100.0;
    out.insert(format!("MovementSpeedMod|percent|max={}", fmt_num(speed)));
    out.extend(flags);
    out
}

/// An output as Lua's `tostring` writes it.
fn output_text(value: Option<&OutputValue>) -> String {
    match value {
        Some(OutputValue::Num(n)) => fmt_num(*n),
        Some(OutputValue::Bool(b)) => b.to_string(),
        Some(OutputValue::Str(s)) => s.clone(),
        None => "nil".into(),
    }
}

/// PoB's `modLib.formatSourceMod`: `value|source|name|type|flags|keywordFlags|tags`.
fn format_source_mod(m: &Mod) -> String {
    let source = match &m.source {
        pob_mods::ModSource::Unset => "nil".to_string(),
        source => source.to_string(),
    };
    format!("{}|{source}|{}", format_value(&m.value), format_params(m))
}

/// PoB's `modLib.formatModParams`: `name|type|flags|keywordFlags|tags`.
fn format_params(m: &Mod) -> String {
    let flags = |names: Vec<&str>| match names.is_empty() {
        true => "-".to_string(),
        false => names.join(","),
    };
    let tags = match m.tags.is_empty() {
        true => "-".to_string(),
        false => join(m.tags.iter().map(|t| format_fields(&tag_fields(t))), ","),
    };
    format!(
        "{}|{}|{}|{}|{tags}",
        m.name.as_str(),
        m.ty.map_or("nil", |t| t.name()),
        flags(m.flags.names()),
        flags(m.keyword_flags.names()),
    )
}

fn join(items: impl Iterator<Item = String>, separator: &str) -> String {
    items.collect::<Vec<_>>().join(separator)
}

/// PoB's `modLib.formatValue`: a table's fields in braces, a mod inside it in brackets.
fn format_value(value: &ModValue) -> String {
    let list = match value {
        ModValue::Number(n) => return fmt_num(*n),
        ModValue::Bool(b) => return b.to_string(),
        ModValue::List(list) => list,
    };
    let ListValue::Mod(payload) = &**list else {
        return format_json(&serde_json::to_value(list).unwrap_or(Value::Null), true);
    };
    let inner = &payload.inner;
    let mut fields = Vec::new();
    fields.extend(payload.minion_type.as_ref().map(|t| format!("type={t}")));
    fields.extend(payload.from_allies.then(|| "fromAllies=true".to_string()));
    fields.push(format!("mod=[{} = {}]", format_value(&inner.value), format_params(inner)));
    fields.extend(payload.only_allies.then(|| "onlyAllies=true".to_string()));
    format!("{{{}}}", fields.join("/"))
}

/// A tag's fields under PoB's names.
fn tag_fields(tag: &Tag) -> Map<String, Value> {
    match serde_json::to_value(tag) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

/// PoB's `modLib.formatTag`: `key=value` for each field, `type` first and then by name.
fn format_fields(fields: &Map<String, Value>) -> String {
    let mut keys: Vec<&String> = fields.keys().collect();
    // Sorting by a pair puts `type` first, since `false` comes before `true`.
    keys.sort_by_key(|k| (*k != "type", *k));
    join(keys.into_iter().map(|k| format!("{k}={}", format_json(&fields[k], true))), "/")
}

/// A field's value; tables get braces when `braces` is set.
fn format_json(value: &Value, braces: bool) -> String {
    let table = match value {
        Value::Null => return "nil".into(),
        Value::Bool(b) => return b.to_string(),
        Value::Number(n) => return fmt_num(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => return s.clone(),
        Value::Array(list) => join(list.iter().map(|v| format_json(v, false)), ","),
        Value::Object(fields) => format_fields(fields),
    };
    if braces { format!("{{{table}}}") } else { table }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_mod(json: Value) -> String {
        format_source_mod(&serde_json::from_value(json).unwrap())
    }

    #[test]
    fn mods_are_written_like_pob() {
        let m = serde_json::json!({
            "name": "Damage", "type": "INC", "value": 12.5, "flags": 5, "keywordFlags": 0,
            "source": "Skill:Hatred",
            "0": { "type": "GlobalEffect", "effectType": "Aura", "effectName": "Hatred" }
        });
        let mut m = m;
        let tag = m.as_object_mut().unwrap().remove("0").unwrap();
        m["tags"] = serde_json::json!([tag]);
        assert_eq!(
            source_mod(m),
            "12.5|Skill:Hatred|Damage|INC|Attack,Hit|-|\
             type=GlobalEffect/effectName=Hatred/effectType=Aura"
        );
    }

    /// The second aura of a name keeps the name; the first becomes its debuff.
    #[test]
    fn a_second_aura_renames_the_first() {
        let mut exports = BuffExports::default();
        let aura = |effect_mult| BuffExport { effect_mult, ..BuffExport::default() };
        exports.aura("Hatred", aura(1.0));
        exports.aura("Hatred", aura(1.5));
        assert_eq!(exports.auras["Hatred"].effect_mult, 1.5);
        assert_eq!(exports.auras["Hatred_Debuff"].effect_mult, 1.0);
        assert_eq!(aura_text(&exports), "Hatred\n150\n---\nHatred_Debuff\n100\n---");
    }
}
