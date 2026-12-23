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
//! Skills granted by items, passives and the config tab get socket groups of their own, which
//! PoB adds to the build and keeps up to date ([`groups_in_use`]); so does the explosion of
//! kills ("On Kill Monster Explosion"). A granted skill also takes the supports of the other
//! groups in its slot. A group's slot can have an imbued support, and "Socketed Support Gems can
//! also support Skills from your Main Hand" makes one slot's supports apply to another's skills.
//!
//! An enabled Energy Blade gem is reported back, since the setup then runs again with it.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::{Build, Gem, Group, LoadContext};
use pob_data::raw::{RawGem, RawModOrGroup, RawSkill};
use pob_mods::{GemInfo, ListValue, Mod, ModCfg, ModDb, ModQuery, ModStorage, ModValue};
use pob_types::ModType;

use crate::active_skill::{ActiveSkill, SkillActor, SkillEffect, create_active_skill_for};
use crate::env::AddedSkill;
use crate::items::{ItemSetup, Requirement};
use crate::tools::names;

/// A skill granted by an item, a passive or the config tab (PoB's `grantedSkill`).
#[derive(Debug, Clone, PartialEq)]
pub struct GrantedSkill {
    pub skill_id: String,
    pub level: u32,
    /// Supports don't apply to it.
    pub no_supports: bool,
    /// Triggered by the item or passive ("Trigger level 20 ... when ..."), with its chance.
    pub triggered: bool,
    pub trigger_chance: Option<f64>,
    /// `Item:<id>:<name>`, `Tree:<node id>` or `Config`; the group PoB adds keeps it.
    pub source: String,
    /// The item's slot (with " Swap" for the second weapon set).
    pub slot: Option<String>,
    /// From an item (PoB's `fromItem` on the gem): supports from items don't apply to it.
    pub from_item: bool,
    /// Granted only while enough items of an influence are equipped.
    pub item_requirement: Option<pob_mods::ItemRequirement>,
}

/// What PoB knows about a group it added for granted skills, beyond the saved group.
#[derive(Debug, Clone, Copy, Default)]
pub struct GroupFlags {
    no_supports: bool,
    /// The group's gems come from an item (PoB's `gemInstance.fromItem`).
    from_item: bool,
    /// The granted skill is triggered, with this chance (PoB's `gemInstance.triggered` and
    /// `triggerChance`).
    triggered: bool,
    trigger_chance: Option<f64>,
}

/// A gem for a granted skill, as PoB's `ProcessSocketGroup` leaves it: found by skill id, so
/// without gem data (see docs/upstream-quirks.md, Q22). `old` is the gem the group had.
fn granted_gem(ctx: &LoadContext<'_>, old: Option<&Gem>, skill_id: &str, level: u32) -> Gem {
    let name = ctx.skills.skills.get(skill_id).map(|s| s.name.clone()).unwrap_or_default();
    let input = pob_skills::GemInstance::new("", skill_id, &name, level);
    let processed = pob_skills::process_gem(&input, None, &ctx.skills);
    let mut gem = old.cloned().unwrap_or_else(|| Gem {
        quality: Some(0.0),
        enabled: true,
        count: 1.0,
        ..Gem::default()
    });
    gem.name_spec = processed.name_spec;
    gem.gem_id = None;
    gem.skill_id = Some(skill_id.to_string());
    gem.level = processed.level;
    gem.color = processed.color;
    gem.enable_global1 = true;
    gem
}

/// The socket groups PoB calculates with: the skill set's groups, with PoB's own groups for
/// granted skills and explosions brought up to date (main mode in `calcs.initEnv`).
///
/// A granted skill reuses a group with the same source, slot, skill and level, or gets a new
/// group at the end. The explosion group gets one gem per source. Groups with a source that
/// nothing grants any more are removed.
fn groups_in_use(
    ctx: &LoadContext<'_>,
    saved: &[Group],
    granted: &[GrantedSkill],
    explode_sources: &[String],
) -> (Vec<Group>, Vec<GroupFlags>) {
    let mut groups: Vec<Group> = saved.to_vec();
    let mut flags = vec![GroupFlags::default(); groups.len()];
    let mut marked = vec![false; groups.len()];
    for g in granted {
        let skill = ctx.skills.skills.get(&g.skill_id);
        let normalized = skill.map(|s| pob_skills::rules::validate_level(g.level, s, None));
        let found = groups.iter().position(|group| {
            let first = group.gems.first();
            group.source.as_deref() == Some(g.source.as_str())
                && group.slot == g.slot
                && first.is_some_and(|gem| {
                    gem.skill_id.as_deref() == Some(g.skill_id.as_str())
                        && (gem.level == g.level || Some(gem.level) == normalized)
                })
        });
        let index = found.unwrap_or_else(|| {
            groups.push(Group {
                enabled: true,
                source: Some(g.source.clone()),
                slot: g.slot.clone(),
                main_active_skill: 1,
                main_active_skill_calcs: 1,
                ..Group::default()
            });
            flags.push(GroupFlags::default());
            marked.push(false);
            groups.len() - 1
        });
        marked[index] = true;
        let gem = granted_gem(ctx, groups[index].gems.first(), &g.skill_id, g.level);
        groups[index].gems = vec![gem];
        flags[index] = GroupFlags {
            no_supports: g.no_supports,
            from_item: g.from_item,
            triggered: g.triggered,
            trigger_chance: g.trigger_chance,
        };
    }
    if !explode_sources.is_empty() {
        let index = groups.iter().position(|g| g.source.as_deref() == Some("Explode"));
        let index = index.unwrap_or_else(|| {
            groups.push(Group {
                enabled: true,
                label: Some("On Kill Monster Explosion".into()),
                source: Some("Explode".into()),
                main_active_skill: 1,
                main_active_skill_calcs: 1,
                ..Group::default()
            });
            flags.push(GroupFlags::default());
            marked.push(false);
            groups.len() - 1
        });
        // Saved explosion gems don't keep their source, so each source gets a new gem.
        let gems: Vec<Gem> =
            explode_sources.iter().map(|_| granted_gem(ctx, None, "EnemyExplode", 1)).collect();
        groups[index].gems = gems;
        flags[index] = GroupFlags { no_supports: true, ..GroupFlags::default() };
        marked[index] = true;
    }
    // Drop the granted groups nothing grants any more.
    let keep: Vec<bool> =
        groups.iter().zip(&marked).map(|(g, m)| g.source.is_none() || *m).collect();
    let pairs = groups.into_iter().zip(flags).zip(keep).filter(|(_, k)| *k).map(|(gf, _)| gf);
    pairs.unzip()
}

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
    /// An enabled gem is Energy Blade, which replaces the weapons.
    pub energy_blade: bool,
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
pub(crate) fn has_global_effect(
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

/// Gem lookups for `GemProperty` keywords that name a gem: a transfigured gem matches its base
/// gem's name (PoB's `calcLib.isGemIdSame`, comparing game ids, a Vaal gem as its base gem).
pub(crate) struct GemNames<'d> {
    gems: &'d BTreeMap<String, RawGem>,
    index: &'d pob_skills::GemNameIndex,
}

impl<'d> GemNames<'d> {
    pub(crate) fn new(data: &'d pob_skills::SkillData) -> Self {
        GemNames { gems: &data.gems, index: data.name_index() }
    }

    /// PoB's `calcLib.getGameIdFromGemName(name, true)`.
    pub(crate) fn game_id(&self, name: &str) -> Option<&str> {
        let id = self.index.by_base_name.get(&name.to_lowercase())?;
        let gem = self.gems.get(id)?;
        let gem = match self.index.vaal_base.get(id) {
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

/// An owned copy of PoB's `calcLib.getGameIdFromGemName` table, for the mod queries'
/// process-wide gem lookups (`SkillName` tags that also match transfigured gems).
struct GameIds {
    /// Lower-case base name -> (the gem's game id, the same with a Vaal gem as its base gem).
    ids: BTreeMap<String, (String, String)>,
}

impl pob_mods::GemLookup for GameIds {
    fn game_id_for_name(&self, name: &str, drop_vaal: bool) -> Option<String> {
        let (id, base) = self.ids.get(&name.to_lowercase())?;
        Some(if drop_vaal { base } else { id }.clone())
    }
}

/// Installs the game id lookups every mod query falls back to (once per program run).
pub(crate) fn install_gem_lookup(data: &pob_skills::SkillData) {
    pob_mods::install_gem_lookup(|| {
        let names = GemNames::new(data);
        let ids = names
            .index
            .by_base_name
            .iter()
            .filter_map(|(name, id)| {
                let own = names.gems.get(id)?.game_id.clone();
                let base = names.game_id(name)?.to_string();
                Some((name.clone(), (own, base)))
            })
            .collect();
        Box::new(GameIds { ids })
    });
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

/// The supports offered to a group's active skills: its own list; for a granted skill, every
/// group's list in its slot too; and the lists of slots cross-linked to its slot ("Supports
/// from ... also support ..."). Only groups in use have lists. PoB walks the slot's lists in
/// hash order; this walks them in group order.
fn applied_supports<'a>(
    gi: usize,
    groups: &[Group],
    cfgs: &[ModCfg],
    supports: &[Vec<SkillEffect<'a>>],
    cross_linked: &[(String, String)],
) -> Vec<SkillEffect<'a>> {
    let mut list = supports[gi].clone();
    let slot = cfgs[gi].slot_name.as_deref();
    let add_slot = |from: &str, list: &mut Vec<SkillEffect<'a>>| {
        for (gj, cfg) in cfgs.iter().enumerate() {
            if cfg.slot_name.as_deref() == Some(from) {
                for s in &supports[gj] {
                    add_best_support(s.clone(), list);
                }
            }
        }
    };
    if let (Some(_), Some(slot)) = (&groups[gi].source, slot) {
        add_slot(slot, &mut list);
    }
    for (from, to) in cross_linked {
        if Some(to.as_str()) == slot {
            add_slot(from, &mut list);
        }
    }
    list
}

/// The group's slot without " Swap" (PoB's `slotName`); "Passive Tree" for a skill granted by a
/// passive.
fn slot_name(group: &Group) -> Option<String> {
    match &group.slot {
        Some(s) => Some(s.replace(" Swap", "")),
        None if group.source.as_deref().is_some_and(|s| s.to_lowercase().contains("tree")) => {
            Some("Passive Tree".into())
        }
        None => None,
    }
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
    /// The Calcs tab's calculation, which uses the gems' `...Calcs` choices.
    calcs: bool,
}

/// A gem's gem data (PoB's `gemData`); `None` for a skill granted by an item.
fn gem_data<'a>(c: &Ctx<'a, '_>, gem: &Gem) -> Option<&'a RawGem> {
    gem.gem_id.as_deref().and_then(|id| c.skills.gems.get(id))
}

/// PoB's `getActiveSkillCount` (`Calcs.lua`): how many of a skill full DPS counts and whether
/// it counts. The group's count wins; else the first gem with gem data whose skill this is
/// gives its count (a Vaal gem's two skills each have their own "enabled" box).
fn full_dps_count(c: &Ctx<'_, '_>, group: &Group, skill_id: &str) -> (f64, bool) {
    if let Some(n) = group.group_count {
        return (n, true);
    }
    for gem in &group.gems {
        let Some(data) = gem_data(c, gem) else { continue };
        let secondary = data.secondary_granted_effect_id.as_deref();
        if data.vaal_gem == Some(true) {
            if data.granted_effect_id == skill_id {
                return (gem.count, gem.enable_global1);
            } else if secondary == Some(skill_id) {
                return (gem.count, gem.enable_global2);
            }
        } else {
            let support = c.skills.skills.get(&data.granted_effect_id).and_then(|s| s.support);
            if (data.granted_effect_id == skill_id && support != Some(true))
                || secondary == Some(skill_id)
            {
                return (gem.count, true);
            }
        }
    }
    (1.0, true)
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
        skill_minion_skill: if c.calcs {
            gem.skill_minion_skill_calcs
        } else {
            gem.skill_minion_skill
        },
        skill_minion_item_set: if c.calcs {
            gem.skill_minion_item_set_calcs
        } else {
            gem.skill_minion_item_set
        },
        skill_part_calcs: gem.skill_part_calcs.map(|p| p as usize),
        // The Calcs tab's calculation uses its own stage and mine counts for every skill.
        stage_count: if c.calcs { gem.skill_stage_count_calcs } else { gem.skill_stage_count },
        mine_count: if c.calcs { gem.skill_mine_count_calcs } else { gem.skill_mine_count },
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

/// Puts the override's gem into its group (see [`crate::env::GemOverride`]).
fn apply_gem_override(ctx: &LoadContext<'_>, groups: &mut [Group], o: &crate::env::GemOverride) {
    let Some(group) = groups.get_mut(o.group) else { return };
    let Some(data) = ctx.skills.gems.get(&o.gem_id) else { return };
    match group.gems.get_mut(o.index) {
        Some(gem) => {
            gem.gem_id = Some(o.gem_id.clone());
            gem.level = o.level;
        }
        None => group.gems.push(Gem {
            name_spec: data.name.clone(),
            gem_id: Some(o.gem_id.clone()),
            skill_id: Some(data.granted_effect_id.clone()),
            level: o.level,
            quality: Some(o.quality),
            enabled: true,
            enable_global1: true,
            enable_global2: true,
            count: 1.0,
            ..Gem::default()
        }),
    }
}

/// The slots whose supports also apply to another slot's skills, as (source slot, target
/// slot) pairs (PoB's `env.crossLinkedSupportGroups`, from `LinkedSupport` mods).
pub(crate) fn cross_linked_slots(db: &ModDb) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for row in ModQuery::new(db).tabulate(Some(ModType::List), None, &names(&["LinkedSupport"])) {
        if let ModValue::List(l) = &row.value
            && let ListValue::LinkedSupport(link) = l.as_ref()
            && let Some(from) = &row.m.source_slot
        {
            out.push((from.clone(), link.target_slot_name.clone()));
        }
    }
    out
}

/// Granted skills that need items of an influence are dropped without enough of them.
fn granted_with_items(granted: &[GrantedSkill], gear: &ItemSetup) -> Vec<GrantedSkill> {
    let enough = |r: &pob_mods::ItemRequirement| {
        gear.db.multipliers.get(&r.multiplier).copied().unwrap_or(0.0) >= f64::from(r.count)
    };
    let kept = granted.iter().filter(|g| g.item_requirement.as_ref().is_none_or(enough));
    kept.cloned().collect()
}

/// The socket groups of a calculated build, as PoB's Skills tab lists them: the skill set's, and the
/// ones made for the skills that items and passives grant.
pub fn shown_groups(build: &Build, ctx: &LoadContext<'_>, env: &crate::env::Env<'_>) -> Vec<Group> {
    flagged_groups(build, ctx, env).0
}

/// [`shown_groups`], with what is known about each group beyond what a build file has.
pub(crate) fn flagged_groups(
    build: &Build,
    ctx: &LoadContext<'_>,
    env: &crate::env::Env<'_>,
) -> (Vec<Group>, Vec<GroupFlags>) {
    let saved = build.skills.sets.iter().find(|s| s.id == build.skills.active_skill_set);
    let saved = saved.map(|s| s.groups.as_slice()).unwrap_or_default();
    let granted = granted_with_items(&env.granted_groups.skills, &env.gear);
    groups_in_use(ctx, saved, &granted, &env.granted_groups.explode_sources)
}

/// The skill part of PoB's `calcs.initEnv` (see the file comment). Adds the `SocketProperty`
/// and `GroupProperty` mods to `db`. `gem` puts a gem into a group first (the gem sort's
/// override); `added` is the Compare tab's.
#[allow(clippy::too_many_arguments)]
pub fn setup_skills<'a>(
    build: &Build,
    ctx: &'a LoadContext<'_>,
    db: &mut ModDb,
    gear: &ItemSetup,
    actor: &SkillActor,
    quality_bonus: f64,
    granted: &[GrantedSkill],
    explode_sources: &[String],
    calcs_group: Option<usize>,
    gem: Option<&crate::env::GemOverride>,
    added: Option<&AddedSkill>,
) -> SkillSetup<'a> {
    let c = Ctx {
        skills: &ctx.skills,
        gear,
        names: GemNames::new(&ctx.skills),
        shared: &ctx.game.skill_stat_map,
        quality_bonus,
        calcs: calcs_group.is_some(),
    };
    let saved: &[Group] = build
        .skills
        .sets
        .iter()
        .find(|s| s.id == build.skills.active_skill_set)
        .map(|s| s.groups.as_slice())
        .unwrap_or_default();
    let granted = granted_with_items(granted, gear);
    let (mut groups, mut group_flags) = groups_in_use(ctx, saved, &granted, explode_sources);
    if let Some(o) = gem {
        apply_gem_override(ctx, &mut groups, o);
    }
    match added {
        Some(AddedSkill::Group(group, flags)) => {
            groups.push(Group::clone(group));
            group_flags.push(*flags);
        }
        Some(AddedSkill::Gem(gem)) => {
            if let Some(main) = groups.get_mut(build.main_socket_group.wrapping_sub(1)) {
                main.gems.push(Gem::clone(gem));
            }
        }
        None => {}
    }
    // Imbued supports by slot (PoB's `skillsTab.imbuedSupportBySlot`), from the saved groups.
    let mut imbued: BTreeMap<String, &'a RawGem> = BTreeMap::new();
    for g in saved {
        if let (Some(slot), Some(name)) = (&g.slot, &g.imbued_support)
            && let Some(gem) = pob_build::model::find_imbued_support_gem(name, &ctx.skills)
        {
            imbued.insert(slot.clone(), gem);
        }
    }
    // Cross-linked supports: the slots whose supports also apply to another slot's skills.
    let cross_linked = cross_linked_slots(db);
    let groups: &[Group] = &groups;
    // PoB's `m_min(m_max(#groups, 1), mainSocketGroup)`: 0 picks no group. The Calcs tab's
    // calculation uses the tab's group (`calcsInput.skill_number`).
    let main_group = calcs_group.unwrap_or(build.main_socket_group).min(groups.len().max(1));
    let use_second = build
        .items
        .item_sets
        .iter()
        .find(|s| s.id == build.items.active_item_set)
        .and_then(|s| s.use_second_weapon_set)
        .unwrap_or(false);
    // A group in a weapon swap slot counts only with that weapon set.
    let switched_on = |group: &Group| {
        let weapon_set = match group.slot.as_deref() {
            Some("Weapon 1" | "Weapon 2") => Some(1),
            Some("Weapon 1 Swap" | "Weapon 2 Swap") => Some(2),
            _ => None,
        };
        let slot_enabled = weapon_set.is_none_or(|ws| ws == if use_second { 2 } else { 1 });
        group.enabled && slot_enabled
    };
    let in_use = |index: usize, group: &Group| index == main_group || switched_on(group);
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
        // The slot's imbued support, at level 1, for the group that picked it. PoB keys the
        // imbued supports by the group's own slot but looks them up without " Swap".
        let imbued_gem = cfgs[gi].slot_name.as_deref().and_then(|s| imbued.get(s));
        if let (Some(gem), true) = (imbued_gem, group.imbued_support.is_some()) {
            let ids =
                std::iter::once(&gem.granted_effect_id).chain(&gem.secondary_granted_effect_id);
            for (n, id) in ids.enumerate() {
                let Some(skill) = ctx.skills.skills.get(id) else { continue };
                // The second effect counts only when it is a support too.
                if n > 0 && skill.support != Some(true) {
                    continue;
                }
                add_best_support(SkillEffect::new(id, skill, 1, 0.0), &mut supports[gi]);
            }
        }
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
                let mut effect = gem_effect(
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
                effect.src_from_item = group_flags[gi].from_item;
                effect.src_no_supports = group_flags[gi].no_supports;
                effect.src_triggered = group_flags[gi].triggered;
                effect.src_trigger_chance = group_flags[gi].trigger_chance;
                // The explosion group has one gem per source, in the sources' order.
                if group.source.as_deref() == Some("Explode") {
                    effect.explode_source = explode_sources.get(i).cloned();
                }
                if let Some(d) = data {
                    req_override.insert((gi, i), req);
                    if processed.insert((gi, i)) {
                        let item = cfgs[gi].slot_name.as_deref().and_then(|s| gear.items.get(s));
                        let name = item.map(|i| i.name.clone());
                        socket_mods(db, &mut cfgs[gi], d, i + 1, name.as_deref());
                    }
                }
                let applied = if group_flags[gi].no_supports {
                    Vec::new()
                } else {
                    applied_supports(gi, groups, &cfgs, &supports, &cross_linked)
                };
                let mut skill = create_active_skill_for(effect, &applied, actor);
                if data.is_some() {
                    skill.slot_name = cfgs[gi].slot_name.clone();
                }
                let (full_dps_count, full_dps_enabled) =
                    full_dps_count(&c, group, &skill.effects[0].skill_id);
                skill.group = Some(crate::active_skill::SkillGroup {
                    index: Some(gi),
                    gem_index: Some(i + 1),
                    source: group.source.clone(),
                    slot: group.slot.clone(),
                    gem_names: group
                        .gems
                        .iter()
                        .map(|g| gem_data(&c, g).map(|d| d.name.clone()))
                        .collect(),
                    include_in_full_dps: group.include_in_full_dps == Some(true),
                    full_dps_count,
                    full_dps_enabled,
                });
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
                        name: gem.name_spec.clone(),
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
            // PoB's `m_min(#skills, mainActiveSkill)`: 0 picks no skill. The Calcs tab has its
            // own choice (`mainActiveSkillCalcs`), and its main skill uses the tab's part.
            let chosen =
                if c.calcs { group.main_active_skill_calcs } else { group.main_active_skill };
            let pick = chosen.min(group_skills[gi].len());
            out.main = pick.checked_sub(1).map(|p| group_skills[gi][p]);
            if c.calcs
                && let Some(effect) = out.main.and_then(|m| out.skills[m].effects.first_mut())
            {
                effect.skill_part = effect.skill_part_calcs;
            }
        }
        // Energy Blade, for which the whole setup runs again (see `init_env`).
        out.energy_blade |= switched_on(group)
            && group.gems.iter().filter(|g| g.enabled).any(|g| {
                let id = gem_data(&c, g).map(|d| d.granted_effect_id.as_str());
                let skill = id.or(g.skill_id.as_deref()).and_then(|id| c.skills.skills.get(id));
                skill.is_some_and(|s| s.name == "Energy Blade" && s.support != Some(true))
            });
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
