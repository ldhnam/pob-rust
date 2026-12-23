//! The calculation environment (PoB's `env`): the player and the enemy, and how the build is
//! being calculated.

use std::collections::BTreeMap;

use pob_build::model::ConfigValue;
use pob_mods::{ActorRef, ModCfg, ModDb, ModQuery};
use pob_types::StatKey;

use crate::active_skill::{ActiveSkill, SkillActor};

/// One value of an output table: PoB's outputs are numbers, booleans, and a few strings (an
/// unmet requirement in red, "Cannot fork").
#[derive(Debug, Clone, PartialEq)]
pub enum OutputValue {
    Num(f64),
    Bool(bool),
    Str(String),
}

/// An actor's calculated stats by name (PoB's `actor.output`).
pub type Output = BTreeMap<String, OutputValue>;

/// A player, enemy or minion (PoB's `actor`): its mod database, level and calculated stats.
#[derive(Debug, Clone, Default)]
pub struct Actor {
    pub mod_db: ModDb,
    pub level: u32,
    pub output: Output,
    /// Each hand's results for attacks (PoB's `output.MainHand` and `output.OffHand`), merged
    /// into `output` afterwards.
    pub hands: [Output; 2],
    /// Melee physical damage from Strength (PoB's `actor.strDmgBonus`).
    pub str_dmg_bonus: f64,
    /// The actor's skills that reserve life or mana and grant buffs, for the stats that read
    /// them (PoB's `GetStat` cases for `ManaReservedPercent` and `LifeReservedPercent`).
    pub reserving_skills: Vec<ReservingSkill>,
    /// Which of the actor's `EnemyModifier` mods (by position in their list) have gone to its
    /// enemy (PoB's `actor.appliedEnemyModifiers`).
    pub applied_enemy_mods: std::collections::BTreeSet<usize>,
    /// The party tab's members, for the player (PoB's `player.partyMembers`): tags with
    /// `actor = "partyMembers"` read them. `Rc` shares the one copy the environment keeps.
    pub party: Option<std::rc::Rc<crate::party::Party>>,
    /// The actor's equipped items, for tags with conditions on them ("if Corrupted"). `None`
    /// for an actor that can't have any (the enemy).
    pub items: Option<std::rc::Rc<crate::items::ItemList>>,
}

/// A skill that reserves life or mana and grants buffs: its buffs' names and what it reserves
/// (`ManaReservedBase`, `LifeReservedBase`).
#[derive(Debug, Clone, Default)]
pub struct ReservingSkill {
    pub buff_names: Vec<String>,
    pub mana_base: f64,
    pub life_base: f64,
}

impl Actor {
    /// A number in the output table (0 if unset).
    pub fn out(&self, name: &str) -> f64 {
        match self.output.get(name) {
            Some(OutputValue::Num(n)) => *n,
            Some(OutputValue::Bool(b)) => f64::from(u8::from(*b)),
            Some(OutputValue::Str(_)) | None => 0.0,
        }
    }

    /// A number in the output table, or `None` when unset (PoB's `output[name]` being nil).
    pub fn get(&self, name: &str) -> Option<f64> {
        match self.output.get(name) {
            Some(OutputValue::Num(n)) => Some(*n),
            _ => None,
        }
    }

    /// Whether an output is set and not `false`: Lua's truth test, where 0 counts as true.
    pub fn truthy(&self, name: &str) -> bool {
        !matches!(self.output.get(name), None | Some(OutputValue::Bool(false)))
    }

    pub fn set(&mut self, name: &str, value: f64) {
        self.output.insert(name.to_string(), OutputValue::Num(value));
    }

    pub fn set_bool(&mut self, name: &str, value: bool) {
        self.output.insert(name.to_string(), OutputValue::Bool(value));
    }

    pub fn set_str(&mut self, name: &str, value: &str) {
        self.output.insert(name.to_string(), OutputValue::Str(value.to_string()));
    }

    /// Sets a condition in the actor's mod database (PoB's `modDB.conditions[name]`).
    pub fn cond(&mut self, name: &str, value: bool) {
        self.mod_db.conditions.insert(name.into(), value);
    }
}

/// Which of PoB's calculations this is: the main one (sidebar, `MAIN`), the Calcs tab's
/// (`CALCS`), which uses the tab's own socket group, skill choices and buff mode, or a side
/// calculation (`CALCULATOR`: mirages here), which builds no breakdowns and calculates a skill
/// again whenever it reads one from the skill cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CalcMode {
    #[default]
    Main,
    Calcs,
    Calculator,
}

/// Changes a calculation makes to the build without changing it (PoB's `override`), for the
/// misc calculator: node power, item and passive comparisons. Calculations a calculation
/// starts (skill cache, mirages, full DPS) keep it.
#[derive(Debug, Clone, Default)]
pub struct CalcOverride {
    /// Conditions set on the player.
    pub conditions: Vec<String>,
    /// Passive nodes allocated or unallocated, by id.
    pub add_nodes: std::collections::BTreeSet<u32>,
    pub remove_nodes: std::collections::BTreeSet<u32>,
    /// A passive granted by an item or a skill (an anoint, for example), taken away. It's
    /// separate from `remove_nodes`, which leaves granted passives alone: PoB puts nodes in
    /// `removeNodes` to unallocate them, but node ids to take granted ones away.
    pub remove_granted: Option<u32>,
    /// The effect an added mastery node takes, by node id (PoB adds a copy of the node with
    /// the effect's lines).
    pub mastery_effects: std::collections::BTreeMap<u32, u32>,
    /// The mods of one more passive that isn't on the tree (the timeless jewel search weighs
    /// what a jewel can give with it).
    pub extra_passive: Vec<pob_mods::Mod>,
    /// An item in place of a slot's, or `None` to empty the slot (PoB's `repSlotName` and
    /// `repItem`).
    pub rep_slot: Option<(String, Option<pob_items::ParsedItem>)>,
    /// The passive tree to use instead of the build's (PoB's `override.spec`), when the item
    /// in `rep_slot` is a jewel that changes the tree. `Rc` is a shared pointer, so copying
    /// the override doesn't copy the tree.
    pub spec: Option<std::rc::Rc<crate::tree::JewelSpec>>,
    /// A flask or tincture switched on, or off if it's on (PoB's `toggleFlask` and
    /// `toggleTincture`). It needn't be in a slot.
    pub toggle_flask: Option<pob_items::ParsedItem>,
    /// The granted skills and explosion sources the socket groups were made from. PoB makes
    /// the groups for them only in its main calculation, so a calculation with an override
    /// keeps the build's groups: a node or item that grants a skill adds none.
    pub base_groups: Option<std::rc::Rc<GrantedGroups>>,
    /// A gem put into a socket group (PoB's gem sort, which changes the group's gem list in
    /// place before calculating: `GemSelectControl:CalcOutputWithThisGem`).
    pub gem: Option<GemOverride>,
    /// A socket group or a gem of another build, added to the build's (the Compare tab's power
    /// report). It comes after the granted groups, so the main group keeps its place.
    pub added: Option<AddedSkill>,
}

/// What [`CalcOverride::added`] adds.
#[derive(Debug, Clone)]
pub enum AddedSkill {
    /// A group, with what is known about it when an item or a passive grants it.
    Group(Box<pob_build::model::Group>, crate::skills::GroupFlags),
    /// A gem at the end of the main socket group.
    Gem(Box<pob_build::model::Gem>),
}

/// A gem in a socket group's slot for one calculation. In a slot that holds a gem, the gem
/// takes the new gem's data and level and keeps the rest (quality, count, enabled boxes), as
/// PoB does; past the last gem, a new gem is added.
#[derive(Debug, Clone, PartialEq)]
pub struct GemOverride {
    /// The group's place in the groups in use (the build's, then the granted ones), from 0.
    pub group: usize,
    /// The gem's place in the group, from 0.
    pub index: usize,
    pub gem_id: String,
    pub level: u32,
    /// The quality of a new gem (PoB's default gem quality).
    pub quality: f64,
}

/// The skills granted by passives, items and the config tab, and the explosion sources, that
/// a calculation made socket groups for.
#[derive(Debug, Clone, Default)]
pub struct GrantedGroups {
    pub skills: Vec<crate::skills::GrantedSkill>,
    pub explode_sources: Vec<String>,
}

/// The Calcs tab's inputs (PoB's `calcsTab.input`, saved under `<Calcs>`).
#[derive(Debug, Clone, PartialEq)]
pub struct CalcsInput {
    /// The socket group the tab shows, counted from 1.
    pub skill_number: usize,
    /// `EFFECTIVE`, `COMBAT`, `BUFFED` or `UNBUFFED`.
    pub buff_mode: String,
}

impl Default for CalcsInput {
    fn default() -> Self {
        CalcsInput { skill_number: 1, buff_mode: "EFFECTIVE".into() }
    }
}

impl CalcsInput {
    /// The inputs saved in a build's `<Calcs>` section, with PoB's defaults for missing ones.
    pub fn from_build(build: &pob_build::model::Build) -> CalcsInput {
        let mut out = CalcsInput::default();
        let section = build.kept_sections.iter().find(|e| e.name == "Calcs");
        for input in section.into_iter().flat_map(|s| s.elements()).filter(|e| e.name == "Input") {
            match input.attr("name") {
                Some("skill_number") => {
                    if let Some(n) = input.attr("number").and_then(|n| n.trim().parse::<f64>().ok())
                    {
                        out.skill_number = n.max(0.0) as usize;
                    }
                }
                Some("misc_buffMode") => {
                    if let Some(s) = input.attr("string") {
                        out.buff_mode = s.to_string();
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// Everything one calculation of a build works on. `'a` is the game data's lifetime: skills
/// borrow their data from it.
#[derive(Debug, Clone, Default)]
pub struct Env<'a> {
    pub player: Actor,
    pub enemy: Actor,
    /// The main skill's minion (PoB's `env.minion`), set up at the start of `perform`.
    pub minion: Option<crate::minion::Minion<'a>>,
    /// The active Animated Guardian (PoB's `guardian` in `perform`) when it isn't the main
    /// skill's minion: its mods are those of the items it wears. `guardian_is_minion` says the
    /// main skill's minion is the Guardian.
    pub guardian_db: Option<pob_mods::ModDb>,
    pub guardian_is_minion: bool,
    /// While the minion is being calculated it takes the player's place (`player`), and the
    /// player waits here as its parent (PoB's `minion.parent`); `None` otherwise.
    pub parent: Option<Box<Actor>>,
    /// The parent's main hand weapon while the minion takes the player's place (PoB's
    /// `actor.parent.weaponData1`); `None` otherwise.
    pub parent_weapon1: Option<crate::active_skill::WeaponData>,
    /// The main calculation or the Calcs tab's.
    pub mode: CalcMode,
    /// The Calcs tab's inputs (used in [`CalcMode::Calcs`]).
    pub calcs_input: CalcsInput,
    /// The enemy's level: the config tab's, else the character's (capped).
    pub enemy_level: f64,
    /// What the calculation assumes (PoB's buff mode; `EFFECTIVE` turns all three on):
    /// buffs are up, the player is in combat, and effects on the enemy apply.
    pub mode_buffs: bool,
    pub mode_combat: bool,
    pub mode_effective: bool,
    /// The character class (index into the tree's classes).
    pub class_id: u8,
    /// The passive tree's version, e.g. `3_25` (PoB's `env.spec.treeVersion`).
    pub tree_version: String,
    /// The class's base Strength, Dexterity and Intelligence (Omniscience keeps these).
    pub class_base: [f64; 3],
    /// The player's weapons and equipped weapon types.
    pub weapons: SkillActor,
    /// The active config set's inputs (PoB's `env.configInput`).
    pub config_input: BTreeMap<String, ConfigValue>,
    /// The active config set's placeholders: the values shown when an input is empty (PoB's
    /// `env.configPlaceholder`, e.g. the default enemy damage).
    pub config_placeholder: BTreeMap<String, ConfigValue>,
    /// The main skill (PoB's `env.player.mainSkill`). It is a copy of its entry in
    /// `active_skills`; the calculation works on this one.
    pub main_skill: Option<ActiveSkill<'a>>,
    /// Every active skill from the socket groups in use, with their mod lists (PoB's
    /// `env.player.activeSkillList`). Default Attack when no group gives a main skill.
    pub active_skills: Vec<ActiveSkill<'a>>,
    /// The main skill's index in `active_skills`.
    pub main_skill_index: Option<usize>,
    /// The gems' attribute requirements, each with the index in `active_skills` of the gem's
    /// skill, whose requirement multiplier applies (PoB's `env.requirementsTableGems`).
    pub gem_requirements: Vec<(crate::items::Requirement, Option<usize>)>,
    /// The names of the buffs applied to the player (PoB's `env.buffs`, guards included), of
    /// the debuffs on the enemy with their stack counts (`env.debuffs`), and of the curses in
    /// the enemy's curse slots (`env.curseSlots`), for the Calcs tab's lists.
    pub buff_names: Vec<String>,
    pub debuff_names: Vec<(String, f64)>,
    pub curse_slot_names: Vec<String>,
    /// The name of the item or gem with the highest requirement of each attribute (`Str`,
    /// `Dex`, `Int`, `Omni`); PoB's `output.Req<attr>Item`, a table there.
    pub requirement_sources: BTreeMap<String, String>,
    /// The tree's keystones by name, with their mods (PoB's `tree.keystoneMap`).
    pub keystones: std::sync::Arc<pob_build::model::Keystones>,
    /// Keystones whose mods have been merged (PoB's `env.keystonesAdded`).
    pub keystones_added: std::collections::BTreeSet<String>,
    /// The equipped items (PoB's `env.player.itemList`, flasks, tinctures, requirements). Its
    /// mod database has been merged into the player's.
    pub gear: crate::items::ItemSetup,
    /// The game's gems and skills, and the shared skill stat map, for skills perform makes
    /// itself (extra curses). Set by setup.
    pub skill_data: Option<&'a pob_skills::SkillData>,
    /// The monster data minions come from (PoB's `data.minions`). Set by setup.
    pub monsters: Option<&'a BTreeMap<String, pob_data::raw::RawMonster>>,
    pub shared_stat_map: Option<&'a BTreeMap<String, pob_data::raw::RawStatMapEntry>>,
    /// The build and load context this environment was made from, so the calculation can
    /// calculate other skills as the main skill (see [`crate::skill_cache`]). Set by setup.
    pub source: Option<crate::skill_cache::CalcSource<'a>>,
    /// The outputs of skills calculated as the main skill (PoB's `GlobalCache.cachedData` for
    /// this mode), shared by this calculation and the ones it starts.
    pub skill_cache: crate::skill_cache::SharedCache<'a>,
    /// Skills that mustn't be calculated again inside their own calculation (PoB's
    /// `env.limitedSkills`, by [`crate::skill_cache::skill_uuid`]): the cap on recursion.
    pub limited_skills: std::collections::BTreeSet<String>,
    /// PoB's `env.buildBreakdown`: breakdowns are built (the main and Calcs tab calculations,
    /// not the ones started for another skill). Some of PoB's breakdown code sets outputs.
    pub build_breakdown: bool,
    /// PoB's `skipEHP`: a calculation started for another skill skips the damage estimates
    /// and the allies' life.
    pub skip_ehp: bool,
    /// The skills whose cost the build can't pay, by PoB's output list name
    /// (`ManaCostWarningList`, `LifePercentCostPercentCostWarningList`, ...), in skill order.
    /// Set by `build_output` in the main calculation; the sidebar lists them.
    pub cost_warning_lists: BTreeMap<String, Vec<String>>,
    /// The full DPS of the skills marked "Include in Full DPS" (PoB's `SkillDPS` list and its
    /// totals). Set by `build_output`; the sidebar lists it.
    pub full_dps: crate::full_dps::FullDps,
    /// What the party tab gives (PoB's `env.partyMembers` and the tab's enemy mods). The
    /// player's `party` points at it.
    pub party: std::rc::Rc<crate::party::Party>,
    /// What the build gives to its party, collected by `perform` when this is set (PoB's
    /// `buffExports`), and the texts it ends up as.
    pub buff_exports: Option<crate::party_export::BuffExports>,
    pub party_texts: Option<pob_build::party::PartyTexts>,
    /// The changes this calculation makes to the build (PoB's `env.override`).
    pub calc_override: std::rc::Rc<CalcOverride>,
    /// PoB's `CALCULATOR` cache: what the side calculations (mirages, full DPS, the misc
    /// calculator) read and write. It lasts for one rebuild of the build's outputs, so it is
    /// shared by those calculations; reads in that mode calculate again, but for a few that
    /// reuse what is there (see [`crate::skill_cache`]).
    pub calculator_cache: crate::skill_cache::SharedCache<'a>,
    /// The main calculation's cache, for a side calculation (`skill_cache` is it otherwise).
    pub main_cache: Option<crate::skill_cache::SharedCache<'a>>,
    /// The granted skills and explosion sources this calculation made socket groups for.
    pub granted_groups: std::rc::Rc<GrantedGroups>,
    /// The passive nodes items grant (PoB's `env.grantedPassives`), which count as allocated.
    pub granted_passives: std::collections::BTreeSet<u32>,
    /// The jewels that change passives in their radius, and the unallocated passives they look at.
    pub radius_jewels:
        std::rc::Rc<(Vec<crate::tree::RadiusJewel>, std::collections::BTreeSet<u32>)>,
    /// The parent of the main skill's mods when it isn't the player's (a mirage's copy: its
    /// [`crate::active_skill::ActiveSkill::actor_db`]).
    pub skill_actor_db: Option<std::rc::Rc<ModDb>>,
}

/// An actor as mod queries see it (PoB's `modDB.actor`): its mod database, and its enemy for
/// tags that look at the enemy (`ActorCondition`, `Multiplier` with `actor = "enemy"`).
pub struct CalcActor<'e> {
    pub db: &'e ModDb,
    /// The actor's outputs, for tags that read a stat (`PerStat`, `StatThreshold`).
    pub output: Option<&'e Output>,
    pub enemy: Option<Box<CalcActor<'e>>>,
    /// A minion's parent (the player), for tags with `actor = "parent"`.
    pub parent: Option<Box<CalcActor<'e>>>,
    /// The actor's reserving skills, for `GetStat`'s reservation cases.
    pub reserving: &'e [ReservingSkill],
    /// The party tab's members, for the player.
    pub party: Option<&'e crate::party::Party>,
    /// The actor's equipped items.
    pub items: Option<&'e crate::items::ItemList>,
    /// This is the enemy, so the player is on the other side (for tags with `actor = "player"`).
    pub is_enemy: bool,
}

impl<'e> CalcActor<'e> {
    /// An actor from its mod database only (no outputs yet), linked to its enemy's database.
    pub fn player(db: &'e ModDb, enemy_db: &'e ModDb) -> CalcActor<'e> {
        let bare = |db: &'e ModDb| CalcActor {
            db,
            output: None,
            enemy: None,
            parent: None,
            reserving: &[],
            party: None,
            items: None,
            is_enemy: false,
        };
        CalcActor { enemy: Some(Box::new(bare(enemy_db))), ..bare(db) }
    }

    /// An actor with its outputs, linked to its enemy.
    pub fn of(actor: &'e Actor, enemy: &'e Actor) -> CalcActor<'e> {
        CalcActor::linked(actor, enemy, None)
    }

    /// An actor with its outputs, linked to its enemy and, for a minion, its parent.
    pub fn linked(actor: &'e Actor, enemy: &'e Actor, parent: Option<&'e Actor>) -> CalcActor<'e> {
        let plain = |a: &'e Actor| CalcActor {
            db: &a.mod_db,
            output: Some(&a.output),
            enemy: None,
            parent: None,
            reserving: &a.reserving_skills,
            party: a.party.as_deref(),
            items: a.items.as_deref(),
            is_enemy: false,
        };
        CalcActor {
            enemy: Some(Box::new(plain(enemy))),
            parent: parent.map(|p| Box::new(plain(p))),
            ..plain(actor)
        }
    }

    /// The current actor of a calculation (the player, or the minion while it is calculated,
    /// with the player as its parent), linked to the enemy.
    pub fn for_env(env: &'e Env<'_>) -> CalcActor<'e> {
        CalcActor::linked(&env.player, &env.enemy, env.parent.as_deref())
    }

    /// The enemy of a calculation, linked to the current actor and through it to the player.
    pub fn enemy_for_env(env: &'e Env<'_>) -> CalcActor<'e> {
        let mut enemy = CalcActor::of(&env.enemy, &env.player);
        enemy.is_enemy = true;
        // While a minion is calculated, the player is its parent.
        if let (Some(minion), Some(player)) = (&mut enemy.enemy, env.parent.as_deref()) {
            minion.parent = Some(Box::new(CalcActor::of(player, &env.enemy)));
        }
        enemy
    }

    /// The player (PoB's `actor.player`): the actor itself, a minion's parent, or for the enemy
    /// whoever that is on the other side.
    fn player_link(&self) -> Option<&CalcActor<'e>> {
        if self.is_enemy {
            return self.enemy.as_deref()?.player_link();
        }
        Some(self.parent.as_deref().unwrap_or(self))
    }

    fn num(&self, stat: &str) -> Option<f64> {
        match self.output?.get(stat)? {
            OutputValue::Num(n) => Some(*n),
            _ => None,
        }
    }
}

impl pob_mods::Actor for CalcActor<'_> {
    fn mod_query(&self) -> ModQuery<'_> {
        ModQuery::new(self.db).with_actor(self)
    }

    fn link(&self, which: ActorRef) -> Option<&dyn pob_mods::Actor> {
        match which {
            ActorRef::Enemy => self.enemy.as_deref().map(|e| e as &dyn pob_mods::Actor),
            ActorRef::Parent => self.parent.as_deref().map(|p| p as &dyn pob_mods::Actor),
            ActorRef::PartyMembers => self.party.map(|p| p as &dyn pob_mods::Actor),
            ActorRef::Player => self.player_link().map(|p| p as &dyn pob_mods::Actor),
            _ => None,
        }
    }

    fn has_item_list(&self) -> bool {
        self.items.is_some()
    }

    fn item(&self, slot: &str) -> Option<&dyn pob_mods::ItemView> {
        self.items?.get(slot).map(|i| i as &dyn pob_mods::ItemView)
    }

    fn items(&self) -> Vec<(String, &dyn pob_mods::ItemView)> {
        let list = self.items.into_iter().flatten();
        list.map(|(slot, i)| (slot.clone(), i as &dyn pob_mods::ItemView)).collect()
    }

    fn output(&self, stat: StatKey) -> Option<f64> {
        // PoB reads `actor.output[stat]` as a number; booleans and strings don't occur there.
        match self.output?.get(stat.as_str())? {
            OutputValue::Num(n) => Some(*n),
            OutputValue::Bool(_) | OutputValue::Str(_) => None,
        }
    }

    /// PoB's `GetStat` cases: the share of life or mana that the asking buff's skill reserves
    /// (at most 100%), and unreserved mana that is never below 0 or NaN.
    fn special_stat(&self, stat: StatKey, cfg: Option<&ModCfg>) -> Option<f64> {
        // The reserving skill whose buffs include the asking skill (or its summoning skill).
        let skill_for = |cfg: Option<&ModCfg>| {
            let cfg = cfg?;
            let names = [cfg.skill_name.as_deref(), cfg.summon_skill_name.as_deref()];
            self.reserving
                .iter()
                .find(|s| s.buff_names.iter().any(|b| names.contains(&Some(b.as_str()))))
        };
        match stat.as_str() {
            "ManaReservedPercent" => {
                let total = self.num("Mana").unwrap_or(0.0);
                if total == 0.0 {
                    return Some(0.0);
                }
                let base = skill_for(cfg).map_or(0.0, |s| s.mana_base);
                Some((base / total * 100.0).floor().min(100.0))
            }
            "LifeReservedPercent" => {
                let total = self.num("Life").unwrap_or(0.0);
                if total == 0.0 {
                    return Some(0.0);
                }
                // Not asked for a reserving skill: the total life reserved (the output).
                let s = skill_for(cfg)?;
                Some((s.life_base / total * 100.0).floor().min(100.0))
            }
            "ManaUnreserved" => {
                let v = self.num("ManaUnreserved")?;
                if v.is_nan() {
                    self.num("Mana")
                } else if v < 0.0 {
                    Some(0.0)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pob_mods::Actor as _;

    /// PoB's `GetStat` reservation cases: the asking buff's skill's share of the pool (at most
    /// 100%), total life reserved when no reserving skill asks, and unreserved mana floored at 0.
    #[test]
    fn get_stat_reservation_cases() {
        let mut player = Actor::default();
        player.set("Mana", 400.0);
        player.set("Life", 1000.0);
        player.set("LifeReservedPercent", 35.0);
        player.set("ManaUnreserved", -20.0);
        player.reserving_skills = vec![ReservingSkill {
            buff_names: vec!["Hatred".into()],
            mana_base: 150.0,
            life_base: 0.0,
        }];
        let enemy = Actor::default();
        let actor = CalcActor::of(&player, &enemy);
        let cfg = |name: &str| ModCfg { skill_name: Some(name.into()), ..ModCfg::default() };
        let stat = |s: &str, c: Option<&ModCfg>| actor.special_stat(StatKey::new(s), c);
        // 150 of 400 mana: 37.5%, rounded down.
        assert_eq!(stat("ManaReservedPercent", Some(&cfg("Hatred"))), Some(37.0));
        // Another skill asking: 0.
        assert_eq!(stat("ManaReservedPercent", Some(&cfg("Grace"))), Some(0.0));
        // Life asked by a skill that reserves none of it falls back to the output.
        assert_eq!(stat("LifeReservedPercent", Some(&cfg("Grace"))), None);
        assert_eq!(stat("ManaUnreserved", None), Some(0.0));
    }
}
