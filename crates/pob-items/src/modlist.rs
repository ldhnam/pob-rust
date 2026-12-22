//! An item's mods and stats: a port of Path of Building's `Item:BuildModList` and
//! `BuildModListForSlotNum`.
//!
//! After parsing, [`ParsedItem::build_mod_list`] turns the item's mod lines into mods:
//! 1. each line that applies to the selected variant is re-parsed at its roll (the *base list*);
//! 2. *local* mods are taken out of the base list and applied to the item itself: attribute
//!    requirements, socket counts, quality, and (per slot) weapon damage, armour values,
//!    flask and tincture stats, jewel data;
//! 3. what remains becomes the item's mod list for each slot it can be in (weapons and rings get
//!    one list per hand or ring slot, with slot names filled into their tags).
//!
//! A mod is *local* when it has the exact flags asked for, no keyword flags and no tags other
//! than `InSlot` (PoB's `calcLocal`). Taking it out of the list stops it applying globally.
//!
//! The data tables (weapon, armour, flask, tincture, jewel data) are kept as JSON-like maps
//! keyed by PoB's field names, because mods can add arbitrary keys to them (`WeaponData`,
//! `ArmourData`, ... list mods).

use std::collections::BTreeMap;

use pob_mods::{
    DataValue, KeyedData, ListValue, Mod, ModList, ModPayload, ModQuery, ModSource, ModValue, Tag,
};
use pob_types::{KeywordFlags, ModFlags, ModName, ModType};
use serde_json::Value;

use crate::item::{ItemData, ModLine, ParsedItem, Socket};
use crate::lua::{gsub_str, lfind, lmatch1};
use crate::range::apply_range;

/// The most sockets (or abyssal sockets) a mod can give an item here.
const MAX_SOCKETS: f64 = 100.0;

/// A data table (`weaponData`, `armourData`, ...): PoB field name → value.
pub type DataMap = BTreeMap<String, Value>;

/// A skill an item grants (PoB's `grantedSkills` entry).
#[derive(Debug, Clone, PartialEq)]
pub struct GrantedSkill {
    pub skill_id: Option<String>,
    pub level: Option<u32>,
    pub no_supports: bool,
    pub source: String,
    pub triggered: bool,
    pub trigger_chance: Option<f64>,
    pub item_requirement: Option<pob_mods::ItemRequirement>,
}

/// A jewel's data (PoB's `jewelData`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JewelData {
    /// Keyed values from `JewelData` mods (`radiusIndex`, `clusterJewelSkill`, ...).
    pub values: DataMap,
    /// The jewel's radius functions (`JewelFunc` mods).
    pub funcs: Vec<ListValue>,
    pub cluster_jewel_notables: Option<Vec<String>>,
    pub cluster_jewel_added_mods: Option<Vec<String>>,
    /// Always set (PoB sets it for every jewel, usually empty).
    pub impossible_escape_keystones: BTreeMap<String, Value>,
    pub blightcore_notables: Option<Vec<ListValue>>,
}

/// What [`ParsedItem::build_mod_list`] computes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ItemMods {
    /// The lines with a roll to choose (PoB's `rangeLineList`).
    pub(crate) range_lines: Vec<crate::edit::RangeLine>,
    /// PoB's `baseModList`: the item's mods after local ones were taken out.
    pub base_mods: Vec<Mod>,
    /// One mod list per slot: two for weapons, three for rings (PoB's `slotModList`), one for
    /// everything else (PoB's `modList`).
    pub slot_mods: Vec<Vec<Mod>>,
    /// Whether `slot_mods` is per slot (weapons and rings).
    pub per_slot: bool,
    /// Per hand, for weapons.
    pub weapon_data: Vec<DataMap>,
    pub armour_data: Option<DataMap>,
    pub flask_data: Option<DataMap>,
    pub tincture_data: Option<DataMap>,
    pub jewel_data: Option<JewelData>,
    /// Flask and tincture buff mods.
    pub buff_mods: Vec<Mod>,
    pub granted_skills: Vec<GrantedSkill>,
    /// Attribute requirements after requirement mods (PoB's `requirements.strMod` etc.).
    pub str_mod: f64,
    pub dex_mod: f64,
    pub int_mod: f64,
    pub selectable_socket_count: f64,
    pub socketed_jewel_effect_modifier: f64,
    pub sockets_always_match: bool,
    pub crafted_quality: Option<f64>,
    pub corrupt_implicit_count: Option<f64>,
    pub has_mod_tags: bool,
}

/// PoB's `calcLocal` for a numeric type: sums (or, for `MORE`, multiplies) the local mods of
/// `name` and removes them from the list.
fn calc_local(list: &mut Vec<Mod>, name: &str, ty: ModType, flags: ModFlags) -> f64 {
    let mut result = if ty == ModType::More { 1.0 } else { 0.0 };
    list.retain(|m| {
        if !is_local(m, name, ty, flags) {
            return true;
        }
        let v = m.value.as_number().unwrap_or(0.0);
        if ty == ModType::More {
            result *= (100.0 + v) / 100.0;
        } else {
            result += v;
        }
        false
    });
    result
}

/// PoB's `calcLocal` for `FLAG` mods: whether any local flag is set (they're removed too).
fn calc_local_flag(list: &mut Vec<Mod>, name: &str) -> bool {
    let mut result = false;
    list.retain(|m| {
        if !is_local(m, name, ModType::Flag, ModFlags::empty()) {
            return true;
        }
        result = result || matches!(m.value, ModValue::Bool(true));
        false
    });
    result
}

fn is_local(m: &Mod, name: &str, ty: ModType, flags: ModFlags) -> bool {
    m.name.as_str() == name
        && m.ty == Some(ty)
        && m.flags == flags
        && m.keyword_flags.is_empty()
        && m.tags.first().is_none_or(|t| matches!(t, Tag::InSlot { .. }))
}

/// PoB's `round(val, dec)` / `round(val)`.
fn round(v: f64, dec: i32) -> f64 {
    let p = 10f64.powi(dec);
    (v * p + 0.5).floor() / p
}

fn num(v: f64) -> Value {
    serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
}

/// PoB's `itemLib.isZeroValueLine`: a line whose value rolled to zero.
pub(crate) fn is_zero_value_line(line: &str) -> bool {
    lfind(line, "^%+?0%%? ", false)
        || (lfind(line, " %+?0%%? ", false)
            && !lfind(line, "0 to [1-9]", false)
            && !lfind(line, "0%% to %d+%%", false))
        || lfind(line, " 0%-0 ", false)
        || lfind(line, " 0 to 0 ", false)
}

/// Sets `t[key] = value` like Lua: a `nil` value removes the key.
fn set_key(map: &mut DataMap, key: String, value: Value) {
    if value.is_null() {
        map.remove(&key);
    } else {
        map.insert(key, value);
    }
}

/// The values of a list mod's `{ key = ..., value = ... }` entries (`WeaponData` and friends).
fn keyed_values(list: &[Mod], name: &str) -> Vec<(String, Value)> {
    let store = ModList { mods: list.to_vec(), ..ModList::default() };
    ModQuery::new(&store)
        .list(None, &[ModName::new(name)])
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::Data(KeyedData { key, value, .. }) => {
                    Some((key, value.map_or(Value::Null, data_value_json)))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn data_value_json(v: DataValue) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// The values of a list mod (PoB's `modList:List(nil, name)`).
fn list_values(list: &[Mod], name: &str) -> Vec<ListValue> {
    let store = ModList { mods: list.to_vec(), ..ModList::default() };
    ModQuery::new(&store)
        .list(None, &[ModName::new(name)])
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => Some(*l),
            _ => None,
        })
        .collect()
}

/// A tag with `{SlotName}`, `{Hand}` and `{OtherSlotNum}` filled in. Tags are typed, so the
/// substitution goes through their JSON form (every string field, as PoB's loop does).
fn fill_tag(tag: &Tag, slot_name: &str, hand: &str, other: &str) -> Tag {
    fn fill(v: &mut Value, slot_name: &str, hand: &str, other: &str) {
        match v {
            Value::String(s) => {
                *s = s
                    .replace("{SlotName}", slot_name)
                    .replace("{Hand}", hand)
                    .replace("{OtherSlotNum}", other);
            }
            Value::Object(o) => o.values_mut().for_each(|x| fill(x, slot_name, hand, other)),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(tag).expect("tags serialize");
    // Only the tag's own string fields are filled in (not nested tables).
    if let Value::Object(o) = &mut v {
        for x in o.values_mut() {
            if x.is_string() {
                fill(x, slot_name, hand, other);
            }
        }
    }
    serde_json::from_value(v).unwrap_or_else(|_| tag.clone())
}

impl ParsedItem {
    /// The slot the item goes in first (PoB's `GetPrimarySlot`), e.g. "Weapon 1" or "Ring 1".
    pub fn primary_slot(&self, data: &ItemData) -> String {
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        let ty = self.item_type.as_deref().unwrap_or_default();
        if base.is_some_and(|b| b.weapon.is_some()) {
            return "Weapon 1".into();
        }
        match ty {
            "Quiver" | "Shield" => "Weapon 2".into(),
            "Ring" => "Ring 1".into(),
            "Flask" | "Tincture" => "Flask 1".into(),
            "Graft" => "Graft 1".into(),
            "Viscera" => {
                let tag = base.and_then(|b| {
                    b.tags
                        .iter()
                        .filter(|(_, on)| **on)
                        .map(|(t, _)| t)
                        .find(|t| t.starts_with("viscera_"))
                });
                match tag {
                    Some(t) => {
                        let rest = &t["viscera_".len()..];
                        let mut c = rest.chars();
                        c.next()
                            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                            .unwrap_or_default()
                    }
                    None => String::new(),
                }
            }
            other => other.to_string(),
        }
    }

    /// The source string of this item's mods (`Item:<id>:<name>`; PoB uses id -1 for items not
    /// in a build, which have no `id`).
    pub fn mod_source(&self) -> String {
        let id = self.id.map_or_else(|| "-1".to_string(), |id| id.to_string());
        format!("Item:{id}:{}", self.name)
    }

    /// The line's mods at its roll, if it has a roll range (PoB's `getRangedModList`). An empty
    /// list when the roll is zero; `None` when the ranged line has text left over.
    fn ranged_mods(&self, ml: &ModLine, data: &ItemData) -> Option<Vec<Mod>> {
        let range = ml.range.as_ref()?;
        if !lfind(&ml.line, "%((%-?%d+%.?%d*)%-(%-?%d+%.?%d*)%)", false) {
            return None;
        }
        let line = apply_range(
            &ml.line.replace('\n', " "),
            &range.to_range(),
            ml.value_scalar,
            ml.corrupted_range,
            &data.scalability,
        )
        .ok()?;
        let mut stats = pob_modparser::ParseStats::default();
        let parsed = pob_modparser::parse_line(&line, &mut stats).ok();
        if is_zero_value_line(&line) {
            return Some(Vec::new());
        }
        match parsed {
            Some(pob_modparser::Parsed { mods, extra: None }) => mods,
            _ => None,
        }
    }

    /// Builds the item's mod lists and item data, like PoB's `BuildModList` (see the module
    /// docs). Also updates the item where PoB does: sockets, quality, class restriction, the
    /// radius of "Variable" jewels, cluster jewel fields, and each line's mods.
    pub fn build_mod_list(&mut self, data: &ItemData) {
        let Some(base) = self.base_name.as_deref().and_then(|b| data.bases.get(b)) else {
            return;
        };
        // The quality a "+#% to Quality" mod gave when the lists were last built, so that adding or
        // removing such a mod changes the quality by the difference.
        let crafted_quality = self.mods.as_ref().and_then(|m| m.crafted_quality);
        let mut out = ItemMods { crafted_quality, ..ItemMods::default() };
        if base.armour.is_some() && base.weapon.is_none() && self.armour_data.is_none() {
            self.armour_data = Some(BTreeMap::new());
        }
        let source = self.mod_source();
        let source_parsed = ModSource::parse(&source);
        // Flask and tincture buffs.
        for i in 0..self.buff_mod_lines.len() {
            let ml = &self.buff_mod_lines[i];
            if ml.extra.is_none() && self.check_line(ml) {
                for m in &ml.mods {
                    let mut m = m.clone();
                    m.source = source_parsed.clone();
                    out.buff_mods.push(m);
                }
            }
        }
        let mut base_list: Vec<Mod> = Vec::new();
        let lists = ["enchant", "scourge", "class", "implicit", "explicit", "crucible"];
        for list in lists {
            let n = self.lines_of(list).len();
            for i in 0..n {
                let ml = self.lines_of(list)[i].clone();
                if ml.has("disabled") {
                    continue;
                }
                let count = self.line_variant_count(&ml);
                if count == 0 {
                    continue;
                }
                if lfind(&ml.line, "Requires Class", false) {
                    let line = gsub_str(&ml.line, "{variant:([%d,]+)}", "", None);
                    self.class_restriction = lmatch1(&line, "Requires Class (.+)");
                }
                let ranged = if ml.extra.is_none() { self.ranged_mods(&ml, data) } else { None };
                let mut mods = ml.mods.clone();
                if let Some(r) = ranged {
                    out.range_lines.push(crate::edit::RangeLine { list, index: i, slider: true });
                    mods = r;
                } else if ml.mod_id.is_some() && ml.new_mod_id.is_some() {
                    out.range_lines.push(crate::edit::RangeLine { list, index: i, slider: false });
                }
                if ml.extra.is_none() {
                    // `modLib.setSource` changes the line's own mods too.
                    for m in &mut mods {
                        m.set_source(source_parsed.clone());
                        for _ in 0..count {
                            base_list.push(m.clone());
                        }
                    }
                    if !ml.mod_tags.is_empty() {
                        out.has_mod_tags = true;
                    }
                }
                self.lines_of_mut(list)[i].mods = mods;
            }
        }
        const NO_ES: &[&str] = &[
            "Tabula Rasa, Simple Robe",
            "Skin of the Loyal, Simple Robe",
            "Skin of the Lords, Simple Robe",
            "The Apostate, Cabalist Regalia",
        ];
        if NO_ES.contains(&self.name.as_str()) {
            // PoB's hack: no energy shield and no intelligence requirement.
            let value: KeyedData =
                serde_json::from_value(serde_json::json!({ "key": "EnergyShield", "value": 0 }))
                    .expect("keyed data");
            base_list.push(Mod::new(
                "ArmourData",
                ModType::List,
                ModValue::List(Box::new(ListValue::Data(value))),
            ));
            self.requirements.int = 0.0;
        }
        if calc_local_flag(&mut base_list, "NoAttributeRequirements") {
            (out.str_mod, out.dex_mod, out.int_mod) = (0.0, 0.0, 0.0);
        } else {
            let base_inc = ModFlags::empty();
            let mut req = |attr: f64, name: &str| {
                let b = calc_local(&mut base_list, name, ModType::Base, base_inc);
                let inc = calc_local(&mut base_list, name, ModType::Inc, base_inc);
                ((attr + b) * (1.0 + inc / 100.0)).floor()
            };
            out.str_mod = req(self.requirements.str, "StrRequirement");
            out.dex_mod = req(self.requirements.dex, "DexRequirement");
            out.int_mod = req(self.requirements.int, "IntRequirement");
        }
        for v in list_values(&base_list, "ExtraSkill") {
            if let ListValue::Skill(s) = v {
                out.granted_skills.push(GrantedSkill {
                    skill_id: s.skill_id,
                    level: s.level,
                    no_supports: s.no_supports,
                    source: source.clone(),
                    triggered: s.triggered,
                    trigger_chance: s.trigger_chance,
                    item_requirement: s.item_requirement,
                });
            }
        }
        let none = ModFlags::empty();
        // PoB has no upper bound here; a cap keeps absurd input ("+1000000000 Sockets") from
        // allocating without limit. Real items have at most 6 sockets plus a few abyssal ones.
        let socket_count =
            calc_local(&mut base_list, "SocketCount", ModType::Base, none).min(MAX_SOCKETS);
        let abyssal =
            calc_local(&mut base_list, "AbyssalSocketCount", ModType::Base, none).min(MAX_SOCKETS);
        self.abyssal_socket_count = abyssal as u32;
        let limit = f64::from(base.socket_limit.unwrap_or(0));
        out.selectable_socket_count = limit.max(self.sockets.len() as f64) - abyssal;
        if calc_local_flag(&mut base_list, "NoSockets") {
            self.sockets.clear();
            out.selectable_socket_count = 0.0;
            self.abyssal_socket_count = 0;
        } else if socket_count > 0.0 {
            // Exactly the stated number of sockets.
            out.selectable_socket_count = socket_count;
            let wanted = socket_count as usize;
            let color = self.default_socket_color.clone().unwrap_or_default();
            let mut group = 0;
            self.sockets.truncate(wanted);
            for i in 0..wanted {
                match self.sockets.get(i) {
                    Some(s) => group = s.group,
                    None => self.sockets.push(Socket { color: color.clone(), group }),
                }
            }
        } else if abyssal > 0.0 {
            // The right number of abyssal sockets, after the normal ones that fit.
            let mut sockets = Vec::new();
            let mut group = 0;
            for s in &self.sockets {
                if s.color != "A" {
                    if sockets.len() as f64 >= out.selectable_socket_count {
                        break;
                    }
                    sockets.push(s.clone());
                    group = s.group;
                }
            }
            for _ in 0..abyssal as usize {
                group += 1;
                sockets.push(Socket { color: "A".into(), group });
            }
            self.sockets = sockets;
        }
        out.sockets_always_match = calc_local_flag(&mut base_list, "SocketAlwaysMatches");
        out.socketed_jewel_effect_modifier =
            1.0 + calc_local(&mut base_list, "SocketedJewelEffect", ModType::Inc, none) / 100.0;

        let ty = self.item_type.clone().unwrap_or_default();
        if base.weapon.is_some() || ty == "Ring" {
            out.per_slot = true;
            let slots: &[u32] = if ty == "Ring" { &[1, 2, 3] } else { &[1, 2] };
            for &slot in slots {
                let list = self.slot_mod_list(&mut base_list, Some(slot), data, &mut out);
                out.slot_mods.push(list);
            }
        } else {
            let list = self.slot_mod_list(&mut base_list, None, data, &mut out);
            out.slot_mods.push(list);
        }
        out.base_mods = base_list;
        if self.defer_radius {
            self.jewel_radius_index = out
                .jewel_data
                .as_ref()
                .and_then(|j| j.values.get("radiusIndex"))
                .and_then(Value::as_f64)
                .map(|r| r as usize);
        }
        if let Some(map) = out.armour_data.as_ref() {
            // PoB fills the item's own `armourData` table, so keep the item's copy in step.
            self.armour_data =
                Some(map.iter().filter_map(|(k, v)| v.as_f64().map(|n| (k.clone(), n))).collect());
        }
        self.mods = Some(out);
    }

    pub(crate) fn lines_of(&self, list: &str) -> &Vec<ModLine> {
        match list {
            "enchant" => &self.enchant_mod_lines,
            "scourge" => &self.scourge_mod_lines,
            "class" => &self.class_requirement_mod_lines,
            "implicit" => &self.implicit_mod_lines,
            "explicit" => &self.explicit_mod_lines,
            _ => &self.crucible_mod_lines,
        }
    }

    pub(crate) fn lines_of_mut(&mut self, list: &str) -> &mut Vec<ModLine> {
        match list {
            "enchant" => &mut self.enchant_mod_lines,
            "scourge" => &mut self.scourge_mod_lines,
            "class" => &mut self.class_requirement_mod_lines,
            "implicit" => &mut self.implicit_mod_lines,
            "explicit" => &mut self.explicit_mod_lines,
            _ => &mut self.crucible_mod_lines,
        }
    }

    /// PoB's `BuildModListForSlotNum`: the mod list for one slot (`None` for items with only
    /// one slot), applying local mods to the item's data.
    fn slot_mod_list(
        &mut self,
        base_list: &mut Vec<Mod>,
        slot_num: Option<u32>,
        data: &ItemData,
        out: &mut ItemMods,
    ) -> Vec<Mod> {
        let base = &data.bases[self.base_name.as_deref().unwrap_or_default()];
        let mut slot_name = self.primary_slot(data);
        if slot_num != Some(1) {
            // PoB writes `tostring(slotNum)`, which is "nil" for single-slot items.
            let n = slot_num.map_or_else(|| "nil".to_string(), |n| n.to_string());
            slot_name = slot_name.replace('1', &n);
        }
        let hand = if slot_num == Some(1) { "MainHand" } else { "OffHand" };
        let other = if slot_num == Some(1) { "2" } else { "1" };
        let mut list: Vec<Mod> = Vec::new();
        for base_mod in base_list.iter() {
            let mut m = base_mod.clone();
            let mut add = true;
            let mut tags = Vec::with_capacity(m.tags.len());
            for tag in &m.tags {
                if let Tag::SlotNumber { num } | Tag::InSlot { num } = tag
                    && slot_num.map(f64::from) != Some(*num)
                {
                    add = false;
                    break;
                }
                tags.push(fill_tag(tag, &slot_name, hand, other));
            }
            if add {
                m.tags = tags;
                m.source_slot = Some(slot_name.clone());
                list.push(m);
            }
        }
        if !self.sockets.is_empty() {
            let mut group_counts: BTreeMap<u32, u32> = BTreeMap::new();
            for s in &self.sockets {
                *group_counts.entry(s.group).or_default() += 1;
                let name = match s.color.as_str() {
                    "R" => Some("Red"),
                    "G" => Some("Green"),
                    "B" => Some("Blue"),
                    "W" => Some("White"),
                    _ => None,
                };
                if let Some(c) = name {
                    list.push(
                        Mod::new(
                            format!("Multiplier:{c}SocketIn{slot_name}").as_str(),
                            ModType::Base,
                            ModValue::Number(1.0),
                        )
                        .with_source("Item Sockets"),
                    );
                }
            }
            let unlinked = group_counts.values().filter(|c| **c == 1).count() as f64;
            list.push(
                Mod::new(
                    format!("Multiplier:UnlinkedSocketIn{slot_name}").as_str(),
                    ModType::Base,
                    ModValue::Number(unlinked),
                )
                .with_source("Unlinked Item Sockets"),
            );
        }
        let none = ModFlags::empty();
        let crafted_quality = calc_local(&mut list, "Quality", ModType::Base, none);
        if Some(crafted_quality) != out.crafted_quality {
            if let Some(old) = out.crafted_quality {
                self.quality = Some(self.quality.unwrap_or(0.0) - old + crafted_quality);
            }
            out.crafted_quality = Some(crafted_quality);
        }
        let corrupt = calc_local(&mut list, "CorruptImplicitCount", ModType::Base, none);
        out.corrupt_implicit_count = (corrupt != 0.0).then_some(corrupt);
        if let Some(q) = self.quality {
            list.push(
                Mod::new(
                    format!("Multiplier:QualityOn{slot_name}").as_str(),
                    ModType::Base,
                    ModValue::Number(q),
                )
                .with_source("Quality"),
            );
        }
        let quality = self.quality.unwrap_or(0.0);
        if let Some(w) = &base.weapon {
            out.weapon_data.push(self.weapon_data(&mut list, w, base, quality, slot_num));
        } else if let Some(a) = &base.armour {
            let ad = self.armour_stats(&mut list, a, quality);
            out.armour_data = Some(ad);
        } else if let Some(f) = &base.flask {
            out.flask_data = Some(self.flask_stats(&mut list, base_list, f, quality));
        } else if let Some(t) = &base.tincture {
            let mut td = DataMap::new();
            let burn_inc = calc_local(&mut list, "TinctureManaBurnRate", ModType::Inc, none);
            let burn_more = calc_local(&mut list, "TinctureManaBurnRate", ModType::More, none);
            let mana_burn = (t.mana_burn.unwrap_or(0.0) + 0.01)
                / (1.0 + burn_inc / 100.0)
                / (1.0 + burn_more / 100.0);
            td.insert("manaBurn".into(), num(mana_burn));
            let cd_inc = calc_local(&mut list, "TinctureCooldownRecovery", ModType::Inc, none)
                + calc_local(&mut list, "CooldownRecovery", ModType::Inc, none);
            td.insert("cooldownInc".into(), num(cd_inc));
            td.insert("cooldown".into(), num(t.cooldown.unwrap_or(0.0) / (1.0 + cd_inc / 100.0)));
            let effect = calc_local(&mut list, "TinctureEffect", ModType::Inc, none)
                + calc_local(&mut list, "LocalEffect", ModType::Inc, none);
            td.insert("effectInc".into(), num(effect));
            for (k, v) in keyed_values(&list, "TinctureData") {
                set_key(&mut td, k, v);
            }
            out.tincture_data = Some(td);
        } else if self.item_type.as_deref() == Some("Jewel") {
            out.jewel_data = Some(self.jewel_data(&mut list, data));
        }
        list
    }

    fn weapon_data(
        &self,
        list: &mut Vec<Mod>,
        w: &pob_data::raw::RawWeaponProps,
        base: &pob_data::raw::RawItemBase,
        quality: f64,
        slot_num: Option<u32>,
    ) -> DataMap {
        let none = ModFlags::empty();
        let mut wd = DataMap::new();
        wd.insert("type".into(), Value::String(base.item_type.clone()));
        if let Some(st) = &base.sub_type {
            wd.insert("subType".into(), Value::String(st.clone()));
        }
        wd.insert("name".into(), Value::String(self.name.clone()));
        let speed_inc = calc_local(list, "Speed", ModType::Inc, ModFlags::Attack)
            + (quality / 8.0
                * calc_local(
                    list,
                    "AlternateQualityLocalAttackSpeedPer8Quality",
                    ModType::Inc,
                    none,
                ))
            .floor();
        wd.insert("AttackSpeedInc".into(), num(speed_inc));
        let rate = round(w.attack_rate_base.unwrap_or(0.0) * (1.0 + speed_inc / 100.0), 2);
        wd.insert("AttackRate".into(), num(rate));
        let range_bonus = calc_local(list, "WeaponRange", ModType::Base, none)
            + 10.0 * calc_local(list, "WeaponRangeMetre", ModType::Base, none)
            + (quality / 10.0
                * calc_local(
                    list,
                    "AlternateQualityLocalWeaponRangePer10Quality",
                    ModType::Base,
                    none,
                ))
            .floor();
        wd.insert("rangeBonus".into(), num(range_bonus));
        wd.insert("range".into(), num(w.range.unwrap_or(0.0) + range_bonus));
        let local_inc_ele = calc_local(list, "LocalElementalDamage", ModType::Inc, none);
        let mut ele_dps: Option<f64> = None;
        for dmg in ["Physical", "Lightning", "Cold", "Fire", "Chaos"] {
            let (base_min, base_max) = if dmg == "Physical" {
                (w.physical_min.unwrap_or(0.0), w.physical_max.unwrap_or(0.0))
            } else {
                (0.0, 0.0)
            };
            let mut min = base_min + calc_local(list, &format!("{dmg}Min"), ModType::Base, none);
            let mut max = base_max + calc_local(list, &format!("{dmg}Max"), ModType::Base, none);
            if dmg == "Physical" {
                let phys_inc = calc_local(list, "PhysicalDamage", ModType::Inc, none);
                let mut q = quality;
                if calc_local(list, "AlternateQualityWeapon", ModType::Base, none) > 0.0 {
                    q = 0.0;
                }
                min = round(min * (1.0 + phys_inc / 100.0) * (1.0 + q / 100.0), 0);
                max = round(max * (1.0 + phys_inc / 100.0) * (1.0 + q / 100.0), 0);
            } else if dmg != "Chaos" {
                let inc = calc_local(list, &format!("Local{dmg}Damage"), ModType::Inc, none)
                    + local_inc_ele;
                min = round(min * (1.0 + inc / 100.0), 0);
                max = round(max * (1.0 + inc / 100.0), 0);
            }
            if min > 0.0 && max > 0.0 {
                wd.insert(format!("{dmg}Min"), num(min));
                wd.insert(format!("{dmg}Max"), num(max));
                let dps = (min + max) / 2.0 * rate;
                wd.insert(format!("{dmg}DPS"), num(dps));
                if dmg != "Physical" && dmg != "Chaos" {
                    ele_dps = Some(ele_dps.unwrap_or(0.0) + dps);
                }
            }
        }
        if let Some(e) = ele_dps {
            wd.insert("ElementalDPS".into(), num(e));
        }
        let crit_base = calc_local(list, "CritChance", ModType::Base, none);
        let crit_inc = calc_local(list, "CritChance", ModType::Inc, none)
            + (quality / 4.0
                * calc_local(
                    list,
                    "AlternateQualityLocalCritChancePer4Quality",
                    ModType::Inc,
                    none,
                ))
            .floor();
        let crit =
            round((w.crit_chance_base.unwrap_or(0.0) + crit_base) * (1.0 + crit_inc / 100.0), 2);
        wd.insert("CritChance".into(), num(crit));
        for (k, v) in keyed_values(list, "WeaponData") {
            set_key(&mut wd, k, v);
        }
        // Accuracy, life/mana on hit, physical leech and impale on the weapon apply only to
        // attacks with this hand.
        let hand_cond = || Tag::Condition {
            actor: None,
            var: Some(pob_types::Var::new(if slot_num == Some(1) {
                "MainHandAttack"
            } else {
                "OffHandAttack"
            })),
            var_list: None,
            neg: false,
        };
        for m in list.iter_mut() {
            let n = m.name.as_str();
            let kw_ok = m.keyword_flags.is_empty() || m.keyword_flags == KeywordFlags::Attack;
            let localised = (n == "Accuracy" && m.flags.is_empty())
                || (n == "ImpaleChance" && m.flags != ModFlags::Spell)
                || ((n == "LifeOnHit" || n == "ManaOnHit") && m.flags == ModFlags::Attack)
                || ((n == "PhysicalDamageLifeLeech" || n == "PhysicalDamageManaLeech")
                    && m.flags == ModFlags::Attack);
            // Poison and bleed chance also become per hand, with or without a crit condition.
            // (PoB writes the first group's tag into slot 1 of an untagged mod and appends the
            // second's; both amount to adding the tag.)
            let ailment = (n == "PoisonChance" || n == "BleedChance")
                && m.flags != ModFlags::Spell
                && (m.tags.is_empty()
                    || (m.tags.len() == 1
                        && matches!(&m.tags[0], Tag::Condition { var: Some(v), .. } if v.as_str() == "CriticalStrike")));
            if (localised && kw_ok && m.tags.is_empty()) || ailment {
                m.tags.push(hand_cond());
            }
        }
        // A fold from 0.0: Rust's `sum` of no floats is -0.0.
        let total: f64 = ["Physical", "Lightning", "Cold", "Fire", "Chaos"]
            .iter()
            .filter_map(|d| wd.get(&format!("{d}DPS")).and_then(Value::as_f64))
            .fold(0.0, |a, b| a + b);
        wd.insert("TotalDPS".into(), num(total));
        wd
    }

    fn armour_stats(
        &mut self,
        list: &mut Vec<Mod>,
        a: &pob_data::raw::RawArmourProps,
        quality: f64,
    ) -> DataMap {
        let none = ModFlags::empty();
        let mut c = |name: &str, ty: ModType| calc_local(list, name, ty, none);
        let armour_base = c("Armour", ModType::Base) + a.armour_base_min.unwrap_or(0.0);
        let armour_var = a.armour_base_max.unwrap_or(0.0) - a.armour_base_min.unwrap_or(0.0);
        let ae_base = c("ArmourAndEvasion", ModType::Base);
        let evasion_base = c("Evasion", ModType::Base) + a.evasion_base_min.unwrap_or(0.0);
        let evasion_var = a.evasion_base_max.unwrap_or(0.0) - a.evasion_base_min.unwrap_or(0.0);
        let ees_base = c("EvasionAndEnergyShield", ModType::Base);
        let es_base = c("EnergyShield", ModType::Base) + a.energy_shield_base_min.unwrap_or(0.0);
        let es_var =
            a.energy_shield_base_max.unwrap_or(0.0) - a.energy_shield_base_min.unwrap_or(0.0);
        let aes_base = c("ArmourAndEnergyShield", ModType::Base);
        let ward_base = c("Ward", ModType::Base) + a.ward_base_min.unwrap_or(0.0);
        let ward_var = a.ward_base_max.unwrap_or(0.0) - a.ward_base_min.unwrap_or(0.0);
        let armour_inc = c("Armour", ModType::Inc);
        let ae_inc = c("ArmourAndEvasion", ModType::Inc);
        let evasion_inc = c("Evasion", ModType::Inc);
        let ees_inc = c("EvasionAndEnergyShield", ModType::Inc);
        let es_inc = c("EnergyShield", ModType::Inc);
        let ward_inc = c("Ward", ModType::Inc);
        let aes_inc = c("ArmourAndEnergyShield", ModType::Inc);
        let def_inc = c("Defences", ModType::Inc);
        let mut q = quality;
        if c("AlternateQualityArmour", ModType::Base) > 0.0 {
            q = 0.0;
        }
        let mut ad: BTreeMap<String, f64> = self.armour_data.clone().unwrap_or_default();
        let qf = 1.0 + q / 100.0;
        // Where the values came from a game copy, work out where each roll sits.
        let percentile =
            |ad: &mut BTreeMap<String, f64>, key: &str, inc: f64, base: f64, var: f64| {
                let pkey = format!("{key}BasePercentile");
                if let Some(v) = ad.get(key).copied().filter(|v| *v > 0.0)
                    && !ad.contains_key(&pkey)
                {
                    let p = (v / ((1.0 + inc / 100.0) * qf) - base) / var;
                    // `clamp` keeps NaN as NaN, like LuaJIT's math.min/max.
                    ad.insert(pkey, round(p.clamp(0.0, 1.0), 4));
                }
            };
        percentile(
            &mut ad,
            "Armour",
            armour_inc + ae_inc + aes_inc + def_inc,
            armour_base,
            armour_var,
        );
        percentile(
            &mut ad,
            "Evasion",
            evasion_inc + ae_inc + ees_inc + def_inc,
            evasion_base,
            evasion_var,
        );
        percentile(&mut ad, "EnergyShield", es_inc + aes_inc + ees_inc + def_inc, es_base, es_var);
        percentile(&mut ad, "Ward", ward_inc + def_inc, ward_base, ward_var);
        let p = |ad: &BTreeMap<String, f64>, key: &str| {
            ad.get(&format!("{key}BasePercentile")).copied().unwrap_or(1.0)
        };
        let armour_p = p(&ad, "Armour");
        ad.insert(
            "ArmourBase".into(),
            round(a.armour_base_min.unwrap_or(0.0) + armour_var * armour_p, 0),
        );
        ad.insert(
            "Armour".into(),
            round(
                (armour_base + ae_base + aes_base + armour_var * armour_p)
                    * (1.0 + (armour_inc + ae_inc + aes_inc + def_inc) / 100.0)
                    * qf,
                0,
            ),
        );
        let evasion_p = p(&ad, "Evasion");
        ad.insert(
            "EvasionBase".into(),
            round(a.evasion_base_min.unwrap_or(0.0) + evasion_var * evasion_p, 0),
        );
        ad.insert(
            "Evasion".into(),
            round(
                (evasion_base + ae_base + ees_base + evasion_var * evasion_p)
                    * (1.0 + (evasion_inc + ae_inc + ees_inc + def_inc) / 100.0)
                    * qf,
                0,
            ),
        );
        let es_p = p(&ad, "EnergyShield");
        ad.insert(
            "EnergyShieldBase".into(),
            round(a.energy_shield_base_min.unwrap_or(0.0) + es_var * es_p, 0),
        );
        ad.insert(
            "EnergyShield".into(),
            round(
                (es_base + ees_base + aes_base + es_var * es_p)
                    * (1.0 + (es_inc + aes_inc + ees_inc + def_inc) / 100.0)
                    * qf,
                0,
            ),
        );
        let ward_p = p(&ad, "Ward");
        ad.insert("WardBase".into(), round(a.ward_base_min.unwrap_or(0.0) + ward_var * ward_p, 0));
        ad.insert(
            "Ward".into(),
            round((ward_base + ward_var * ward_p) * (1.0 + (ward_inc + def_inc) / 100.0) * qf, 0),
        );
        for key in ["Armour", "Evasion", "EnergyShield", "Ward"] {
            let pkey = format!("{key}BasePercentile");
            if !ad.contains_key(&pkey) && ad.get(key).is_some_and(|v| *v > 0.0) {
                ad.insert(pkey, 1.0);
            }
        }
        let mut map: DataMap = ad.iter().map(|(k, v)| (k.clone(), num(*v))).collect();
        if let Some(block) = a.block_chance {
            let b = calc_local(list, "BlockChance", ModType::Base, none);
            let inc = calc_local(list, "BlockChance", ModType::Inc, none);
            map.insert("BlockChance".into(), num(((block + b) * (1.0 + inc / 100.0)).floor()));
        }
        if let Some(pen) = a.movement_penalty {
            list.push(
                Mod::new("MovementSpeed", ModType::Inc, ModValue::Number(-pen))
                    .with_source(&self.mod_source())
                    .with_tag(Tag::Condition {
                        actor: None,
                        var: Some(pob_types::Var::new("IgnoreMovementPenalties")),
                        var_list: None,
                        neg: true,
                    }),
            );
        }
        for (k, v) in keyed_values(list, "ArmourData") {
            set_key(&mut map, k, v);
        }
        map
    }

    fn flask_stats(
        &self,
        list: &mut Vec<Mod>,
        base_list: &mut Vec<Mod>,
        f: &pob_data::raw::RawFlaskProps,
        quality: f64,
    ) -> DataMap {
        let none = ModFlags::empty();
        let mut fd = DataMap::new();
        let dur_inc = calc_local(list, "Duration", ModType::Inc, none);
        let dur_more = calc_local(list, "Duration", ModType::More, none);
        let duration = f.duration.unwrap_or(0.0);
        if f.life.is_some() || f.mana.is_some() {
            let instant = calc_local(list, "FlaskInstantRecovery", ModType::Base, none);
            fd.insert("instantPerc".into(), num(instant));
            let low_life = calc_local(list, "FlaskLowLifeInstantRecovery", ModType::Base, none);
            fd.insert("instantLowLifePerc".into(), num(low_life));
            let recovery = 1.0 + calc_local(list, "FlaskRecovery", ModType::Inc, none) / 100.0;
            let rate = 1.0 + calc_local(list, "FlaskRecoveryRate", ModType::Inc, none) / 100.0;
            fd.insert(
                "duration".into(),
                num(round(duration * (1.0 + dur_inc / 100.0) / rate * dur_more, 1)),
            );
            if let Some(life) = f.life {
                let lb = life * (1.0 + quality / 100.0) * recovery;
                fd.insert("lifeBase".into(), num(lb));
                fd.insert("lifeInstant".into(), num(lb * instant / 100.0));
                fd.insert("lifeGradual".into(), num(lb * (1.0 - instant / 100.0)));
                fd.insert(
                    "lifeTotal".into(),
                    num(lb * instant / 100.0 + lb * (1.0 - instant / 100.0)),
                );
                let add = calc_local(list, "FlaskAdditionalLifeRecovery", ModType::Base, none);
                fd.insert("lifeAdditional".into(), num(add));
                // PoB reads (and removes) this one from the base list.
                let kept = calc_local_flag(base_list, "LifeFlaskEffectNotRemoved");
                fd.insert("lifeEffectNotRemoved".into(), Value::Bool(kept));
            }
            if let Some(mana) = f.mana {
                let mb = mana * (1.0 + quality / 100.0) * recovery;
                fd.insert("manaBase".into(), num(mb));
                fd.insert("manaInstant".into(), num(mb * instant / 100.0));
                fd.insert("manaGradual".into(), num(mb * (1.0 - instant / 100.0)));
                fd.insert(
                    "manaTotal".into(),
                    num(mb * instant / 100.0 + mb * (1.0 - instant / 100.0)),
                );
                let kept = calc_local_flag(base_list, "ManaFlaskEffectNotRemoved");
                fd.insert("manaEffectNotRemoved".into(), Value::Bool(kept));
            }
        } else {
            fd.insert(
                "duration".into(),
                num(round(
                    duration * (1.0 + dur_inc / 100.0) * (1.0 + quality / 100.0) * dur_more,
                    1,
                )),
            );
        }
        let charges = calc_local(list, "FlaskCharges", ModType::Base, none);
        fd.insert("chargesMax".into(), num(f.charges_max.unwrap_or(0.0) + charges));
        let used_inc = calc_local(list, "FlaskChargesUsed", ModType::Inc, none);
        fd.insert(
            "chargesUsed".into(),
            num((f.charges_used.unwrap_or(0.0) * (1.0 + used_inc / 100.0)).floor()),
        );
        let gain = calc_local(list, "FlaskChargeRecovery", ModType::Inc, none);
        fd.insert("gainMod".into(), num(1.0 + gain / 100.0));
        let effect = calc_local(list, "FlaskEffect", ModType::Inc, none)
            + calc_local(list, "LocalEffect", ModType::Inc, none);
        fd.insert("effectInc".into(), num(effect));
        for (k, v) in keyed_values(list, "FlaskData") {
            set_key(&mut fd, k, v);
        }
        fd
    }

    fn jewel_data(&mut self, list: &mut Vec<Mod>, data: &ItemData) -> JewelData {
        if lfind(&self.name, "Grand Spectrum", true) {
            let spectrum =
                Mod::new("Multiplier:GrandSpectrum", ModType::Base, ModValue::Number(1.0))
                    .with_source(&self.name);
            list.push(spectrum.clone());
            list.push(
                Mod::new(
                    "MinionModifier",
                    ModType::List,
                    ModValue::List(Box::new(ListValue::Mod(ModPayload {
                        inner: Box::new(spectrum),
                        only_allies: false,
                        from_allies: false,
                        minion_type: None,
                    }))),
                )
                .with_source(&self.name),
            );
        }
        let mut jd = JewelData { funcs: list_values(list, "JewelFunc"), ..JewelData::default() };
        for (k, v) in keyed_values(list, "JewelData") {
            set_key(&mut jd.values, k, v);
        }
        let base = self.base_name.as_deref().and_then(|b| data.bases.get(b));
        if base.and_then(|b| b.sub_type.as_deref()) == Some("Blightcore") {
            jd.blightcore_notables = Some(list_values(list, "BlightcoreNotable"));
        }
        for (k, v) in keyed_values(list, "ImpossibleEscapeKeystones") {
            set_key(&mut jd.impossible_escape_keystones, k, v);
        }
        let cluster = self.base_name.as_deref().and_then(|b| data.cluster_jewels.get(b));
        if let Some(cj) = cluster {
            let strings = |name: &str| -> Vec<String> {
                list_values(list, name)
                    .into_iter()
                    .filter_map(|v| match v {
                        ListValue::Str(s) => Some(s),
                        _ => None,
                    })
                    .collect()
            };
            jd.cluster_jewel_notables = Some(strings("ClusterJewelNotable"));
            jd.cluster_jewel_added_mods = Some(strings("AddToClusterJewelNode"));
            // Small and medium curse clusters parse to the same skill; fix it by size.
            let size = self.cluster_size(data);
            let skill =
                jd.values.get("clusterJewelSkill").and_then(Value::as_str).map(String::from);
            if size.as_deref() == Some("Small")
                && skill.as_deref() == Some("affliction_curse_effect")
            {
                jd.values
                    .insert("clusterJewelSkill".into(), "affliction_curse_effect_small".into());
            } else if size.as_deref() == Some("Medium")
                && skill.as_deref() == Some("affliction_curse_effect_small")
            {
                jd.values.insert("clusterJewelSkill".into(), "affliction_curse_effect".into());
            }
            if let Some(count) = jd.values.get("clusterJewelNodeCount").and_then(Value::as_f64) {
                jd.values.insert(
                    "clusterJewelNodeCount".into(),
                    num(count.max(cj.min_nodes).min(cj.max_nodes)),
                );
            }
            let skill =
                jd.values.get("clusterJewelSkill").and_then(Value::as_str).map(String::from);
            if skill.as_ref().is_some_and(|s| !cj.skills.contains_key(s)) {
                jd.values.remove("clusterJewelSkill");
            }
            if self.cluster_jewel_skill.is_none() {
                self.cluster_jewel_skill =
                    jd.values.get("clusterJewelSkill").and_then(Value::as_str).map(String::from);
            }
            if self.cluster_jewel_node_count.is_none() {
                self.cluster_jewel_node_count =
                    jd.values.get("clusterJewelNodeCount").and_then(Value::as_f64);
            }
            // PoB's `a or ((b or c) and d) or (e and f)`: Lua's `and`/`or` return one of their
            // operands, so the result is a value (often the node count), not just true/false.
            let get = |k: &str| jd.values.get(k).cloned().unwrap_or(Value::Null);
            let truthy = |v: &Value| !v.is_null() && v != &Value::Bool(false);
            let or = |a: Value, b: Value| if truthy(&a) { a } else { b };
            let and = |a: Value, b: Value| if truthy(&a) { b } else { a };
            let valid = or(
                or(
                    get("clusterJewelKeystone"),
                    and(
                        or(get("clusterJewelSkill"), get("clusterJewelSmallsAreNothingness")),
                        get("clusterJewelNodeCount"),
                    ),
                ),
                and(get("clusterJewelSocketCountOverride"), get("clusterJewelNothingnessCount")),
            );
            if !valid.is_null() {
                jd.values.insert("clusterJewelValid".into(), valid);
            }
        }
        jd
    }

    fn cluster_size(&self, data: &ItemData) -> Option<String> {
        let _ = data;
        let name = self.base_name.as_deref()?;
        ["Small", "Medium", "Large"].iter().find(|s| name.starts_with(*s)).map(|s| s.to_string())
    }
}
