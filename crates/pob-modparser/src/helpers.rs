//! Rust ports of the helper functions at the top of Path of Building's (PoB's) Lua module
//! `ModParser`.
//!
//! The transpiled function entries call these by name (`extraSupport`, `triggerExtraSkill`,
//! ...) through [`crate::lua_rt::builtin`], which converts the arguments and turns the typed
//! mods returned here back into Lua tables. Lookup tables they need (gem ids, support gems,
//! conquerors) are parsed once from the generated data by `lookups`.

use std::collections::HashMap;
use std::sync::OnceLock;

use pob_mods::{
    ConqueredBy, Conqueror, ConquerorId, DataValue, Explode, KeyedData, ListValue, Mod, ModList,
    ModPayload, ModValue, SkillGrant, Tag,
};
use pob_types::ModType;
use serde_json::Value;

use crate::dsl::{Arg, create_mod, flag};
use crate::generated::tables as generated_tables;
use crate::lua::tonumber;

/// `firstToUpper(str)`: `str:gsub("^%l", string.upper)`.
pub fn first_to_upper(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(c) = out.get(..1)
        && c.as_bytes()[0].is_ascii_lowercase()
    {
        out.replace_range(..1, &c.to_ascii_uppercase());
    }
    out
}

/// PoB's `damageTypeList`.
pub const DAMAGE_TYPES: [&str; 5] = ["Physical", "Lightning", "Cold", "Fire", "Chaos"];

/// A LIST mod wrapping another mod (e.g. a `MinionModifier` holding the mod for minions).
fn wrap(name: &str, inner: Mod, tags: Vec<Tag>) -> Mod {
    let payload = ListValue::Mod(ModPayload {
        inner: Box::new(inner),
        only_allies: false,
        from_allies: false,
        minion_type: None,
    });
    let mut m = Mod::new(name, ModType::List, ModValue::List(Box::new(payload)));
    m.tags = tags;
    m
}

/// `dealNoNonDamageType(dmgType, forMinion)`: "deal no X damage" flags for every damage type
/// except the one kept; `None` for an unknown type.
pub fn deal_no_non_damage_type(dmg_type: &str, for_minion: bool) -> Option<Vec<Mod>> {
    let keep = first_to_upper(dmg_type);
    if !DAMAGE_TYPES.contains(&keep.as_str()) {
        return None;
    }
    Some(
        DAMAGE_TYPES
            .iter()
            .filter(|d| **d != keep)
            .map(|d| {
                let deal_no = flag(&format!("DealNo{d}"));
                if for_minion { wrap("MinionModifier", deal_no, Vec::new()) } else { deal_no }
            })
            .collect(),
    )
}

/// Lookup tables from the generated data, parsed once by [`lookups`].
struct Lookups {
    gem_id: HashMap<&'static str, String>,
    support: HashMap<String, SupportInfo>,
    conquerors: HashMap<&'static str, (ConquerorId, String)>,
}

/// What a support gem grants: its effect, plus an optional second effect and whether that
/// one is also a support.
struct SupportInfo {
    granted_effect_id: String,
    secondary: Option<(String, bool)>,
}

/// The lookup tables, built on first use (`OnceLock` makes that happen exactly once).
fn lookups() -> &'static Lookups {
    static L: OnceLock<Lookups> = OnceLock::new();
    L.get_or_init(|| {
        let json = |v: &str| serde_json::from_str::<Value>(v).expect("generated JSON is valid");
        let gem_id = generated_tables::GEM_ID_LOOKUP
            .data
            .iter()
            .map(|(k, v)| (*k, json(v).as_str().expect("skill id").to_string()))
            .collect();
        let support = generated_tables::SUPPORT_GEM_INFO
            .data
            .iter()
            .map(|(k, v)| {
                let v = json(v);
                let secondary = v["secondaryGrantedEffectId"]
                    .as_str()
                    .map(|s| (s.to_string(), v["secondaryIsSupport"].as_bool().unwrap_or(false)));
                (
                    k.to_string(),
                    SupportInfo {
                        granted_effect_id: v["grantedEffectId"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                        secondary,
                    },
                )
            })
            .collect();
        let conquerors = generated_tables::CONQUEROR_LIST
            .data
            .iter()
            .map(|(k, v)| {
                let v = json(v);
                let id = match &v["id"] {
                    Value::Number(n) => ConquerorId::Number(n.as_u64().unwrap_or(0) as u32),
                    other => ConquerorId::Str(other.as_str().unwrap_or_default().to_string()),
                };
                (*k, (id, v["type"].as_str().unwrap_or_default().to_string()))
            })
            .collect();
        Lookups { gem_id, support, conquerors }
    })
}

/// `gemIdLookup[name]`: a skill id by its lower-case name.
pub fn gem_id(name: &str) -> Option<&'static str> {
    lookups().gem_id.get(name).map(String::as_str)
}

/// A level argument: `tonumber(level)` (a string capture or a number).
///
/// `'a` lets `Str` borrow the captured text instead of copying it.
#[derive(Debug, Clone, Copy)]
pub enum Level<'a> {
    Str(&'a str),
    Num(f64),
    None,
}

impl Level<'_> {
    fn value(self) -> Option<u32> {
        match self {
            Level::Str(s) => tonumber(s).map(|v| v as u32),
            Level::Num(n) => Some(n as u32),
            Level::None => None,
        }
    }
}

/// A skill grant with every option off.
fn skill_grant(skill_id: Option<&str>, level: Option<u32>) -> SkillGrant {
    SkillGrant {
        skill_id: skill_id.map(str::to_string),
        level,
        triggered: false,
        no_supports: false,
        trigger_chance: None,
        value: None,
        applies_to_granted_skills: false,
        apply_to_player: false,
        item_requirement: None,
        source: None,
    }
}

/// A LIST mod with the given value and tags.
fn list(name: &str, value: ListValue, tags: Vec<Tag>) -> Mod {
    let mut m = Mod::new(name, ModType::List, ModValue::List(Box::new(value)));
    m.tags = tags;
    m
}

/// `grantedExtraSkill(name, level, noSupports)`: an `ExtraSkill` mod for an item that grants
/// a skill. `None` if the skill name is unknown.
pub fn granted_extra_skill(name: &str, level: Level<'_>, no_supports: bool) -> Option<Vec<Mod>> {
    let name = name.replace(" skill", "");
    let id = gem_id(&name)?;
    let mut grant = skill_grant(Some(id), level.value());
    grant.no_supports = no_supports;
    Some(vec![list("ExtraSkill", ListValue::Skill(grant), Vec::new())])
}

/// The `options` table of `triggerExtraSkill`.
#[derive(Debug, Clone, Default)]
pub struct TriggerOptions<'a> {
    pub source_skill: Option<&'a str>,
    pub no_supports: bool,
    pub trigger_chance: Option<&'a str>,
    pub ignore_hexproof: bool,
    pub on_crit: bool,
}

/// `triggerExtraSkill(name, level, options)`: an `ExtraSkill` mod for a triggered skill, plus
/// `SkillData` mods for the `ignoreHexproof` and `onCrit` options.
pub fn trigger_extra_skill(name: &str, level: Level<'_>, options: TriggerOptions<'_>) -> Vec<Mod> {
    let name = name.replace(" skill", "");
    let id = gem_id(&name);
    let mut mods = Vec::new();
    if let Some(id) = id {
        let mut grant = skill_grant(Some(id), level.value());
        grant.no_supports = options.no_supports;
        grant.triggered = true;
        grant.source = options.source_skill.map(|s| s.replace(" skill", ""));
        grant.trigger_chance = options.trigger_chance.and_then(tonumber);
        mods.push(list("ExtraSkill", ListValue::Skill(grant), Vec::new()));
    }
    let skill_tag = || Tag::SkillId { skill_id: id.unwrap_or_default().to_string() };
    let data = |key: &str| {
        ListValue::Data(KeyedData {
            key: key.to_string(),
            value: Some(DataValue::Bool(true)),
            merge: None,
            key_of_scaled_mod: None,
            keyword: None,
            keyword_list: None,
        })
    };
    if options.ignore_hexproof {
        mods.push(list("SkillData", data("ignoreHexproof"), vec![skill_tag()]));
    }
    if options.on_crit {
        let inner = list("SkillData", data("triggerOnCrit"), Vec::new());
        mods.push(wrap("ExtraSkillMod", inner, vec![skill_tag()]));
    }
    mods
}

/// The slot name normalisation in `extraSupport`: capitalises each word, e.g. "body armour"
/// becomes "Body Armour".
///
/// The Lua code runs `gsub` with `%W%l` (a non-alphanumeric byte, then a lower-case letter)
/// and `string.upper`, on the slot with a space put in front so the first word counts too.
/// This loop does the same by hand.
fn title_slot(slot: &str) -> String {
    let src = format!(" {slot}").into_bytes();
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        if i + 1 < src.len() && !src[i].is_ascii_alphanumeric() && src[i + 1].is_ascii_lowercase() {
            out.push(src[i]);
            out.push(src[i + 1].to_ascii_uppercase());
            i += 2;
        } else {
            out.push(src[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out[1..]).into_owned()
}

/// `extraSupport(name, level, slot, appliesToGrantedSkills)`: `ExtraSupport` mods for an item
/// that supports the gems socketed in it. `None` if the gem name is unknown.
pub fn extra_support(
    name: &str,
    level: Level<'_>,
    slot: Option<&str>,
    applies_to_granted_skills: bool,
) -> Option<Vec<Mod>> {
    let skill_id = gem_id(name)
        .or_else(|| gem_id(name.strip_prefix("increased ").unwrap_or(name)))
        .or_else(|| gem_id(name.strip_suffix(" support").unwrap_or(name)))?;
    let slot = match slot {
        Some("main hand" | "main hand weapon") => "Weapon 1".to_string(),
        Some("off hand" | "off hand weapon") => "Weapon 2".to_string(),
        Some(s) => title_slot(s),
        None => "{SlotName}".to_string(),
    };
    let slot_tag = Tag::SocketedIn {
        slot_name: slot,
        keyword: None,
        socket_color: None,
        sockets: None,
        neg: false,
    };
    let level = level.value();
    let support = |id: &str| {
        let mut g = skill_grant(Some(id), level);
        g.applies_to_granted_skills = applies_to_granted_skills;
        list("ExtraSupport", ListValue::Skill(g), vec![slot_tag.clone()])
    };
    Some(match lookups().support.get(skill_id) {
        Some(info) => {
            let mut mods = vec![support(&info.granted_effect_id)];
            if let Some((secondary, is_support)) = &info.secondary {
                if *is_support {
                    mods.push(support(secondary));
                } else {
                    mods.push(list(
                        "ExtraSkill",
                        ListValue::Skill(skill_grant(Some(secondary), level)),
                        Vec::new(),
                    ));
                }
            }
            mods
        }
        None => vec![support(skill_id)],
    })
}

/// `explodeFunc(chance, amount, type, ...)`: mods for "enemies you kill have N% chance to
/// explode". `amount` is a number or the words "tenth" or "quarter".
pub fn explode_func(chance: f64, amount: &str, ty: &str, tags: Vec<Tag>) -> Option<Vec<Mod>> {
    let amount = tonumber(amount).or(match amount {
        "tenth" => Some(10.0),
        "quarter" => Some(25.0),
        _ => None,
    })?;
    let explode = ListValue::Explode(Explode {
        amount,
        chance: chance / 100.0,
        key_of_scaled_mod: "chance".into(),
        kind: first_to_upper(ty),
    });
    Some(vec![list("ExplodeMod", explode, tags), flag("CanExplode")])
}

/// `timelessJewel(num, _, name)`: the `JewelData` mod that records which conqueror (`name`)
/// and seed (`num`) a timeless jewel has.
pub fn timeless_jewel(num: f64, name: &str) -> Option<Vec<Mod>> {
    let (id, kind) = lookups().conquerors.get(name.to_ascii_lowercase().as_str())?;
    let value = DataValue::ConqueredBy(ConqueredBy {
        id: num as u32,
        conqueror: Conqueror { id: id.clone(), kind: kind.clone() },
    });
    let data = ListValue::Data(KeyedData {
        key: "conqueredBy".into(),
        value: Some(value),
        merge: None,
        key_of_scaled_mod: None,
        keyword: None,
        keyword_list: None,
    });
    Some(vec![list("JewelData", data, Vec::new())])
}

/// A passive node as [`SimpleConv`] sees it. (The jewel functions that actually run use
/// [`crate::JewelNode`].)
pub struct JewelNode<'a> {
    pub mods: &'a [Mod],
    pub is_tattoo: bool,
}

/// `getSimpleConv(srcList, dst, type, remove, factor, srcType)`: a radius jewel function that
/// converts a node's matching mods into `dst` (optionally removing the source).
///
/// This is a hand port, checked by the tests. The parser itself runs the transpiled
/// `getSimpleConv` closures through [`crate::JewelFunc`] instead.
#[derive(Debug, Clone)]
pub struct SimpleConv {
    pub src_list: Vec<String>,
    pub dst: String,
    pub ty: ModType,
    pub remove: bool,
    pub factor: Option<f64>,
    pub src_type: Option<ModType>,
}

impl SimpleConv {
    /// Applies to one node, merging into `out` (`out:MergeNewMod(...)`). Tattoo nodes don't
    /// convert attributes.
    pub fn apply(&self, node: Option<&JewelNode<'_>>, out: &mut ModList) {
        let Some(node) = node else { return };
        let attributes = ["Dex", "Int", "Str"];
        for src in &self.src_list {
            for m in node.mods {
                let type_ok = match self.src_type {
                    Some(t) => m.ty == Some(t),
                    None => m.ty == Some(self.ty),
                };
                if m.name.as_str() != src
                    || !type_ok
                    || (node.is_tattoo && attributes.contains(&src.as_str()))
                {
                    continue;
                }
                let Some(v) = m.value.as_number() else { continue };
                let new_mod = |name: &str, value: f64| {
                    let mut args = vec![
                        match &m.source {
                            pob_mods::ModSource::Unset => Arg::Nil,
                            s => Arg::Str(s.to_string()),
                        },
                        Arg::Num(m.flags.bits()),
                        Arg::Num(m.keyword_flags.bits()),
                    ];
                    args.extend(m.tags.iter().cloned().map(Arg::Tag));
                    create_mod(name, self.ty, ModValue::Number(value), &args)
                };
                if self.remove {
                    out.merge_mod(new_mod(src, -v), false);
                }
                let value = self.factor.map_or(v, |f| (v * f).floor());
                out.merge_mod(new_mod(&self.dst, value), false);
            }
        }
    }
}
