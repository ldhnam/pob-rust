//! The stat differences tooltips show ("Allocating this node will give you: ...").
//!
//! A tab draws its tooltip every frame and asks for the lines with a [`CompareRequest`].
//! [`Comparisons`] answers from what is worked out already and notes what is missing; the app
//! works that out with `pob_calc::compare`, on another thread on native targets. The app throws
//! the answers away when the build's stats change.

use eframe::egui;
use pob_calc::compare::{self, BuildChange};
use pob_calc::env::GemOverride;
use pob_calc::item_choice::compare_choice;
use pob_items::choice::Choice;

/// What a tooltip compares the build with.
#[derive(Debug, Clone, PartialEq)]
pub enum CompareRequest {
    /// An item equipped, or taken off.
    Item {
        /// The build's item, or `None` for one that isn't in the build (yet).
        id: Option<u32>,
        text: String,
        /// Compare only with this slot (the pointer is on it), not with every slot it fits.
        slot: Option<String>,
    },
    /// A choice of a popup that changes the shown item, by the item's id and text.
    Choice { id: Option<u32>, item: String, choice: Choice },
    /// A passive allocated or unallocated, by node id.
    Node(u32),
    /// A mastery given an effect, by their ids.
    Mastery { node: u32, effect: u32 },
    /// What a jewel socket's tooltip says about the passives around it, by node id.
    Socket(u32),
    /// A gem of the picker in its slot, and whether to count the full DPS.
    Gem(GemOverride, bool),
    /// The names and stats of the passives a cluster jewel adds, by the jewel's text.
    Notables(String),
    /// A cluster jewel's notable, by name.
    Notable(String),
    /// What a click on a gem's box, a config option, ... would do.
    Change(BuildChange),
}

/// The stat differences worked out so far, and the ones still missing.
#[derive(Default)]
pub struct Comparisons {
    /// A plain list: requests hold numbers that can't be a map's key (`f64`), and there are
    /// only as many as the user has pointed at since the build changed.
    done: Vec<(CompareRequest, Vec<String>)>,
    /// What this frame's tooltips still miss.
    wanted: Vec<CompareRequest>,
}

impl Comparisons {
    /// Forgets what the last frame's tooltips asked for. Tabs call it before they draw.
    pub fn start_frame(&mut self) {
        self.wanted.clear();
    }

    /// The lines for a request: none while they aren't known, or when nothing changes.
    pub fn get(&mut self, request: CompareRequest) -> Vec<String> {
        if let Some((_, lines)) = self.done.iter().find(|(r, _)| *r == request) {
            return lines.clone();
        }
        self.wanted.push(request);
        Vec::new()
    }

    /// [`Self::get`] for items and passives, with PoB's tip on how to switch the lines off
    /// (`shown` is the tab's switch).
    pub fn lines(&mut self, request: CompareRequest, shown: bool) -> Vec<String> {
        const TIP: &str = "^x80A080Tip: Press Ctrl+D to";
        if !shown {
            return vec![format!("{TIP} enable the display of stat differences.")];
        }
        let tip = format!("{TIP} disable the display of stat differences.");
        // PoB's tooltips put the tip first for an item and last for a passive.
        let tip_first =
            matches!(request, CompareRequest::Item { .. } | CompareRequest::Choice { .. });
        let mut lines = self.get(request);
        lines.insert(if tip_first { 0 } else { lines.len() }, tip);
        lines
    }

    /// The lines of an item's tooltip before the stat differences: what a cluster jewel's notables
    /// do. None for other items.
    pub fn notables(&mut self, text: &str) -> Vec<String> {
        if !text.contains(" Cluster Jewel") {
            return Vec::new();
        }
        self.get(CompareRequest::Notables(text.to_string()))
    }

    /// The next comparison to work out.
    pub fn next(&self) -> Option<&CompareRequest> {
        self.wanted.first()
    }

    pub fn add(&mut self, request: CompareRequest, lines: Vec<String>) {
        self.done.push((request, lines));
    }
}

/// Whether Ctrl+D (Cmd+D on a Mac), PoB's switch for stat differences, was pressed this frame.
pub fn toggle_pressed(ui: &egui::Ui) -> bool {
    ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::D))
}

/// Shows a control's tooltip next to the pointer: its own text, then the stat differences of
/// `request`, which are only asked for while the pointer is on the control.
pub fn tooltip(
    response: &egui::Response,
    text: &str,
    compare: &mut Comparisons,
    request: Option<CompareRequest>,
) {
    if !response.hovered() {
        return;
    }
    let mut all = text.to_string();
    for line in request.map(|r| compare.get(r)).unwrap_or_default() {
        if !all.is_empty() {
            all.push('\n');
        }
        all.push_str(&line);
    }
    if !all.is_empty() {
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(420.0);
            ui.label(crate::text::job(&all, 14.0));
        });
    }
}

/// Works out a request's lines for the build in `xml`. A calculation that fails gives none.
pub fn work_out(
    ctx: &pob_build::model::LoadContext<'_>,
    xml: &str,
    request: &CompareRequest,
) -> Vec<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let build = pob_build::model::load_build(xml, ctx).ok()?;
        if let CompareRequest::Notables(text) = request {
            return Some(notable_lines(ctx, &build, text));
        }
        // Made before the calculator, which borrows it for as long as it lives.
        let changed = match request {
            CompareRequest::Change(change) => Some(change.apply(&build, ctx)?),
            _ => None,
        };
        let calculator = pob_calc::output::MiscCalculator::new(&build, ctx);
        let nf = pob_calc::sidebar::NumberFormat::default();
        Some(match request {
            CompareRequest::Item { id, text, slot } => {
                let own = id.and_then(|id| build.items.items.get(&id)).cloned();
                let item = match own {
                    Some(item) => item,
                    None => pob_items::load_item_checked(text, None, false, &ctx.items).ok()?,
                };
                compare::compare_item(&calculator, &item, slot.as_deref(), &nf)
            }
            CompareRequest::Choice { id, item, choice } => {
                let mut item = pob_items::load_item_checked(item, None, false, &ctx.items).ok()?;
                item.id = *id;
                compare_choice(&calculator, &item, choice, &nf)
            }
            CompareRequest::Node(id) => compare::compare_node(&calculator, *id, None, &nf),
            CompareRequest::Mastery { node, effect } => {
                compare::compare_mastery(&calculator, *node, *effect, None, &nf)
            }
            CompareRequest::Socket(id) => compare::socket_lines(&calculator, *id),
            CompareRequest::Gem(gem, use_full_dps) => {
                compare::compare_gem(&calculator, gem.clone(), *use_full_dps, &nf)
            }
            CompareRequest::Notable(name) => compare::compare_notable(&calculator, name, &nf),
            CompareRequest::Notables(_) => return None,
            CompareRequest::Change(_) => {
                let (changed, header) = changed.as_ref()?;
                compare::compare_change(&calculator, changed, header, &nf)
            }
        })
    }))
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// The notables (or the keystone) a cluster jewel adds, each with its stats, as in PoB's item
/// tooltip.
fn notable_lines(
    ctx: &pob_build::model::LoadContext<'_>,
    build: &pob_build::model::Build,
    text: &str,
) -> Vec<String> {
    let jewel = pob_items::load_item_checked(text, None, false, &ctx.items).ok();
    let jewel = jewel.and_then(|item| pob_build::model::cluster_jewel_data(&item));
    let spec = build.tree.specs.get(build.tree.active_spec.saturating_sub(1));
    let tree = spec.and_then(|spec| ctx.tree(&spec.tree_version));
    let (Some(jewel), Some(tree)) = (jewel, tree) else { return Vec::new() };
    let mut out = Vec::new();
    let keystone = jewel.keystone.iter().filter(|_| jewel.notables.is_empty());
    for name in jewel.notables.iter().chain(keystone) {
        let Some((_, passive)) = pob_tree::cluster_passive(&tree.raw, name) else { continue };
        out.push(format!("^x8888FF{name}"));
        let stats = passive.stats.iter().flat_map(|s| s.split('\n'));
        out.extend(stats.map(|s| format!("^x7F7F7F{s}")));
    }
    if !out.is_empty() {
        out.push(String::new());
    }
    out
}
