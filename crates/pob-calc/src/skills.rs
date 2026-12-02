//! Skills from socket groups: a port of the skill part of PoB's `calcs.initEnv`
//! (`CalcSetup.lua`, from "Determine main skill group" to "Build skill modifier lists").
//!
//! PoB goes over the socket groups of the active skill set twice:
//! 1. Supports: each group in use collects the supports that can apply to its skills. A support
//!    gem in the group counts, and so do supports from the item the group is in ("Socketed gems
//!    are supported by ...", `ExtraSupport`). Of two copies of a support, the higher level (then
//!    quality) wins, and a "plus" version replaces the plain one (`addBestSupport`).
//! 2. Active skills: each active skill gem in a group in use becomes an active skill with the
//!    group's supports (`calcs.createActiveSkill`).
//!
//! On the way, item mods change the gems: `GemProperty` raises their level or quality (e.g.
//! "+1 to Level of Socketed Gems"), a gem in a socket of its own colour gets bonus quality on
//! items whose sockets give it, `SocketProperty` mods go to the player for each socketed gem and
//! `GroupProperty` mods for each group. Gems also add their attribute requirements.
//!
//! The main skill is the main group's chosen active skill; without one, the player uses
//! Default Attack. Every active skill then gets its mod list
//! (`calcs.buildActiveSkillModList`).
//!
//! Not ported yet, marked with a TODO where it belongs: skills granted by items and passives
//! (PoB adds socket groups for them), explosions, cross-linked supports (`LinkedSupport`),
//! imbued supports, and Energy Blade.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::{Build, Gem, Group, LoadContext};
use pob_data::raw::{RawGem, RawModOrGroup, RawSkill};
use pob_mods::{GemInfo, ListValue, Mod, ModCfg, ModDb, ModQuery, ModStorage, ModValue};
use pob_types::ModType;

use crate::active_skill::{ActiveSkill, SkillActor, SkillEffect, create_active_skill_for};
use crate::items::{ItemSetup, Requirement};
use crate::tools::names;

/// What the socket groups add to a calculation.
#[derive(Debug, Default)]
pub struct SkillSetup<'a> {
    /// Every active skill from the groups in use, in group and gem order (PoB's
    /// `env.player.activeSkillList`), without their mod lists yet.
    pub skills: Vec<ActiveSkill<'a>>,
    /// The main skill's index in `skills`.
    pub main: Option<usize>,
    /// The gems' attribute requirements (PoB's `env.requirementsTableGems`). `skill` is the
    /// index of the gem's first active skill, whose requirement multiplier applies.
    pub requirements: Vec<(Requirement, Option<usize>)>,
}

/// A group's mod config (PoB's `groupCfg`): its slot, and the gems of each colour counted so
/// far, which socket mods check.
fn group_cfg(slot_name: Option<&str>) -> ModCfg {
    ModCfg { slot_name: slot_name.map(String::from), ..ModCfg::default() }
}

/// A gem's name and set tags, as mod configs carry it.
fn gem_info(gem: &RawGem) -> GemInfo {
    GemInfo {
        name: gem.name.clone(),
        tags: gem.tags.iter().filter(|(_, on)| **on).map(|(t, _)| t.clone()).collect(),
    }
}

/// Whether one of a skill's own mods has a `GlobalEffect` tag (PoB's
/// `grantedEffect.hasGlobalEffect`, set while it loads the skill). Such a skill is an active
/// skill only when its gem enables it (`enableGlobal1`/`enableGlobal2`).
///
/// PoB also sets the flag when it first reads a stat from the shared stat map for the skill;
/// this checks the shared entries of the skill's own stats, which is what PoB has seen once
/// the skill was calculated.
fn has_global_effect(
    skill: &RawSkill,
    shared: &BTreeMap<String, pob_data::raw::RawStatMapEntry>,
) -> bool {
    let global = |list: &[RawModOrGroup]| {
        list.iter().any(|mg| {
            let mods: Vec<&pob_data::raw::RawMod> = match mg {
                RawModOrGroup::Mod(m) => vec![m],
                RawModOrGroup::Group(g) => g.mods.iter().collect(),
            };
            mods.iter().any(|m| {
                m.tags
                    .iter()
                    .any(|t| t.get("type").and_then(|v| v.as_str()) == Some("GlobalEffect"))
            })
        })
    };
    if global(&skill.base_mods) || global(&skill.level_mods) {
        return true;
    }
    if skill.stat_map.values().any(|e| global(&e.mods)) {
        return true;
    }
    let stats = skill.stats.iter().chain(skill.constant_stats.iter().map(|(s, _)| s));
    stats
        .filter(|s| !skill.stat_map.contains_key(*s))
        .any(|s| shared.get(s).is_some_and(|e| global(&e.mods)))
}

/// PoB's `data.gemForBaseName`: gem ids by lower-case base name. A support's base name ends in
/// " Support" (except Barrage's), and a gem is also listed under its base type name.
fn gem_for_base_name(
    gems: &BTreeMap<String, RawGem>,
    skills: &BTreeMap<String, RawSkill>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (id, gem) in gems {
        let support = skills.get(&gem.granted_effect_id).is_some_and(|s| s.support == Some(true));
        let mut base = gem.name.clone();
        if support && gem.granted_effect_id != "SupportBarrage" {
            base.push_str(" Support");
        }
        if let Some(bt) = gem.base_type_name.as_deref().filter(|bt| *bt != base) {
            out.insert(bt.to_lowercase(), id.clone());
        }
        out.insert(base.to_lowercase(), id.clone());
    }
    out
}

/// Gem lookups for `GemProperty` keywords that name a gem: a transfigured gem matches its base
/// gem's name (PoB's `calcLib.isGemIdSame`, comparing game ids, a Vaal gem as its base gem).
struct GemNames<'d> {
    gems: &'d BTreeMap<String, RawGem>,
    by_base_name: BTreeMap<String, String>,
    /// A Vaal gem's base gem (PoB's `data.gemVaalGemIdForBaseGemId`).
    vaal_base: BTreeMap<String, String>,
}

impl<'d> GemNames<'d> {
    fn new(gems: &'d BTreeMap<String, RawGem>, skills: &BTreeMap<String, RawSkill>) -> Self {
        let mut vaal_base = BTreeMap::new();
        for (id, gem) in gems.iter().filter(|(_, g)| g.vaal_gem == Some(true)) {
            let Some(second) = &gem.secondary_granted_effect_id else { continue };
            if let Some((other, _)) = gems.iter().find(|(_, o)| &o.granted_effect_id == second) {
                vaal_base.insert(id.clone(), other.clone());
            }
        }
        GemNames { gems, by_base_name: gem_for_base_name(gems, skills), vaal_base }
    }

    /// PoB's `calcLib.getGameIdFromGemName(name, true)`.
    fn game_id(&self, name: &str) -> Option<&str> {
        let id = self.by_base_name.get(&name.to_lowercase())?;
        let gem = self.gems.get(id)?;
        let gem = match self.vaal_base.get(id) {
            Some(base) if gem.vaal_gem == Some(true) => self.gems.get(base)?,
            _ => gem,
        };
        Some(gem.game_id.as_str())
    }

    /// PoB's `calcLib.gemIsType(gem, keyword, true)`.
    fn gem_is_type(&self, gem: &GemInfo, keyword: &str) -> bool {
        pob_mods::gem_is_type(gem, keyword)
            || self.game_id(&gem.name).is_some_and(|a| self.game_id(keyword) == Some(a))
    }
}

/// What `GemProperty` mods add to a gem's effect (PoB's `applyGemMods`): level and quality,
/// and `req` (an attribute requirement override).
fn apply_gem_mods(
    names: &GemNames<'_>,
    effect: &mut SkillEffect<'_>,
    req: &mut Option<f64>,
    rows: &[(ListValue, Mod)],
) {
    let Some(gem) = effect.gem.clone() else { return };
    for (value, row_mod) in rows {
        let ListValue::Data(data) = value else { continue };
        let matches = match &data.keyword_list {
            Some(list) => list.iter().all(|k| names.gem_is_type(&gem, k)),
            None => data.keyword.as_deref().is_some_and(|k| names.gem_is_type(&gem, k)),
        };
        if !matches {
            continue;
        }
        let amount = match data.value {
            Some(pob_mods::DataValue::Number(n)) => n,
            _ => 0.0,
        };
        match data.key.as_str() {
            "level" => effect.level = (f64::from(effect.level) + amount) as u32,
            "quality" => effect.quality += amount,
            "req" => *req = Some(req.unwrap_or(0.0) + amount),
            _ => {}
        }
        // The skill records each one as `Gem<Item|Global><Key>` (Item for "socketed" mods).
        let socketed = row_mod.tags.iter().any(|t| matches!(t, pob_mods::Tag::SocketedIn { .. }));
        let mut key = data.key.clone();
        if let Some(first) = key.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        let name = format!("Gem{}{key}", if socketed { "Item" } else { "Global" });
        let mut m = Mod::new(name.as_str(), ModType::Base, amount);
        m.source = row_mod.source.clone();
        m.tags = row_mod.tags.first().cloned().into_iter().collect();
        effect.gem_property_mods.push(m);
    }
}

/// The `GemProperty` rows for a config: the list values with their mods.
fn gem_properties(db: &ModDb, cfg: &ModCfg) -> Vec<(ListValue, Mod)> {
    ModQuery::new(db)
        .tabulate(Some(ModType::List), Some(cfg), &names(&["GemProperty"]))
        .into_iter()
        .filter_map(|row| match row.value {
            ModValue::List(l) => Some((*l, row.m.clone())),
            _ => None,
        })
        .collect()
}

/// PoB's `addBestSupport`: adds a support to a list, unless a better copy is there. A higher
/// level (then quality) replaces a copy; a "plus" version replaces the plain support and isn't
/// replaced by it.
fn add_best_support<'a>(support: SkillEffect<'a>, list: &mut Vec<SkillEffect<'a>>) {
    for other in list.iter_mut() {
        if support.skill_id == other.skill_id {
            if support.level > other.level
                || (support.level == other.level && support.quality > other.quality)
            {
                *other = support;
            }
            return;
        }
        if support.skill.plus_version_of.as_deref() == Some(other.skill_id.as_str()) {
            *other = support;
            return;
        }
        if other.skill.plus_version_of.as_deref() == Some(support.skill_id.as_str()) {
            return;
        }
    }
    list.push(support);
}

/// The groups' slot without " Swap" (PoB's `slotName`).
fn slot_name(group: &Group) -> Option<String> {
    group.slot.as_deref().map(|s| s.replace(" Swap", ""))
}

/// PoB's `getMatchingSocketQuality`: bonus quality for a gem in a socket of its colour, on an
/// item in the group's slot (or always, when the item's sockets always match).
fn socket_quality(
    gear: &ItemSetup,
    slot: Option<&str>,
    skill: &RawSkill,
    socket_index: Option<usize>,
    bonus: f64,
) -> f64 {
    let Some(item) = slot.and_then(|s| gear.items.get(s)) else { return 0.0 };
    if item.mods.as_ref().is_some_and(|m| m.sockets_always_match) {
        return bonus;
    }
    let colour = match skill.color {
        Some(1) => "R",
        Some(2) => "G",
        Some(3) => "B",
        _ => return 0.0,
    };
    let socket = socket_index.and_then(|i| item.sockets.get(i - 1));
    if socket.is_some_and(|s| s.color == colour) { bonus } else { 0.0 }
}

/// What processing a gem needs to know.
struct Ctx<'a, 'b> {
    skills: &'a pob_skills::SkillData,
    gear: &'b ItemSetup,
    names: GemNames<'a>,
    shared: &'a BTreeMap<String, pob_data::raw::RawStatMapEntry>,
    quality_bonus: f64,
}

/// A gem's gem data (PoB's `gemData`); `None` for a skill granted by an item.
fn gem_data<'a>(c: &Ctx<'a, '_>, gem: &Gem) -> Option<&'a RawGem> {
    gem.gem_id.as_deref().and_then(|id| c.skills.gems.get(id))
}

/// A skill effect for a gem in a group (PoB's `activeEffect` / `supportEffect`), with its
/// matching socket quality and gem properties applied, and the gem's socket noted.
#[allow(clippy::too_many_arguments)]
fn gem_effect<'a>(
    c: &Ctx<'a, '_>,
    db: &ModDb,
    cfg: &ModCfg,
    group_properties: &[(ListValue, Mod)],
    gem: &Gem,
    gem_index: usize,
    socket_index: Option<usize>,
    skill_id: &str,
    skill: &'a RawSkill,
    req: &mut Option<f64>,
) -> SkillEffect<'a> {
    let slot = cfg.slot_name.as_deref();
    let bonus = socket_quality(c.gear, slot, skill, socket_index, c.quality_bonus);
    let quality = gem.quality.unwrap_or(0.0) + bonus;
    let data = gem_data(c, gem);
    let mut effect = SkillEffect {
        has_gem: data.is_some(),
        src_level: Some(gem.level),
        src_quality: Some(gem.quality.unwrap_or(0.0)),
        skill_part: gem.skill_part.map(|p| p as usize),
        skill_minion: gem.skill_minion.clone(),
        gem: data.map(gem_info),
        socket_quality: bonus,
        ..SkillEffect::new(skill_id, skill, gem.level, quality)
    };
    if data.is_some() {
        // The gem's socket in the group's item (PoB's `gemCfg`).
        let socket =
            slot.and_then(|s| c.gear.items.get(s)).and_then(|i| i.sockets.get(gem_index - 1));
        effect.slot_name = cfg.slot_name.clone();
        effect.socket_color = socket.map(|s| s.color.clone());
        effect.socket_num = Some(gem_index as u32);
        let rows = if socket.is_some() {
            let gem_cfg = ModCfg {
                socket_color: effect.socket_color.clone(),
                socket_num: effect.socket_num,
                ..cfg.clone()
            };
            gem_properties(db, &gem_cfg)
        } else {
            group_properties.to_vec()
        };
        apply_gem_mods(&c.names, &mut effect, req, &rows);
    }
    effect
}

/// Adds the mods inside the `name` list mods (`SocketProperty` or `GroupProperty`) that apply
/// for `cfg` to the player, with `source`.
///
/// PoB's `modLib.setSource` changes the inner mod in place, and that inner mod is the item
/// mod's own value, so the item's mod in the database gets the new source too (see
/// docs/upstream-quirks.md, Q49).
fn add_property_mods(db: &mut ModDb, cfg: &ModCfg, name: &str, source: &str) {
    let source = pob_mods::ModSource::parse(source);
    let key = pob_types::ModName::new(name);
    // Which of the database's mods apply, by position in their list.
    let applies: Vec<usize> = {
        let query = ModQuery::new(&*db);
        let rows = query.tabulate(Some(ModType::List), Some(cfg), &[key]);
        let list = db.mods.get(&key).map(Vec::as_slice).unwrap_or_default();
        list.iter()
            .enumerate()
            .filter(|(_, m)| rows.iter().any(|r| std::ptr::eq(r.m, *m)))
            .map(|(i, _)| i)
            .collect()
    };
    let mut added = Vec::new();
    if let Some(list) = db.mods.get_mut(&key) {
        for i in applies {
            if let ModValue::List(l) = &mut list[i].value
                && let ListValue::Property(p) = l.as_mut()
            {
                p.value.set_source(source.clone());
                added.push((*p.value).clone());
            }
        }
    }
    for m in added {
        db.add_mod(m);
    }
}

/// PoB's `applySocketMods` and gem colour counts, once per gem: the `SocketProperty` mods for
/// the gem's socket go to the player, and the group counts the gem's colour.
fn socket_mods(
    db: &mut ModDb,
    cfg: &mut ModCfg,
    gem: &RawGem,
    gem_index: usize,
    item_name: Option<&str>,
) {
    let socket_cfg = ModCfg {
        skill_gem: Some(gem_info(gem)),
        socket_num: Some(gem_index as u32),
        ..cfg.clone()
    };
    let source = item_name.map(String::from).or_else(|| cfg.slot_name.clone()).unwrap_or_default();
    add_property_mods(db, &socket_cfg, "SocketProperty", &source);
    let tag = |t: &str| if gem.tags.get(t).copied().unwrap_or(false) { 1.0 } else { 0.0 };
    cfg.intelligence_gems = Some(cfg.intelligence_gems.unwrap_or(0.0) + tag("intelligence"));
    cfg.dexterity_gems = Some(cfg.dexterity_gems.unwrap_or(0.0) + tag("dexterity"));
    cfg.strength_gems = Some(cfg.strength_gems.unwrap_or(0.0) + tag("strength"));
}

/// The skill part of PoB's `calcs.initEnv` (see the file comment). Adds the `SocketProperty`
/// and `GroupProperty` mods to `db`.
pub fn setup_skills<'a>(
    build: &Build,
    ctx: &'a LoadContext<'_>,
    db: &mut ModDb,
    gear: &ItemSetup,
    actor: &SkillActor,
    quality_bonus: f64,
) -> SkillSetup<'a> {
    let c = Ctx {
        skills: &ctx.skills,
        gear,
        names: GemNames::new(&ctx.skills.gems, &ctx.skills.skills),
        shared: &ctx.game.skill_stat_map,
        quality_bonus,
    };
    let groups: &[Group] = build
        .skills
        .sets
        .iter()
        .find(|s| s.id == build.skills.active_skill_set)
        .map(|s| s.groups.as_slice())
        .unwrap_or_default();
    // TODO: skills granted by items and passives, which PoB adds as socket groups here, and
    // explosions.
    // PoB's `m_min(m_max(#groups, 1), mainSocketGroup)`: 0 picks no group.
    let main_group = build.main_socket_group.min(groups.len().max(1));
    let use_second = build
        .items
        .item_sets
        .iter()
        .find(|s| s.id == build.items.active_item_set)
        .and_then(|s| s.use_second_weapon_set)
        .unwrap_or(false);
    // A group in a weapon swap slot counts only with that weapon set.
    let in_use = |index: usize, group: &Group| {
        let weapon_set = match group.slot.as_deref() {
            Some("Weapon 1" | "Weapon 2") => Some(1),
            Some("Weapon 1 Swap" | "Weapon 2 Swap") => Some(2),
            _ => None,
        };
        let slot_enabled = weapon_set.is_none_or(|ws| ws == if use_second { 2 } else { 1 });
        index == main_group || (group.enabled && slot_enabled)
    };
    // The socket index of each gem in its item: groups in one slot fill its sockets in turn.
    let mut socket_index: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut slot_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (gi, group) in groups.iter().enumerate() {
        if let Some(slot) = &group.slot {
            let offset = slot_counts.get(slot).copied().unwrap_or(0);
            for i in 0..group.gems.len() {
                socket_index.insert((gi, i), offset + i + 1);
            }
            slot_counts.insert(slot.clone(), offset + group.gems.len());
        }
    }

    let mut cfgs: Vec<ModCfg> = groups.iter().map(|g| group_cfg(slot_name(g).as_deref())).collect();
    let properties: Vec<Vec<(ListValue, Mod)>> = cfgs
        .iter()
        .map(|cfg| {
            gem_properties(db, &ModCfg { slot_name: cfg.slot_name.clone(), ..ModCfg::default() })
        })
        .collect();
    let mut supports: Vec<Vec<SkillEffect<'a>>> = vec![Vec::new(); groups.len()];
    let mut processed: BTreeSet<(usize, usize)> = BTreeSet::new();
    // Requirement overrides by gem (PoB's `gemInstance.reqOverride`).
    let mut req_override: BTreeMap<(usize, usize), Option<f64>> = BTreeMap::new();

    // Pass 1: supports.
    for (gi, group) in groups.iter().enumerate() {
        if !in_use(gi + 1, group) {
            continue;
        }
        // Supports from the item the group is in.
        let extra: Vec<pob_mods::SkillGrant> = ModQuery::new(&*db)
            .list(Some(&cfgs[gi]), &names(&["ExtraSupport"]))
            .into_iter()
            .filter_map(|v| match v {
                ModValue::List(l) => match *l {
                    ListValue::Skill(s) => Some(s),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        for value in extra {
            if group.source.is_some() && !value.applies_to_granted_skills {
                continue;
            }
            let Some(id) = value.skill_id.as_deref() else { continue };
            // A skill gem can share its name with a support (Barrage): take the support.
            let found = match ctx.skills.skills.get(id) {
                Some(s) if s.support != Some(true) => {
                    let sid = format!("Support{id}");
                    ctx.skills.skills.get_key_value(sid.as_str()).map(|(k, s)| (k.clone(), s))
                }
                Some(s) => Some((id.to_string(), s)),
                None => None,
            };
            if let Some((sid, skill)) = found {
                let effect = SkillEffect {
                    from_item: true,
                    applies_to_granted_skills: value.applies_to_granted_skills,
                    ..SkillEffect::new(&sid, skill, value.level.unwrap_or(1), 0.0)
                };
                add_best_support(effect, &mut supports[gi]);
            }
        }
        // TODO: the imbued support of the group's slot.
        let supports_disabled =
            ModQuery::new(&*db).flag(Some(&cfgs[gi]), &names(&["SocketedSupportGemsHaveNoEffect"]));
        for (i, gem) in group.gems.iter().enumerate() {
            if !gem.enabled {
                continue;
            }
            let data = gem_data(&c, gem);
            let effect_ids: Vec<String> = match data {
                Some(d) => std::iter::once(d.granted_effect_id.clone())
                    .chain(d.secondary_granted_effect_id.clone())
                    .collect(),
                None => gem.skill_id.clone().into_iter().collect(),
            };
            for id in effect_ids {
                let Some(skill) = ctx.skills.skills.get(&id) else { continue };
                if skill.support != Some(true) {
                    continue;
                }
                let mut req = None;
                let si = socket_index.get(&(gi, i)).copied();
                let mut effect = gem_effect(
                    &c,
                    db,
                    &cfgs[gi],
                    &properties[gi],
                    gem,
                    i + 1,
                    si,
                    &id,
                    skill,
                    &mut req,
                );
                if let Some(d) = data {
                    req_override.insert((gi, i), req);
                    if processed.insert((gi, i)) {
                        let item = cfgs[gi].slot_name.as_deref().and_then(|s| gear.items.get(s));
                        let name = item.map(|i| i.name.clone());
                        socket_mods(db, &mut cfgs[gi], d, i + 1, name.as_deref());
                    }
                }
                effect.level = pob_skills::rules::validate_level(
                    effect.level,
                    skill,
                    data.map(|d| d.natural_max_level),
                );
                // A skill gem's support part still applies when socketed supports don't.
                let gem_is_support = data
                    .and_then(|d| ctx.skills.skills.get(&d.granted_effect_id))
                    .is_some_and(|s| s.support == Some(true));
                if !supports_disabled || (data.is_some() && !gem_is_support) {
                    add_best_support(effect, &mut supports[gi]);
                }
            }
        }
    }

    // Pass 2: active skills.
    let mut out = SkillSetup::default();
    let mut group_skills: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    for (gi, group) in groups.iter().enumerate() {
        if !in_use(gi + 1, group) {
            continue;
        }
        for (i, gem) in group.gems.iter().enumerate() {
            let data = gem_data(&c, gem);
            let granted = gem.skill_id.as_deref().and_then(|id| ctx.skills.skills.get(id));
            if !gem.enabled || (data.is_none() && granted.is_none()) {
                continue;
            }
            let effect_ids: Vec<String> = match data {
                Some(d) => std::iter::once(d.granted_effect_id.clone())
                    .chain(d.secondary_granted_effect_id.clone())
                    .collect(),
                None => gem.skill_id.clone().into_iter().collect(),
            };
            let mut gem_skill: Option<usize> = None;
            for (index, id) in effect_ids.iter().enumerate() {
                let Some(skill) = ctx.skills.skills.get(id) else { continue };
                let enabled = if index == 0 { gem.enable_global1 } else { gem.enable_global2 };
                if skill.support == Some(true) || (has_global_effect(skill, c.shared) && !enabled) {
                    continue;
                }
                let mut req = None;
                let si = socket_index.get(&(gi, i)).copied();
                let effect = gem_effect(
                    &c,
                    db,
                    &cfgs[gi],
                    &properties[gi],
                    gem,
                    i + 1,
                    si,
                    id,
                    skill,
                    &mut req,
                );
                if let Some(d) = data {
                    req_override.insert((gi, i), req);
                    if processed.insert((gi, i)) {
                        let item = cfgs[gi].slot_name.as_deref().and_then(|s| gear.items.get(s));
                        let name = item.map(|i| i.name.clone());
                        socket_mods(db, &mut cfgs[gi], d, i + 1, name.as_deref());
                    }
                }
                // TODO: supports from other groups in the slot for granted skills, and
                // cross-linked supports.
                let mut skill = create_active_skill_for(effect, &supports[gi], actor);
                if data.is_some() {
                    skill.slot_name = cfgs[gi].slot_name.clone();
                }
                gem_skill.get_or_insert(out.skills.len());
                group_skills[gi].push(out.skills.len());
                out.skills.push(skill);
            }
            if data.is_some() {
                let req = req_override.get(&(gi, i)).copied().flatten();
                let value = |v: Option<u32>| req.unwrap_or(f64::from(v.unwrap_or(0)));
                out.requirements.push((
                    Requirement {
                        slot: "Gem".into(),
                        str_: value(gem.req_str),
                        dex: value(gem.req_dex),
                        int: value(gem.req_int),
                    },
                    gem_skill,
                ));
            }
        }
    }

    // Group mods, and the main skill.
    for (gi, group) in groups.iter().enumerate() {
        if !in_use(gi + 1, group) {
            continue;
        }
        let source = cfgs[gi].slot_name.clone().unwrap_or_default();
        add_property_mods(db, &cfgs[gi], "GroupProperty", &source);
        if gi + 1 == main_group && !group_skills[gi].is_empty() {
            // PoB's `m_min(#skills, mainActiveSkill)`: 0 picks no skill.
            let pick = group.main_active_skill.min(group_skills[gi].len());
            out.main = pick.checked_sub(1).map(|p| group_skills[gi][p]);
        }
        // TODO: Energy Blade, which makes PoB set up the calculation again.
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PoB's `modLib.setSource` changes the item mod's inner mod in place, so the item's mod
    /// keeps the new source (docs/upstream-quirks.md, Q49).
    #[test]
    fn property_mods_take_their_source_in_place() {
        let list = |v: ListValue| ModValue::List(Box::new(v));
        let inner = Mod::new("Keystone", ModType::List, list(ListValue::Str("Vaal Pact".into())));
        let payload = pob_mods::PropertyPayload { value: Box::new(inner) };
        let item_mod = Mod::new("GroupProperty", ModType::List, list(ListValue::Property(payload)))
            .with_source("Item:3:Red Maul");
        let mut db = ModDb::new();
        db.add_mod(item_mod);
        add_property_mods(&mut db, &group_cfg(Some("Weapon 1")), "GroupProperty", "Weapon 1");
        let source_of = |name: &str| -> Vec<String> {
            db.mods[&pob_types::ModName::new(name)]
                .iter()
                .map(|m| match &m.value {
                    ModValue::List(l) => match l.as_ref() {
                        ListValue::Property(p) => p.value.source.to_string(),
                        _ => m.source.to_string(),
                    },
                    _ => m.source.to_string(),
                })
                .collect()
        };
        assert_eq!(source_of("GroupProperty"), ["Weapon 1"]);
        assert_eq!(source_of("Keystone"), ["Weapon 1"]);
    }
}
