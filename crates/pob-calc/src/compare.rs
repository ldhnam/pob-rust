//! Stat comparisons for tooltips: "Equipping this item in Ring 1 will give you: ...".
//!
//! [`compare_outputs`] is Path of Building's `Build:AddStatComparesToTooltip`: the sidebar's
//! stats that differ between two calculations, one coloured line each. [`compare_item`] is
//! `ItemsTab:AddItemStatDifferences`: it swaps an item into each slot it fits (or takes it out,
//! or switches a flask on or off) with the misc calculator and compares the result with the
//! build. [`compare_node`] is the same for a passive (`PassiveTreeView:AddNodeTooltip`):
//! allocating it, or unallocating it. [`compare_gem`] is a gem chosen in the picker, and
//! [`BuildChange`] with [`compare_change`] what a click on a gem's box, a config option or
//! another tree would do. Lines keep PoB's colour codes (`^7`, `^xRRGGBB`).
//!
//! Jewels that change the tree (timeless jewels, Intuitive Leap, Impossible Escape) are compared
//! on a tree rebuilt with them ([`JewelSpec`]). A flask's or tincture's lines
//! start with what it does on this character (`flask_stats.rs`).

use std::cmp::Ordering;

use pob_build::model::{Build, ConfigValue, Gem, LoadContext};
use pob_items::ParsedItem;
use pob_tree::NodeKind;
use pob_types::SkillFlags;

use crate::env::{CalcOverride, Env, GemOverride};
use crate::items::Slot;
use crate::output::MiscCalculator;
use crate::sidebar::colors::{NEGATIVE, POSITIVE};
use crate::sidebar::{
    Ctx, DisplayStat, NumberFormat, c_format, display_stats, dot_dps_cap, format_num_sep,
    match_flags, minion_display_stats, trim_zeros,
};
use crate::tree::JewelSpec;

/// The stats compared with a percentage too (PoB's `compPercent`).
const COMP_PERCENT: &[&str] = &[
    "Armour",
    "AverageBurstDamage",
    "AverageDamage",
    "AverageHit",
    "BleedDPS",
    "BleedDamage",
    "BurningGroundDPS",
    "CausticGroundDPS",
    "ChannelTimeToTrigger",
    "ChaosMaximumHitTaken",
    "ColdMaximumHitTaken",
    "CombinedAvg",
    "CombinedDPS",
    "CorruptingBloodDPS",
    "CullingDPS",
    "DecayDPS",
    "ESCost",
    "ESPerSecondCost",
    "ESPercentPerSecondCost",
    "EnergyShield",
    "EnergyShieldLeechGainPerHit",
    "EnergyShieldLeechGainRate",
    "Evasion",
    "FireMaximumHitTaken",
    "FullDPS",
    "FullDotDPS",
    "HitSpeed",
    "HitTime",
    "IgniteDPS",
    "IgniteDamage",
    "ImpaleDPS",
    "KineticFusilladeMaxEffectiveAPS",
    "Life",
    "LifeCost",
    "LifeLeechGainPerHit",
    "LifeLeechGainRate",
    "LifePerSecondCost",
    "LifePercentCost",
    "LifePercentPerSecondCost",
    "LifeUnreserved",
    "LightningMaximumHitTaken",
    "Mana",
    "ManaCost",
    "ManaLeechGainPerHit",
    "ManaLeechGainRate",
    "ManaPerSecondCost",
    "ManaPercentCost",
    "ManaPercentPerSecondCost",
    "ManaUnreserved",
    "MineLayingTime",
    "MirageBurningGroundDPS",
    "MirageCausticGroundDPS",
    "MirageDPS",
    "PhysicalMaximumHitTaken",
    "PoisonDPS",
    "PoisonDamage",
    "PvpAverageDamage",
    "PvpAverageHit",
    "PvpTotalDPS",
    "Rage",
    "RageCost",
    "RagePerSecondCost",
    "RageRegenRecovery",
    "ReservationDPS",
    "SoulCost",
    "Speed",
    "TotalDPS",
    "TotalDot",
    "TotalDotDPS",
    "TotalEHP",
    "TotemPlacementTime",
    "TrapThrowingTime",
    "WarcryCastTime",
    "Ward",
    "WithBleedDPS",
    "WithDotDPS",
    "WithIgniteAverageDamage",
    "WithIgniteDPS",
    "WithImpaleDPS",
    "WithPoisonDPS",
];

/// The stats that are better when lower (PoB's `lowerIsBetter`).
const LOWER_IS_BETTER: &[&str] = &[
    "ChannelTimeToTrigger",
    "Cooldown",
    "ESCost",
    "ESPerSecondCost",
    "ESPercentPerSecondCost",
    "HitTime",
    "LifeCost",
    "LifePerSecondCost",
    "LifePercentCost",
    "LifePercentPerSecondCost",
    "ManaCost",
    "ManaPerSecondCost",
    "ManaPercentCost",
    "ManaPercentPerSecondCost",
    "MineLayingTime",
    "PvPTotalTakenHit",
    "RageCost",
    "RagePerSecondCost",
    "ReqDex",
    "ReqInt",
    "ReqOmni",
    "ReqStr",
    "SealCooldown",
    "SoulCost",
    "TimeMaxSeals",
    "TotalBuildDegen",
    "TotemPlacementTime",
    "TrapCooldown",
    "TrapThrowingTime",
    "WarcryCastTime",
];

/// A stat's [percentage shown, lower is better] in comparisons. The minion's list has one
/// difference: no percentage for the hit rate.
fn comparison_flags(stat: &str, minion: bool) -> (bool, bool) {
    let percent = COMP_PERCENT.contains(&stat) && !(minion && stat == "HitSpeed");
    (percent, LOWER_IS_BETTER.contains(&stat))
}

/// Every display stat with its comparison flags, `(stat, percentage, lower is better)`: the
/// player's list, then the minion's. For the test that checks them against PoB's.
pub fn comparison_stats() -> [Vec<(&'static str, bool, bool)>; 2] {
    [(display_stats(), false), (minion_display_stats(), true)].map(|(stats, minion)| {
        let names = stats.iter().filter_map(|s| s.stat);
        names
            .map(|s| {
                let (percent, lower) = comparison_flags(s, minion);
                (s, percent, lower)
            })
            .collect()
    })
}

/// PoB's `CompareStatList` for one actor: a line per stat that changed, after `header` when
/// there is any. `per_points` adds the change per passive point.
#[allow(clippy::too_many_arguments)]
fn compare_stat_list(
    out: &mut Vec<String>,
    stats: &[DisplayStat],
    minion: bool,
    flags: SkillFlags,
    base: &Ctx<'_>,
    new: &Ctx<'_>,
    header: &str,
    per_points: Option<f64>,
    nf: &NumberFormat,
) -> usize {
    let mut count = 0;
    for st in stats {
        let Some(stat) = st.stat else { continue };
        if st.child.is_some() || !match_flags(st.flag, st.not_flag, flags) {
            continue;
        }
        let (new_v, base_v) = (new.or0(stat), base.or0(stat));
        let mut diff = new_v - base_v;
        if stat == "FullDPS" && new.get(stat).is_none() {
            diff = 0.0;
        }
        // Two infinite values give NaN here, which counts as no change, as in Lua.
        let changed = diff > 0.001 || diff < -0.001;
        if !changed || st.cond.is_some_and(|c| !c(new_v, new) && !c(base_v, base)) {
            continue;
        }
        if count == 0 {
            // PoB's tooltip splits text at line breaks.
            out.extend(header.split('\n').map(str::to_string));
        }
        count += 1;
        let (percent, lower) = comparison_flags(stat, minion);
        let color = if (diff < 0.0) == lower { POSITIVE } else { NEGATIVE };
        let val = diff * if st.pc || st.modv { 100.0 } else { 1.0 };
        let fmt = format!("+{}", st.fmt);
        let text = format_num_sep(&trim_zeros(&c_format(&fmt, val)), nf);
        let mut line = format!("{color}{text} {}", st.label);
        let mut per_point_percent = String::new();
        if percent && new_v != 0.0 && base_v != 0.0 {
            let pc = new_v / base_v * 100.0 - 100.0;
            line.push_str(&format!(" ({}%)", c_format("+.1f", pc)));
            if let Some(n) = per_points {
                per_point_percent = format!(" ({}%)", c_format("+.1f", pc / n));
            }
        }
        if let Some(n) = per_points {
            let each = c_format(&fmt, val / n);
            line.push_str(&format!(" ^8[{each}{per_point_percent} per point]"));
        }
        out.push(line);
    }
    count
}

/// The sidebar stats that change from `base` to `new`, as tooltip lines under `header` (PoB's
/// `AddStatComparesToTooltip`): the minion's, then the player's. Empty when nothing changes.
/// `per_points` (PoB's `nodeCount`) adds the change per passive point.
pub fn compare_outputs(
    ctx: &pob_build::model::LoadContext<'_>,
    base: &Env<'_>,
    new: &Env<'_>,
    header: &str,
    per_points: Option<f64>,
    nf: &NumberFormat,
) -> Vec<String> {
    let mut out = Vec::new();
    let dot_cap = dot_dps_cap(&ctx.game.tables);
    let sources = &base.requirement_sources;
    let side = |actor| Ctx { actor, requirement_sources: sources, dot_cap };
    let mut header = header.to_string();
    if let (Some(a), Some(b)) = (&base.minion, &new.minion) {
        let flags = a.main_skill.as_ref().map(|s| s.flags).unwrap_or_default();
        let minion_header = format!("{header}\n^7Minion:");
        let count = compare_stat_list(
            &mut out,
            &minion_display_stats(),
            true,
            flags,
            &side(&a.actor),
            &side(&b.actor),
            &minion_header,
            per_points,
            nf,
        );
        header = if count > 0 { "^7Player:".into() } else { format!("{header}\n^7Player:") };
    }
    let flags = base.main_skill.as_ref().map(|s| s.flags).unwrap_or_default();
    compare_stat_list(
        &mut out,
        &display_stats(),
        false,
        flags,
        &side(&base.player),
        &side(&new.player),
        &header,
        per_points,
        nf,
    );
    out
}

/// What PoB's tooltip says about a jewel socket besides its name: which threshold jewels the
/// passives around it are enough for (40 of an attribute in the Medium radius).
///
/// Empty for a socket without a radius (one inside a cluster jewel).
pub fn socket_lines(calc: &MiscCalculator<'_>, id: u32) -> Vec<String> {
    use crate::sidebar::colors::{DEXTERITY, INTELLIGENCE, STRENGTH};
    let (build, ctx) = (calc.build, calc.ctx);
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let Some(spec) = spec else { return Vec::new() };
    let Some(tree) = ctx.tree(&spec.tree_version) else { return Vec::new() };
    let view = crate::tree::TreeView::new(build, ctx, spec, &tree, &CalcOverride::default());
    let (radius, granted) = (&calc.base.radius_jewels, &calc.base.granted_passives);
    let Some(totals) = crate::tree::attributes_near(&view, radius, granted, id) else {
        return Vec::new();
    };
    let names = [(STRENGTH, "Strength"), (DEXTERITY, "Dexterity"), (INTELLIGENCE, "Intelligence")];
    totals
        .iter()
        .zip(names)
        .filter(|(total, _)| **total >= 40.0)
        .map(|(_, (colour, name))| format!("^7Can support {colour}{name} ^7threshold jewels"))
        .collect()
}

/// The comparison lines of a passive's tooltip (the "Mod differences" part of PoB's
/// `AddNodeTooltip`): what allocating the node gives, then the node with the path to it; for an
/// allocated node, what unallocating it gives, then the node with those that depend on it; for
/// one an item grants, what losing it gives.
///
/// `path` is the way to an unallocated node, the node included; `None` takes the shortest.
/// Empty for class starts and allocated jewel sockets, whose tooltips compare nothing in PoB.
pub fn compare_node(
    calc: &MiscCalculator<'_>,
    id: u32,
    path: Option<&[u32]>,
    nf: &NumberFormat,
) -> Vec<String> {
    let (build, ctx) = (calc.build, calc.ctx);
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let Some(spec) = spec else { return Vec::new() };
    let Some(tree) = ctx.tree(&spec.tree_version) else { return Vec::new() };
    let view = crate::tree::TreeView::new(build, ctx, spec, &tree, &CalcOverride::default());
    let graph = view.graph();
    let Some(node) = graph.nodes.get(&id) else { return Vec::new() };
    let allocated = spec.spec.alloc.contains(&id);
    if matches!(node.kind, NodeKind::ClassStart | NodeKind::AscendancyStart)
        || (allocated && node.kind == NodeKind::JewelSocket)
    {
        return Vec::new();
    }
    let compare = |ov: CalcOverride, header: &str, points: Option<f64>| {
        compare_outputs(ctx, &calc.base, &calc.calc(ov, true), header, points, nf)
    };
    let none = CalcOverride::default;
    let granted = calc.base.granted_passives.contains(&id);
    let mut lines;
    if allocated {
        let ov = CalcOverride { remove_nodes: [id].into(), ..none() };
        lines = compare(ov, "^7Unallocating this node will give you:", None);
        let depends = crate::power::depends(&spec.spec, graph, id);
        if depends.len() > 1 && !granted {
            let points = Some(depends.len() as f64);
            let ov = CalcOverride { remove_nodes: depends, ..none() };
            let header = "^7Unallocating this node and all nodes depending on it will give you:";
            lines.extend(compare(ov, header, points));
        }
    } else if granted {
        let ov = CalcOverride { remove_granted: Some(id), ..none() };
        let header = "^7This node is granted by an item. Removing it will give you:";
        lines = compare(ov, header, None);
    } else {
        // A mastery without a chosen effect gives nothing by itself, only the path to it does.
        let undecided = node.kind == NodeKind::Mastery && !spec.overrides.contains_key(&id);
        lines = if undecided {
            Vec::new()
        } else {
            let ov = CalcOverride { add_nodes: [id].into(), ..none() };
            compare(ov, "^7Allocating this node will give you:", None)
        };
        let paths;
        let path = match path {
            Some(path) => path,
            None => {
                paths = spec.spec.paths(graph);
                paths.path.get(&id).map_or(&[][..], Vec::as_slice)
            }
        };
        // A node in an Intuitive Leap's radius needs no path.
        if path.len() > 1 && !spec.spec.leap_held(graph, id) {
            let add_nodes = path.iter().copied().filter(|n| !(undecided && *n == id)).collect();
            let ov = CalcOverride { add_nodes, ..none() };
            let header = "^7Allocating this node and all nodes leading to it will give you:";
            lines.extend(compare(ov, header, Some(path.len() as f64)));
        }
    }
    if lines.is_empty() && granted {
        let text = "^7This node is granted by an item. Removing it will cause no changes";
        lines.push(text.to_string());
    } else if lines.is_empty() {
        // PoB means to add "or the nodes leading to it" here, but never does (see
        // docs/upstream-quirks.md, Q71).
        let verb = if allocated { "unallocating" } else { "allocating" };
        lines.push(format!("^7No changes from {verb} this node."));
    }
    lines
}

/// The stat changes of giving a mastery an effect (a row's tooltip in PoB's mastery popup): for an
/// allocated one the change from its effect now, else what allocating it gives, then the mastery
/// with the path to it. `path` is as for [`compare_node`].
pub fn compare_mastery(
    calc: &MiscCalculator<'_>,
    id: u32,
    effect: u32,
    path: Option<&[u32]>,
    nf: &NumberFormat,
) -> Vec<String> {
    let (build, ctx) = (calc.build, calc.ctx);
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let Some(spec) = spec else { return Vec::new() };
    let Some(tree) = ctx.tree(&spec.tree_version) else { return Vec::new() };
    let compare = |nodes: &[u32], header: &str, points: Option<f64>| {
        let ov = CalcOverride {
            add_nodes: nodes.iter().copied().collect(),
            mastery_effects: [(id, effect)].into(),
            ..CalcOverride::default()
        };
        compare_outputs(ctx, &calc.base, &calc.calc(ov, true), header, points, nf)
    };
    let allocated = spec.spec.alloc.contains(&id);
    let mut lines;
    if allocated {
        lines = compare(&[id], "^7Reallocating this node will give you:", None);
    } else {
        lines = compare(&[id], "^7Allocating this node will give you:", None);
        // The graph with the cluster jewels' passives, which the path can go through.
        let view = crate::tree::TreeView::new(build, ctx, spec, &tree, &CalcOverride::default());
        let paths;
        let path = match path {
            Some(path) => path,
            None => {
                paths = spec.spec.paths(view.graph());
                paths.path.get(&id).map_or(&[][..], Vec::as_slice)
            }
        };
        if path.len() > 1 && !spec.spec.leap_held(view.graph(), id) {
            let header = "^7Allocating this node and all nodes leading to it will give you:";
            lines.extend(compare(path, header, Some(path.len() as f64)));
        }
    }
    if lines.is_empty() {
        let verb = if allocated { "unallocating" } else { "allocating" };
        lines.push(format!("^7No changes from {verb} this node."));
    }
    lines
}

/// The stat changes in the tooltip of a cluster jewel's notable, from its passive in the tree data
/// (PoB's `AppendAddedNotableTooltip`): the build with the notable allocated, without the jewel.
pub fn compare_notable(calc: &MiscCalculator<'_>, name: &str, nf: &NumberFormat) -> Vec<String> {
    let (build, ctx) = (calc.build, calc.ctx);
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let Some(tree) = spec.and_then(|spec| ctx.tree(&spec.tree_version)) else { return Vec::new() };
    let Some((id, _)) = pob_tree::cluster_passive(&tree.raw, name) else { return Vec::new() };
    let output =
        calc.calc(CalcOverride { add_nodes: [id].into(), ..CalcOverride::default() }, false);
    let header = format!("^7Allocating {name} will give you: ");
    let lines = compare_outputs(ctx, &calc.base, &output, &header, None, nf);
    if lines.is_empty() { vec![format!("^7Allocating {name} changes nothing.")] } else { lines }
}

/// A gem picked for a socket group's slot, compared with the build (the gem picker's
/// tooltip). `use_full_dps` adds the full DPS; PoB only does so when it sorts gems by it.
pub fn compare_gem(
    calc: &MiscCalculator<'_>,
    gem: GemOverride,
    use_full_dps: bool,
    nf: &NumberFormat,
) -> Vec<String> {
    let env = calc.calc(CalcOverride { gem: Some(gem), ..CalcOverride::default() }, use_full_dps);
    let header = "^7Selecting this gem will give you:";
    compare_outputs(calc.ctx, &calc.base, &env, header, None, nf)
}

/// A change to the build that a control's tooltip compares: what a click on it would do.
/// Places are counted from 0.
#[derive(Debug, Clone, PartialEq)]
pub enum BuildChange {
    /// A gem's enabled box clicked, by socket group and gem.
    ToggleGem { group: usize, gem: usize },
    /// A gem's quality set to 20.
    GemQuality { group: usize, gem: usize },
    /// A config option set to a value: a box ticked or unticked, or a list's choice.
    Config { var: String, value: ConfigValue },
    /// A group of custom modifiers switched on or off, by its place in the config set.
    ToggleModGroup(usize),
    /// Another passive tree chosen.
    Tree(usize),
}

impl BuildChange {
    /// A copy of the build with the change and the tooltip's header for it, or `None` when
    /// the build has no such gem, group or tree.
    pub fn apply(&self, build: &Build, ctx: &LoadContext<'_>) -> Option<(Build, &'static str)> {
        let mut b = build.clone();
        let header = match self {
            BuildChange::ToggleGem { group, gem } => {
                let gem = gem_mut(&mut b, *group, *gem)?;
                gem.enabled = !gem.enabled;
                if gem.enabled {
                    "^7Enabling this gem will give you:"
                } else {
                    "^7Disabling this gem will give you:"
                }
            }
            BuildChange::GemQuality { group, gem } => {
                gem_mut(&mut b, *group, *gem)?.quality = Some(20.0);
                "^7Setting to 20 quality will give you:"
            }
            BuildChange::Config { var, value } => {
                let set = b.config.sets.get_mut(&b.config.active_config_set)?;
                set.input.insert(var.clone(), value.clone());
                b.rebuild_config(ctx);
                if matches!(value, ConfigValue::Bool(_)) {
                    "^7Toggling this option will give you:"
                } else {
                    "^7Selecting this option will give you:"
                }
            }
            BuildChange::ToggleModGroup(index) => {
                let set = b.config.sets.get_mut(&b.config.active_config_set)?;
                let block = set.custom_mods.get_mut(*index)?;
                block.enabled = !block.enabled;
                let enabled = block.enabled;
                b.rebuild_config(ctx);
                if enabled {
                    "^7Enabling this group will give you:"
                } else {
                    "^7Disabling this group will give you:"
                }
            }
            BuildChange::Tree(index) => {
                b.tree.specs.get(*index)?;
                b.tree.active_spec = index + 1;
                "^7Switching to this tree will give you:"
            }
        };
        Some((b, header))
    }
}

/// A gem of the active skill set.
fn gem_mut(build: &mut Build, group: usize, gem: usize) -> Option<&mut Gem> {
    let skills = &mut build.skills;
    let set = skills.sets.iter_mut().find(|s| s.id == skills.active_skill_set)?;
    set.groups.get_mut(group)?.gems.get_mut(gem)
}

/// The comparison lines for a changed copy of the build (from [`BuildChange::apply`]).
pub fn compare_change<'c>(
    calc: &MiscCalculator<'c>,
    changed: &'c Build,
    header: &str,
    nf: &NumberFormat,
) -> Vec<String> {
    let env = calc.calc_build(changed, CalcOverride::default(), true);
    compare_outputs(calc.ctx, &calc.base, &env, header, None, nf)
}

/// PoB's colour code for a rarity (`colorCodes[item.rarity]`).
fn rarity_code(rarity: &str) -> &'static str {
    match rarity {
        "MAGIC" => "^x8888FF",
        "RARE" => "^xFFFF77",
        "UNIQUE" => "^xAF6025",
        "RELIC" => "^x60C060",
        _ => "^xC8C8C8",
    }
}

/// Whether a jewel changes which passives are allocated or what they are (PoB's
/// `itemChangesPassiveTree`).
fn changes_tree(item: Option<&ParsedItem>) -> bool {
    let Some(item) = item.filter(|i| i.item_type.as_deref() == Some("Jewel")) else {
        return false;
    };
    let Some(data) = item.mods.as_ref().and_then(|m| m.jewel_data.as_ref()) else { return false };
    let has = |key: &str| data.values.contains_key(key);
    has("conqueredBy")
        || item.jewel_radius_index.is_some()
            && (has("intuitiveLeapLike") || has("impossibleEscapeKeystone"))
}

/// A slot an item can be compared in.
pub(crate) struct CompareSlot {
    pub(crate) name: String,
    /// The slot's label in PoB: "Weapon 1" for its swap slot too, "Socket #2", "Abyssal #1".
    label: String,
    /// The item in the slot.
    pub(crate) current: Option<u32>,
}

/// The slots of the build's active item set and tree, with what's in them.
pub(crate) struct Slots<'a, 'c> {
    calc: &'a MiscCalculator<'c>,
    set: Option<&'c pob_build::model::ItemSetData>,
    spec: Option<&'c pob_build::model::Spec>,
    pub(crate) second_set: bool,
}

impl<'a, 'c> Slots<'a, 'c> {
    pub(crate) fn new(calc: &'a MiscCalculator<'c>) -> Self {
        let items = &calc.build.items;
        let set = (items.item_sets.iter().find(|s| s.id == items.active_item_set))
            .or_else(|| items.item_sets.first());
        let tree = &calc.build.tree;
        Slots {
            calc,
            set,
            spec: tree.specs.get(tree.active_spec.saturating_sub(1)),
            second_set: set.and_then(|s| s.use_second_weapon_set).unwrap_or(false),
        }
    }

    /// The item in an equipment slot.
    fn in_slot(&self, name: &str) -> Option<&'c ParsedItem> {
        let id = self.set?.slots.get(name)?.item_id;
        self.calc.build.items.items.get(&id)
    }

    pub(crate) fn base(&self, item: &ParsedItem) -> Option<&'c pob_data::raw::RawItemBase> {
        self.calc.ctx.items.bases.get(item.base_name.as_deref()?)
    }

    /// Every slot in use that PoB shows, in its order: the active weapon set's, abyssal sockets
    /// the parent item has, allocated jewel sockets, and those of the build's tree version.
    pub(crate) fn shown(&self) -> Vec<CompareSlot> {
        let ctx = self.calc.ctx;
        let sockets = ctx.tree(&ctx.latest_tree).map(|t| crate::items::tree_sockets(&t));
        let version = self.spec.map_or("", |s| s.tree_version.as_str());
        let extra_ring = crate::tools::Q::player(&self.calc.base).flag("AdditionalRingSlot");
        let mut socket_count = 0;
        let mut out = Vec::new();
        for slot in crate::items::ordered_slots(&sockets.unwrap_or_default()) {
            let Slot { name, weapon_set, parent, num, node } = slot;
            if weapon_set.is_some_and(|ws| (ws == 2) != self.second_set) {
                continue;
            }
            if let Some(node) = node {
                let Some(spec) = self.spec.filter(|s| s.spec.alloc.contains(&node)) else {
                    continue;
                };
                socket_count += 1;
                let label = format!("Socket #{socket_count}");
                out.push(CompareSlot { name, label, current: spec.jewels.get(&node).copied() });
                continue;
            }
            let shown = match (name.as_str(), &parent) {
                (_, Some(parent)) => self
                    .in_slot(parent)
                    .is_some_and(|p| p.abyssal_socket_count as usize >= num.unwrap_or(0)),
                ("Graft 1" | "Graft 2", _) => version.contains("3_27"),
                ("Ring 3", _) => extra_ring,
                ("Head" | "Body" | "Arm" | "Leg", _) => version.contains("3_30"),
                _ => true,
            };
            if shown {
                let label = match parent {
                    Some(_) => format!("Abyssal #{}", num.unwrap_or(0)),
                    None => name.trim_end_matches(" Swap").to_string(),
                };
                let current = self.in_slot(&name).and_then(|i| i.id);
                out.push(CompareSlot { name, label, current });
            }
        }
        out
    }

    /// Whether an item can go in a slot next to what's equipped (PoB's `IsItemValidForSlot`).
    pub(crate) fn fits(&self, item: &ParsedItem, slot: &str) -> bool {
        let Some(base) = self.base(item) else { return false };
        let ty = item.item_type.as_deref().unwrap_or("");
        let sub_type = base.sub_type.as_deref();
        // "Ring 2" is of type "Ring"; names that don't end in a number stay whole.
        let (slot_type, number) = match slot.rsplit_once(' ') {
            Some((t, n)) if n.bytes().all(|b| b.is_ascii_digit()) => (t, n.parse::<u32>().ok()),
            _ => (slot, None),
        };
        if slot_type == "Jewel" {
            let Some(node) = number else { return false };
            return self.jewel_fits(item, node);
        }
        if ty == slot_type {
            return true;
        }
        let one_handed =
            |t: &str| crate::active_skill::weapon_type_info(t).is_some_and(|(one, _, _)| one);
        match (ty, slot) {
            ("Viscera", _) if base.tags.contains_key(&format!("viscera_{}", lower_first(slot))) => {
                true
            }
            ("Tincture", _) if slot_type == "Flask" => true,
            ("Jewel", _) if sub_type == Some("Abyss") && slot.contains("Abyssal Socket") => true,
            (_, "Weapon 1" | "Weapon 1 Swap") => base.weapon.is_some(),
            (_, "Weapon 2" | "Weapon 2 Swap") => {
                let main = if slot == "Weapon 2" { "Weapon 1" } else { "Weapon 1 Swap" };
                let main = self.in_slot(main).and_then(|i| i.item_type.as_deref());
                match main {
                    None => ty == "Shield" || one_handed(ty),
                    Some("Bow") => ty == "Quiver",
                    Some(main) if one_handed(main) => {
                        ty == "Shield" || one_handed(ty) && (main == "Wand") == (ty == "Wand")
                    }
                    Some(_) => false,
                }
            }
            _ => false,
        }
    }

    /// Whether an item is a jewel that fits this socket of the tree.
    fn jewel_fits(&self, item: &ParsedItem, node: u32) -> bool {
        let Some(tree) = self.spec.and_then(|s| self.calc.ctx.tree(&s.tree_version)) else {
            return false;
        };
        let Some(base) = self.base(item) else { return false };
        pob_build::sockets::jewel_fits(
            &tree.raw,
            node,
            item.base_name.as_deref().unwrap_or(""),
            base,
        )
    }
}

/// The text with its first letter in lower case.
fn lower_first(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map_or_else(String::new, |c| c.to_ascii_lowercase().to_string() + chars.as_str())
}

/// One slot's comparison, with what PoB orders the slots by.
struct SlotResult {
    slot: CompareSlot,
    lines: Vec<String>,
    same_unique: bool,
    /// An empty slot, a similar item in it, then the full DPS, combined DPS and effective hit
    /// pool with the item there.
    order: [Option<f64>; 5],
}

/// PoB's order for the slots: highest value first, value by value (one that is missing on
/// either side doesn't count), then the label and slot name, also descending.
fn slot_order(a: &SlotResult, b: &SlotResult) -> Ordering {
    for pair in a.order.iter().zip(&b.order) {
        if let (Some(a), Some(b)) = pair
            && let Some(o @ (Ordering::Less | Ordering::Greater)) = b.partial_cmp(a)
        {
            return o;
        }
    }
    b.slot.label.cmp(&a.slot.label).then_with(|| b.slot.name.cmp(&a.slot.name))
}

/// The comparison lines of an item's tooltip (PoB's `AddItemStatDifferences`): what equipping
/// it in each slot it fits gives, what removing it gives where it is equipped, or what
/// switching a flask or tincture on or off gives.
///
/// An item of the build is known by its id; one without an id (from the unique list, or not
/// saved yet) is new. With `slot`, only that slot is compared (PoB does this when the pointer
/// is on a slot, with its default "Show tooltips only for affected slots" option).
pub fn compare_item(
    calc: &MiscCalculator<'_>,
    item: &ParsedItem,
    slot: Option<&str>,
    nf: &NumberFormat,
) -> Vec<String> {
    let slots = Slots::new(calc);
    let Some(base) = slots.base(item) else { return Vec::new() };
    let compare =
        |env: &Env<'_>, header: &str| compare_outputs(calc.ctx, &calc.base, env, header, None, nf);
    if base.flask.is_some() || base.tincture.is_some() {
        let (kind, list) = if base.flask.is_some() {
            ("flask", &calc.base.gear.flasks)
        } else {
            ("tincture", &calc.base.gear.tinctures)
        };
        let active = list.iter().any(|f| f.active && item.id.is_some() && f.item.id == item.id);
        let ov = CalcOverride { toggle_flask: Some(item.clone()), ..CalcOverride::default() };
        let verb = if active { "Deactivating" } else { "Activating" };
        let mut lines = if base.flask.is_some() {
            let empty = (1..=5).filter(|n| slots.in_slot(&format!("Flask {n}")).is_none()).count();
            crate::flask_stats::flask_stats(&calc.base, item, base, empty)
        } else {
            crate::flask_stats::tincture_stats(&calc.base, item, base)
        };
        let header = format!("^7{verb} this {kind} will give you:");
        lines.extend(compare(&calc.calc(ov, true), &header));
        return lines;
    }
    let unique = |i: &ParsedItem| matches!(i.rarity.as_str(), "UNIQUE" | "RELIC");
    let compare_slot = |slot: CompareSlot| -> Option<SlotResult> {
        let current = slot.current.and_then(|id| calc.build.items.items.get(&id));
        let removing = item.id.is_some() && current.is_some_and(|c| c.id == item.id);
        let new_item = (!removing).then_some(item);
        let socket = slot.name.strip_prefix("Jewel ").and_then(|id| id.parse::<u32>().ok());
        let spec = match (socket, slots.spec) {
            (Some(socket), Some(spec)) if changes_tree(Some(item)) || changes_tree(current) => {
                let over_limit = &calc.base.gear.over_limit;
                calc.ctx.tree(&spec.tree_version).map(|tree| {
                    let change = (socket, new_item);
                    let (build, ctx) = (calc.build, calc.ctx);
                    std::rc::Rc::new(JewelSpec::new(build, ctx, spec, &tree, change, over_limit))
                })
            }
            _ => None,
        };
        let rep_slot = Some((slot.name.clone(), new_item.cloned()));
        let env = calc.calc(CalcOverride { rep_slot, spec, ..CalcOverride::default() }, true);
        let header = if removing {
            format!("^7Removing this item from {} will give you:", slot.label)
        } else {
            let replacing = current.map_or_else(String::new, |c| {
                format!("\n(replacing {}{}^7)", rarity_code(&c.rarity), c.name)
            });
            format!("^7Equipping this item in {} will give you:{replacing}", slot.label)
        };
        let same_unique = unique(item) && current.is_some_and(|c| c.name == item.name);
        let same_base = |c: &ParsedItem| {
            !unique(item)
                && !unique(c)
                && c.item_type == item.item_type
                && slots.base(c).and_then(|b| b.sub_type.as_ref()) == base.sub_type.as_ref()
        };
        let similar = current.is_some_and(|c| same_unique || same_base(c));
        let order = [
            Some(f64::from(u8::from(current.is_none()))),
            Some(f64::from(u8::from(similar))),
            env.player.get("FullDPS"),
            env.player.get("CombinedDPS"),
            env.player.get("TotalEHP"),
        ];
        Some(SlotResult { lines: compare(&env, &header), slot, same_unique, order })
    };
    let shown = slots.shown();
    if let Some(name) = slot {
        let one = shown.into_iter().find(|s| s.name == name);
        return one.and_then(compare_slot).map(|r| r.lines).unwrap_or_default();
    }
    let mut results: Vec<SlotResult> =
        shown.into_iter().filter(|s| slots.fits(item, &s.name)).filter_map(compare_slot).collect();
    // A limited unique that is already equipped as often as allowed is only compared with its
    // other copies (PoB does this before sorting, in no fixed order; slot order here).
    let copies = results.iter().filter(|r| r.same_unique).count();
    if item.limit == Some(copies as f64) {
        results.retain(|r| r.same_unique);
    } else {
        results.sort_by(slot_order);
    }
    results.into_iter().flat_map(|r| r.lines).collect()
}
