//! The "Compare Power Report" under the stats: what each passive, item, gem and option of the other
//! build would give to the primary one, for one stat (PoB's `ComparePowerBuilder`).
//!
//! Each of them is put into the primary build on its own, which is then calculated again:
//! - a passive the other build has allocated, without the way to it;
//! - an item in its slot, with the jewels in its abyssal sockets; a jewel in its socket, or in the
//!   best one of the tree when the primary build hasn't allocated it;
//! - a socket group with gems that no group of the primary build has;
//! - a support of the other build's main group, in the primary build's main group;
//! - an option of the Configuration tab, set to the other build's value.
//!
//! What makes no difference isn't listed. The calculations are planned first, then run in parallel.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::model::{Build, ConfigValue, Gem, Group, LoadContext};
use pob_items::ParsedItem;
use pob_items::side_by_side::rarity_code;
use pob_skills::SkillData;
use pob_tree::NodeKind;

use super::config::normal;
use super::items::{Gear, abyssal_slots, socket_label, sockets};
use super::skills::{gem_name, skill_of};
use crate::config_view::{ConfigEntry, config_entries};
use crate::env::{AddedSkill, CalcOverride};
use crate::item_sort::Progress;
use crate::output::MiscCalculator;
use crate::power::{Outputs, PowerStat, stat_value};
use crate::sidebar::{NumberFormat, c_format, colors, format_num_sep, power_format};
use crate::skills::flagged_groups;

/// Passives of cluster jewels have ids from here on.
const CLUSTER_NODES: u32 = 65536;

const SLOTS: [&str; 15] = [
    "Weapon 1",
    "Weapon 2",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Belt",
    "Flask 1",
    "Flask 2",
    "Flask 3",
    "Flask 4",
    "Flask 5",
];

/// What the report looks at: its boxes, all ticked at first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Categories {
    pub tree: bool,
    pub items: bool,
    pub skill_gems: bool,
    pub support_gems: bool,
    pub config: bool,
}

impl Default for Categories {
    fn default() -> Self {
        Categories { tree: true, items: true, skill_gems: true, support_gems: true, config: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Tree,
    Item,
    SkillGem,
    SupportGem,
    Config,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Tree => "Tree",
            Category::Item => "Item",
            Category::SkillGem => "Skill gem",
            Category::SupportGem => "Support gem",
            Category::Config => "Config",
        }
    }
}

/// A row of the report. The texts have PoB's colour codes.
#[derive(Debug, Clone)]
pub struct PowerRow {
    pub category: Category,
    /// The colour of the category.
    pub color: &'static str,
    pub name: String,
    /// The change of the stat, times 100 for one shown in percent.
    pub impact: f64,
    /// The change as text, with its share of the stat: "+1,234.5 (+4.3%)".
    pub impact_text: String,
    /// For a passive: the points it takes to get to it, and the change per point.
    pub points: Option<u32>,
    pub per_point: Option<f64>,
    pub per_point_text: String,
    /// The passive, for its tooltip.
    pub node: Option<u32>,
    /// The item, for its tooltip.
    pub item: Option<Box<ParsedItem>>,
}

/// The columns the report can be sorted by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortBy {
    Category,
    #[default]
    Impact,
    Points,
    PerPoint,
}

/// Sorts the rows as PoB does; rows it puts in no order (Lua's sort isn't stable) stay as they are.
pub fn sort_power_rows(rows: &mut [PowerRow], by: SortBy) {
    let most = |a: f64, b: f64| b.partial_cmp(&a).unwrap_or(std::cmp::Ordering::Equal);
    let size = |a: &PowerRow, b: &PowerRow| most(a.impact.abs(), b.impact.abs());
    rows.sort_by(|a, b| match by {
        SortBy::Category => a.category.label().cmp(b.category.label()).then(size(a, b)),
        SortBy::Impact => most(a.impact, b.impact),
        SortBy::Points => {
            let points = |row: &PowerRow| row.points.unwrap_or(99999);
            points(a).cmp(&points(b)).then(size(a, b))
        }
        SortBy::PerPoint => most(a.per_point.unwrap_or(-99999.0), b.per_point.unwrap_or(-99999.0)),
    });
}

/// A change to the primary build that is calculated.
enum Change {
    Passive(u32),
    /// An item in a slot. `socket` is a jewel socket to allocate with it.
    Item {
        slot: String,
        item: Box<ParsedItem>,
        socket: Option<u32>,
    },
    Added(AddedSkill),
    /// Only the build changes.
    Build,
}

struct Job {
    change: Change,
    /// The primary build with what an override can't do: jewels in an item's sockets, an option.
    build: Option<Box<Build>>,
}

impl Job {
    fn new(change: Change) -> Job {
        Job { change, build: None }
    }
}

/// A row before the calculations it needs are done.
struct Plan {
    row: PowerRow,
    /// The jobs whose results it takes the best of.
    jobs: Vec<usize>,
    /// The name's end when the job isn't tied to a socket.
    best_socket: bool,
}

/// Everything there is to calculate.
#[derive(Default)]
struct Plans {
    jobs: Vec<Job>,
    rows: Vec<Plan>,
}

impl Plans {
    fn job(&mut self, job: Job) -> usize {
        self.jobs.push(job);
        self.jobs.len() - 1
    }

    fn row(&mut self, category: Category, color: &'static str, name: String, jobs: Vec<usize>) {
        let row = PowerRow {
            category,
            color,
            name,
            impact: 0.0,
            impact_text: String::new(),
            points: None,
            per_point: None,
            per_point_text: String::new(),
            node: None,
            item: None,
        };
        self.rows.push(Plan { row, jobs, best_socket: false });
    }
}

/// A build with what the plans need to know of it.
struct Planned<'s> {
    build: &'s Build,
    gear: Gear<'s>,
    groups: Vec<Group>,
    flags: Vec<crate::skills::GroupFlags>,
}

impl<'s> Planned<'s> {
    fn new(build: &'s Build, ctx: &LoadContext<'_>) -> Self {
        let main = crate::output::calculate(build, ctx);
        let (groups, flags) = flagged_groups(build, ctx, &main);
        Planned { build, gear: Gear::new(build, &main), groups, flags }
    }

    fn main_group(&self) -> Option<&Group> {
        self.groups.get(self.build.main_socket_group.wrapping_sub(1))
    }

    fn config(&self) -> Option<&BTreeMap<String, ConfigValue>> {
        let config = &self.build.config;
        config.sets.get(&config.active_config_set).map(|set| &set.input)
    }
}

/// The report for `stat`, in the order PoB finds the rows. `progress` counts the calculations; an
/// interrupted report is `None`.
pub fn power_report(
    primary: &Build,
    other: &Build,
    ctx: &LoadContext<'_>,
    stat: &PowerStat,
    categories: Categories,
    nf: &NumberFormat,
    progress: &Progress,
) -> Option<Vec<PowerRow>> {
    let mut plans = Plans::default();
    let sides = [Planned::new(primary, ctx), Planned::new(other, ctx)];
    if categories.tree {
        plan_passives(&mut plans, &sides, ctx);
    }
    if categories.items {
        plan_items(&mut plans, &sides, ctx);
        plan_jewels(&mut plans, &sides, ctx);
    }
    if categories.skill_gems {
        plan_groups(&mut plans, &sides, &ctx.skills);
    }
    if categories.support_gems {
        plan_supports(&mut plans, &sides, &ctx.skills);
    }
    if categories.config {
        plan_config(&mut plans, &sides, ctx);
    }
    if plans.jobs.is_empty() {
        return Some(Vec::new());
    }
    progress.expect(plans.jobs.len());
    let values = run_jobs(primary, ctx, &plans.jobs, stat, progress)?;
    let base = stat_value(&Outputs::of(&MiscCalculator::new(primary, ctx).base), stat);
    let texts = Texts::new(stat, base, nf);
    Some(plans.rows.into_iter().filter_map(|plan| texts.finish(plan, &values)).collect())
}

/// How the changes are written.
struct Texts<'n> {
    fmt: &'static str,
    /// 100 for a stat shown in percent.
    factor: f64,
    base: f64,
    nf: &'n NumberFormat,
}

impl<'n> Texts<'n> {
    fn new(stat: &PowerStat, base: f64, nf: &'n NumberFormat) -> Self {
        let (fmt, factor) = power_format(stat.stat.unwrap_or_default());
        Texts { fmt, factor, base, nf }
    }

    /// The text of a change with its colour, and whether it is 0 as written. A number with a percent
    /// sign never is: PoB can't read it back (see docs/upstream-quirks.md, Q110).
    fn change(&self, change: f64) -> (String, &'static str, bool) {
        let shown = change * self.factor;
        let number = c_format(self.fmt, shown);
        let zero = number.parse::<f64>() == Ok(0.0);
        let (color, sign) = if shown > 0.0 {
            (colors::POSITIVE, "+")
        } else if shown < 0.0 {
            (colors::NEGATIVE, "")
        } else {
            ("^7", "")
        };
        (format!("{color}{sign}{}", format_num_sep(&number, self.nf)), color, zero)
    }

    /// The row with the results in it, or `None` without a difference.
    fn finish(&self, plan: Plan, values: &[f64]) -> Option<PowerRow> {
        let mut best: Option<f64> = None;
        for job in &plan.jobs {
            let change = values[*job] - self.base;
            if best.is_none_or(|b| change > b) {
                best = Some(change);
            }
        }
        let change = best?;
        let (text, color, zero) = self.change(change);
        if zero {
            return None;
        }
        let mut row = plan.row;
        if plan.best_socket {
            row.name.push_str(" (best socket)");
        }
        row.impact = change * self.factor;
        let percent = if self.base == 0.0 { 0.0 } else { change / self.base.abs() * 100.0 };
        row.impact_text = if percent == 0.0 {
            text
        } else {
            format!("{text} ^7({color}{}%^7)", c_format("+.1f", percent))
        };
        if let Some(points) = row.points {
            let per_point = change / f64::from(points);
            row.per_point = Some(per_point * self.factor);
            row.per_point_text = self.change(per_point).0;
        }
        Some(row)
    }
}

/// The stat with each job's change, or `None` when the report is interrupted.
fn run_jobs<'c>(
    build: &'c Build,
    ctx: &'c LoadContext<'c>,
    jobs: &'c [Job],
    stat: &PowerStat,
    progress: &Progress,
) -> Option<Vec<f64>> {
    let full = stat.stat == Some("FullDPS");
    let run = |calc: &mut MiscCalculator<'c>, job: &'c Job| {
        if progress.is_cancelled() {
            return None;
        }
        let changed = job.build.as_deref().unwrap_or(build);
        let mut ov = CalcOverride::default();
        let env = match &job.change {
            Change::Passive(node) => {
                ov.add_nodes.insert(*node);
                calc.calc_build(changed, ov, full)
            }
            Change::Item { slot, item, socket } => {
                ov.rep_slot = Some((slot.clone(), Some(ParsedItem::clone(item))));
                ov.add_nodes.extend(*socket);
                calc.calc_build(changed, ov, full)
            }
            Change::Added(added) => {
                ov.added = Some(added.clone());
                calc.calc_fresh(changed, ov, full)
            }
            Change::Build => calc.calc_fresh(changed, ov, full),
        };
        progress.step();
        Some(stat_value(&Outputs::of(&env), stat))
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

/// The passives only the other build has, by id (PoB has them in no fixed order).
fn plan_passives(plans: &mut Plans, [primary, other]: &[Planned<'_>; 2], ctx: &LoadContext<'_>) {
    let (Some(spec), Some(theirs)) = (primary.gear.spec, other.gear.spec) else { return };
    let Some(tree) = ctx.tree(&spec.tree_version) else { return };
    let none = CalcOverride::default();
    let view = crate::tree::TreeView::new(primary.build, ctx, spec, &tree, &none);
    let paths = spec.spec.paths(view.graph());
    // Passives with the same mods share a calculation.
    let mut done: BTreeMap<String, usize> = BTreeMap::new();
    let ids: BTreeSet<u32> = theirs.spec.alloc.iter().copied().collect();
    for id in ids {
        if id >= CLUSTER_NODES || spec.spec.alloc.contains(&id) {
            continue;
        }
        let Some(node) = view.graph().nodes.get(&id) else { continue };
        let listed = matches!(node.kind, NodeKind::Normal | NodeKind::Notable | NodeKind::Keystone);
        if !listed || node.ascendancy.is_some() {
            continue;
        }
        let Some(key) = view.mod_key(id) else { continue };
        let job = *done.entry(key).or_insert_with(|| plans.job(Job::new(Change::Passive(id))));
        let points = match paths.dist.get(&id) {
            // PoB's distance of a passive that can't be reached.
            None => 1000,
            Some(0) => paths.path.get(&id).map_or(1, |p| p.len().max(1)) as u32,
            Some(distance) => *distance,
        };
        let name = view.node_name(id).unwrap_or(&node.name).to_string();
        plans.row(Category::Tree, "^7", format!("^7{name}"), vec![job]);
        if let Some(plan) = plans.rows.last_mut() {
            plan.row.node = Some(id);
            plan.row.points = Some(points);
        }
    }
}

/// The other build's item as it is put into the primary one: read from its text again, which loses
/// rolls that old files keep outside of it (see docs/upstream-quirks.md, Q112).
fn new_item(item: &ParsedItem, ctx: &LoadContext<'_>) -> Box<ParsedItem> {
    let mut item = Box::new(pob_items::load_item(&item.raw, None, false, &ctx.items));
    item.normalise_quality(&ctx.items);
    item
}

fn same_name(ours: Option<&ParsedItem>, theirs: &ParsedItem) -> bool {
    ours.is_some_and(|item| item.name == theirs.name)
}

fn plan_items(plans: &mut Plans, [primary, other]: &[Planned<'_>; 2], ctx: &LoadContext<'_>) {
    let mut slots: Vec<String> = SLOTS.iter().map(|s| s.to_string()).collect();
    if primary.gear.third_ring || other.gear.third_ring {
        slots.insert(9, "Ring 3".into());
    }
    slots.extend(abyssal_slots(|slot, n| {
        primary.gear.shows_socket(slot, n) && other.gear.shows_socket(slot, n)
    }));
    for slot in slots {
        let Some(item) = other.gear.in_slot(&slot) else { continue };
        if same_name(primary.gear.in_slot(&slot), item) {
            continue;
        }
        let new = new_item(item, ctx);
        let mut jewels = 0;
        let build = (new.abyssal_socket_count > 0).then(|| {
            // PoB calculates one new item at a time, so the jewels go into the build itself.
            let mut build = Box::new(primary.build.clone());
            for number in 1..=new.abyssal_socket_count {
                let socket = format!("{slot} Abyssal Socket {number}");
                let jewel = other.gear.in_slot(&socket);
                jewels += u32::from(jewel.is_some());
                equip(&mut build, &socket, jewel);
            }
            build
        });
        let count = match jewels {
            0 => String::new(),
            1 => ", 1 Jewel".into(),
            n => format!(", {n} Jewels"),
        };
        let color = rarity_code(&item.rarity);
        let name = format!("{color}{}, {slot}{count}", item.name);
        let change = Change::Item { slot, item: new.clone(), socket: None };
        let job = plans.job(Job { change, build });
        plans.row(Category::Item, color, name, vec![job]);
        if let Some(plan) = plans.rows.last_mut() {
            plan.row.item = Some(new);
        }
    }
}

/// Puts a copy of an item into a slot of the active item set, or empties the slot.
fn equip(build: &mut Build, slot: &str, item: Option<&ParsedItem>) {
    let items = &mut build.items;
    let id = item.map_or(0, |item| {
        let id = items.items.keys().next_back().map_or(1, |last| last + 1);
        items.items.insert(id, ParsedItem { id: Some(id), ..item.clone() });
        id
    });
    let place = items.item_sets.iter().position(|s| s.id == items.active_item_set).unwrap_or(0);
    if let Some(set) = items.item_sets.get_mut(place) {
        set.slots.entry(slot.to_string()).or_default().item_id = id;
    }
}

fn plan_jewels(plans: &mut Plans, [primary, other]: &[Planned<'_>; 2], ctx: &LoadContext<'_>) {
    let (Some(spec), Some(theirs)) = (primary.gear.spec, other.gear.spec) else { return };
    let sockets = sockets(ctx);
    let tree = ctx.tree(&spec.tree_version);
    let on_tree = |socket: &u32| tree.as_ref().is_some_and(|t| t.graph.nodes.contains_key(socket));
    for node in theirs.jewels.keys() {
        let Some(item) = other.gear.jewel(*node) else { continue };
        if same_name(primary.gear.jewel(*node), item) {
            continue;
        }
        let new = new_item(item, ctx);
        let mut in_socket = |socket: u32, allocate: bool| {
            let slot = format!("Jewel {socket}");
            let change =
                Change::Item { slot, item: new.clone(), socket: allocate.then_some(socket) };
            plans.job(Job::new(change))
        };
        let there = primary.gear.allocated(*node);
        let jobs = if there {
            vec![in_socket(*node, false)]
        } else {
            let all = sockets.iter().copied().filter(on_tree);
            all.map(|socket| in_socket(socket, !primary.gear.allocated(socket))).collect()
        };
        let color = rarity_code(&item.rarity);
        let label = socket_label(&primary.gear, &sockets, *node);
        plans.row(Category::Item, color, format!("{color}{}, {label}", item.name), jobs);
        if let Some(plan) = plans.rows.last_mut() {
            plan.best_socket = !there;
            plan.row.item = Some(new);
        }
    }
}

/// The names of a group's gems in alphabetical order, which tell the groups apart.
fn signature(group: &Group, data: &SkillData) -> String {
    let mut names: Vec<&str> = group.gems.iter().map(|gem| gem_name(gem, data)).collect();
    names.sort_unstable();
    names.join("+")
}

/// A group's name in the report: its gems. PoB means to leave out the supports, but only knows those
/// without gem data (see docs/upstream-quirks.md, Q111).
fn group_name(group: &Group, data: &SkillData) -> String {
    let support = |gem: &&Gem| {
        gem.gem_id.is_none() && skill_of(gem, data).is_some_and(|s| s.support == Some(true))
    };
    let mut shown: Vec<&str> =
        group.gems.iter().filter(|gem| !support(gem)).map(|gem| gem_name(gem, data)).collect();
    if shown.is_empty() {
        shown = group.gems.iter().map(|gem| gem_name(gem, data)).collect();
    }
    if shown.is_empty() { "(empty group)".into() } else { shown.join(" + ") }
}

fn plan_groups(plans: &mut Plans, [primary, other]: &[Planned<'_>; 2], data: &SkillData) {
    let ours: BTreeSet<String> = primary.groups.iter().map(|g| signature(g, data)).collect();
    for (group, flags) in other.groups.iter().zip(&other.flags) {
        let signature = signature(group, data);
        if signature.is_empty() || ours.contains(&signature) {
            continue;
        }
        let added = AddedSkill::Group(Box::new(group.clone()), *flags);
        let job = plans.job(Job::new(Change::Added(added)));
        let name = format!("{}{}", colors::GEM, group_name(group, data));
        plans.row(Category::SkillGem, colors::GEM, name, vec![job]);
    }
}

fn plan_supports(plans: &mut Plans, [primary, other]: &[Planned<'_>; 2], data: &SkillData) {
    let (Some(ours), Some(theirs)) = (primary.main_group(), other.main_group()) else { return };
    let support = |gem: &Gem| {
        let skill = skill_of(gem, data).filter(|s| s.support == Some(true))?;
        Some(skill.name.clone())
    };
    let have: BTreeSet<String> = ours.gems.iter().filter_map(support).collect();
    for gem in &theirs.gems {
        let Some(name) = support(gem).filter(|name| !have.contains(name)) else { continue };
        let added = AddedSkill::Gem(Box::new(gem.clone()));
        let job = plans.job(Job::new(Change::Added(added)));
        plans.row(Category::SupportGem, colors::GEM, format!("{}{name}", colors::GEM), vec![job]);
    }
}

/// A value as the Config view writes it, without colours (PoB's `FormatConfigValue`).
fn value_text(entry: &ConfigEntry, value: Option<&ConfigValue>) -> String {
    let Some(value) = value else { return "(not set)".into() };
    let plain = || match value {
        ConfigValue::Number(n) => pob_modparser::lua_rt::fmt_num(*n),
        ConfigValue::String(s) => s.clone(),
        ConfigValue::Bool(b) => b.to_string(),
    };
    let text = match entry.kind.as_str() {
        "check" => if *value == ConfigValue::Bool(false) { "No" } else { "Yes" }.into(),
        "list" => {
            let choice = entry.list.iter().find(|(_, v)| v == value);
            choice.map_or_else(plain, |(label, _)| label.clone())
        }
        _ => plain(),
    };
    use pob_lua_pattern::str::gsub;
    let text = gsub(&text, "%^%x", "").map_or(text, |r| r.0);
    gsub(&text, "%^x%x%x%x%x%x%x", "").map_or(text, |r| r.0)
}

fn plan_config(plans: &mut Plans, [primary, other]: &[Planned<'_>; 2], ctx: &LoadContext<'_>) {
    let (Some(ours), Some(theirs)) = (primary.config(), other.config()) else { return };
    for entry in config_entries(&ctx.game.tables) {
        let Some(var) = entry.var.as_ref().filter(|_| entry.has_apply && entry.kind != "text")
        else {
            continue;
        };
        let values = [ours.get(var), theirs.get(var)];
        let [a, b] = values.map(|value| normal(&entry, value));
        if a == b {
            continue;
        }
        let mut build = Box::new(primary.build.clone());
        if let Some(set) = build.config.sets.get_mut(&primary.build.config.active_config_set) {
            match values[1] {
                Some(value) => set.input.insert(var.clone(), value.clone()),
                None => set.input.remove(var),
            };
        }
        // Without its dropdown, as PoB does (see docs/upstream-quirks.md, Q113).
        build.rebuild_config_showing(Some(ours), ctx);
        let label = entry.label.as_ref().unwrap_or(var);
        let label = label.strip_suffix(':').unwrap_or(label);
        let [from, to] = values.map(|value| value_text(&entry, value));
        let job = plans.job(Job { change: Change::Build, build: Some(build) });
        let name = format!("^7{label}  ({from} -> {to})");
        plans.row(Category::Config, colors::FRACTURED, name, vec![job]);
    }
}
