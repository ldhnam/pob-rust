//! The sidebar's stat list: Path of Building's `displayStats` (`Modules/BuildDisplayStats.lua`)
//! turned into lines the way `Build.lua` does it (`RefreshStatList`, `AddDisplayStatList`,
//! `FormatStat`, `formatNumSep`), plus the warnings shown under the stats.
//!
//! [`sidebar`] reads a calculated [`Env`] and returns [`Sidebar`]: one [`StatLine`] per row,
//! with PoB's colour codes (`^7`, `^xRRGGBB`) left in the text for the GUI to draw. Each display
//! stat names an output, a label, a C-style number format (`".1f"`, `"d%%"`), and optionally a
//! colour, skill flags it needs, a condition for showing it and a warning.

use std::collections::BTreeMap;

use pob_lua_pattern::{Capture, Replacement};
use pob_types::{SkillFlag, SkillFlags};

use crate::env::{Actor, Env, OutputValue};

/// PoB's `colorCodes` used by the sidebar.
pub mod colors {
    pub const POSITIVE: &str = "^x33FF77";
    pub const NEGATIVE: &str = "^xDD0022";
    pub const CUSTOM: &str = "^x5CF0BB";
    pub const WARNING: &str = "^xFF9922";
    pub const GREY: &str = "^x808080";
    pub const LIFE: &str = "^xE05030";
    pub const MANA: &str = "^x7070FF";
    pub const ES: &str = "^x88FFFF";
    pub const WARD: &str = "^xFFFF77";
    pub const RAGE: &str = "^xFF9922";
    pub const STRENGTH: &str = "^xE05030";
    pub const DEXTERITY: &str = "^x70FF70";
    pub const INTELLIGENCE: &str = "^x7070FF";
    pub const RARE: &str = "^xFFFF77";
    pub const EVASION: &str = "^x33FF77";
    pub const PHYS: &str = "^xC8C8C8";
    pub const FIRE: &str = "^xB97123";
    pub const COLD: &str = "^x3F6DB3";
    pub const LIGHTNING: &str = "^xADAA47";
    pub const CHAOS: &str = "^xD02090";
    pub const CURRENCY: &str = "^xAA9E82";
    pub const GEM: &str = "^x1AA29B";
    pub const FRACTURED: &str = "^xA29160";
}
use colors::*;

/// One row of the sidebar (an entry of PoB's `statBox.list`).
#[derive(Debug, Clone, PartialEq)]
pub struct StatLine {
    /// Row height in pixels: 16 for a stat, 14 for a note, 6 for a gap.
    pub height: u32,
    /// Notes are centred in the sidebar (PoB's `align = "CENTER_X"`).
    pub centred: bool,
    /// The left text (a stat's label with its colon), absent for a gap.
    pub label: Option<String>,
    /// The right text (a stat's formatted value).
    pub value: Option<String>,
}

impl StatLine {
    fn gap() -> StatLine {
        StatLine { height: 6, centred: false, label: None, value: None }
    }

    fn note(text: String) -> StatLine {
        StatLine { height: 14, centred: true, label: Some(text), value: None }
    }

    fn stat(label: String, value: String) -> StatLine {
        StatLine { height: 16, centred: false, label: Some(label), value: Some(value) }
    }

    /// A section header ("Minion:", "Player:").
    fn header(label: &str) -> StatLine {
        StatLine { height: 18, centred: false, label: Some(label.into()), value: None }
    }
}

/// The sidebar's rows and the warnings under them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sidebar {
    pub lines: Vec<StatLine>,
    pub warnings: Vec<String>,
}

/// How numbers are written: PoB's options (Options menu), with its defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberFormat {
    pub show_thousands_separators: bool,
    pub thousands_separator: String,
    pub decimal_separator: String,
    /// Large values as `712.3K`, `1.2M`, `3.4B` (for stats that allow it).
    pub compact_values: bool,
}

impl Default for NumberFormat {
    fn default() -> Self {
        NumberFormat {
            show_thousands_separators: true,
            thousands_separator: ",".into(),
            decimal_separator: ".".into(),
            compact_values: false,
        }
    }
}

/// What a display stat's functions see: the actor's outputs (PoB's `output` argument) and the
/// few other values they read.
pub struct Ctx<'e> {
    pub(crate) actor: &'e Actor,
    pub(crate) requirement_sources: &'e BTreeMap<String, String>,
    /// `data.misc.DotDpsCap`: the most damage over time the game deals per second.
    pub(crate) dot_cap: f64,
}

impl Ctx<'_> {
    /// A number output, or `None` where PoB's would be nil.
    pub(crate) fn get(&self, name: &str) -> Option<f64> {
        self.actor.get(name)
    }

    /// Lua's `(o.X or 0)`.
    pub(crate) fn or0(&self, name: &str) -> f64 {
        self.get(name).unwrap_or(0.0)
    }

    /// Lua's truth test of `o.X`: set and not `false`.
    fn truthy(&self, name: &str) -> bool {
        self.actor.truthy(name)
    }

    /// Lua's `v ~= o.X`: a number never equals nil.
    fn ne(&self, v: f64, name: &str) -> bool {
        self.get(name) != Some(v)
    }

    /// PoB's "You do not meet the <attribute> requirement of <item or gem>" warning.
    fn requirement(&self, attr: &str, name: &str) -> Option<String> {
        let source = self.requirement_sources.get(attr)?;
        Some(format!("You do not meet the {name} requirement of {source}"))
    }

    /// Lua's `v >= data.misc.DotDpsCap and "<text>"`.
    fn over_cap(&self, v: f64, text: &str) -> Option<String> {
        (v >= self.dot_cap).then(|| text.to_string())
    }
}

/// A display stat's condition: PoB's `condFunc(value, output)`.
type Cond = fn(f64, &Ctx<'_>) -> bool;
/// A display stat's warning: PoB's `warnFunc(value, output)`, a message or nothing.
type Warn = fn(f64, &Ctx<'_>) -> Option<String>;

/// The text in brackets after a value.
#[derive(Clone, Copy)]
enum Suffix {
    Text(&'static str),
    /// PoB's `maxHitSuffix`: "Immune" for an infinite maximum hit, "Guard" with a guard skill.
    MaxHit,
}

/// One entry of PoB's `displayStats` (the fields it uses for comparisons are in
/// `compare.rs`; those for breakdowns are left out). An entry without a stat is a gap between groups.
#[derive(Clone, Default)]
pub(crate) struct DisplayStat {
    pub(crate) stat: Option<&'static str>,
    pub(crate) child: Option<&'static str>,
    pub(crate) label: &'static str,
    pub(crate) fmt: &'static str,
    pub(crate) color: Option<&'static str>,
    pub(crate) flag: Option<SkillFlag>,
    pub(crate) not_flag: Option<SkillFlag>,
    pub(crate) cond: Option<Cond>,
    warn: Option<Warn>,
    warn_color: bool,
    suffix: Option<Suffix>,
    suffix_cond: Option<Cond>,
    over_cap: Option<&'static str>,
    over_cap_cond: Option<Cond>,
    compact: bool,
    pub(crate) pc: bool,
    pub(crate) modv: bool,
    pub(crate) hide: bool,
}

// Builder methods, so the table below reads like PoB's: `s("Life", "Total Life", "d").color(..)`.
// Each takes `self` by value and returns the changed copy.
impl DisplayStat {
    fn color(mut self, c: &'static str) -> Self {
        self.color = Some(c);
        self
    }
    fn flag(mut self, f: SkillFlag) -> Self {
        self.flag = Some(f);
        self
    }
    fn not_flag(mut self, f: SkillFlag) -> Self {
        self.not_flag = Some(f);
        self
    }
    fn cond(mut self, c: Cond) -> Self {
        self.cond = Some(c);
        self
    }
    fn warn(mut self, w: Warn) -> Self {
        self.warn = Some(w);
        self
    }
    fn warn_color(mut self) -> Self {
        self.warn_color = true;
        self
    }
    fn suffix(mut self, s: Suffix) -> Self {
        self.suffix = Some(s);
        self
    }
    fn suffix_cond(mut self, c: Cond) -> Self {
        self.suffix_cond = Some(c);
        self
    }
    fn over_cap(mut self, stat: &'static str) -> Self {
        self.over_cap = Some(stat);
        self
    }
    fn over_cap_cond(mut self, c: Cond) -> Self {
        self.over_cap_cond = Some(c);
        self
    }
    fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
    fn pc(mut self) -> Self {
        self.pc = true;
        self
    }
    fn modv(mut self) -> Self {
        self.modv = true;
        self
    }
    fn hide(mut self) -> Self {
        self.hide = true;
        self
    }
    fn child(mut self, c: &'static str) -> Self {
        self.child = Some(c);
        self
    }
}

/// A display stat.
fn s(stat: &'static str, label: &'static str, fmt: &'static str) -> DisplayStat {
    DisplayStat { stat: Some(stat), label, fmt, ..Default::default() }
}

/// A gap between groups of stats.
fn gap() -> DisplayStat {
    DisplayStat::default()
}

/// The player's display stats, in PoB's order.
///
/// Where PoB's table gives an entry two `flag` keys, Lua keeps the last one, so the first is
/// dropped here too (see docs/upstream-quirks.md, Q60).
pub(crate) fn display_stats() -> Vec<DisplayStat> {
    // Shared conditions. `|v, o| ...` closures that capture nothing turn into plain `fn`s.
    let untriggered: Cond = |v, o| v > 0.0 && o.or0("TriggerTime") == 0.0;
    let no_trigger_time: Cond = |_, o| o.get("TriggerTime").is_none();
    let always: Cond = |_, _| true;
    let positive: Cond = |v, _| v > 0.0;
    let max_hit_split: Cond = |_, o| {
        o.get("LightningMaximumHitTaken") != o.get("ColdMaximumHitTaken")
            || o.get("LightningMaximumHitTaken") != o.get("FireMaximumHitTaken")
    };
    let precise: Cond = |_, o| o.truthy("PreciseTechnique");
    let precise_warn: Warn = |v, o| {
        (v < o.or0("Life")).then(|| "You do not have enough Accuracy for Precise Technique".into())
    };
    vec![
        s("ActiveMinionLimit", "Active Minion Limit", "d"),
        s("AverageHit", "Average Hit", ".1f").compact(),
        s("PvpAverageHit", "PvP Average Hit", ".1f").compact().flag(SkillFlag::IsPvP),
        s("AverageDamage", "Average Damage", ".1f").compact().flag(SkillFlag::Attack),
        s("AverageDamage", "Average Damage", ".1f")
            .compact()
            .flag(SkillFlag::MonsterExplode)
            .cond(|_, o| o.get("HitChance") != Some(100.0)),
        s("AverageBurstDamage", "Average Burst Damage", ".1f")
            .compact()
            .cond(|v, o| o.get("AverageBurstHits").is_some_and(|h| h > 1.0) && v > 0.0),
        s("PvpAverageDamage", "PvP Average Damage", ".1f").compact().flag(SkillFlag::AttackPvP),
        s("Speed", "Attack Rate", ".2f").flag(SkillFlag::Attack).cond(untriggered),
        s("KineticFusilladeMaxEffectiveAPS", "Max Eff. KF Attack Rate", ".2f")
            .flag(SkillFlag::Attack)
            .cond(positive),
        s("Speed", "Cast Rate", ".2f").flag(SkillFlag::Spell).cond(untriggered),
        s("Speed", "Effective Trigger Rate", ".2f")
            .not_flag(SkillFlag::SkipEffectiveRate)
            .cond(|_, o| o.or0("TriggerTime") != 0.0),
        s("WarcryCastTime", "Cast Time", ".2fs").flag(SkillFlag::Warcry),
        s("HitSpeed", "Hit Rate", ".2f").cond(no_trigger_time),
        s("HitTime", "Channel Time", ".2fs").flag(SkillFlag::ChannelRelease).cond(no_trigger_time),
        s("ChannelTimeToTrigger", "Channel Time", ".2fs"),
        s("TrapThrowingTime", "Trap Throwing Time", ".2fs"),
        s("TrapCooldown", "Trap Cooldown", ".3fs"),
        s("MineLayingTime", "Mine Throwing Time", ".2fs"),
        s("TrapThrowCount", "Avg. Traps per Throw", ".2f"),
        s("MineThrowCount", "Avg. Mines per Throw", ".2f"),
        s("TotemPlacementTime", "Totem Placement Time", ".2fs").cond(no_trigger_time),
        s("PreEffectiveCritChance", "Crit Chance", ".2f%%").flag(SkillFlag::Hit),
        s("CritChance", "Effective Crit Chance", ".2f%%")
            .flag(SkillFlag::Hit)
            .cond(|v, o| o.ne(v, "PreEffectiveCritChance")),
        s("CritMultiplier", "Crit Multiplier", "d%%").pc().cond(|_, o| o.or0("CritChance") > 0.0),
        s("HitChance", "Hit Chance", ".0f%%").flag(SkillFlag::Attack),
        s("HitChance", "Hit Chance", ".0f%%").cond(|_, o| o.truthy("enemyHasSpellBlock")),
        s("TotalDPS", "Hit DPS", ".1f").compact().flag(SkillFlag::NotAverage),
        s("PvpTotalDPS", "PvP Hit DPS", ".1f").compact().flag(SkillFlag::NotAveragePvP),
        s("TotalDPS", "Hit DPS", ".1f")
            .compact()
            .flag(SkillFlag::ShowAverage)
            .cond(|_, o| o.or0("TriggerTime") != 0.0),
        s("TotalDot", "DoT DPS", ".1f").compact(),
        s("WithDotDPS", "Total DPS inc. DoT", ".1f").compact().flag(SkillFlag::NotAverage).cond(
            |v, o| {
                o.ne(v, "TotalDPS")
                    && o.or0("PoisonDPS") == 0.0
                    && o.or0("IgniteDPS") == 0.0
                    && o.or0("ImpaleDPS") == 0.0
                    && o.or0("BleedDPS") == 0.0
            },
        ),
        s("BleedDPS", "Bleed DPS", ".1f")
            .compact()
            .warn(|v, o| o.over_cap(v, "Bleed DPS exceeds in game limit")),
        s("CorruptingBloodDPS", "Corrupting Blood DPS", ".1f")
            .compact()
            .warn(|v, o| o.over_cap(v, "Corrupting Blood DPS exceeds in game limit")),
        s("BleedDamage", "Total Damage per Bleed", ".1f").compact().flag(SkillFlag::ShowAverage),
        s("WithBleedDPS", "Total DPS inc. Bleed", ".1f")
            .compact()
            .flag(SkillFlag::NotAverage)
            .cond(|v, o| {
                o.ne(v, "TotalDPS")
                    && o.or0("TotalDot") == 0.0
                    && o.or0("PoisonDPS") == 0.0
                    && o.or0("ImpaleDPS") == 0.0
                    && o.or0("IgniteDPS") == 0.0
            }),
        s("IgniteDPS", "Ignite DPS", ".1f")
            .compact()
            .warn(|v, o| o.over_cap(v, "Ignite DPS exceeds in game limit")),
        s("IgniteDamage", "Total Damage per Ignite", ".1f").compact().flag(SkillFlag::ShowAverage),
        s("BurningGroundDPS", "Burning Ground DPS", ".1f")
            .compact()
            .warn(|v, o| o.over_cap(v, "Burning Ground DPS exceeds in game limit")),
        s("MirageBurningGroundDPS", "Mirage Burning Ground DPS", ".1f")
            .compact()
            .cond(|v, o| o.ne(v, "BurningGroundDPS"))
            .warn(|v, o| o.over_cap(v, "Mirage Burning Ground DPS exceeds in game limit")),
        s("WithIgniteDPS", "Total DPS inc. Ignite", ".1f")
            .compact()
            .flag(SkillFlag::NotAverage)
            .cond(|v, o| {
                o.ne(v, "TotalDPS")
                    && o.or0("TotalDot") == 0.0
                    && o.or0("PoisonDPS") == 0.0
                    && o.or0("ImpaleDPS") == 0.0
                    && o.or0("BleedDPS") == 0.0
            }),
        s("WithIgniteAverageDamage", "Average Dmg. inc. Ignite", ".1f").compact(),
        s("PoisonDPS", "Single Poison DPS", ".1f")
            .compact()
            .warn(|v, o| o.over_cap(v, "Poison DPS exceeds in game limit")),
        s("CausticGroundDPS", "Caustic Ground DPS", ".1f")
            .compact()
            .warn(|v, o| o.over_cap(v, "Caustic Ground DPS exceeds in game limit")),
        s("MirageCausticGroundDPS", "Mirage Caustic Ground DPS", ".1f")
            .compact()
            .cond(|v, o| o.ne(v, "CausticGroundDPS"))
            .warn(|v, o| o.over_cap(v, "Mirage Caustic Ground DPS exceeds in game limit")),
        s("PoisonDamage", "Total Damage per Poison", ".1f").compact(),
        // PoB lists `flag = "poison", flag = "notAverage"`; Lua keeps the last.
        s("WithPoisonDPS", "Total DPS inc. Poison", ".1f")
            .compact()
            .flag(SkillFlag::NotAverage)
            .cond(|v, o| {
                o.ne(v, "TotalDPS")
                    && o.or0("TotalDot") == 0.0
                    && o.or0("IgniteDPS") == 0.0
                    && o.or0("ImpaleDPS") == 0.0
                    && o.or0("BleedDPS") == 0.0
            }),
        s("DecayDPS", "Decay DPS", ".1f").compact(),
        s("TotalDotDPS", "Total DoT DPS", ".1f")
            .compact()
            .cond(|v, o| {
                // `(o.TotalIgniteDPS or o.IgniteDPS)`
                let ignite = o.get("TotalIgniteDPS").or(o.get("IgniteDPS"));
                o.truthy("showTotalDotDPS")
                    || (o.ne(v, "TotalDot")
                        && o.ne(v, "TotalPoisonDPS")
                        && o.ne(v, "CausticGroundDPS")
                        && ignite != Some(v)
                        && o.ne(v, "BurningGroundDPS")
                        && o.ne(v, "BleedDPS")
                        && o.ne(v, "CorruptingBloodDPS")
                        && o.ne(v, "MirageCausticGroundDPS")
                        && o.ne(v, "MirageBurningGroundDPS"))
            })
            .warn(|v, o| o.over_cap(v, "DoT DPS exceeds in game limit")),
        // The impale rows list `flag = "impale"` and then the averaging flag; Lua keeps the last.
        s("ImpaleDPS", "Impale Damage", ".1f").compact().flag(SkillFlag::ShowAverage),
        s("WithImpaleDPS", "Damage inc. Impale", ".1f")
            .compact()
            .flag(SkillFlag::ShowAverage)
            .cond(|v, o| {
                o.ne(v, "TotalDPS")
                    && o.or0("TotalDot") == 0.0
                    && o.or0("IgniteDPS") == 0.0
                    && o.or0("PoisonDPS") == 0.0
                    && o.or0("BleedDPS") == 0.0
            }),
        s("ImpaleDPS", "Impale DPS", ".1f").compact().flag(SkillFlag::NotAverage),
        s("WithImpaleDPS", "Total DPS inc. Impale", ".1f")
            .compact()
            .flag(SkillFlag::NotAverage)
            .cond(|v, o| {
                o.ne(v, "TotalDPS")
                    && o.or0("TotalDot") == 0.0
                    && o.or0("IgniteDPS") == 0.0
                    && o.or0("PoisonDPS") == 0.0
                    && o.or0("BleedDPS") == 0.0
            }),
        s("MirageDPS", "Total Mirage DPS", ".1f")
            .compact()
            .flag(SkillFlag::MirageArcher)
            .cond(positive),
        s("MirageDPS", "Total Wisp DPS", ".1f").compact().flag(SkillFlag::Wisp).cond(positive),
        s("CullingDPS", "Culling DPS", ".1f").compact().cond(|_, o| o.or0("CullingDPS") > 0.0),
        s("ReservationDPS", "Reservation DPS", ".1f")
            .compact()
            .cond(|_, o| o.or0("ReservationDPS") > 0.0),
        s("CombinedDPS", "Combined DPS", ".1f").compact().flag(SkillFlag::NotAverage).cond(
            |v, o| {
                v != o.or0("TotalDPS") + o.or0("TotalDot")
                    && o.ne(v, "WithImpaleDPS")
                    && (o.truthy("showTotalDotDPS")
                        || (o.ne(v, "WithPoisonDPS")
                            && o.ne(v, "WithIgniteDPS")
                            && o.ne(v, "WithBleedDPS")))
            },
        ),
        s("CombinedAvg", "Combined Total Damage", ".1f")
            .compact()
            .flag(SkillFlag::ShowAverage)
            .cond(|v, o| {
                (o.ne(v, "AverageDamage") && o.or0("TotalDot") == 0.0)
                    && (o.ne(v, "WithPoisonDPS")
                        || o.ne(v, "WithIgniteDPS")
                        || o.ne(v, "WithBleedDPS"))
            }),
        s("ExplodeChance", "Total Explode Chance", ".0f%%"),
        s("CombinedAvgToMonsterLife", "Enemy Life Equivalent", ".1f%%"),
        s("Cooldown", "Skill Cooldown", ".3fs").not_flag(SkillFlag::SkipEffectiveRate),
        s("SealCooldown", "Seal Gain Frequency", ".2fs"),
        s("SealMax", "Max Number of Seals", "d"),
        s("TimeMaxSeals", "Time to Gain Max Seals", ".2fs"),
        s("AreaOfEffectRadiusMetres", "AoE Radius", ".1fm"),
        s("BrandAttachmentRangeMetre", "Attachment Range", ".1fm").flag(SkillFlag::Brand),
        s("BrandTicks", "Activations per Brand", "d").flag(SkillFlag::Brand),
        s("ManaCost", "Mana Cost", "d").color(MANA).cond(|_, o| o.truthy("ManaHasCost")),
        s("ManaPercentCost", "Mana Cost", "d%%")
            .color(MANA)
            .cond(|_, o| o.truthy("ManaPercentHasCost")),
        s("ManaPerSecondCost", "Mana Cost per second", ".2f")
            .color(MANA)
            .cond(|_, o| o.truthy("ManaPerSecondHasCost")),
        s("ManaPercentPerSecondCost", "Mana Cost per second", ".2f%%")
            .color(MANA)
            .cond(|_, o| o.truthy("ManaPercentPerSecondHasCost")),
        s("LifeCost", "Life Cost", "d").color(LIFE).cond(|_, o| o.truthy("LifeHasCost")),
        s("LifePercentCost", "Life Cost", "d%%")
            .color(LIFE)
            .cond(|_, o| o.truthy("LifePercentHasCost")),
        s("LifePerSecondCost", "Life Cost per second", ".2f")
            .color(LIFE)
            .cond(|_, o| o.truthy("LifePerSecondHasCost")),
        s("LifePercentPerSecondCost", "Life Cost per second", ".2f%%")
            .color(LIFE)
            .cond(|_, o| o.truthy("LifePercentPerSecondHasCost")),
        s("ESCost", "Energy Shield Cost", "d").color(ES).cond(|_, o| o.truthy("ESHasCost")),
        s("ESPerSecondCost", "ES Cost per second", ".2f")
            .color(ES)
            .cond(|_, o| o.truthy("ESPerSecondHasCost")),
        s("ESPercentPerSecondCost", "ES Cost per second", ".2f%%")
            .color(ES)
            .cond(|_, o| o.truthy("ESPercentPerSecondHasCost")),
        s("RageCost", "Rage Cost", "d").color(RAGE).cond(|_, o| o.truthy("RageHasCost")),
        s("RagePerSecondCost", "Rage Cost per second", ".2f")
            .color(RAGE)
            .cond(|_, o| o.truthy("RagePerSecondHasCost")),
        s("SoulCost", "Soul Cost", "d").color(RAGE).cond(|_, o| o.truthy("SoulHasCost")),
        gap(),
        s("Str", "Strength", "d").color(STRENGTH),
        s("ReqStr", "Strength Required", "d")
            .color(STRENGTH)
            .cond(|v, o| v > o.or0("Str"))
            .warn(|_, o| o.requirement("Str", "Strength")),
        s("Dex", "Dexterity", "d").color(DEXTERITY),
        s("ReqDex", "Dexterity Required", "d")
            .color(DEXTERITY)
            .cond(|v, o| v > o.or0("Dex"))
            .warn(|_, o| o.requirement("Dex", "Dexterity")),
        s("Int", "Intelligence", "d").color(INTELLIGENCE),
        s("ReqInt", "Intelligence Required", "d")
            .color(INTELLIGENCE)
            .cond(|v, o| v > o.or0("Int"))
            .warn(|_, o| o.requirement("Int", "Intelligence")),
        s("Omni", "Omniscience", "d").color(RARE),
        s("ReqOmni", "Omniscience Required", "d")
            .color(RARE)
            .cond(|v, o| v > o.or0("Omni"))
            .warn(|_, o| o.requirement("Omni", "Omniscience")),
        gap(),
        s("Devotion", "Devotion", "d").color(RARE),
        gap(),
        s("TotalEHP", "Effective Hit Pool", ".0f")
            .compact()
            .suffix(Suffix::Text("Guard"))
            .suffix_cond(|_, o| o.truthy("GuardSkillActive")),
        s("PvPTotalTakenHit", "PvP Hit Taken", ".1f").flag(SkillFlag::IsPvP).compact(),
        s("PhysicalMaximumHitTaken", "Phys Max Hit", ".0f")
            .compact()
            .color(PHYS)
            .suffix(Suffix::MaxHit),
        s("LightningMaximumHitTaken", "Elemental Max Hit", ".0f")
            .compact()
            .color(LIGHTNING)
            .suffix(Suffix::MaxHit)
            .cond(|_, o| {
                o.get("LightningMaximumHitTaken") == o.get("ColdMaximumHitTaken")
                    && o.get("LightningMaximumHitTaken") == o.get("FireMaximumHitTaken")
            }),
        s("FireMaximumHitTaken", "Fire Max Hit", ".0f")
            .compact()
            .color(FIRE)
            .suffix(Suffix::MaxHit)
            .cond(max_hit_split),
        s("ColdMaximumHitTaken", "Cold Max Hit", ".0f")
            .compact()
            .color(COLD)
            .suffix(Suffix::MaxHit)
            .cond(max_hit_split),
        s("LightningMaximumHitTaken", "Lightning Max Hit", ".0f")
            .compact()
            .color(LIGHTNING)
            .suffix(Suffix::MaxHit)
            .cond(max_hit_split),
        s("ChaosMaximumHitTaken", "Chaos Max Hit", ".0f")
            .compact()
            .color(CHAOS)
            .suffix(Suffix::MaxHit),
        gap(),
        s("MainHand", "MH Accuracy", "d")
            .child("Accuracy")
            .cond(precise)
            .warn(precise_warn)
            .warn_color(),
        s("OffHand", "OH Accuracy", "d")
            .child("Accuracy")
            .cond(precise)
            .warn(precise_warn)
            .warn_color(),
        s("Life", "Total Life", "d").compact().color(LIFE),
        s("Spec:LifeInc", "%Inc Life from Tree", "d%%")
            .color(LIFE)
            .cond(|v, o| v > 0.0 && o.or0("Life") > 1.0),
        s("LifeUnreserved", "Unreserved Life", "d")
            .color(LIFE)
            .cond(|v, o| v < o.or0("Life"))
            .warn(|v, _| (v <= 0.0).then(|| "Your unreserved Life is below 1".into())),
        s("LifeRecoverable", "Life Recoverable", "d")
            .color(LIFE)
            .cond(|v, o| v < o.or0("LifeUnreserved")),
        s("LifeUnreservedPercent", "Unreserved Life", "d%%").color(LIFE).cond(|v, _| v < 100.0),
        s("LifeRegenRecovery", "Life Regen", ".1f")
            .color(LIFE)
            .cond(|_, o| o.or0("LifeRecovery") <= 0.0 && o.or0("LifeRegenRecovery") != 0.0),
        s("LifeRegenRecovery", "Life Recovery", ".1f")
            .color(LIFE)
            .cond(|_, o| o.or0("LifeRecovery") > 0.0 && o.or0("LifeRegenRecovery") != 0.0),
        s("LifeRecharge", "Life Recharge", ".1f").color(LIFE).cond(positive),
        s("LifeLeechGainRate", "Life Leech/On Hit Rate", ".1f").color(LIFE),
        s("LifeLeechGainPerHit", "Life Leech/Gain per Hit", ".1f").color(LIFE),
        gap(),
        s("Mana", "Total Mana", "d").compact().color(MANA),
        s("Spec:ManaInc", "%Inc Mana from Tree", "d%%").color(MANA),
        s("ManaUnreserved", "Unreserved Mana", "d")
            .color(MANA)
            .cond(|v, o| v < o.or0("Mana"))
            .warn(|v, _| (v < 0.0).then(|| "Your unreserved Mana is negative".into())),
        s("ManaUnreservedPercent", "Unreserved Mana", "d%%").color(MANA).cond(|v, _| v < 100.0),
        s("ManaRegenRecovery", "Mana Regen", ".1f")
            .color(MANA)
            .cond(|_, o| o.or0("ManaRecovery") <= 0.0 && o.or0("ManaRegenRecovery") != 0.0),
        s("ManaRegenRecovery", "Mana Recovery", ".1f")
            .color(MANA)
            .cond(|_, o| o.or0("ManaRecovery") > 0.0 && o.or0("ManaRegenRecovery") != 0.0),
        s("ManaLeechGainRate", "Mana Leech/On Hit Rate", ".1f").color(MANA),
        s("ManaLeechGainPerHit", "Mana Leech/Gain per Hit", ".1f").color(MANA),
        gap(),
        s("EnergyShield", "Energy Shield", "d").compact().color(ES),
        s("EnergyShieldRecoveryCap", "Recoverable ES", "d")
            .color(ES)
            .cond(|_, o| o.truthy("CappingES")),
        s("Spec:EnergyShieldInc", "%Inc ES from Tree", "d%%").color(ES),
        s("EnergyShieldRegenRecovery", "ES Regen", ".1f").color(ES).cond(|_, o| {
            o.or0("EnergyShieldRecovery") <= 0.0 && o.or0("EnergyShieldRegenRecovery") != 0.0
        }),
        s("EnergyShieldRegenRecovery", "ES Recovery", ".1f").color(ES).cond(|_, o| {
            o.or0("EnergyShieldRecovery") > 0.0 && o.or0("EnergyShieldRegenRecovery") != 0.0
        }),
        s("EnergyShieldLeechGainRate", "ES Leech/On Hit Rate", ".1f").color(ES),
        s("EnergyShieldLeechGainPerHit", "ES Leech/Gain per Hit", ".1f").color(ES),
        gap(),
        s("Ward", "Ward", "d").compact().color(WARD),
        gap(),
        s("Rage", "Rage", "d").color(RAGE),
        s("RageRegenRecovery", "Rage Regen", ".1f").color(RAGE),
        gap(),
        s("TotalBuildDegen", "Total Degen", ".1f"),
        s("TotalNetRegen", "Total Net Recovery", "+.1f"),
        s("NetLifeRegen", "Net Life Recovery", "+.1f").color(LIFE),
        s("NetManaRegen", "Net Mana Recovery", "+.1f").color(MANA),
        s("NetEnergyShieldRegen", "Net ES Recovery", "+.1f").color(ES),
        gap(),
        s("Evasion", "Evasion rating", "d").color(EVASION),
        s("Spec:EvasionInc", "%Inc Evasion from Tree", "d%%").color(EVASION),
        s("MeleeEvadeChance", "Evade Chance", "d%%")
            .color(EVASION)
            .cond(|v, o| v > 0.0 && o.get("MeleeEvadeChance") == o.get("ProjectileEvadeChance")),
        s("MeleeEvadeChance", "Melee Evade Chance", "d%%")
            .color(EVASION)
            .cond(|v, o| v > 0.0 && o.get("MeleeEvadeChance") != o.get("ProjectileEvadeChance")),
        s("ProjectileEvadeChance", "Projectile Evade Chance", "d%%")
            .color(EVASION)
            .cond(|v, o| v > 0.0 && o.get("MeleeEvadeChance") != o.get("ProjectileEvadeChance")),
        gap(),
        s("Armour", "Armour", "d"),
        s("Spec:ArmourInc", "%Inc Armour from Tree", "d%%"),
        s("PhysicalDamageReduction", "Phys. Damage Reduction", "d%%").cond(always),
        gap(),
        s("EffectiveBlockChance", "Block Chance", ".3f%%").over_cap("BlockChanceOverCap"),
        s("EffectiveSpellBlockChance", "Spell Block Chance", ".3f%%")
            .over_cap("SpellBlockChanceOverCap"),
        s("AttackDodgeChance", "Attack Dodge Chance", "d%%").over_cap("AttackDodgeChanceOverCap"),
        s("SpellDodgeChance", "Spell Dodge Chance", "d%%").over_cap("SpellDodgeChanceOverCap"),
        s("EffectiveSpellSuppressionChance", "Spell Suppression Chance", ".2f%%")
            .over_cap("SpellSuppressionChanceOverCap"),
        gap(),
        s("FireResist", "Fire Resistance", "d%%")
            .color(FIRE)
            .cond(always)
            .over_cap("FireResistOverCap"),
        s("FireResistOverCap", "Fire Res. Over Max", "d%%").hide(),
        s("ColdResist", "Cold Resistance", "d%%")
            .color(COLD)
            .cond(always)
            .over_cap("ColdResistOverCap"),
        s("ColdResistOverCap", "Cold Res. Over Max", "d%%").hide(),
        s("LightningResist", "Lightning Resistance", "d%%")
            .color(LIGHTNING)
            .cond(always)
            .over_cap("LightningResistOverCap"),
        s("LightningResistOverCap", "Lightning Res. Over Max", "d%%").hide(),
        s("ChaosResist", "Chaos Resistance", "d%%")
            .color(CHAOS)
            .over_cap("ChaosResistOverCap")
            .over_cap_cond(|_, o| !o.truthy("ChaosInoculation"))
            .suffix(Suffix::Text("Immune"))
            .suffix_cond(|_, o| o.truthy("ChaosInoculation")),
        s("ChaosResistOverCap", "Chaos Res. Over Max", "d%%").hide(),
        gap(),
        s("EffectiveMovementSpeedMod", "Movement Speed Modifier", "+d%%").modv().cond(always),
        gap(),
        s("FullDPS", "Full DPS", ".1f").compact().color(CURRENCY),
        s("FullDotDPS", "Full Dot DPS", ".1f")
            .compact()
            .color(CURRENCY)
            .cond(|v, o| v >= o.dot_cap)
            .warn(|_, _| Some("Full Dot DPS exceeds in game limit".into())),
        gap(),
        // PoB's last entry, `SkillDPS`, lists each skill counted in full DPS: see
        // `full_dps_lines`.
    ]
}

/// How the power report writes a stat's change (PoB's `BuildPowerReportList`): the number
/// format of the first player display stat for it, and 100 for a percentage (`pc` or `mod`);
/// `".1f"` and 1 for a stat the sidebar doesn't show.
pub(crate) fn power_format(stat: &str) -> (&'static str, f64) {
    display_stats()
        .into_iter()
        .find(|d| d.stat == Some(stat))
        .map_or((".1f", 1.0), |d| (d.fmt, if d.pc || d.modv { 100.0 } else { 1.0 }))
}

/// The minion's display stats (PoB's `minionDisplayStats`), in PoB's order.
pub(crate) fn minion_display_stats() -> Vec<DisplayStat> {
    // `(o.X or 0) == 0` for each name.
    fn zero(o: &Ctx<'_>, names: &[&str]) -> bool {
        names.iter().all(|n| o.or0(n) == 0.0)
    }
    let cap = |stat: &'static str, label: &'static str, warn: Warn| {
        s(stat, label, ".1f").compact().warn(warn)
    };
    vec![
        s("AverageDamage", "Average Damage", ".1f").compact(),
        s("Speed", "Attack/Cast Rate", ".2f").cond(|v, o| v > 0.0 && o.or0("TriggerTime") == 0.0),
        s("HitSpeed", "Hit Rate", ".2f"),
        s("Speed", "Effective Trigger Rate", ".2f")
            .not_flag(SkillFlag::SkipEffectiveRate)
            .cond(|_, o| o.or0("TriggerTime") != 0.0),
        s("TotalDPS", "Hit DPS", ".1f").compact(),
        s("TotalDot", "DoT DPS", ".1f").compact(),
        s("WithDotDPS", "Total DPS inc. DoT", ".1f").compact().cond(|v, o| {
            o.ne(v, "TotalDPS") && zero(o, &["PoisonDPS", "IgniteDPS", "ImpaleDPS", "BleedDPS"])
        }),
        cap("BleedDPS", "Bleed DPS", |v, o| {
            o.over_cap(v, "Minion Bleed DPS exceeds in game limit")
        }),
        s("WithBleedDPS", "Total DPS inc. Bleed", ".1f").compact().cond(|v, o| {
            o.ne(v, "TotalDPS") && zero(o, &["TotalDot", "PoisonDPS", "ImpaleDPS", "IgniteDPS"])
        }),
        cap("IgniteDPS", "Ignite DPS", |v, o| {
            o.over_cap(v, "Minion Ignite DPS exceeds in game limit")
        }),
        s("WithIgniteDPS", "Total DPS inc. Ignite", ".1f").compact().cond(|v, o| {
            o.ne(v, "TotalDPS") && zero(o, &["TotalDot", "PoisonDPS", "ImpaleDPS", "BleedDPS"])
        }),
        cap("PoisonDPS", "Poison DPS", |v, o| {
            o.over_cap(v, "Minion Poison dps exceeds in game limit")
        }),
        s("PoisonDamage", "Total Damage per Poison", ".1f").compact(),
        s("WithPoisonDPS", "Total DPS inc. Poison", ".1f").compact().cond(|v, o| {
            o.ne(v, "TotalDPS") && zero(o, &["TotalDot", "IgniteDPS", "ImpaleDPS", "BleedDPS"])
        }),
        s("DecayDPS", "Decay DPS", ".1f").compact(),
        s("TotalDotDPS", "Total DoT DPS", ".1f")
            .compact()
            .cond(|v, o| {
                let ignite = o.get("TotalIgniteDPS").or_else(|| o.get("IgniteDPS"));
                o.ne(v, "TotalDot")
                    && o.ne(v, "ImpaleDPS")
                    && o.ne(v, "TotalPoisonDPS")
                    && ignite != Some(v)
                    && o.ne(v, "BleedDPS")
            })
            .warn(|v, o| o.over_cap(v, "Minion DoT DPS exceeds in game limit")),
        s("ImpaleDPS", "Impale DPS", ".1f").compact().flag(SkillFlag::Impale),
        s("WithImpaleDPS", "Total DPS inc. Impale", ".1f").compact().flag(SkillFlag::Impale).cond(
            |v, o| {
                o.ne(v, "TotalDPS") && zero(o, &["TotalDot", "IgniteDPS", "PoisonDPS", "BleedDPS"])
            },
        ),
        s("CullingDPS", "Culling DPS", ".1f").compact().cond(|_, o| o.or0("CullingDPS") > 0.0),
        s("ReservationDPS", "Reservation DPS", ".1f")
            .compact()
            .cond(|_, o| o.or0("ReservationDPS") > 0.0),
        s("CombinedDPS", "Combined DPS", ".1f").compact().cond(|v, o| {
            v != o.or0("TotalDPS") + o.or0("TotalDot")
                && o.ne(v, "WithImpaleDPS")
                && o.ne(v, "WithPoisonDPS")
                && o.ne(v, "WithIgniteDPS")
                && o.ne(v, "WithBleedDPS")
        }),
        s("Cooldown", "Skill Cooldown", ".3fs").not_flag(SkillFlag::SkipEffectiveRate),
        s("Life", "Total Life", ".1f").compact().color(LIFE),
        s("LifeRegenRecovery", "Life Recovery", ".1f").color(LIFE),
        s("LifeLeechGainRate", "Life Leech/On Hit Rate", ".1f").color(LIFE),
        s("EnergyShield", "Energy Shield", "d").compact().color(ES),
        s("EnergyShieldRegenRecovery", "ES Recovery", ".1f").color(ES),
        s("EnergyShieldLeechGainRate", "ES Leech/On Hit Rate", ".1f").color(ES),
    ]
}

/// PoB's `matchFlags`: the skill has the required flag and not the excluded one.
pub(crate) fn match_flags(
    flag: Option<SkillFlag>,
    not_flag: Option<SkillFlag>,
    flags: SkillFlags,
) -> bool {
    flag.is_none_or(|f| flags.contains(f)) && not_flag.is_none_or(|f| !flags.contains(f))
}

/// Lua's `string.format("%" .. fmt, value)` for the formats display stats use: an optional
/// `+` (or several, which mean the same), an optional precision, `d` or `f`, then literal text
/// (`%%` is a percent sign).
pub(crate) fn c_format(fmt: &str, value: f64) -> String {
    let rest = fmt.trim_start_matches('+');
    let plus = rest.len() < fmt.len();
    let (precision, rest) = match rest.strip_prefix('.') {
        Some(r) => {
            let digits = r.chars().take_while(char::is_ascii_digit).count();
            (r[..digits].parse::<usize>().ok(), &r[digits..])
        }
        None => (None, rest),
    };
    let (conv, tail) = rest.split_at(1);
    let tail = tail.replace("%%", "%");
    let mut number = if conv == "d" {
        // LuaJIT's `%d` drops the fraction (and saturates, like Rust's `as`).
        (value.trunc() as i64).to_string()
    } else if value.is_nan() {
        "nan".to_string()
    } else {
        format!("{value:.*}", precision.unwrap_or(6))
    };
    if plus && !number.starts_with('-') {
        number.insert(0, '+');
    }
    number + &tail
}

/// The part of `FormatStat` that drops trailing zeros: Lua's
/// `valStr:match("^([%+%-]?%d+%.%d+)(%D*)$")`, then the number without trailing `0`s and `.`.
pub(crate) fn trim_zeros(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let int_start = i;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == int_start || bytes.get(i) != Some(&b'.') {
        return s.to_string();
    }
    i += 1;
    let frac_start = i;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == frac_start || bytes[i..].iter().any(u8::is_ascii_digit) {
        return s.to_string();
    }
    let number = s[..i].trim_end_matches('0').trim_end_matches('.');
    format!("{number}{}", &s[i..])
}

/// PoB's `formatNumSep`: thousands separators and the decimal separator in every number of a
/// text, keeping colour codes. Uses our port of Lua's patterns so odd inputs come out the same.
pub fn format_num_sep(text: &str, nf: &NumberFormat) -> String {
    use pob_lua_pattern::str as lp;
    let mut repl = |caps: &[Capture<'_>]| -> Option<Vec<u8>> {
        let m = caps.first()?.to_str().into_owned();
        let colour = lp::match_(&m, "(^x%x%x%x%x%x%x)")
            .ok()
            .flatten()
            .or_else(|| lp::match_(&m, "(%^%d)").ok().flatten())
            .and_then(|c| c.into_iter().next())
            .unwrap_or_default();
        let stripped = lp::gsub(&m, "(^x%x%x%x%x%x%x)", "").map(|r| r.0).unwrap_or_default();
        let stripped = lp::gsub(&stripped, "(%^%d)", "").map(|r| r.0).unwrap_or_default();
        if stripped.is_empty() || (colour.is_empty() && m.contains('^')) {
            return None;
        }
        let (_, _, parts) = lp::find(&stripped, "(-?)(%d+)(%.?%d*)").ok().flatten()?;
        let [minus, integer, fraction] = <[String; 3]>::try_from(parts).ok()?;
        let integer = if nf.show_thousands_separators && !nf.thousands_separator.is_empty() {
            // Groups of three digits from the right.
            let digits: Vec<char> = integer.chars().collect();
            let mut out = String::new();
            for (i, c) in digits.iter().enumerate() {
                if i > 0 && (digits.len() - i) % 3 == 0 {
                    out.push_str(&nf.thousands_separator);
                }
                out.push(*c);
            }
            out
        } else {
            integer
        };
        let fraction = fraction.replacen('.', &nf.decimal_separator, 1);
        Some(format!("{colour}{minus}{integer}{fraction}").into_bytes())
    };
    let pattern = "(%^?x?%x?%x?%x?%x?%x?%x?-?%d+%.?%d+)";
    match pob_lua_pattern::gsub(
        text.as_bytes(),
        pattern.as_bytes(),
        Replacement::Fn(&mut repl),
        None,
    ) {
        Ok((out, _)) => String::from_utf8_lossy(&out).into_owned(),
        Err(_) => text.to_string(),
    }
}

/// PoB's `FormatStat`: a value with its colour, format, separators and over-cap note.
fn format_stat(
    st: &DisplayStat,
    v: f64,
    over_cap: Option<f64>,
    color_override: Option<&str>,
    nf: &NumberFormat,
) -> String {
    let val = v * if st.pc || st.modv { 100.0 } else { 1.0 } - if st.modv { 100.0 } else { 0.0 };
    let mut color = color_override.unwrap_or(if v >= 0.0 { "^7" } else { NEGATIVE });
    if st.label == "Unreserved Life" && v == 0.0 {
        color = NEGATIVE;
    }
    let mut text = None;
    if st.compact && nf.compact_values && val.is_finite() {
        let abs = val.abs();
        text = if abs >= 1e9 {
            Some(format!("{:.1}B", val / 1e9))
        } else if abs >= 1e6 {
            Some(format!("{:.1}M", val / 1e6))
        } else if abs >= 1e4 {
            Some(format!("{:.1}K", val / 1e3))
        } else {
            None
        };
    }
    let text = text.unwrap_or_else(|| trim_zeros(&c_format(st.fmt, val)));
    let mut out = format!("{color}{}", format_num_sep(&text, nf));
    if let Some(over) = over_cap.filter(|o| *o > 0.0) {
        out.push_str(&format!("{GREY} (+{}%)", over.trunc() as i64));
    }
    out
}

/// Lua's `InsertIfNew`.
fn insert_if_new(list: &mut Vec<String>, line: String) {
    if !list.contains(&line) {
        list.push(line);
    }
}

/// `data.misc.DotDpsCap` (see [`Ctx`]).
pub(crate) fn dot_dps_cap(tables: &BTreeMap<String, serde_json::Value>) -> f64 {
    tables
        .get("data_misc.json")
        .and_then(|m| m.get("DotDpsCap"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(35_791_394.0)
}

/// The sidebar for a calculated build: the main skill's note, the player's display stats and
/// the warnings (PoB's `RefreshStatList`, without the passive point warnings, which need the
/// tree: see [`point_warnings`]).
pub fn sidebar(
    env: &Env<'_>,
    tables: &BTreeMap<String, serde_json::Value>,
    nf: &NumberFormat,
) -> Sidebar {
    let mut out = Sidebar::default();
    let skill = env.main_skill.as_ref();
    if let Some(skill) = skill {
        push_info_message(&mut out, skill);
    }
    let dot_cap = dot_dps_cap(tables);
    // The main skill's minion comes first, under its own header.
    if let Some(minion) = &env.minion {
        out.lines.push(StatLine::header("^7Minion:"));
        let minion_skill = minion.main_skill.as_ref();
        if let Some(skill) = minion_skill {
            push_info_message(&mut out, skill);
        }
        let ctx =
            Ctx { actor: &minion.actor, requirement_sources: &env.requirement_sources, dot_cap };
        let flags = minion_skill.map(|s| s.flags).unwrap_or_default();
        add_display_stats(&mut out, &minion_display_stats(), &ctx, flags, nf);
        let q = crate::tools::Q::new(&minion.actor, &env.enemy);
        // The minion's outputs have no cost lists.
        actor_warnings(&mut out.warnings, &minion.actor, &q, &BTreeMap::new());
        out.lines.push(StatLine { height: 10, centred: false, label: None, value: None });
        out.lines.push(StatLine::header("^7Player:"));
    }
    if let Some(s) = skill.filter(|s| s.flags.contains(SkillFlag::Disable)) {
        out.lines.push(StatLine {
            height: 16,
            centred: false,
            label: Some("^7Skill disabled:".into()),
            value: None,
        });
        out.lines.push(StatLine::note(s.disable_reason.clone().unwrap_or_default()));
    }
    let ctx = Ctx { actor: &env.player, requirement_sources: &env.requirement_sources, dot_cap };
    let flags = skill.map(|s| s.flags).unwrap_or_default();
    add_display_stats(&mut out, &display_stats(), &ctx, flags, nf);
    full_dps_lines(&mut out, &env.full_dps.skills, nf);
    let q = crate::tools::Q::player(env);
    actor_warnings(&mut out.warnings, &env.player, &q, &env.cost_warning_lists);
    item_warnings(&mut out.warnings, env);
    out
}

/// The last display stat, `SkillDPS`: each line of the full DPS list, largest first, with what
/// triggers it, then its skill part and the source of a "best" line under it.
///
/// PoB sorts with Lua's `table.sort`, which isn't stable; lines with the same DPS keep their
/// order here.
fn full_dps_lines(out: &mut Sidebar, skills: &[crate::full_dps::FullDpsSkill], nf: &NumberFormat) {
    let mut sorted: Vec<&crate::full_dps::FullDpsSkill> = skills.iter().collect();
    sorted.sort_by(|a, b| (b.dps * b.count).total_cmp(&(a.dps * a.count)));
    let st = s("SkillDPS", "Skill DPS", ".1f").compact();
    for skill in sorted {
        let trigger = match skill.trigger.as_deref() {
            Some(t) if !t.is_empty() => format!("{WARNING} ({t}){CUSTOM}"),
            _ => String::new(),
        };
        let count = if skill.count >= 2.0 {
            let n = skill.count;
            if n.fract() == 0.0 { format!("{}x ", n as i64) } else { format!("{n}x ") }
        } else {
            String::new()
        };
        let label = format!("{CUSTOM}{count}{}{trigger}:", skill.name);
        out.lines
            .push(StatLine::stat(label, format_stat(&st, skill.dps * skill.count, None, None, nf)));
        if let Some(part) = &skill.skill_part {
            out.lines.push(StatLine::note(format!("^8{part}")));
        }
        if let Some(source) = &skill.source {
            out.lines.push(StatLine::note(format!("{WARNING}from {source}")));
        }
    }
}

/// A skill's note (PoB's `infoMessage`), centred; a long one is split at colons (Lua's
/// `gmatch("([^:]+)")`). Its second note (`infoMessage2`) follows in grey.
fn push_info_message(out: &mut Sidebar, skill: &crate::active_skill::ActiveSkill<'_>) {
    let Some(message) = &skill.info_message else { return };
    if message.len() > 40 {
        for part in message.split(':').filter(|p| !p.is_empty()) {
            out.lines.push(StatLine::note(format!("{CUSTOM}{part}")));
        }
    } else {
        out.lines.push(StatLine::note(format!("{CUSTOM}{message}")));
    }
    if let Some(second) = &skill.info_message2 {
        out.lines.push(StatLine::note(format!("^8{second}")));
    }
}

/// PoB's `AddDisplayStatList` for one actor.
fn add_display_stats(
    out: &mut Sidebar,
    stats: &[DisplayStat],
    ctx: &Ctx<'_>,
    flags: SkillFlags,
    nf: &NumberFormat,
) {
    for st in stats {
        if !match_flags(st.flag, st.not_flag, flags) {
            continue;
        }
        let label_color = st.color.unwrap_or("^7");
        let Some(stat) = st.stat else {
            // A gap, unless the list is empty or already ends with one.
            if out.lines.last().is_none_or(|l| l.label.is_some()) {
                out.lines.push(StatLine::gap());
            }
            continue;
        };
        // The value: a number output, or one of a hand's (`MainHand.Accuracy`). Other kinds of
        // value don't occur for display stats.
        let value = match st.child {
            Some(child) => {
                let hand = match stat {
                    "MainHand" => Some(&ctx.actor.hands[0]),
                    "OffHand" => Some(&ctx.actor.hands[1]),
                    _ => None,
                };
                hand.and_then(|h| h.get(child))
            }
            None => ctx.actor.output.get(stat),
        };
        let Some(&OutputValue::Num(v)) = value else { continue };
        let shown = match st.cond {
            Some(cond) => cond(v, ctx),
            None => v != 0.0,
        };
        if shown && !st.hide {
            let over_cap = st
                .over_cap
                .and_then(|k| ctx.get(k))
                .filter(|_| st.over_cap_cond.is_none_or(|c| c(v, ctx)));
            // The value turns red when the stat has a warning output, or a warning that colours.
            let warned = ctx.truthy(&format!("{stat}Warning"))
                || (st.warn_color && st.warn.is_some_and(|w| w(v, ctx).is_some()));
            let mut value = format_stat(st, v, over_cap, warned.then_some(NEGATIVE), nf);
            if let Some(suffix) = st.suffix
                && st.suffix_cond.is_none_or(|c| c(v, ctx))
            {
                let text = match suffix {
                    Suffix::Text(t) => Some(t),
                    Suffix::MaxHit if v == f64::INFINITY => Some("Immune"),
                    Suffix::MaxHit if ctx.truthy("GuardSkillActive") => Some("Guard"),
                    Suffix::MaxHit => None,
                };
                if let Some(text) = text {
                    value.push_str(&format!("{GREY} ({text})"));
                }
            }
            out.lines.push(StatLine::stat(format!("{label_color}{}:", st.label), value));
        }
        if let Some(warn) = st.warn
            && st.cond.is_none_or(|c| c(v, ctx))
            && let Some(line) = warn(v, ctx)
        {
            insert_if_new(&mut out.warnings, line);
        }
    }
}

/// The warnings `AddDisplayStatList` adds after an actor's stats: the skills whose cost the
/// build can't pay (`cost_lists`, from the main calculation), Vixen's Entrapment and more than
/// one Aspect skill. `q` reads the actor's mods.
///
/// PoB adds the cost lines by `pairs` over small tables, in an order that changes from run to
/// run (see docs/upstream-quirks.md, Q61); they are sorted here, as the fixture sorts them.
fn actor_warnings(
    warnings: &mut Vec<String>,
    p: &Actor,
    q: &crate::tools::Q<'_>,
    cost_lists: &BTreeMap<String, Vec<String>>,
) {
    let mut cost_lines = Vec::new();
    for (pool, list) in [
        ("Life", "LifeCostWarningList"),
        ("Mana", "ManaCostWarningList"),
        ("Rage", "RageCostWarningList"),
        ("Energy Shield", "ESCostWarningList"),
    ] {
        if let Some(skills) = cost_lists.get(list) {
            let pool = if p.truthy("EnergyShieldProtectsMana") && pool == "Mana" {
                "Energy Shield and Mana"
            } else {
                pool
            };
            cost_lines.push(format!("You do not have enough {pool} to use: {}", skills.join(", ")));
        }
    }
    for (pool, list) in [
        ("Unreserved life", "LifePercentCostPercentCostWarningList"),
        ("Unreserved Mana", "ManaPercentCostPercentCostWarningList"),
    ] {
        if let Some(skills) = cost_lists.get(list) {
            cost_lines
                .push(format!("You do not have enough {pool}% to use: {}", skills.join(", ")));
        }
    }
    cost_lines.sort();
    for line in cost_lines {
        insert_if_new(warnings, line);
    }
    if p.truthy("VixensTooMuchCastSpeedWarn") {
        insert_if_new(
            warnings,
            "You may have too much cast speed or too little cooldown reduction to effectively use Vixen's Curse replacement".into(),
        );
    }
    if p.truthy("VixenModeNoVixenGlovesWarn") {
        insert_if_new(
            warnings,
            "Vixen's calculation mode for Doom Blast is selected but you do not have Vixen's Entrapment Embroidered Gloves equipped".into(),
        );
    }
    let mut aspects = usize::from(p.out("CrabBarriersMax") > 0.0 && p.out("CrabBarriers") > 0.0);
    for conds in [
        &["Condition:AspectOfTheSpiderActive"][..],
        &["Condition:CatsAgilityActive", "Condition:CatsStealthActive"],
        &["Condition:AviansFlightActive", "Condition:AviansMightActive"],
    ] {
        if aspects < 2 && q.flag_any(conds) {
            aspects += 1;
        }
    }
    if aspects > 1 {
        insert_if_new(warnings, "You have more than one Aspect skill active".into());
    }
}

/// PoB's `InsertItemWarnings`: jewel limits, too many gems in a slot, missing anoints.
fn item_warnings(warnings: &mut Vec<String>, env: &Env<'_>) {
    let gear = &env.gear;
    for jewel in &gear.jewel_limit_warnings {
        insert_if_new(warnings, format!("You are exceeding jewel limit with the jewel {jewel}"));
    }
    for slot in &gear.socket_limit_warnings {
        insert_if_new(warnings, format!("You have too many gems in your {slot} slot"));
    }
    if !gear.missing_anoints.is_empty() {
        insert_if_new(
            warnings,
            format!(
                "You have eligible items missing an anoint: {}",
                gear.missing_anoints.join(", ")
            ),
        );
    }
}

/// The passive point warnings of PoB's `EstimatePlayerProgress`: more points allocated than a
/// level 100 character has (99 from levels, 23 from quests, plus extra points such as the
/// bandit's), or more than 8 ascendancy points of either kind.
pub fn point_warnings(
    used: u32,
    ascendancy: u32,
    secondary: u32,
    extra_points: f64,
) -> Vec<String> {
    let mut out = Vec::new();
    if f64::from(used) > 99.0 + 23.0 + extra_points {
        out.push("You have too many passive points allocated".to_string());
    }
    if ascendancy > 8 {
        out.push("You have too many ascendancy points allocated".to_string());
    }
    if secondary > 8 {
        out.push("You have too many secondary ascendancy points allocated".to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_lua() {
        assert_eq!(c_format(".1f", 1447.65), "1447.7");
        assert_eq!(c_format("d%%", 150.0), "150%");
        assert_eq!(c_format("+d%%", -3.7), "-3%");
        assert_eq!(c_format("+d%%", 0.0), "+0%");
        assert_eq!(c_format("++d%%", 3.0), "+3%");
        assert_eq!(c_format(".2fs", 0.5), "0.50s");
        assert_eq!(c_format(".0f", f64::INFINITY), "inf");
        assert_eq!(trim_zeros("1.20"), "1.2");
        assert_eq!(trim_zeros("5.00%"), "5%");
        assert_eq!(trim_zeros("-0.00"), "-0");
        assert_eq!(trim_zeros("150%"), "150%");
        let nf = NumberFormat::default();
        assert_eq!(format_num_sep("12345.678", &nf), "12,345.678");
        assert_eq!(format_num_sep("-1234", &nf), "-1,234");
        assert_eq!(format_num_sep("+1234%", &nf), "+1,234%");
        assert_eq!(format_num_sep("123456", &nf), "123,456");
        assert_eq!(format_num_sep("5", &nf), "5");
    }

    /// PoB's table gives `WithPoisonDPS` both `flag = "poison"` and `flag = "notAverage"`;
    /// Lua keeps the last key, so a skill without poison still shows it.
    #[test]
    fn duplicate_flag_keeps_the_last() {
        let stats = display_stats();
        let poison = stats.iter().find(|s| s.stat == Some("WithPoisonDPS")).unwrap();
        assert_eq!(poison.flag, Some(SkillFlag::NotAverage));
        let impale = stats.iter().find(|s| s.label == "Impale Damage").unwrap();
        assert_eq!(impale.flag, Some(SkillFlag::ShowAverage));
    }

    /// The power report takes the first display stat's format, ×100 for `pc` and `mod`
    /// stats, and PoB's `".1f"` for a stat the sidebar doesn't list.
    #[test]
    fn power_formats() {
        assert_eq!(power_format("Life"), ("d", 1.0));
        assert_eq!(power_format("CombinedDPS"), (".1f", 1.0));
        assert_eq!(power_format("CritMultiplier"), ("d%%", 100.0));
        assert_eq!(power_format("EffectiveMovementSpeedMod"), ("+d%%", 100.0));
        assert_eq!(power_format("LifeRegen"), (".1f", 1.0));
    }
}
