//! The party tab: a port of Path of Building's `PartyTab:ParseBuffs` (`Classes/PartyTab.lua`)
//! and `modLib.parseFormattedSourceMod` (`Modules/ModTools.lua`).
//!
//! A build can hold what its party members give it, as text pasted into the party tab (another
//! build's exported buffs) and saved under `<Party>` as `<ImportedBuffs name="...">` blocks:
//!
//! - `PartyMemberStats`: lines `Name` (a flag on the party member, like
//!   `PartyMemberFortifyEqualToYours`) and `Key=value` (its outputs, e.g. `BlockChance=40`,
//!   `MainHand.CritChance=50`, `MovementSpeedMod|percent|max=120`);
//! - `Aura`, `Curse`, `Warcry Skills`, `Link Skills`: buffs, each a name, an effect (in percent)
//!   and mods written `value|source|name|type|flags|keywordFlags|tags`, ended by `---`; the
//!   curse block starts with the party's curse limit, and each curse says whether it's a mark;
//! - `EnemyConditions` and `EnemyMods`: conditions and mods on the enemy.
//!
//! The calculation reads the result through [`Party`] (PoB's `env.partyMembers` and the party
//! tab's `enemyModList`).

use std::collections::BTreeMap;

use pob_build::party::{PartyBlock, PartyTexts};
use pob_modparser::lua_rt::fmt_num;
use pob_mods::{Mod, ModDb, ModStorage, ModValue, Tag};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType};
use serde_json::{Map, Value};

/// One buff from the party (PoB's `{ modList, effectMult }`).
#[derive(Debug, Clone, Default)]
pub struct PartyBuff {
    pub mods: Vec<Mod>,
    /// The buff's effect in percent (PoB's `effectMult`).
    pub effect_mult: f64,
    pub is_mark: bool,
}

/// The buffs of one kind by name; Vaal skills' apart (PoB's `list[kind]["Vaal"]`).
#[derive(Debug, Clone, Default)]
pub struct PartyBuffs {
    pub named: BTreeMap<String, PartyBuff>,
    pub vaal: BTreeMap<String, PartyBuff>,
}

/// A party member's output value: a number, or a table of them (`MainHand.CritChance`).
#[derive(Debug, Clone, PartialEq)]
pub enum PartyOutput {
    Num(f64),
    Table(BTreeMap<String, f64>),
}

/// What the party tab gives (PoB's `partyTab.actor` and `partyTab.enemyModList`).
#[derive(Debug, Clone, Default)]
pub struct Party {
    /// The aura block's buffs by kind: `Aura`, `AuraDebuff`, `extraAura`, `otherEffects`, ...
    /// (the kind is the mods' `GlobalEffect` type).
    pub auras: BTreeMap<String, PartyBuffs>,
    /// The curse block's buffs by kind (`Curse`), and the party's curse limit.
    pub curses: BTreeMap<String, PartyBuffs>,
    pub curse_limit: Option<f64>,
    pub warcries: BTreeMap<String, PartyBuffs>,
    pub links: BTreeMap<String, PartyBuffs>,
    /// The party member's flags (PoB's `partyMembers.modDB`).
    pub mod_db: ModDb,
    /// The party member's outputs (PoB's `partyMembers.output`).
    pub output: BTreeMap<String, PartyOutput>,
    /// Mods and conditions on the enemy.
    pub enemy_mods: Vec<Mod>,
}

impl Party {
    /// A party member's number output.
    pub fn out(&self, key: &str) -> Option<f64> {
        match self.output.get(key) {
            Some(PartyOutput::Num(n)) => Some(*n),
            _ => None,
        }
    }

    /// A value in one of the party member's output tables (`MainHand.CritChance`).
    pub fn out_in(&self, table: &str, key: &str) -> Option<f64> {
        match self.output.get(table) {
            Some(PartyOutput::Table(t)) => t.get(key).copied(),
            _ => None,
        }
    }

    /// A flag on the party member.
    pub fn flag(&self, name: &str) -> bool {
        pob_mods::ModQuery::new(&self.mod_db).flag(None, &[ModName::new(name)])
    }
}

/// The party member as tags see it (`actor = "partyMembers"`): its flags and outputs.
impl pob_mods::Actor for Party {
    fn mod_query(&self) -> pob_mods::ModQuery<'_> {
        pob_mods::ModQuery::new(&self.mod_db).with_actor(self)
    }

    fn link(&self, _which: pob_mods::ActorRef) -> Option<&dyn pob_mods::Actor> {
        None
    }

    fn output(&self, stat: pob_types::StatKey) -> Option<f64> {
        self.out(stat.as_str())
    }
}

/// Lua's `tonumber` for the plain numbers the party text holds.
fn lua_number(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

/// The lines of a block (Lua's `gmatch("([^\n]*)\n?")`, which also yields a last empty line).
fn lines(buf: &str) -> impl Iterator<Item = &str> {
    buf.split('\n')
}

/// PoB's `modLib.parseTags`: `type=Condition/var=Ignited,type=...`; values stay strings, but
/// `true` and the number `threshold`.
fn parse_tags(text: &str) -> Vec<Map<String, Value>> {
    if text.is_empty() || text == "-" {
        return Vec::new();
    }
    let mut out = Vec::new();
    for group in text.split(',').filter(|g| !g.is_empty()) {
        let mut set = Map::new();
        for part in group.split('/').filter(|p| !p.is_empty()) {
            // `^(%a+)=(.+)`: letters, then the rest.
            let Some((name, value)) = part.split_once('=') else { continue };
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphabetic()) || value.is_empty()
            {
                continue;
            }
            let value = if value == "true" {
                Value::Bool(true)
            } else if name == "threshold" {
                lua_number(value).map_or(Value::Null, |n| serde_json::json!(n))
            } else {
                Value::String(value.to_string())
            };
            set.insert(name.to_string(), value);
        }
        out.push(set);
    }
    out
}

/// PoB's `modLib.parseFormattedSourceMod`: `value|source|name|type|flags|keywordFlags|tags`.
/// The flags are looked up by their whole text, so a mod with two flags ("Attack,Hit") keeps
/// none; a list value ("{...}") becomes 0. A tag this port can't read drops the mod.
fn parse_formatted_mod(line: &str) -> Option<Mod> {
    // Lua's `gmatch("([^|]*)|?")` splits on every `|`.
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() < 4 {
        return None;
    }
    let value = match parts[0] {
        "true" => ModValue::Bool(true),
        v => ModValue::Number(lua_number(v).unwrap_or(0.0)),
    };
    let ty = ModType::from_name(parts[3]).unwrap_or(ModType::Base);
    let flags = parts.get(4).and_then(|f| ModFlags::from_name(f)).unwrap_or(ModFlags::empty());
    let keyword_flags =
        parts.get(5).and_then(|f| KeywordFlags::from_name(f)).unwrap_or(KeywordFlags::empty());
    let mut m = Mod::new(ModName::new(parts[2]), ty, value)
        .with_flags(flags)
        .with_keyword_flags(keyword_flags)
        .with_source(parts[1]);
    // The tags are everything after the sixth `|` (they hold no `|`).
    for set in parse_tags(parts.get(6).copied().unwrap_or("")) {
        let tag: Tag = serde_json::from_value(Value::Object(set)).ok()?;
        m.tags.push(tag);
    }
    Some(m)
}

/// The party tab of a build (PoB's `PartyTab:Load`, which parses each block).
pub fn party(build: &pob_build::model::Build, skills: &pob_skills::SkillData) -> Party {
    let section = build.kept_sections.iter().find(|s| s.name == "Party");
    let texts = section.map(|s| PartyTexts::read(s, "ImportedBuffs")).unwrap_or_default();
    let mut party = Party::default();
    member_stats(&mut party, &texts[PartyBlock::MemberStats]);
    party.auras = buffs(&texts[PartyBlock::Auras], Kind::Aura, skills, &mut None);
    let mut limit = None;
    party.curses = buffs(&texts[PartyBlock::Curses], Kind::Curse, skills, &mut limit);
    party.curse_limit = limit;
    party.warcries = buffs(&texts[PartyBlock::Warcries], Kind::Warcry, skills, &mut None);
    party.links = buffs(&texts[PartyBlock::Links], Kind::Link, skills, &mut None);
    for line in lines(&texts[PartyBlock::EnemyConditions]).filter(|l| !l.is_empty()) {
        let name = line.replace("Condition:", "Condition:Party:");
        party
            .enemy_mods
            .push(Mod::new(ModName::new(&name), ModType::Flag, true).with_source("Party"));
    }
    for line in lines(&texts[PartyBlock::EnemyMods]).filter(|l| l.contains('|')) {
        if let Some(mut m) = parse_formatted_mod(line) {
            m.source = pob_mods::ModSource::parse(&format!("Party{}", m.source));
            party.enemy_mods.push(m);
        }
    }
    party
}

/// The line around the lists the party tab shows.
const RULE: &str = "---------------------------\n";

/// What the party tab shows for each text while "Show Advanced Info" isn't ticked, with PoB's
/// colour codes. PoB lists the enemy's mods and the other effects in no particular order; here
/// they are sorted by name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartyLabels {
    pub auras: String,
    pub curses: String,
    pub warcries: String,
    pub links: String,
    pub enemy_mods: String,
}

/// The labels of the party tab's texts (the end of PoB's `PartyTab:ParseBuffs`), as PoB shows them
/// after "Rebuild All" or when the build is loaded. "Clear" leaves some of them without their line.
pub fn labels(texts: &PartyTexts, skills: &pob_skills::SkillData) -> PartyLabels {
    let simple = |block: PartyBlock, kind: Kind, key: &str| {
        let parsed = buffs(&texts[block], kind, skills, &mut None);
        let effects = effect_lines(parsed.get(key).into_iter().flat_map(|l| &l.named));
        if effects.is_empty() { String::new() } else { format!("^7{RULE}{effects}{RULE}") }
    };
    PartyLabels {
        auras: aura_label(&texts[PartyBlock::Auras], skills),
        curses: simple(PartyBlock::Curses, Kind::Curse, "Curse"),
        warcries: simple(PartyBlock::Warcries, Kind::Warcry, "Warcry"),
        links: simple(PartyBlock::Links, Kind::Link, "Link"),
        enemy_mods: enemy_mods_label(&texts[PartyBlock::EnemyMods]),
    }
}

/// A sorted line `name: effect%` for each buff.
fn effect_lines<'b>(buffs: impl Iterator<Item = (&'b String, &'b PartyBuff)>) -> String {
    let mut lines: Vec<String> =
        buffs.map(|(name, b)| format!("{name}: {}%\n", fmt_num(b.effect_mult))).collect();
    lines.sort();
    lines.concat()
}

fn aura_label(text: &str, skills: &pob_skills::SkillData) -> String {
    let parsed = buffs(text, Kind::Aura, skills, &mut None);
    let mut out = format!("^7{RULE}");
    let empty = PartyBuffs::default();
    let auras = parsed.get("Aura").unwrap_or(&empty);
    let debuffs = parsed.get("AuraDebuff").unwrap_or(&empty);
    // A debuff only when its aura isn't listed. PoB lists a Vaal aura's debuff in any case.
    let own = debuffs.named.iter().filter(|(name, _)| !auras.named.contains_key(*name));
    let effects =
        effect_lines(auras.named.iter().chain(&auras.vaal).chain(own).chain(&debuffs.vaal));
    if !effects.is_empty() {
        out = format!("{out}{effects}{RULE}");
    }
    for (key, title) in [("extraAura", "extraAuras:"), ("otherEffects", "otherEffects:")] {
        let Some(list) = parsed.get(key) else { continue };
        out.push_str(title);
        out.push('\n');
        for m in list.named.values().chain(list.vaal.values()).flat_map(|b| &b.mods) {
            let ty = match m.ty {
                Some(ModType::Flag) | None => String::new(),
                Some(ty) => format!("{} ", ty.name()),
            };
            let value = match &m.value {
                ModValue::Number(n) => fmt_num(*n),
                _ => "true".into(),
            };
            out.push_str(&format!("  {ty}{}: {value}\n", m.name.as_str()));
        }
        out.push_str(RULE);
    }
    out
}

/// The enemy's mods by name. PoB means to show each value but always shows "True" (see
/// docs/upstream-quirks.md, Q103).
fn enemy_mods_label(text: &str) -> String {
    let mut mods: BTreeMap<&str, String> = BTreeMap::new();
    let mut name = "";
    for line in lines(text) {
        if !line.contains('|') {
            name = line;
            if !name.is_empty() {
                mods.entry(name).or_default();
            }
        } else if let Some(m) = parse_formatted_mod(line) {
            let ty = match m.ty {
                Some(ModType::Flag) | None => "",
                Some(ty) => ty.name(),
            };
            mods.entry(name).or_default().push_str(&format!(" True {ty}, "));
        }
    }
    let list: String = mods.iter().map(|(name, values)| format!("\n{name}:{values}")).collect();
    let rule = RULE.trim_end();
    if mods.is_empty() { format!("^7{rule}\n") } else { format!("^7{rule}{list}\n{RULE}") }
}

/// The `PartyMemberStats` block.
fn member_stats(party: &mut Party, buf: &str) {
    // PoB's patterns, run with our port of Lua's string matching.
    let lua_match = |line: &str, pat: &str| -> Option<Vec<String>> {
        pob_lua_pattern::str::match_(line, pat).ok().flatten()
    };
    for line in lines(buf) {
        if line.contains('=') {
            if let Some(c) = lua_match(line, "^([%w ]-%w+)%.([%w ]-%w+)=(.+)$") {
                // `Table.Key=value`.
                let entry =
                    party.output.entry(c[0].clone()).or_insert(PartyOutput::Table(BTreeMap::new()));
                if !matches!(entry, PartyOutput::Table(_)) {
                    *entry = PartyOutput::Table(BTreeMap::new());
                }
                if let (PartyOutput::Table(t), Some(v)) = (entry, lua_number(&c[2])) {
                    t.insert(c[1].clone(), v);
                }
            } else if line.contains('|') {
                // `Key|tag|tag=value`: `percent` divides by 100, `max` keeps at least the
                // current value (or 1).
                let Some(c) = lua_match(line, "([%w ]-%w+)|(.+)=(.+)") else { continue };
                let Some(mut v) = lua_number(&c[2]) else { continue };
                for tag in c[1].split('|') {
                    match tag {
                        "percent" => v /= 100.0,
                        "max" => v = v.max(party.out(&c[0]).unwrap_or(1.0)),
                        _ => {}
                    }
                }
                party.output.insert(c[0].clone(), PartyOutput::Num(v));
            } else if let Some(c) = lua_match(line, "([%w ]-%w+)=(.+)") {
                match lua_number(&c[1]) {
                    Some(v) => party.output.insert(c[0].clone(), PartyOutput::Num(v)),
                    None => party.output.remove(&c[0]),
                };
            }
        } else if !line.is_empty() {
            party
                .mod_db
                .add_mod(Mod::new(ModName::new(line), ModType::Flag, true).with_source("Party"));
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Aura,
    Curse,
    Warcry,
    Link,
}

/// The `Aura`, `Curse`, `Warcry Skills` and `Link Skills` blocks (PoB's `ParseBuffs`).
fn buffs(
    buf: &str,
    kind: Kind,
    skills: &pob_skills::SkillData,
    curse_limit: &mut Option<f64>,
) -> BTreeMap<String, PartyBuffs> {
    #[derive(PartialEq)]
    enum Mode {
        CurseLimit,
        Name,
        Effect,
        IsMark,
        Stats,
    }
    let mut list: BTreeMap<String, PartyBuffs> = BTreeMap::new();
    let mut mode = if kind == Kind::Curse { Mode::CurseLimit } else { Mode::Name };
    let mut name = String::new();
    let mut effect = 0.0;
    // PoB keeps the last curse's mark setting until another curse sets it.
    let mut is_mark = false;
    let mut mod_kind = match kind {
        Kind::Link => "Link",
        Kind::Warcry => "Warcry",
        _ => "Unknown",
    }
    .to_string();
    for line in lines(buf) {
        if line != "---" && line.contains("---") {
            // A comment.
        } else if mode == Mode::CurseLimit && !line.is_empty() {
            *curse_limit = lua_number(line);
            mode = Mode::Name;
        } else if mode == Mode::Name && !line.is_empty() {
            name = line.replace("_Debuff", "");
            effect = 0.0;
            if line == "extraAura" || line == "otherEffects" {
                mod_kind = line.to_string();
                mode = Mode::Stats;
            } else {
                mode = Mode::Effect;
                mod_kind = "Unknown".into();
            }
        } else if mode == Mode::Effect {
            effect = lua_number(line).unwrap_or(f64::NAN);
            mode = if kind == Kind::Curse { Mode::IsMark } else { Mode::Stats };
        } else if mode == Mode::IsMark {
            is_mark = line == "true";
            mode = Mode::Stats;
        } else if line == "---" {
            mode = Mode::Name;
        } else if line.contains('|') && name != "SKIP" && !line.contains("MinionModifier|LIST") {
            let mut line = line;
            if mod_kind == "otherEffects" {
                // `Name|effect|mod`.
                let mut parts = line.splitn(3, '|');
                let (Some(n), Some(e), Some(rest)) = (parts.next(), parts.next(), parts.next())
                else {
                    continue;
                };
                name = n.to_string();
                effect = lua_number(e).unwrap_or(f64::NAN);
                line = rest;
            }
            let Some(mut m) = parse_formatted_mod(line) else { continue };
            for tag in &m.tags {
                if let Tag::GlobalEffect { effect_type, .. } = tag
                    && !["Link", "Warcry", "otherEffects"].contains(&mod_kind.as_str())
                {
                    mod_kind = effect_type.clone();
                }
            }
            let group = list.entry(mod_kind.clone()).or_default();
            let map = if name.starts_with("Vaal") { &mut group.vaal } else { &mut group.named };
            match map.get(&name) {
                None => {
                    map.insert(
                        name.clone(),
                        PartyBuff { effect_mult: effect, is_mark, ..Default::default() },
                    );
                }
                Some(b) if b.effect_mult != effect => {
                    if b.effect_mult < effect {
                        map.insert(
                            name.clone(),
                            PartyBuff { effect_mult: effect, ..Default::default() },
                        );
                    } else {
                        name = "SKIP".into();
                        continue;
                    }
                }
                Some(_) => {}
            }
            fix_source(&mut m, &name, skills);
            if kind == Kind::Link {
                m.name = ModName::new(&m.name.as_str().replace("Parent", "PartyMember"));
                for tag in &mut m.tags {
                    tag_actor_to_party(tag);
                }
            }
            if let Some(b) = map.get_mut(&name) {
                b.mods.push(m);
            }
        }
    }
    list
}

/// An item source becomes `Party - <item name>`; a skill source that names no skill is
/// renamed after the buff (`Skill:<Name without spaces>`) or loses its `Skill:` part.
fn fix_source(m: &mut Mod, name: &str, skills: &pob_skills::SkillData) {
    let source = m.source.to_string();
    if source.contains("Item") {
        // `Item:(%d+):(.+)`.
        if let Some(rest) = source.split_once("Item:").map(|(_, r)| r)
            && let Some((id, item)) = rest.split_once(':')
            && !id.is_empty()
            && id.chars().all(|c| c.is_ascii_digit())
        {
            m.source = pob_mods::ModSource::parse(&format!("Party - {item}"));
        }
    }
    let source = m.source.to_string();
    if source.contains("Skill") {
        let Some((_, id)) = source.split_once("Skill:") else { return };
        if !skills.skills.contains_key(id) {
            // `gsub(" %l", string.upper)` keeps the space, then spaces go.
            let mut out = String::new();
            let mut chars = name.chars().peekable();
            while let Some(c) = chars.next() {
                if c == ' '
                    && let Some(&next) = chars.peek()
                    && next.is_ascii_lowercase()
                {
                    out.push(' ');
                    out.push(next.to_ascii_uppercase());
                    chars.next();
                } else {
                    out.push(c);
                }
            }
            let minimised: String = out.chars().filter(|c| *c != ' ').collect();
            let new = if skills.skills.contains_key(&minimised) {
                format!("Skill:{minimised}")
            } else {
                id.to_string()
            };
            m.source = pob_mods::ModSource::parse(&new);
        }
    }
}

/// A link's `actor = "parent"` tags read the party member instead.
fn tag_actor_to_party(tag: &mut Tag) {
    let mut json = serde_json::to_value(&*tag).unwrap_or(Value::Null);
    if json.get("actor").and_then(Value::as_str) == Some("parent") {
        json["actor"] = Value::String("partyMembers".into());
        if let Ok(t) = serde_json::from_value(json) {
            *tag = t;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link's `actor = "parent"` tags read the party member, and its `Parent` names become
    /// `PartyMember` (text exported by PoB from a build with Flame Link).
    #[test]
    fn links_read_the_party_member() {
        let text = "Flame Link\n100\n219|Skill:FlameLink|FireMin|BASE|-|-|type=GlobalEffect/effectType=Link\n3|Skill:FlameLink|FireMin|BASE|-|-|type=GlobalEffect/effectType=Link,type=PercentStat/actor=parent/percent=1/stat=Life\n---";
        let skills = pob_skills::SkillData::default();
        let links = buffs(text, Kind::Link, &skills, &mut None);
        let link = &links["Link"].named["Flame Link"];
        assert_eq!(link.effect_mult, 100.0);
        assert_eq!(link.mods.len(), 2);
        let json = serde_json::to_value(&link.mods[1].tags[1]).unwrap();
        assert_eq!(json["actor"], "partyMembers");
    }

    #[test]
    fn formatted_mods_parse_like_pob() {
        let m = parse_formatted_mod("10|Skill:Hatred|ColdDamageGainAsChaos|BASE|-|-|type=GlobalEffect/effectType=Aura/effectName=Hatred").unwrap();
        assert_eq!(m.name.as_str(), "ColdDamageGainAsChaos");
        assert_eq!(m.value, ModValue::Number(10.0));
        assert_eq!(m.tags.len(), 1);
        // Two flag names are looked up as one, so none is kept.
        let m = parse_formatted_mod("5|x|Damage|INC|Attack,Hit|-|-").unwrap();
        assert_eq!(m.flags, ModFlags::empty());
        let m = parse_formatted_mod("5|x|Damage|INC|Attack|-|-").unwrap();
        assert_eq!(m.flags, ModFlags::Attack);
    }
}
