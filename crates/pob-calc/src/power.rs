//! Node power: a port of Path of Building's `CalcsTab:PowerBuilder` and
//! `data.powerStatList` (`Classes/CalcsTab.lua`, `Modules/Data.lua`).
//!
//! For the tree's heat map and power report, PoB calculates the build with each passive node
//! added (or, for an allocated node, removed) through the misc calculator, and compares the
//! result with the build's:
//!
//! - with a chosen stat ("Life", "Combined DPS", ...): the stat's change (`singleStat`), and
//!   the change when the whole path to the node is added, or the node and the nodes that
//!   depend on it are removed (`pathPower`);
//! - with PoB's default ("Offence/Defence"): the relative change in DPS (`offence`) and a
//!   weighted sum of the defences' changes (`defence`), for unallocated nodes only.
//!
//! Nodes with the same mods share one calculation (PoB's `modKey` cache), even where a radius
//! jewel changes one of them. An unallocated mastery is tried with each effect it can take.
//! The tree tab's depth limit leaves out nodes further away. [`power_report`] lists the
//! results for the tree tab's power report. With a chosen stat, each cluster jewel notable and
//! keystone (PoB's `clusterNodeMap`, tree nodes without a group) is also tried on its own, for
//! the report. Not ported yet: distances through Intuitive Leap-like jewels.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::{Build, LoadContext};
use pob_tree::NodeKind;

use crate::env::{CalcOverride, Env, Output, OutputValue};
use crate::output::MiscCalculator;
use crate::sidebar::{NumberFormat, c_format, colors, format_num_sep};

/// A stat the heat map can show (an entry of PoB's `data.powerStatList`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerStat {
    /// The output it reads; `None` for "Offence/Defence".
    pub stat: Option<&'static str>,
    pub label: &'static str,
    /// Less is better (damage taken): PoB's `transform` negates it.
    pub negate: bool,
}

const fn stat(stat: &'static str, label: &'static str) -> PowerStat {
    PowerStat { stat: Some(stat), label, negate: false }
}

/// PoB's `data.powerStatList` (without the "Name" entry, which is for items only): the stats
/// below, then the minion's own for the ones minions have.
pub fn power_stats() -> &'static [PowerStat] {
    static STATS: std::sync::OnceLock<Vec<PowerStat>> = std::sync::OnceLock::new();
    STATS.get_or_init(|| {
        // Stats a minion doesn't have, or not apart from the player's (PoB's
        // `minionNonApplicableStats`); damage stats already count the minion's.
        const NOT_MINION: &[&str] =
            &["AverageDamage", "TotalDot", "Str", "Dex", "Int", "LightRadiusMod"];
        let minion = BASE_STATS.iter().filter_map(|s| {
            let stat = s.stat?;
            if stat.contains("DPS") || NOT_MINION.contains(&stat) {
                return None;
            }
            // Made once and kept for the whole program, so the names can live that long too
            // (`leak` gives a `&'static str`).
            Some(PowerStat {
                stat: Some(format!("Minion{stat}").leak()),
                label: format!("Minion {}", s.label).leak(),
                negate: s.negate,
            })
        });
        BASE_STATS.iter().copied().chain(minion).collect()
    })
}

const BASE_STATS: &[PowerStat] = &[
    PowerStat { stat: None, label: "Offence/Defence", negate: false },
    stat("FullDPS", "Full DPS"),
    stat("CombinedDPS", "Combined DPS"),
    stat("TotalDPS", "Hit DPS"),
    stat("WithImpaleDPS", "Impale + Hit DPS"),
    stat("AverageDamage", "Average Hit"),
    stat("Speed", "Attack/Cast Speed"),
    stat("TotalDot", "DoT DPS"),
    stat("BleedDPS", "Bleed DPS"),
    stat("IgniteDPS", "Ignite DPS"),
    stat("PoisonDPS", "Poison DPS"),
    stat("Life", "Life"),
    stat("LifeRegen", "Life regen"),
    stat("LifeLeechRate", "Life leech"),
    stat("Armour", "Armour"),
    stat("Evasion", "Evasion"),
    stat("EnergyShield", "Energy Shield"),
    stat("EnergyShieldRecoveryCap", "Recoverable ES"),
    stat("EnergyShieldRegen", "Energy Shield regen"),
    stat("EnergyShieldLeechRate", "Energy Shield leech"),
    stat("Mana", "Mana"),
    stat("ManaRegen", "Mana regen"),
    stat("ManaLeechRate", "Mana leech"),
    stat("Ward", "Ward"),
    stat("Str", "Strength"),
    stat("Dex", "Dexterity"),
    stat("Int", "Intelligence"),
    stat("TotalAttr", "Total Attributes"),
    stat("MeleeAvoidChance", "Melee avoid chance"),
    stat("SpellAvoidChance", "Spell avoid chance"),
    stat("ProjectileAvoidChance", "Projectile avoid chance"),
    stat("TotalEHP", "Effective Hit Pool"),
    stat("SecondMinimalMaximumHitTaken", "Eff. Maximum Hit Taken"),
    PowerStat { stat: Some("PhysicalTakenHit"), label: "Taken Phys dmg", negate: true },
    PowerStat { stat: Some("LightningTakenHit"), label: "Taken Lightning dmg", negate: true },
    PowerStat { stat: Some("ColdTakenHit"), label: "Taken Cold dmg", negate: true },
    PowerStat { stat: Some("FireTakenHit"), label: "Taken Fire dmg", negate: true },
    PowerStat { stat: Some("ChaosTakenHit"), label: "Taken Chaos dmg", negate: true },
    stat("CritChance", "Crit Chance"),
    stat("CritMultiplier", "Crit Multiplier"),
    stat("BleedChance", "Bleed Chance"),
    stat("FreezeChance", "Freeze Chance"),
    stat("IgniteChance", "Ignite Chance"),
    stat("ShockChance", "Shock Chance"),
    stat("EffectiveMovementSpeedMod", "Move speed"),
    stat("LightRadiusMod", "Light Radius"),
    stat("BlockChance", "Block Chance"),
    stat("SpellBlockChance", "Spell Block Chance"),
    stat("SpellSuppressionChance", "Spell Suppression Chance"),
];

fn num(output: &Output, key: &str) -> Option<f64> {
    match output.get(key) {
        Some(OutputValue::Num(n)) => Some(*n),
        _ => None,
    }
}

/// A calculation's player and minion outputs (PoB's `output` with `output.Minion`).
#[derive(Debug, Clone, Default)]
pub struct Outputs {
    pub player: Output,
    pub minion: Option<Output>,
}

impl Outputs {
    pub fn of(env: &Env<'_>) -> Outputs {
        Outputs {
            player: env.player.output.clone(),
            minion: env.minion.as_ref().map(|m| m.actor.output.clone()),
        }
    }
}

/// PoB's `data.powerStatList.GetFromOutput`: the stat from a calculation, with the minion's
/// added for damage stats.
pub fn stat_value(out: &Outputs, st: &PowerStat) -> f64 {
    let Some(name) = st.stat else { return 0.0 };
    let player = &out.player;
    let minion = out.minion.as_ref();
    let minion_num = |k: &str| minion.and_then(|o| num(o, k)).unwrap_or(0.0);
    let value = if name == "FullDPS" {
        num(player, "FullDPS").unwrap_or_else(|| {
            num(player, "CombinedDPS").unwrap_or(0.0) + minion_num("CombinedDPS")
        })
    } else if let Some(minion_stat) = name.strip_prefix("Minion") {
        minion_num(minion_stat)
    } else if name == "AverageDamage" || name == "TotalDot" || name.contains("DPS") {
        num(player, name).unwrap_or(0.0) + minion_num(name)
    } else {
        num(player, name).unwrap_or(0.0)
    };
    if st.negate { -value } else { value }
}

/// PoB's `CalculateCombinedOffDefStat(original, modified)`: the relative DPS change and the
/// weighted change of life, armour, energy shield, evasion and regeneration.
fn off_def(original: &Outputs, modified: &Outputs) -> (f64, f64) {
    let o = &original.player;
    let m = &modified.player;
    let g = |out: &Output, k: &str| num(out, k).unwrap_or(0.0);
    let es = |out: &Output| {
        num(out, "EnergyShieldRecoveryCap").unwrap_or_else(|| g(out, "EnergyShield"))
    };
    let defence = (g(o, "LifeUnreserved") - g(m, "LifeUnreserved")) / g(m, "Life").max(3000.0)
        + (g(o, "Armour") - g(m, "Armour")) / g(m, "Armour").max(10000.0)
        + (es(o) - es(m)) / es(m).max(3000.0)
        + (g(o, "Evasion") - g(m, "Evasion")) / g(m, "Evasion").max(10000.0)
        + (g(o, "LifeRegenRecovery") - g(m, "LifeRegenRecovery")) / 500.0
        + (g(o, "EnergyShieldRegenRecovery") - g(m, "EnergyShieldRegenRecovery")) / 1000.0;
    let minion_dps =
        |e: &Outputs| e.minion.as_ref().and_then(|mm| num(mm, "CombinedDPS")).unwrap_or(0.0);
    let modified_dps = g(m, "CombinedDPS") + minion_dps(modified);
    let increase = g(o, "CombinedDPS") + minion_dps(original) - modified_dps;
    (increase / modified_dps, defence)
}

/// One node's power (PoB's `node.power`); absent values are nil in PoB.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodePower {
    pub distance: Option<f64>,
    pub single_stat: Option<f64>,
    pub path_power: Option<f64>,
    pub offence: Option<f64>,
    pub defence: Option<f64>,
    /// For a mastery: each effect's power.
    pub mastery_effects: BTreeMap<u32, NodePower>,
}

/// The largest values over the nodes on a path (PoB's `powerMax`), for the heat map's scale.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PowerMax {
    pub single_stat: f64,
    pub offence: f64,
    pub offence_per_point: f64,
    pub defence: f64,
    pub defence_per_point: f64,
}

/// PoB's `PowerBuilder` for a build: each node's power with `stat` (`None`: offence and
/// defence), for nodes up to `max_depth` points away (`None`: all).
///
/// The calculations are planned first (which calculation each node needs; the order of the
/// work doesn't depend on their results), then run in parallel, each worker with its own misc
/// calculator, then put together.
pub fn node_power(
    build: &Build,
    ctx: &LoadContext<'_>,
    st: Option<&PowerStat>,
    max_depth: Option<f64>,
) -> (BTreeMap<u32, NodePower>, PowerMax) {
    let (powers, max, _granted) = powers_and_granted(build, ctx, st, max_depth);
    (powers, max)
}

/// Node power and the power report made from it (see [`power_report`]).
#[derive(Debug, Clone, Default)]
pub struct PowerResult {
    pub powers: BTreeMap<u32, NodePower>,
    pub max: PowerMax,
    /// `None` with "Offence/Defence", which the report doesn't support.
    pub report: Option<Vec<ReportEntry>>,
}

/// [`node_power`] and, for a chosen stat, the power report, written with `nf`.
pub fn node_power_with_report(
    build: &Build,
    ctx: &LoadContext<'_>,
    st: Option<&PowerStat>,
    max_depth: Option<f64>,
    nf: &NumberFormat,
) -> PowerResult {
    let (powers, max, granted) = powers_and_granted(build, ctx, st, max_depth);
    let report =
        st.filter(|s| s.stat.is_some()).map(|s| power_report(build, ctx, s, &powers, &granted, nf));
    PowerResult { powers, max, report }
}

/// [`node_power`] with the passives items and skills grant (PoB's `grantedPassives`), which
/// count as allocated in the power report.
fn powers_and_granted(
    build: &Build,
    ctx: &LoadContext<'_>,
    st: Option<&PowerStat>,
    max_depth: Option<f64>,
) -> (BTreeMap<u32, NodePower>, PowerMax, BTreeSet<u32>) {
    let (base, granted) = {
        let calculator = MiscCalculator::new(build, ctx);
        (Outputs::of(&calculator.base), calculator.base.granted_passives.clone())
    };
    let use_full_dps = st.is_some_and(|s| s.stat == Some("FullDPS"));
    let mut req = Requests::default();
    assemble(build, ctx, st, max_depth, &base, &granted, &mut req);
    req.results = Some(run_jobs(build, ctx, &req.jobs, use_full_dps));
    let (powers, max) = assemble(build, ctx, st, max_depth, &base, &granted, &mut req);
    (powers, max, granted)
}

/// What a node's calculation changes: nodes added or removed, a mastery's effect.
#[derive(Debug, Clone, Default)]
struct Job {
    add_nodes: BTreeSet<u32>,
    remove_nodes: BTreeSet<u32>,
    mastery_effects: BTreeMap<u32, u32>,
}

/// The calculations node power asks for, by key (PoB's cache by mod key, and one each for the
/// paths), and their results once run.
#[derive(Default)]
struct Requests {
    jobs: Vec<Job>,
    index: BTreeMap<String, usize>,
    results: Option<Vec<Outputs>>,
}

impl Requests {
    /// The outputs for `key` (the first job asked for under it): empty while planning.
    fn get(&mut self, key: String, job: Job) -> Outputs {
        let jobs = &mut self.jobs;
        let i = *self.index.entry(key).or_insert_with(|| {
            jobs.push(job);
            jobs.len() - 1
        });
        self.results.as_ref().map(|r| r[i].clone()).unwrap_or_default()
    }
}

/// Runs the jobs: in parallel on native targets (rayon), each worker with its own misc
/// calculator; one after another in the browser.
fn run_jobs(
    build: &Build,
    ctx: &LoadContext<'_>,
    jobs: &[Job],
    use_full_dps: bool,
) -> Vec<Outputs> {
    let run = |calc: &mut MiscCalculator<'_>, job: &Job| {
        let ov = CalcOverride {
            add_nodes: job.add_nodes.clone(),
            remove_nodes: job.remove_nodes.clone(),
            mastery_effects: job.mastery_effects.clone(),
            ..CalcOverride::default()
        };
        Outputs::of(&calc.calc(ov, use_full_dps))
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        // `map_init` makes a calculator per piece of work rayon splits off, not per job.
        jobs.par_iter().map_init(|| MiscCalculator::new(build, ctx), run).collect()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let mut calc = MiscCalculator::new(build, ctx);
        jobs.iter().map(|job| run(&mut calc, job)).collect()
    }
}

/// The node power from the requests' results (or, while planning, the requests themselves).
fn assemble(
    build: &Build,
    ctx: &LoadContext<'_>,
    st: Option<&PowerStat>,
    max_depth: Option<f64>,
    base: &Outputs,
    granted: &BTreeSet<u32>,
    req: &mut Requests,
) -> (BTreeMap<u32, NodePower>, PowerMax) {
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let Some(spec) = spec else { return Default::default() };
    let Some(tree) = ctx.tree(&spec.tree_version) else { return Default::default() };
    let view = crate::tree::TreeView::new(build, ctx, spec, &tree, &CalcOverride::default());
    let graph = view.graph();
    let alloc = &spec.spec.alloc;
    let paths = spec.spec.paths(graph);
    let stat_mode = st.filter(|s| s.stat.is_some());
    let mut calc = |key: String, job: Job| req.get(key, job);
    let mut powers: BTreeMap<u32, NodePower> = BTreeMap::new();
    let mut max = PowerMax::default();
    let mut by_distance: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
    let mut masteries: Vec<u32> = Vec::new();
    let dist_of = |id: u32| paths.dist.get(&id).map_or(1000.0, |d| f64::from(*d));
    let within = |d: f64| max_depth.is_none_or(|m| d <= m);
    // By id: the graph's map has no fixed order (PoB walks its nodes with `pairs`, also in no
    // fixed order), and the first node of a mod key decides the shared calculation.
    let mut ids: Vec<u32> = graph.nodes.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let node = &graph.nodes[&id];
        let mut power = NodePower::default();
        let unallocated_mastery = node.kind == NodeKind::Mastery && !alloc.contains(&id);
        let key = view.mod_key(id);
        if (key.is_some() || unallocated_mastery) && !granted.contains(&id) {
            if unallocated_mastery {
                if within(dist_of(id)) {
                    masteries.push(id);
                }
            } else {
                let d = dist_of(id);
                power.distance = Some(d);
                by_distance.entry(d as u64).or_default().push(id);
            }
        }
        powers.insert(id, power);
    }
    let path_nodes = |id: u32| -> BTreeSet<u32> {
        paths.path.get(&id).map(|p| p.iter().copied().collect()).unwrap_or_default()
    };
    for (&d, ids) in &by_distance {
        let d = d as f64;
        if !within(d) {
            break;
        }
        for &id in ids {
            let node = &graph.nodes[&id];
            let key = view.mod_key(id).unwrap_or_default();
            let on_path = paths.path.contains_key(&id) && node.ascendancy.is_none();
            let mut power = std::mem::take(powers.get_mut(&id).expect("listed"));
            if !alloc.contains(&id) {
                let ov = Job { add_nodes: [id].into(), ..Job::default() };
                let output = calc(key, ov);
                if let Some(st) = stat_mode {
                    let single = stat_value(&output, st) - stat_value(base, st);
                    power.single_stat = Some(single);
                    if on_path {
                        max.single_stat = max.single_stat.max(single);
                        power.path_power = Some(single);
                        if d > 1.0 {
                            let ov = Job { add_nodes: path_nodes(id), ..Job::default() };
                            let path = calc(format!("path {ov:?}"), ov);
                            power.path_power = Some(stat_value(&path, st) - stat_value(base, st));
                        }
                    }
                } else {
                    let (offence, defence) = off_def(&output, base);
                    power.offence = Some(offence);
                    power.defence = Some(defence);
                    power.single_stat = Some(offence);
                    if on_path {
                        max.offence = max.offence.max(offence);
                        max.defence = max.defence.max(defence);
                        max.offence_per_point = max.offence_per_point.max(offence / d);
                        max.defence_per_point = max.defence_per_point.max(defence / d);
                    }
                }
            } else {
                let ov = Job { remove_nodes: [id].into(), ..Job::default() };
                let output = calc(format!("{key}_remove"), ov);
                if let Some(st) = stat_mode {
                    let single = stat_value(&output, st) - stat_value(base, st);
                    power.single_stat = Some(single);
                    if node.ascendancy.is_none() {
                        power.path_power = Some(single);
                        let depends = depends(&spec.spec, graph, id);
                        if depends.len() > 1 {
                            let ov = Job { remove_nodes: depends, ..Job::default() };
                            let path = calc(format!("path {ov:?}"), ov);
                            power.path_power = Some(stat_value(&path, st) - stat_value(base, st));
                        }
                    }
                }
            }
            if node.kind == NodeKind::Mastery
                && let Some(effect) = spec.spec.mastery_effects.get(&id)
            {
                let copy = NodePower {
                    single_stat: power.single_stat,
                    path_power: power.path_power,
                    offence: power.offence,
                    defence: power.defence,
                    ..NodePower::default()
                };
                power.mastery_effects.insert(*effect, copy);
            }
            powers.insert(id, power);
        }
    }
    // Unallocated masteries: each effect no other mastery has taken.
    let taken: BTreeSet<u32> = spec.spec.mastery_effects.values().copied().collect();
    for id in masteries {
        let node = &graph.nodes[&id];
        let d = dist_of(id);
        for &effect in &node.mastery_options {
            if taken.contains(&effect) {
                continue;
            }
            let Some(lines) = graph.mastery_effects.get(&effect) else { continue };
            let mods = pob_tree::stats::process_stats(id, lines, None).mods;
            if mods.is_empty() {
                continue;
            }
            let key = crate::tree::mods_key(&mods);
            let ov = Job {
                add_nodes: [id].into(),
                mastery_effects: [(id, effect)].into(),
                ..Job::default()
            };
            let output = calc(key, ov);
            let mut ep = NodePower::default();
            let on_path = paths.path.contains_key(&id) && node.ascendancy.is_none();
            if let Some(st) = stat_mode {
                let single = stat_value(&output, st) - stat_value(base, st);
                ep.single_stat = Some(single);
                if on_path {
                    max.single_stat = max.single_stat.max(single);
                    ep.path_power = Some(single);
                    if d > 1.0 {
                        let ov = Job {
                            add_nodes: path_nodes(id),
                            mastery_effects: [(id, effect)].into(),
                            ..Job::default()
                        };
                        let path = calc(format!("path {ov:?}"), ov);
                        ep.path_power = Some(stat_value(&path, st) - stat_value(base, st));
                    }
                }
            } else {
                let (offence, defence) = off_def(&output, base);
                ep.offence = Some(offence);
                ep.defence = Some(defence);
                ep.single_stat = Some(offence);
                if on_path {
                    max.offence = max.offence.max(offence);
                    max.defence = max.defence.max(defence);
                    max.offence_per_point = max.offence_per_point.max(offence / d);
                    max.defence_per_point = max.defence_per_point.max(defence / d);
                }
            }
            let power = powers.get_mut(&id).expect("listed");
            if stat_mode.is_some() {
                let path = ep.path_power.or(ep.single_stat);
                ep.path_power = path;
                power.single_stat =
                    Some(power.single_stat.unwrap_or(0.0).max(ep.single_stat.unwrap_or(0.0)));
                power.path_power = Some(power.path_power.unwrap_or(0.0).max(path.unwrap_or(0.0)));
            } else {
                power.offence = Some(power.offence.unwrap_or(0.0).max(ep.offence.unwrap_or(0.0)));
                power.defence = Some(power.defence.unwrap_or(0.0).max(ep.defence.unwrap_or(0.0)));
                power.single_stat =
                    Some(power.single_stat.unwrap_or(0.0).max(ep.single_stat.unwrap_or(0.0)));
            }
            power.mastery_effects.insert(effect, ep);
        }
    }
    // The cluster jewel notables and keystones (PoB's `clusterNodeMap`), for the power
    // report: each one added on its own, at any depth, with the chosen stat only (PoB works
    // them out with offence and defence too but keeps nothing). They aren't on the tree, so
    // they never count towards the heat map's maximum.
    if let Some(st) = stat_mode {
        for id in pob_tree::cluster_node_map(&tree.raw).into_values().collect::<BTreeSet<_>>() {
            let Some(key) = view.mod_key(id) else { continue };
            if granted.contains(&id) {
                continue;
            }
            let output = calc(key, Job { add_nodes: [id].into(), ..Job::default() });
            let single = stat_value(&output, st) - stat_value(base, st);
            powers.insert(id, NodePower { single_stat: Some(single), ..NodePower::default() });
        }
    }
    (powers, max)
}

/// One row of the power report (an entry of PoB's `TreeTab:BuildPowerReportList`).
#[derive(Debug, Clone, PartialEq)]
pub struct ReportEntry {
    pub id: u32,
    /// The node's name; for a mastery, with the effect's lines after a colon.
    pub name: String,
    /// PoB's node type: "Normal", "Notable", "Keystone" or "Mastery".
    pub kind: &'static str,
    /// The stat's change with the node (without it, for an allocated node), and as text with
    /// PoB's colour code (green for better, red for worse).
    pub power: f64,
    pub power_str: String,
    /// The change for the whole path (or the node and those depending on it) per point.
    pub path_power: f64,
    pub path_power_str: String,
    pub allocated: bool,
    /// The points: the path's length, or for an allocated node the nodes depending on it.
    /// 1000 for a node that can't be reached (PoB shows "Anoint"); 0 for a cluster notable.
    pub points: u32,
    /// A cluster jewel notable or keystone (PoB's "Cluster" in the Points column): listed
    /// only with "Show Unallocated & Clusters", without path power ("--").
    pub cluster: bool,
    /// The node's stat lines, for the row's tooltip (PoB's `node.sd`).
    pub lines: Vec<String>,
}

/// PoB's `TreeTab:BuildPowerReportList` for a chosen stat: a row for each normal, notable and
/// keystone node and each mastery effect with power, outside the ascendancies, the most
/// powerful first. Changes are written in the stat's sidebar format (×100 for percentages).
///
/// Then a row for each cluster jewel notable and keystone (PoB's `clusterNodeMap`), never
/// allocated.
///
/// PoB walks its nodes in hash order and sorts with Lua's unstable sort; rows of equal power
/// here stay in node id order.
pub fn power_report(
    build: &Build,
    ctx: &LoadContext<'_>,
    st: &PowerStat,
    powers: &BTreeMap<u32, NodePower>,
    granted: &BTreeSet<u32>,
    nf: &NumberFormat,
) -> Vec<ReportEntry> {
    let Some(stat) = st.stat else { return Vec::new() };
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let Some(spec) = spec else { return Vec::new() };
    let Some(tree) = ctx.tree(&spec.tree_version) else { return Vec::new() };
    let view = crate::tree::TreeView::new(build, ctx, spec, &tree, &CalcOverride::default());
    let graph = view.graph();
    let paths = spec.spec.paths(graph);
    let (fmt, multiplier) = crate::sidebar::power_format(stat);
    // PoB's `formatPower`: no stat in the list is "lower is better", so more is green.
    let format = |power: f64| {
        let text = format_num_sep(&c_format(fmt, power), nf);
        if power > 0.0 {
            format!("{}{text}", colors::POSITIVE)
        } else if power < 0.0 {
            format!("{}{text}", colors::NEGATIVE)
        } else {
            text
        }
    };
    let mut report = Vec::new();
    let mut ids: Vec<u32> = graph.nodes.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let node = &graph.nodes[&id];
        let kind = crate::tree::kind_name(node.kind);
        let listed = matches!(
            node.kind,
            NodeKind::Normal | NodeKind::Notable | NodeKind::Keystone | NodeKind::Mastery
        );
        if !listed || node.ascendancy.is_some() {
            continue;
        }
        let allocated = spec.spec.alloc.contains(&id) || granted.contains(&id);
        let default = NodePower::default();
        let power = powers.get(&id).unwrap_or(&default);
        // PoB's `getNodePathDist`: the nodes depending on an allocated node, else the
        // distance (or the path's length), at least 1.
        let points = if allocated {
            depends(&spec.spec, graph, id).len() as f64
        } else {
            power
                .distance
                .unwrap_or_else(|| paths.path.get(&id).map_or(1.0, |p| p.len().max(1) as f64))
        };
        let lines = view.node_lines(id);
        let mut push = |name: String, node_power: f64, path_power: f64, lines: Vec<String>| {
            report.push(ReportEntry {
                id,
                name,
                kind,
                power: node_power,
                power_str: format(node_power),
                path_power,
                path_power_str: format(path_power),
                allocated,
                points: points as u32,
                cluster: false,
                lines,
            });
        };
        if node.kind != NodeKind::Mastery {
            let node_power = power.single_stat.unwrap_or(0.0) * multiplier;
            let path_power = power.path_power.unwrap_or(0.0) / points * multiplier;
            // Tattoos and timeless jewels give a node another name.
            let name = view.node_name(id).unwrap_or(&node.name);
            push(name.to_string(), node_power, path_power, lines);
            continue;
        }
        // A mastery: a row per effect it has power for, in the tree's order. An allocated
        // mastery is named by its selected effect's lines, the others by each effect's.
        for effect in &node.mastery_options {
            let Some(effect_power) = power.mastery_effects.get(effect) else { continue };
            let Some(effect_lines) = graph.mastery_effects.get(effect) else { continue };
            let label = if allocated && spec.spec.mastery_effects.contains_key(&id) {
                &lines
            } else {
                effect_lines
            };
            let name = if label.is_empty() {
                node.name.clone()
            } else {
                format!("{}: {}", node.name, label.join(" / "))
            };
            let node_power = effect_power.single_stat.unwrap_or(0.0) * multiplier;
            let path = effect_power.path_power.or(effect_power.single_stat).unwrap_or(0.0);
            push(name, node_power, path / points * multiplier, effect_lines.clone());
        }
    }
    // The cluster notables, by id. PoB checks only `node.alloc` here, which its template
    // nodes never have, so granted ones are listed too (with no power).
    for id in pob_tree::cluster_node_map(&tree.raw).into_values().collect::<BTreeSet<_>>() {
        let Some(kind) = view.kind(id) else { continue };
        let name = tree.raw.nodes.get(&id.to_string()).and_then(|n| n.name.clone());
        let power = powers.get(&id).and_then(|p| p.single_stat).unwrap_or(0.0) * multiplier;
        report.push(ReportEntry {
            id,
            name: name.unwrap_or_default(),
            kind: crate::tree::kind_name(kind),
            power,
            power_str: format(power),
            path_power: 0.0,
            path_power_str: "--".into(),
            allocated: false,
            points: 0,
            cluster: true,
            lines: view.node_lines(id),
        });
    }
    // Most powerful first; `sort_by` is stable, so ties keep node id order.
    report.sort_by(|a, b| b.power.total_cmp(&a.power));
    report
}

/// The allocated nodes that depend on `id` (PoB's `node.depends`): the node itself and those
/// that lose their connection to the start without it.
pub(crate) fn depends(
    spec: &pob_tree::spec::PassiveSpec,
    graph: &pob_tree::spec::TreeGraph,
    id: u32,
) -> BTreeSet<u32> {
    let mut without = spec.clone();
    without.alloc.remove(&id);
    let connected = without.connected_to_start(graph);
    let mut out: BTreeSet<u32> = without
        .alloc
        .iter()
        .filter(|n| {
            !connected.contains(n)
                && graph.nodes.get(n).is_some_and(|node| {
                    !matches!(node.kind, NodeKind::ClassStart | NodeKind::AscendancyStart)
                })
        })
        .copied()
        .collect();
    out.insert(id);
    out
}
