//! Active skills: a port of PoB's `calcs.createActiveSkill` and
//! `calcs.buildActiveSkillModList` (`CalcActiveSkill.lua`).
//!
//! An active skill is one skill effect (a gem, or a skill granted by an item or the tree) with
//! the supports that apply to it. Building it works out:
//! - its skill types (supports can add some) and skill flags (`attack`, `melee`, `area`, ...),
//! - which weapons it uses and the mod flags those give,
//! - the mod config used to query mods for this skill (`skillCfg`),
//! - its own mod list: gem level and quality, the stat mods of the skill and its supports,
//! - skill data (critical strike chance, cooldown, ...), buffs it grants, and its minion.

use std::collections::BTreeMap;

use pob_data::raw::{RawSkill, RawStatMapEntry};
use pob_mods::{
    DataValue, ListValue, Mod, ModCfg, ModDb, ModList, ModQuery, ModStorage, ModValue, Tag,
};
use pob_types::{
    KeywordFlags, ModFlags, ModName, ModType, SkillDataKey as Key, SkillFlag, SkillFlags,
    SkillType, SkillTypes,
};
use serde_json::Value;

use crate::env::CalcActor;
use crate::skill_stats::{SkillInstance, merge_skill_instance_mods_with};

/// A weapon as the calculations see it (PoB's `weaponData`). `ty` is `None` for an empty hand.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeaponData {
    pub ty: Option<String>,
    /// The weapon counts as every one-handed melee weapon type (Varunastra).
    pub counts_as_all_1h: bool,
    /// Weapon types the skill check uses instead of the weapon's own (PoB's `asThoughUsing`,
    /// from Hide of the Vendigo): type name → whether it applies.
    pub as_though_using: Option<BTreeMap<String, bool>>,
    /// Numbers such as `AttackRate`, `CritChance`, `PhysicalMin`, `PhysicalMax`.
    pub values: BTreeMap<String, f64>,
    /// The weapon item's name and base sub-type (e.g. "Thrusting").
    pub name: Option<String>,
    pub sub_type: Option<String>,
    /// The weapon is both hands at once (PoB's `countsAsDualWielding`).
    pub counts_as_dual_wielding: bool,
    /// Weapon types "counts as all one-handed weapons" added that weren't there already (PoB's
    /// `AddedUsingAxe`, ... on the weapon data), set by `perform`.
    pub added_using: BTreeMap<String, bool>,
}

impl WeaponData {
    /// PoB's `data.unarmedWeaponData[classId]`.
    pub fn unarmed(class_id: u8) -> WeaponData {
        let max = match class_id {
            1 => 8.0,
            2 | 3 | 6 => 5.0,
            _ => 6.0,
        };
        WeaponData {
            ty: Some("None".into()),
            counts_as_all_1h: false,
            as_though_using: None,
            values: BTreeMap::from([
                ("AttackRate".into(), 1.2),
                ("CritChance".into(), 0.0),
                ("PhysicalMin".into(), 2.0),
                ("PhysicalMax".into(), max),
            ]),
            ..WeaponData::default()
        }
    }
}

/// PoB's `data.weaponTypeInfo`: held in one hand, melee, and the mod flag name.
pub(crate) fn weapon_type_info(ty: &str) -> Option<(bool, bool, &'static str)> {
    Some(match ty {
        "None" => (true, true, "Unarmed"),
        "Bow" => (false, false, "Bow"),
        "Claw" => (true, true, "Claw"),
        "Dagger" => (true, true, "Dagger"),
        "Staff" => (false, true, "Staff"),
        "Wand" => (true, false, "Wand"),
        "One Handed Axe" => (true, true, "Axe"),
        "One Handed Mace" => (true, true, "Mace"),
        "One Handed Sword" => (true, true, "Sword"),
        "Sceptre" => (true, true, "Mace"),
        "Thrusting One Handed Sword" => (true, true, "Sword"),
        "Fishing Rod" => (false, true, "Fishing"),
        "Two Handed Axe" => (false, true, "Axe"),
        "Two Handed Mace" => (false, true, "Mace"),
        "Two Handed Sword" => (false, true, "Sword"),
        _ => return None,
    })
}

/// One skill effect in an active skill: the skill, gem level and quality, and where it came
/// from (PoB's `activeEffect` / `supportEffect`).
#[derive(Debug, Clone)]
pub struct SkillEffect<'a> {
    pub skill_id: String,
    pub skill: &'a RawSkill,
    pub level: u32,
    pub quality: f64,
    /// The skill comes from a gem (PoB's `gemData`).
    pub has_gem: bool,
    /// The gem instance's own level and quality (`srcInstance`), when there is one.
    pub src_level: Option<u32>,
    pub src_quality: Option<f64>,
    /// The chosen skill part (1-based) and minion (`srcInstance.skillPart`, `skillMinion`).
    pub skill_part: Option<usize>,
    pub skill_minion: Option<String>,
    /// Which of the minion's skills is its main one, counted from 1 (`skillMinionSkill`; the
    /// Calcs tab's own in its calculation).
    pub skill_minion_skill: Option<f64>,
    /// The item set the minion takes its items from, for skills whose minions have one
    /// (`skillMinionItemSet`; the Calcs tab's own in its calculation).
    pub skill_minion_item_set: Option<f64>,
    /// The part the Calcs tab chose (`srcInstance.skillPartCalcs`), used for the main skill of
    /// the Calcs tab's calculation.
    pub skill_part_calcs: Option<usize>,
    /// The chosen stage and mine counts (`srcInstance.skillStageCount`, `skillMineCount`; the
    /// Calcs tab's own in its calculation).
    pub stage_count: Option<f64>,
    pub mine_count: Option<f64>,
    /// The gem's name and tags (PoB's `gemData`), which the skill's mod config carries for mods
    /// that check the gem (`skillCfg.skillGem`).
    pub gem: Option<pob_mods::GemInfo>,
    /// Where the gem is socketed (PoB's `gemCfg`): the slot, the socket's colour and number.
    pub slot_name: Option<String>,
    pub socket_color: Option<String>,
    pub socket_num: Option<u32>,
    /// A support added by an item ("Socketed gems are supported by ..."). PoB tags a copy of
    /// such a granted effect with `fromItem`.
    pub from_item: bool,
    /// The item's support also applies to skills granted by items (Pearl of Tsoatha).
    pub applies_to_granted_skills: bool,
    /// The skill's gem comes from an item (PoB's `srcInstance.fromItem`): supports from items
    /// don't apply to it.
    pub src_from_item: bool,
    /// For a skill granted by an item or passive: supports don't apply to it, it's triggered,
    /// with this chance (PoB's `srcInstance.noSupports`, `triggered` and `triggerChance`).
    pub src_no_supports: bool,
    pub src_triggered: bool,
    pub src_trigger_chance: Option<f64>,
    /// Bonus quality from a socket of the gem's colour (included in `quality`).
    pub socket_quality: f64,
    /// What gem properties from items added, as the skill records them: `Gem<Global|Item>Level`
    /// and `...Quality` mods (PoB's `gemPropertyInfo`).
    pub gem_property_mods: Vec<Mod>,
    /// For a monster explosion skill: the mod source of the item or passive whose explosion it
    /// is (PoB's `srcInstance.explodeSource`, as `modSource` or `Tree:<id>`).
    pub explode_source: Option<String>,
}

impl<'a> SkillEffect<'a> {
    /// A skill effect at a level and quality, not from a gem, with nothing else set.
    pub fn new(skill_id: &str, skill: &'a RawSkill, level: u32, quality: f64) -> Self {
        SkillEffect {
            skill_id: skill_id.to_string(),
            skill,
            level,
            quality,
            has_gem: false,
            src_level: None,
            src_quality: None,
            skill_part: None,
            skill_minion: None,
            skill_minion_skill: None,
            skill_minion_item_set: None,
            skill_part_calcs: None,
            stage_count: None,
            mine_count: None,
            gem: None,
            slot_name: None,
            socket_color: None,
            socket_num: None,
            from_item: false,
            applies_to_granted_skills: false,
            src_from_item: false,
            src_no_supports: false,
            src_triggered: false,
            src_trigger_chance: None,
            socket_quality: 0.0,
            gem_property_mods: Vec::new(),
            explode_source: None,
        }
    }
}

/// The actor using a skill, as active skills need it.
#[derive(Debug, Clone, Default)]
pub struct SkillActor {
    pub weapon_data1: WeaponData,
    pub weapon_data2: WeaponData,
    /// The item types equipped in `Weapon 1` and `Weapon 2` (for shield and staff checks).
    pub weapon1_type: Option<String>,
    pub weapon2_type: Option<String>,
    /// The actor is a minion (PoB's `actor.minionData`), at this level.
    pub minion_level: Option<u32>,
    /// The minion's `damageFixup` (its data's damage correction for attacks), if it has one.
    pub minion_damage_fixup: Option<f64>,
    /// Each hand's melee range for the main skill (PoB's `actor.weaponRange1`/`2`), set by the
    /// offence code.
    pub weapon_range1: Option<f64>,
    pub weapon_range2: Option<f64>,
}

/// A buff or debuff a skill grants (PoB's `buffList` entry), from the `GlobalEffect` tags of the
/// skill's mods.
#[derive(Debug, Clone, Default)]
pub struct SkillBuff {
    /// `Buff`, `Aura`, `Debuff`, `AuraDebuff`, `Curse`, `Guard`, `Warcry`, `Link`, ...
    pub ty: String,
    pub name: String,
    pub mods: Vec<Mod>,
    /// Applies only while this skill condition holds (`effectCond`).
    pub cond: Option<pob_types::Var>,
    /// A debuff stacks with this multiplier, up to the limit (`effectStackVar`/`Limit`).
    pub stack_var: Option<pob_types::Var>,
    pub stack_limit: Option<f64>,
    /// A totem's buff still applies (`allowTotemBuff`).
    pub allow_totem_buff: bool,
    /// The buff doesn't reach the player, or reaches minions or allies.
    pub apply_not_player: bool,
    pub apply_minions: bool,
    pub apply_allies: bool,
    /// The buff comes from the skill's own mods, so its effect is read from the skill's mod
    /// list and config (`activeSkillBuff`).
    pub active_skill_buff: bool,
}

/// The minion a skill summons (PoB's `activeSkill.minion` as `buildActiveSkillModList` sets it
/// up): its type and level, and what it fights with.
#[derive(Debug, Clone, Default)]
pub struct SkillMinion {
    pub ty: String,
    pub level: f64,
    /// Fights for the enemy (its parent is the enemy).
    pub hostile: bool,
    /// Raised from the build's spectre list.
    pub is_spectre: bool,
    /// The `misc.json` table its base life comes from (PoB's `minion.lifeTable`).
    pub life_table: &'static str,
    /// Item slots whose items it uses (PoB's `minionUses`).
    pub uses: Vec<String>,
    /// For skills whose minions have their own item set (`minion.itemSet`: Animate Guardian,
    /// Animate Weapon), the items it takes from that set, by slot ("Weapon 1 Swap" when the set
    /// uses its second weapon set). `None`: the minion uses the player's items.
    pub set_items: Option<BTreeMap<String, pob_items::ParsedItem>>,
    /// Its weapons (PoB's `minion.weaponData1`/`2`).
    pub weapon_data1: WeaponData,
    pub weapon_data2: WeaponData,
}

/// Mirages using a copy of a skill (PoB's `activeSkill.mirage`).
#[derive(Debug, Clone)]
pub struct Mirage {
    /// The skill's name.
    pub name: String,
    /// How many there are at once.
    pub count: f64,
    /// The copy's skill part, for the full DPS list.
    pub skill_part_name: Option<String>,
    /// The outputs of the copy's calculation: one mirage's damage.
    pub output: crate::env::Output,
}

/// An active skill.
#[derive(Debug, Clone)]
pub struct ActiveSkill<'a> {
    /// The active effect first, then the supports that apply.
    pub effects: Vec<SkillEffect<'a>>,
    /// For a minion's skill, the name of the skill that summons the minion (PoB's
    /// `activeSkill.summonSkill`, and `summonSkillName` in the skill's config).
    pub summon_skill_name: Option<String>,
    /// For a minion's skill, the summoning skill's summon speed once its offence has worked it
    /// out (PoB's `summonSkill.skillData.summonSpeed`).
    pub summon_speed: Option<f64>,
    /// The support that triggers the skill (PoB's `triggeredBy`), by index in `effects`.
    pub triggered_by: Option<usize>,
    /// A second note under the skill's note in the sidebar (PoB's `infoMessage2`).
    pub info_message2: Option<String>,
    /// What triggers the skill, for its line in the full DPS list (PoB's `infoTrigger`): the
    /// trigger's name, empty when no source was found.
    pub info_trigger: Option<String>,
    /// The mods of the skill's actor when they aren't the calculation's player's (PoB's
    /// `activeSkill.actor.modDB`): a mirage's copy keeps the actor of the skill it copies, from
    /// another calculation, as the parent of its mods. `None`: the calculation's player.
    pub actor_db: Option<std::rc::Rc<pob_mods::ModDb>>,
    /// The mirages that use the skill alongside the player (PoB's `activeSkill.mirage`: Mirage
    /// Archer, Sacred Wisps), calculated before the skill's offence. `Box` keeps the skill
    /// small, since most have none.
    pub mirage: Option<Box<Mirage>>,
    /// The supports offered to the skill, compatible or not (PoB's `supportList`); a minion's
    /// skills pick theirs from the summoning skill's.
    pub support_list: Vec<SkillEffect<'a>>,
    /// Mods `ExtraSkillMod` added to the skill (PoB's `extraSkillModList`); its minion gets
    /// them too.
    pub extra_skill_mods: Vec<Mod>,
    /// For a skill that summons minions, other than the main skill, its minion's skills
    /// (PoB's `minion.activeSkillList`), whose buffs, auras and curses apply. The main skill's
    /// are on `Env::minion`.
    pub minion_skills: Vec<ActiveSkill<'a>>,
    /// The minion types the skill can summon (PoB's `minionList`, supports' included).
    pub minion_list: Vec<String>,
    pub skill_types: SkillTypes,
    pub minion_types: Option<SkillTypes>,
    /// Skill flags that are set (PoB keeps only true ones).
    pub flags: SkillFlags,
    /// The skill's own flags (attack, melee, ...) without a weapon's (PoB's `skillModFlags`).
    /// `cfg` has the first weapon's too.
    pub mod_flags: ModFlags,
    pub weapon1_flags: Option<ModFlags>,
    pub weapon2_flags: Option<ModFlags>,
    pub skill_part: Option<usize>,
    pub skill_part_name: Option<String>,
    pub cfg: ModCfg,
    /// The skill's own mods (PoB's `skillModList`; the actor's mods are its parent).
    pub mods: ModList,
    pub skill_data: BTreeMap<Key, DataValue>,
    pub buffs: Vec<SkillBuff>,
    pub minion: Option<SkillMinion>,
    pub disable_reason: Option<String>,
    /// A note the sidebar shows above the stats (PoB's `activeSkill.infoMessage`), like
    /// "DPS for 1 attached Brand".
    pub info_message: Option<String>,
    /// The configs offence made for damage over time, by PoB's name without `Cfg`: `dot`,
    /// `dotFire`, ..., `bleed`, `poison`, `ignite` (`OHbleed`, ... for the off hand), `decay`.
    /// PoB keeps them on the skill (`activeSkill.bleedCfg`); the Calcs tab's mod cells use them.
    pub named_cfgs: BTreeMap<String, ModCfg>,
    /// The slot of the item a gem skill is socketed in (PoB's `activeSkill.slotName`).
    pub slot_name: Option<String>,
    /// Mines out at once, for a mine skill (PoB's `activeMineCount`).
    pub active_mine_count: Option<f64>,
    /// Stages after the first, for a skill with stages (PoB's `activeStageCount`).
    pub active_stage_count: Option<f64>,
    /// The socket group the skill comes from (PoB's `activeSkill.socketGroup`), if any.
    pub group: Option<SkillGroup>,
}

/// What a skill knows of its socket group: where it is and its gems' names.
#[derive(Debug, Clone, Default)]
pub struct SkillGroup {
    /// The group's place in the skill set's list of groups in use, which tells groups apart
    /// (PoB compares the group tables themselves).
    pub index: Option<usize>,
    /// The place of the skill's gem in the group, counted from 1 (for the skill cache's id).
    pub gem_index: Option<usize>,
    /// Where a granted skill's group comes from (`Item:...`, `Tree:...`).
    pub source: Option<String>,
    pub slot: Option<String>,
    /// Each gem's name, `None` for a gem without gem data.
    pub gem_names: Vec<Option<String>>,
    /// The group is marked "Include in Full DPS" (PoB's `includeInFullDPS`).
    pub include_in_full_dps: bool,
    /// How many of the skill full DPS counts, and whether it counts at all (PoB's
    /// `getActiveSkillCount`: the group's count, else the count of the gem with this skill, and
    /// for a Vaal gem whether that skill is enabled).
    pub full_dps_count: f64,
    pub full_dps_enabled: bool,
}

/// What building an active skill needs from the calculation environment.
pub struct SkillContext<'d> {
    /// The skill's actor's mods (the minion's for a minion's skill).
    pub mod_db: &'d ModDb,
    /// The player's mods (PoB's `env.modDB`), where skill data from the config tab is read
    /// for every skill, a minion's included.
    pub player_db: &'d ModDb,
    /// The enemy's mods, for tags that look at the enemy.
    pub enemy_db: &'d ModDb,
    pub enemy_level: f64,
    pub mode_buffs: bool,
    pub mode_combat: bool,
    pub mode_effective: bool,
    /// `meleeDistance` / `projectileDistance` from the config tab (input, else placeholder).
    pub melee_distance: Option<f64>,
    pub projectile_distance: Option<f64>,
    pub character_level: u32,
    pub shared_stat_map: &'d BTreeMap<String, RawStatMapEntry>,
    pub game_constants: &'d Value,
    pub minions: &'d BTreeMap<String, pob_data::raw::RawMonster>,
    /// The build's spectres, for skills with an empty minion list (Raise Spectre).
    pub spectres: &'d [String],
    /// `misc.json`: the monster tables minions' damage comes from.
    pub misc: &'d Value,
    /// The Iron Mass is equipped (its skeletons use the player's main hand weapon).
    pub iron_mass: bool,
    /// The build's items and item sets, for minions with their own item set.
    pub items: Option<&'d pob_build::model::ItemsSection>,
    /// The items the skill's actor has equipped, for mods with conditions on them.
    pub equipped: Option<&'d crate::items::ItemList>,
}

/// PoB's `calcs.createActiveSkill`: the active effect with the supports that can apply, for an
/// actor without weapons (see [`create_active_skill_for`]).
pub fn create_active_skill<'a>(
    active: SkillEffect<'a>,
    supports: &[SkillEffect<'a>],
) -> ActiveSkill<'a> {
    create_active_skill_for(active, supports, &SkillActor::default())
}

/// PoB's `calcs.createActiveSkill` for an actor: supports that need a weapon type check the
/// actor's weapons for skills granted by supports, and Varunastra's "counts as every one
/// handed weapon".
pub fn create_active_skill_for<'a>(
    active: SkillEffect<'a>,
    supports: &[SkillEffect<'a>],
    actor: &SkillActor,
) -> ActiveSkill<'a> {
    create_skill(active, supports, actor, None)
}

/// A minion's skill (PoB's `createActiveSkill` with `summonSkill`): the summoning skill's
/// supports apply when they can support the summoning skill (its types decide), but their
/// skill flags don't, and its name is in the skill's config.
pub fn create_minion_skill<'a>(
    active: SkillEffect<'a>,
    minion: &SkillActor,
    summon: &ActiveSkill<'a>,
) -> ActiveSkill<'a> {
    let summoner = Summoner {
        name: summon.effects[0].skill.name.clone(),
        skill_types: summon.skill_types,
        minion_types: summon.minion_types,
    };
    create_skill(active, &summon.support_list, minion, Some(summoner))
}

/// What a minion's skill needs from the skill that summons the minion.
struct Summoner {
    name: String,
    /// The summoning skill's types (with those its supports added) and minion types, which
    /// decide the supports (PoB's `summonSkill.skillTypes` / `minionSkillTypes`).
    skill_types: SkillTypes,
    minion_types: Option<SkillTypes>,
}

/// The items a minion with its own item set takes (PoB's `minion.itemSet` and the item set
/// part of `addMinionItems`): the set the gem chose (`wanted`), else the build's first, and
/// from it the item in each slot the minion uses. A weapon slot reads the swap slot when the
/// set uses its second weapon set, and is kept under that name.
fn minion_item_set(
    items: &pob_build::model::ItemsSection,
    wanted: Option<f64>,
    uses: &[String],
) -> Option<BTreeMap<String, pob_items::ParsedItem>> {
    let wanted = wanted.map(|w| w as u32);
    let set = wanted
        .and_then(|w| items.item_sets.iter().find(|s| s.id == w))
        .or_else(|| items.item_sets.first())?;
    let mut out = BTreeMap::new();
    for slot in uses {
        let name = if matches!(slot.as_str(), "Weapon 1" | "Weapon 2")
            && set.use_second_weapon_set == Some(true)
        {
            format!("{slot} Swap")
        } else {
            slot.clone()
        };
        let item = set.slots.get(&name).and_then(|s| items.items.get(&s.item_id));
        if let Some(item) = item {
            out.insert(name, item.clone());
        }
    }
    Some(out)
}

/// The flags a table in the skill data turns on (`baseFlags`, `addFlags`).
fn flags_on(table: &BTreeMap<String, bool>) -> impl Iterator<Item = SkillFlag> + '_ {
    table.iter().filter(|(_, on)| **on).filter_map(|(name, _)| SkillFlag::from_name(name))
}

fn create_skill<'a>(
    active: SkillEffect<'a>,
    supports: &[SkillEffect<'a>],
    actor: &SkillActor,
    summoner: Option<Summoner>,
) -> ActiveSkill<'a> {
    let summon = summoner.as_ref().map(|s| s.name.clone());
    let skill = active.skill;
    let skill_types = pob_skills::rules::skill_types(skill);
    let minion_types = pob_skills::rules::minion_types(skill);
    let mut flags = SkillFlags::from_iter(flags_on(&skill.base_flags));
    let hits = [SkillType::Attack, SkillType::Damage, SkillType::Projectile];
    if hits.into_iter().any(|t| skill_types.contains(t)) {
        flags.insert(SkillFlag::Hit);
    }
    let mut out = ActiveSkill {
        effects: vec![active],
        summon_skill_name: summon,
        summon_speed: None,
        triggered_by: None,
        info_message2: None,
        info_trigger: None,
        actor_db: None,
        mirage: None,
        support_list: Vec::new(),
        extra_skill_mods: Vec::new(),
        minion_skills: Vec::new(),
        minion_list: Vec::new(),
        skill_types,
        minion_types,
        flags,
        mod_flags: ModFlags::empty(),
        weapon1_flags: None,
        weapon2_flags: None,
        skill_part: None,
        skill_part_name: None,
        cfg: ModCfg::default(),
        mods: ModList::new(),
        skill_data: BTreeMap::new(),
        buffs: Vec::new(),
        minion: None,
        disable_reason: None,
        info_message: None,
        named_cfgs: BTreeMap::new(),
        slot_name: None,
        active_mine_count: None,
        active_stage_count: None,
        group: None,
    };
    let weapon_types: Vec<String> =
        [&actor.weapon_data1, &actor.weapon_data2].iter().filter_map(|w| w.ty.clone()).collect();
    let all_one_hand = actor.weapon_data1.counts_as_all_1h || actor.weapon_data2.counts_as_all_1h;
    let can = |out: &ActiveSkill<'_>, s: &SkillEffect<'_>| {
        // A minion's skill is checked with the summoning skill's types.
        let (skill_types, minion_types) = match &summoner {
            Some(s) => (s.skill_types, s.minion_types),
            None => (out.skill_types, out.minion_types),
        };
        let view = pob_skills::ActiveSkillView {
            effect: Some(out.effects[0].skill),
            has_gem: out.effects[0].has_gem,
            skill_types,
            minion_types,
            weapon_types: weapon_types.clone(),
            all_one_hand,
            source_from_item: out.effects[0].src_from_item,
            actor_is_not_player: actor.minion_level.is_some(),
        };
        s.skill.support == Some(true)
            && pob_skills::can_support(s.skill, s.from_item, &view, s.applies_to_granted_skills)
    };
    // Constriction (a failed imbue) stops every other support from applying.
    let supports =
        match supports.iter().find(|s| s.skill_id == "SupportConstriction" && can(&out, s)) {
            Some(constriction) => std::slice::from_ref(constriction),
            None => supports,
        };
    // PoB keeps the list as offered (`activeSkill.supportList`); a minion's skills pick theirs
    // from it.
    out.support_list = supports.to_vec();
    // Pass 1: types from compatible supports, retrying the rejected ones until none is added.
    let mut rejected: Vec<usize> = Vec::new();
    for (i, s) in supports.iter().enumerate() {
        if s.skill.support == Some(true) {
            if can(&out, s) {
                out.skill_types.insert_all(&SkillTypes::from_names(&s.skill.add_skill_types));
            }
        } else {
            rejected.push(i);
        }
    }
    loop {
        let mut added = false;
        rejected.retain(|&i| {
            let s = &supports[i];
            if can(&out, s) {
                out.skill_types.insert_all(&SkillTypes::from_names(&s.skill.add_skill_types));
                added = true;
                false
            } else {
                true
            }
        });
        if !added {
            break;
        }
    }
    // Pass 2: add every compatible support.
    for s in supports {
        if can(&out, s) {
            // A support's flags (Remote Mine's `mine`) don't go to a minion's skill.
            if out.summon_skill_name.is_none() {
                out.flags.extend(flags_on(&s.skill.add_flags));
            }
            out.effects.push(s.clone());
        }
    }
    out
}

/// PoB's `getWeaponFlags`: the mod flags a weapon gives a skill, or `None` when the skill can't
/// use it; the second value says whether the weapon type is known.
fn weapon_flags(
    weapon: &WeaponData,
    weapon_types: &[&BTreeMap<String, bool>],
) -> (Option<ModFlags>, Option<(bool, bool)>) {
    let Some(ty) = weapon.ty.as_deref() else { return (None, None) };
    let Some((one_hand, melee, flag)) = weapon_type_info(ty) else { return (None, None) };
    let info = Some((one_hand, melee));
    for types in weapon_types {
        // Hide of the Vendigo replaces the weapon type when checking which skills can be used
        // (PoB's `checkAsThoughWeaponTypes`).
        if let Some(using) = &weapon.as_though_using {
            if !using.iter().any(|(t, applies)| *applies && types.contains_key(t)) {
                return (None, info);
            }
            continue;
        }
        let all_1h = ["Claw", "Dagger", "One Handed Axe", "One Handed Mace", "One Handed Sword"]
            .iter()
            .any(|t| types.contains_key(*t));
        if !types.contains_key(ty) && !(weapon.counts_as_all_1h && all_1h) {
            return (None, info);
        }
    }
    let mut flags = ModFlags::from_name(flag).unwrap_or(ModFlags::empty());
    if weapon.counts_as_all_1h {
        flags =
            ModFlags::Axe | ModFlags::Claw | ModFlags::Dagger | ModFlags::Mace | ModFlags::Sword;
    }
    if ty != "None" {
        flags |= ModFlags::Weapon;
        flags |= if one_hand { ModFlags::Weapon1H } else { ModFlags::Weapon2H };
        flags |= if melee { ModFlags::WeaponMelee } else { ModFlags::WeaponRanged };
    }
    (Some(flags), info)
}

fn new_mod(name: &str, ty: ModType, value: impl Into<ModValue>, source: &str) -> Mod {
    Mod::new(ModName::new(name), ty, value.into()).with_source(source)
}

/// A query over a skill's mod list with the actor's mods as parent, as the actor sees it.
fn query<'q>(
    list: &'q ModList,
    ctx: &'q SkillContext<'_>,
    actor: &'q CalcActor<'q>,
) -> ModQuery<'q> {
    ModQuery::new(list).with_parent(ctx.mod_db).with_actor(actor)
}

/// The values of a `{ key, value }` list query as `(key, value)` pairs.
fn keyed(values: Vec<ModValue>) -> Vec<(String, Option<DataValue>)> {
    values
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::Data(d) => Some((d.key, d.value)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// PoB's `calcs.buildActiveSkillModList` (main mode, player or minion actor).
pub fn build_active_skill_mod_list(
    ctx: &SkillContext<'_>,
    actor: &SkillActor,
    skill: &mut ActiveSkill<'_>,
) {
    let calc_actor =
        CalcActor { items: ctx.equipped, ..CalcActor::player(ctx.mod_db, ctx.enemy_db) };
    let ca = &calc_actor;
    let active = skill.effects[0].clone();
    let granted = active.skill;
    let flags = &mut skill.flags;
    for (on, flag) in [
        (ctx.mode_buffs, SkillFlag::Buffs),
        (ctx.mode_combat, SkillFlag::Combat),
        (ctx.mode_effective, SkillFlag::Effective),
    ] {
        if on {
            flags.insert(flag);
        }
    }
    // Skill parts.
    if granted.parts.len() > 1 {
        let part = active.skill_part.unwrap_or(1).min(granted.parts.len());
        skill.skill_part = Some(part);
        if let Some(Value::Object(p)) = granted.parts.get(part - 1) {
            for (k, v) in p {
                if let (Value::Bool(on), Some(flag)) = (v, SkillFlag::from_name(k)) {
                    flags.set(flag, *on);
                }
            }
            skill.skill_part_name = p.get("name").and_then(Value::as_str).map(String::from);
        }
        flags.insert(SkillFlag::MultiPart);
    }
    let has = |t: SkillType| skill.skill_types.contains(t);
    // A minion's skill doesn't check the weapons it needs.
    let summon = skill.summon_skill_name.is_some();
    if (has(SkillType::RequiresShield) || flags.contains(SkillFlag::ShieldAttack))
        && !summon
        && actor.weapon2_type.as_deref() != Some("Shield")
    {
        flags.insert(SkillFlag::Disable);
        skill.disable_reason = Some("This skill requires a Shield".into());
    }
    if has(SkillType::RequiresStaff) && !summon && actor.weapon1_type.as_deref() != Some("Staff") {
        flags.insert(SkillFlag::Disable);
        skill.disable_reason = Some("This skill requires a Staff".into());
    }
    if flags.contains(SkillFlag::ShieldAttack) {
        flags.insert(SkillFlag::Weapon2Attack);
        skill.weapon2_flags = Some(ModFlags::empty());
    } else {
        // PoB's `{ activeGrantedEffect.weaponTypes }` plus each support's: a skill without
        // weapon types leaves the first slot empty, so the supports' lists move up.
        let mut weapon_types: Vec<&BTreeMap<String, bool>> = Vec::new();
        if !granted.weapon_types.is_empty() {
            weapon_types.push(&granted.weapon_types);
        }
        for e in &skill.effects {
            if e.skill.support == Some(true) && !e.skill.weapon_types.is_empty() {
                weapon_types.push(&e.skill.weapon_types);
            }
        }
        let attack = flags.contains(SkillFlag::Attack) || flags.contains(SkillFlag::DotFromAttack);
        let (mut w1, mut w1_info) = if flags.contains(SkillFlag::ForceOffHand) {
            (None, None)
        } else {
            weapon_flags(&actor.weapon_data1, &weapon_types)
        };
        if w1.is_none() && summon {
            // "Minion skills seem to ignore weapon types": they attack as unarmed.
            let unarmed = WeaponData { ty: Some("None".into()), ..WeaponData::default() };
            (w1, w1_info) = weapon_flags(&unarmed, &[]);
        }
        if let Some(w) = w1 {
            if attack {
                skill.weapon1_flags = Some(w);
                flags.insert(SkillFlag::Weapon1Attack);
                let melee = w1_info.is_some_and(|(_, m)| m);
                if melee && flags.contains(SkillFlag::Melee) {
                    flags.remove(SkillFlag::Projectile);
                } else if !melee && flags.contains(SkillFlag::Projectile) {
                    flags.remove(SkillFlag::Melee);
                }
            }
        } else if (has(SkillType::DualWieldOnly)
            || flags.contains(SkillFlag::ForceMainHand)
            || w1_info.is_some())
            && !summon
        {
            flags.insert(SkillFlag::Disable);
            skill.disable_reason = Some("Main Hand weapon is not usable with this skill".into());
        }
        if !flags.contains(SkillFlag::ForceMainHand) {
            let (mut w2, mut w2_info) = weapon_flags(&actor.weapon_data2, &weapon_types);
            // With Hide of the Vendigo the main hand alone decides which skills can be used: an
            // unarmed off hand (Hollow Palm Technique) attacks with any skill the main hand can.
            if w2.is_none()
                && w1.is_some()
                && actor.weapon_data1.as_though_using.is_some()
                && actor.weapon_data2.ty.as_deref() == Some("None")
                && !has(SkillType::DualWieldOnly)
            {
                (w2, w2_info) = weapon_flags(&actor.weapon_data2, &[]);
            }
            if let Some(w) = w2 {
                let same_type = actor.weapon_data1.ty == actor.weapon_data2.ty;
                if has(SkillType::DualWieldRequiresDifferentTypes)
                    && same_type
                    && !(actor.weapon_data1.counts_as_all_1h || actor.weapon_data2.counts_as_all_1h)
                {
                    flags.insert(SkillFlag::Disable);
                    skill
                        .disable_reason
                        .get_or_insert_with(|| "Weapon Types Need to be Different".into());
                } else if attack {
                    skill.weapon2_flags = Some(w);
                    flags.insert(SkillFlag::Weapon2Attack);
                }
            } else if (has(SkillType::DualWieldOnly) || w2_info.is_some()) && !summon {
                flags.insert(SkillFlag::Disable);
                skill
                    .disable_reason
                    .get_or_insert_with(|| "Off Hand weapon is not usable with this skill".into());
            } else if flags.contains(SkillFlag::Disable) {
                skill.disable_reason = Some("No usable weapon equipped".into());
            }
        }
        if flags.contains(SkillFlag::Attack)
            && flags.contains(SkillFlag::Weapon1Attack)
            && flags.contains(SkillFlag::Weapon2Attack)
        {
            flags.insert(SkillFlag::BothWeaponAttack);
        }
    }
    // Skill flags from stats (`skillFlag` in the stat map).
    let level = pob_skills::rules::validate_level(active.level, granted, None);
    let inst = SkillInstance {
        skill_id: &active.skill_id,
        skill: granted,
        level,
        quality: active.quality,
        actor_level: actor.minion_level.map(f64::from),
    };
    for (stat, value) in crate::skill_stats::instance_stats(&inst, ctx.game_constants) {
        let entry = granted.stat_map.get(&stat).or_else(|| ctx.shared_stat_map.get(&stat));
        if value != 0.0
            && let Some(name) = entry.and_then(|e| e.skill_flag.as_ref())
            && let Some(flag) = SkillFlag::from_name(name)
        {
            flags.insert(flag);
        }
    }
    // Mod flags.
    let mut mod_flags = ModFlags::empty();
    if flags.contains(SkillFlag::Hit) {
        mod_flags |= ModFlags::Hit;
    }
    if flags.contains(SkillFlag::Attack) {
        mod_flags |= ModFlags::Attack;
    } else {
        mod_flags |= ModFlags::Cast;
        if flags.contains(SkillFlag::Spell) {
            mod_flags |= ModFlags::Spell;
        }
    }
    if flags.contains(SkillFlag::Melee) {
        mod_flags |= ModFlags::Melee;
    } else if flags.contains(SkillFlag::Projectile) {
        mod_flags |= ModFlags::Projectile;
        flags.insert(SkillFlag::Chaining);
    }
    if flags.contains(SkillFlag::Area) {
        mod_flags |= ModFlags::Area;
    }
    // Keyword flags.
    let mut kw = KeywordFlags::empty();
    if flags.contains(SkillFlag::Hit) {
        kw |= KeywordFlags::Hit;
    }
    for (t, k) in [
        (SkillType::Aura, KeywordFlags::Aura),
        (SkillType::AppliesCurse, KeywordFlags::Curse),
        (SkillType::Warcry, KeywordFlags::Warcry),
        (SkillType::Movement, KeywordFlags::Movement),
        (SkillType::Vaal, KeywordFlags::Vaal),
        (SkillType::Lightning, KeywordFlags::Lightning),
        (SkillType::Cold, KeywordFlags::Cold),
        (SkillType::Fire, KeywordFlags::Fire),
        (SkillType::Chaos, KeywordFlags::Chaos),
        (SkillType::Physical, KeywordFlags::Physical),
    ] {
        if skill.skill_types.contains(t) {
            kw |= k;
        }
    }
    if flags.contains(SkillFlag::Weapon1Attack)
        && skill.weapon1_flags.is_some_and(|w| w.contains(ModFlags::Bow))
    {
        kw |= KeywordFlags::Bow;
    }
    if flags.contains(SkillFlag::Brand) {
        kw |= KeywordFlags::Brand;
    }
    if flags.contains(SkillFlag::Arrow) {
        kw |= KeywordFlags::Arrow;
    }
    if flags.contains(SkillFlag::Totem) {
        kw |= KeywordFlags::Totem;
    } else if flags.contains(SkillFlag::Trap) {
        kw |= KeywordFlags::Trap;
    } else if flags.contains(SkillFlag::Mine) {
        kw |= KeywordFlags::Mine;
    } else if !skill.skill_types.contains(SkillType::Triggered) {
        flags.insert(SkillFlag::SelfCast);
    }
    if skill.skill_types.contains(SkillType::Attack) {
        kw |= KeywordFlags::Attack;
    }
    if skill.skill_types.contains(SkillType::Spell) && !flags.contains(SkillFlag::Cast) {
        kw |= KeywordFlags::Spell;
    }
    let range =
        if flags.contains(SkillFlag::Melee) { ctx.melee_distance } else { ctx.projectile_distance };
    let weapon = skill.weapon1_flags.or(skill.weapon2_flags).unwrap_or(ModFlags::empty());
    skill.mod_flags = mod_flags;
    skill.cfg = ModCfg {
        flags: mod_flags | weapon,
        keyword_flags: kw,
        skill_name: Some(granted.name.strip_prefix("Vaal ").unwrap_or(&granted.name).to_string()),
        summon_skill_name: skill.summon_skill_name.clone(),
        skill_types: Some(skill.skill_types),
        skill_id: Some(active.skill_id.clone()),
        skill_part: skill.skill_part.map(|p| p as u32),
        skill_dist: if ctx.mode_effective { range } else { None },
        skill_gem: active.gem.clone(),
        slot_name: skill.slot_name.clone().or_else(|| active.slot_name.clone()),
        socket_color: active.socket_color.clone(),
        socket_num: active.socket_num,
        ..ModCfg::default()
    };
    // The skill's mod list, with the actor's mods as parent.
    let query_flag = |list: &ModList, name: &str, cfg: Option<&ModCfg>| {
        query(list, ctx, ca).flag(cfg, &[ModName::new(name)])
    };
    // Curses an item triggers stay enabled under Gruthkul's Pelt's "Your spells are disabled"
    // (PoB's `curseApplicationSkill`).
    let src = &skill.effects[0];
    let curse_application = src.src_from_item
        && flags.contains(SkillFlag::Curse)
        && src.src_no_supports
        && src.src_triggered;
    if query_flag(&skill.mods, "DisableSkill", Some(&skill.cfg))
        && !(query_flag(&skill.mods, "EnableSkill", Some(&skill.cfg))
            || (curse_application && query_flag(&skill.mods, "ForceEnableCurseApplication", None)))
    {
        flags.insert(SkillFlag::Disable);
        skill.disable_reason = Some("Skills of this type are disabled".into());
    }
    if flags.contains(SkillFlag::Disable) {
        *flags = SkillFlags::EMPTY;
        flags.insert(SkillFlag::Disable);
        return;
    }
    // A minion's damage correction for attacks (PoB's `damageFixup`).
    if let Some(fixup) = actor.minion_damage_fixup {
        let attack = |name: &str, value: f64| {
            new_mod(name, ModType::More, value, "Damage Fixup").with_flags(ModFlags::Attack)
        };
        skill.mods.add_mod(attack("Damage", -100.0 * fixup));
        skill.mods.add_mod(attack("Speed", 100.0 * fixup));
    }
    // Support mods.
    for e in skill.effects.iter().skip(1) {
        let inst = SkillInstance {
            skill_id: &e.skill_id,
            skill: e.skill,
            level: e.level,
            quality: e.quality,
            actor_level: None,
        };
        skill.mods.add_list(merge_skill_instance_mods_with(
            &inst,
            ctx.shared_stat_map,
            ctx.game_constants,
            &[],
        ));
        let lvl = pob_skills::rules::validate_level(e.level, e.skill, None);
        if let Some(l) = e.skill.levels.iter().find(|l| l.level == lvl) {
            let source = format!("Skill:{}", e.skill_id);
            if let Some(m) = l.mana_multiplier {
                skill.mods.add_mod(new_mod("SupportManaMultiplier", ModType::More, m, &source));
            }
            if let Some(p) = l.mana_reservation_percent {
                skill.skill_data.insert(Key::ManaReservationPercent, DataValue::Number(p));
            }
            if let Some(p) = l.pvp_damage_multiplier {
                skill.mods.add_mod(new_mod("PvpDamageMultiplier", ModType::More, p, &source));
            }
            if let Some(u) = l.stored_uses {
                skill.skill_data.insert(Key::StoredUses, DataValue::Number(u));
            }
            if let Some(v) = l.vaal_stored_uses {
                // PoB's `storedUses or 0 + vaalStoredUses` keeps any earlier value.
                skill.skill_data.entry(Key::StoredUses).or_insert(DataValue::Number(v));
            }
        }
    }
    // The support that triggers the skill (PoB's `triggeredBy`); a second one disables it.
    let triggers: Vec<usize> = skill
        .effects
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, e)| e.skill.is_trigger == Some(true))
        .map(|(i, _)| i)
        .collect();
    for i in triggers {
        if flags.contains(SkillFlag::Disable) {
            break;
        }
        if skill.triggered_by.is_some() {
            flags.insert(SkillFlag::Disable);
            skill.disable_reason = Some("This skill is supported by more than one trigger".into());
        } else {
            skill.triggered_by = Some(i);
        }
    }
    let gem_level = active.src_level.unwrap_or(active.level);
    let gem_quality = active.src_quality.unwrap_or(active.quality);
    skill.mods.add_mod(new_mod("GemLevel", ModType::Base, f64::from(gem_level), "Max Level"));
    skill.mods.add_mod(new_mod("GemQuality", ModType::Base, gem_quality, "Max Quality"));
    if active.socket_quality > 0.0 {
        let q = active.socket_quality;
        skill.mods.add_mod(new_mod("GemSocketQuality", ModType::Base, q, "Socket Quality"));
    }
    // Supports that raise the level or quality of the active skill gems they support (Empower,
    // Enhance): the skill's own mods use the raised values.
    let mut level = level;
    let mut quality = active.quality;
    let rows: Vec<(ModValue, Mod)> = query(&skill.mods, ctx, ca)
        .tabulate(Some(ModType::List), Some(&skill.cfg), &[ModName::new("SupportedGemProperty")])
        .into_iter()
        .map(|r| (r.value, r.m.clone()))
        .collect();
    let gem_is_active = active.gem.as_ref().is_some_and(|g| !g.tags.iter().any(|t| t == "support"));
    for (value, row_mod) in rows {
        let ModValue::List(list) = value else { continue };
        let ListValue::Data(data) = *list else { continue };
        if data.keyword.as_deref() != Some("grants_active_skill") || !gem_is_active {
            continue;
        }
        let amount = match data.value {
            Some(DataValue::Number(n)) => n,
            _ => 0.0,
        };
        let name = match data.key.as_str() {
            "level" => {
                level = (f64::from(level) + amount) as u32;
                "GemSupportLevel"
            }
            "quality" => {
                quality += amount;
                "GemSupportQuality"
            }
            _ => continue,
        };
        let mut m = Mod::new(ModName::new(name), ModType::Base, amount);
        m.source = row_mod.source.clone();
        m.tags = row_mod.tags.first().cloned().into_iter().collect();
        skill.mods.add_mod(m);
    }
    skill.mods.add_list(active.gem_property_mods.iter().cloned());
    // PoB's `mergeSkillInstanceMods` checks the level again (`validateGemLevel`), and the skill
    // keeps the result.
    let level = pob_skills::rules::validate_level(level, granted, None);
    skill.effects[0].level = level;
    skill.effects[0].quality = quality;
    let inst = SkillInstance { level, quality, ..inst };
    // The active skill's own mods (with extra stats from `ExtraSkillStat`).
    let extra: Vec<(String, f64)> = keyed(
        query(&skill.mods, ctx, ca).list(Some(&skill.cfg), &[ModName::new("ExtraSkillStat")]),
    )
    .into_iter()
    .filter_map(|(k, v)| match v {
        Some(DataValue::Number(n)) => Some((k, n)),
        _ => None,
    })
    .collect();
    let mods =
        merge_skill_instance_mods_with(&inst, ctx.shared_stat_map, ctx.game_constants, &extra);
    skill.mods.add_list(mods);
    let source = format!("Skill:{}", active.skill_id);
    if let Some(l) = granted.levels.iter().find(|l| l.level == level) {
        let mut data = |k: Key, v: Option<f64>| {
            if let Some(v) = v {
                skill.skill_data.insert(k, DataValue::Number(v));
            }
        };
        data(Key::CritChance, l.crit_chance);
        data(Key::AttackTime, l.attack_time);
        data(Key::AttackSpeedMultiplier, l.attack_speed_multiplier);
        data(Key::Cooldown, l.cooldown);
        data(Key::StoredUses, l.stored_uses);
        if let Some(v) = l.vaal_stored_uses {
            skill.skill_data.entry(Key::StoredUses).or_insert(DataValue::Number(v));
        }
        if let Some(v) = l.soul_prevention_duration {
            skill.skill_data.insert(Key::SoulPreventionDuration, DataValue::Number(v));
        }
        if let Some(p) = l.pvp_damage_multiplier {
            skill.mods.add_mod(new_mod("PvpDamageMultiplier", ModType::More, p, &source));
        }
        if flags.contains(SkillFlag::Totem)
            && let Some(r) = l.level_requirement
        {
            skill.skill_data.insert(Key::TotemLevel, DataValue::Number(f64::from(r)));
        }
    }
    // Extra mods from other sources (`ExtraSkillMod`).
    let extra_mods: Vec<Mod> = query(&skill.mods, ctx, ca)
        .list(Some(&skill.cfg), &[ModName::new("ExtraSkillMod")])
        .into_iter()
        .filter_map(|v| match v {
            ModValue::List(l) => match *l {
                ListValue::Mod(p) => Some(*p.inner),
                _ => None,
            },
            _ => None,
        })
        .collect();
    skill.extra_skill_mods = extra_mods.clone();
    skill.mods.add_list(extra_mods);
    // Active mines: the count chosen for the gem (the enemy's `ActiveMineCount` multiplier is
    // set by setup, which owns the enemy).
    if flags.contains(SkillFlag::Mine) {
        skill.active_mine_count = active.mine_count;
        if let Some(n) = active.mine_count.filter(|n| *n > 0.0) {
            skill.mods.add_mod(new_mod("Multiplier:ActiveMineCount", ModType::Base, n, "Base"));
        }
    }
    // Stages.
    let base = granted.name.replace(char::is_whitespace, "");
    let sum = |list: &ModList, cfg: &ModCfg, name: &str| {
        query(list, ctx, ca).sum(ModType::Base, Some(cfg), &[ModName::new(name)])
    };
    let limit = sum(&skill.mods, &skill.cfg, &format!("Multiplier:{base}MaxStages"));
    if limit > 0.0 {
        skill.skill_data.insert(Key::StagesMax, DataValue::Number(limit));
        flags.insert(SkillFlag::MultiStage);
        let min_stage =
            1.0 + sum(&skill.mods, &skill.cfg, &format!("Multiplier:{base}MinimumStage"));
        // The stage count chosen for the gem, else the maximum.
        let count = active.stage_count.unwrap_or(limit).max(min_stage);
        if count > 0.0 {
            skill.mods.add_mod(new_mod(
                &format!("Multiplier:{base}Stage"),
                ModType::Base,
                limit.min(count),
                "Base",
            ));
            skill.mods.add_mod(new_mod(
                &format!("Multiplier:{base}StageAfterFirst"),
                ModType::Base,
                (limit - 1.0).min(count - 1.0),
                "Base",
            ));
            // PoB keeps the stages after the first (`activeStageCount`).
            skill.active_stage_count = Some(count - 1.0);
        }
    }
    // Skill data from the player's mods, then the skill's.
    let db_data = keyed(
        ModQuery::new(ctx.player_db)
            .with_actor(ca)
            .list(Some(&skill.cfg), &[ModName::new("SkillData")]),
    );
    let own_data = keyed(
        ModQuery::new(&skill.mods)
            .with_actor(ca)
            .list(Some(&skill.cfg), &[ModName::new("SkillData")]),
    );
    for (k, v) in db_data.into_iter().chain(own_data) {
        // A key that isn't in the enum is one that neither PoB's code nor ours reads.
        let Some(k) = Key::from_name(&k) else { continue };
        match v {
            Some(v) => skill.skill_data.insert(k, v),
            None => skill.skill_data.remove(&k),
        };
    }
    // The minion.
    let mut minion_list: Vec<String> = match &granted.minion_list {
        Some(list) if !list.is_empty() => list.clone(),
        // An empty list (Raise Spectre) means the build's spectres.
        Some(_) => ctx.spectres.to_vec(),
        None => Vec::new(),
    };
    let mut support_level: BTreeMap<String, u32> = BTreeMap::new();
    for e in skill.effects.iter().skip(1) {
        for m in &e.skill.add_minion_list {
            if !minion_list.contains(m) {
                let lvl = e
                    .skill
                    .levels
                    .iter()
                    .find(|l| l.level == e.level)
                    .and_then(|l| l.level_requirement);
                if let Some(l) = lvl {
                    support_level.insert(m.clone(), l);
                }
                minion_list.push(m.clone());
            }
        }
    }
    skill.minion_list = minion_list.clone();
    if !minion_list.is_empty() && actor.minion_level.is_none() {
        let ty = active
            .skill_minion
            .as_ref()
            .filter(|m| minion_list.contains(m))
            .cloned()
            .unwrap_or_else(|| minion_list[0].clone());
        if ctx.minions.contains_key(&ty) {
            flags.insert(SkillFlag::HaveMinion);
            let num = |k: Key| match skill.skill_data.get(&k) {
                Some(DataValue::Number(n)) => Some(*n),
                Some(DataValue::Bool(true)) => Some(1.0),
                _ => None,
            };
            let req = granted
                .levels
                .iter()
                .find(|l| l.level == level)
                .and_then(|l| l.level_requirement)
                .map(f64::from);
            let lvl = if num(Key::MinionLevelIsEnemyLevel).is_some() {
                ctx.enemy_level
            } else if num(Key::MinionLevelIsPlayerLevel).is_some() {
                f64::from(ctx.character_level)
                    .min(num(Key::MinionLevelIsPlayerLevel).unwrap_or(100.0))
            } else {
                support_level
                    .get(&ty)
                    .map(|l| f64::from(*l))
                    .or(num(Key::MinionLevel))
                    .or(req)
                    .unwrap_or(1.0)
            };
            let level = lvl.clamp(1.0, 100.0);
            let data = &ctx.minions[&ty];
            let hostile = data.hostile == Some(true);
            let is_spectre = granted.minion_list.as_ref().is_some_and(Vec::is_empty);
            let life_table = if hostile {
                "monsterLifeTable"
            } else {
                match data.life_scaling.as_deref() {
                    Some("AltLife1") => "monsterLifeTable2",
                    Some("AltLife2") => "monsterLifeTable3",
                    _ if is_spectre => "monsterLifeTable",
                    _ => "monsterAllyLifeTable",
                }
            };
            // Its own weapon: the monster's attack, scaled by the monster damage table.
            let attack_time = data.attack_time.unwrap_or(1.0);
            let table =
                if is_spectre || hostile { "monsterDamageTable" } else { "monsterAllyDamageTable" };
            let base = ctx.misc[table][(level as usize).saturating_sub(1)].as_f64().unwrap_or(0.0);
            let mut damage = base * data.damage.unwrap_or(0.0);
            if data.base_damage_ignores_attack_speed != Some(true) {
                damage *= attack_time;
            }
            let round = |x: f64| (x + 0.5).floor();
            let spread = data.damage_spread.unwrap_or(0.0);
            let uses_player_weapon = (num(Key::MinionUseBowAndQuiver).is_some()
                && actor.weapon_data1.ty.as_deref() == Some("Bow"))
                || num(Key::MinionUseMainHandWeapon).is_some()
                || (ctx.iron_mass && ty == "RaisedSkeleton");
            let mut weapon_data1 = if uses_player_weapon {
                actor.weapon_data1.clone()
            } else {
                WeaponData {
                    ty: Some(data.weapon_type1.clone().unwrap_or_else(|| "None".into())),
                    values: BTreeMap::from([
                        ("AttackRate".into(), 1.0 / attack_time),
                        ("CritChance".into(), 5.0),
                        ("PhysicalMin".into(), round(damage * (1.0 - spread))),
                        ("PhysicalMax".into(), round(damage * (1.0 + spread))),
                        ("range".into(), data.attack_range.unwrap_or(0.0)),
                    ]),
                    ..WeaponData::default()
                }
            };
            let mut weapon_data2 = WeaponData::default();
            // A minion with its own item set (Animate Guardian, Animate Weapon) takes the gem's
            // chosen set, else the first one.
            let uses: Vec<String> = granted
                .minion_uses
                .iter()
                .filter(|(_, v)| !matches!(v, Value::Null | Value::Bool(false)))
                .map(|(k, _)| k.clone())
                .collect();
            let item_set = match (granted.minion_has_item_set, ctx.items) {
                (Some(true), Some(items)) => {
                    minion_item_set(items, active.skill_minion_item_set, &uses)
                }
                _ => None,
            };
            // The weapons of the slots it uses: from its item set (only an item there with
            // weapon data replaces its own attack), else the player's.
            for (slot, hand, weapon, player) in [
                ("Weapon 1", 0, &mut weapon_data1, &actor.weapon_data1),
                ("Weapon 2", 1, &mut weapon_data2, &actor.weapon_data2),
            ] {
                if !uses.iter().any(|s| s == slot) {
                    continue;
                }
                match &item_set {
                    Some(set_items) => {
                        let item =
                            set_items.get(slot).or_else(|| set_items.get(&format!("{slot} Swap")));
                        let data = item.and_then(|i| i.mods.as_ref()?.weapon_data.get(hand));
                        if let Some(data) = data {
                            *weapon = crate::items::weapon_data(data);
                        }
                    }
                    None => *weapon = player.clone(),
                }
            }
            let parent_rate = actor.weapon_data1.values.get("AttackRate").copied().unwrap_or(0.0);
            if !is_spectre
                && parent_rate > 0.0
                && query(&skill.mods, ctx, ca).flag(
                    Some(&skill.cfg),
                    &[ModName::new("NonSpectreMinionsUseParentMainHandAttackTime")],
                )
            {
                weapon_data1.values.insert("AttackRate".into(), parent_rate);
            }
            skill.minion = Some(SkillMinion {
                ty,
                level,
                hostile,
                is_spectre,
                life_table,
                uses,
                set_items: item_set,
                weapon_data1,
                weapon_data2,
            });
        }
    }
    // Buffs: mods with a `GlobalEffect` tag leave the skill's list for a buff.
    let mut kept = Vec::new();
    let cond_query = skill.mods.clone();
    let data_true = |data: &BTreeMap<Key, DataValue>, k: Key| {
        !matches!(data.get(&k), None | Some(DataValue::Bool(false)))
    };
    let skill_source = format!("Skill:{}", active.skill_id);
    for m in std::mem::take(&mut skill.mods.mods) {
        let tag = m.tags.iter().find_map(|t| match t {
            Tag::GlobalEffect { .. } => Some(t.clone()),
            _ => None,
        });
        let Some(Tag::GlobalEffect {
            effect_type: ty,
            effect_name: name,
            mod_cond: cond,
            effect_cond,
            effect_stack_var,
            effect_stack_limit,
            allow_totem_buff,
            apply_not_player,
            apply_minions,
            ..
        }) = tag
        else {
            kept.push(m);
            continue;
        };
        if let Some(c) = cond
            && !query(&cond_query, ctx, ca).get_condition(c, Some(&skill.cfg), false)
        {
            continue;
        }
        let name = name.unwrap_or_else(|| granted.name.clone());
        let pos = skill.buffs.iter().position(|b| b.ty == ty && b.name == name);
        let buff = match pos {
            Some(i) => &mut skill.buffs[i],
            None => {
                let mut buff = SkillBuff {
                    ty,
                    name,
                    cond: effect_cond,
                    stack_var: effect_stack_var,
                    stack_limit: effect_stack_limit,
                    allow_totem_buff,
                    apply_not_player,
                    apply_minions,
                    ..SkillBuff::default()
                };
                // A buff made from the skill's own mod takes the skill's buff settings.
                if m.source.to_string() == skill_source {
                    let data = &skill.skill_data;
                    buff.active_skill_buff = true;
                    buff.apply_not_player |= data_true(data, Key::BuffNotPlayer);
                    buff.apply_minions |= data_true(data, Key::BuffMinions);
                    buff.apply_allies = data_true(data, Key::BuffAllies);
                    buff.allow_totem_buff = data_true(data, Key::AllowTotemBuff);
                }
                skill.buffs.push(buff);
                skill.buffs.last_mut().expect("just pushed")
            }
        };
        let merge = buff
            .mods
            .iter_mut()
            .find(|d| m.same_params(d) && matches!(d.ty, Some(ModType::Base | ModType::Inc)));
        match merge {
            Some(d) => {
                if let (ModValue::Number(a), ModValue::Number(b)) = (&mut d.value, &m.value) {
                    *a += *b;
                }
            }
            None => buff.mods.push(m),
        }
    }
    skill.mods.mods = kept;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hide of the Vendigo: the skill check uses the "as though using" types instead of the
    /// weapon's own type (PoB 2.69.0's `getWeaponFlags`).
    #[test]
    fn as_though_using_replaces_the_weapon_type() {
        let mut claw = WeaponData { ty: Some("Claw".into()), ..WeaponData::default() };
        let claw_skill = BTreeMap::from([("Claw".to_string(), true)]);
        let staff_skill = BTreeMap::from([("Staff".to_string(), true)]);
        assert!(weapon_flags(&claw, &[&claw_skill]).0.is_some());
        assert!(weapon_flags(&claw, &[&staff_skill]).0.is_none());
        claw.as_though_using = Some(BTreeMap::from([("Staff".to_string(), true)]));
        assert!(weapon_flags(&claw, &[&staff_skill]).0.is_some());
        // The claw's own type no longer counts.
        assert!(weapon_flags(&claw, &[&claw_skill]).0.is_none());
    }
}
