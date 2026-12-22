//! The stat differences tooltips show ("Allocating this node will give you: ...").
//!
//! A tab draws its tooltip every frame and asks for the lines with a [`CompareRequest`].
//! [`Comparisons`] answers from what is worked out already and notes what is missing; the app
//! works that out with `pob_calc::compare`, on another thread on native targets. The app throws
//! the answers away when the build's stats change.

use std::collections::HashMap;

use eframe::egui;

/// What a tooltip compares the build with.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CompareRequest {
    /// An item equipped, or taken off.
    Item {
        /// The build's item, or `None` for one that isn't in the build (yet).
        id: Option<u32>,
        text: String,
        /// Compare only with this slot (the pointer is on it), not with every slot it fits.
        slot: Option<String>,
    },
    /// A passive allocated or unallocated, by node id.
    Node(u32),
}

/// The stat differences worked out so far, and the ones still missing.
#[derive(Default)]
pub struct Comparisons {
    done: HashMap<CompareRequest, Vec<String>>,
    /// What this frame's tooltips still miss.
    wanted: Vec<CompareRequest>,
}

impl Comparisons {
    /// Forgets what the last frame's tooltips asked for. Tabs call it before they draw.
    pub fn start_frame(&mut self) {
        self.wanted.clear();
    }

    /// The lines for a request, with PoB's tip on how to switch them off (`shown` is the tab's
    /// switch). While the lines aren't known there is only the tip.
    pub fn lines(&mut self, request: CompareRequest, shown: bool) -> Vec<String> {
        const TIP: &str = "^x80A080Tip: Press Ctrl+D to";
        if !shown {
            return vec![format!("{TIP} enable the display of stat differences.")];
        }
        let tip = format!("{TIP} disable the display of stat differences.");
        let Some(lines) = self.done.get(&request) else {
            self.wanted.push(request);
            return vec![tip];
        };
        // PoB's tooltips put the tip first for an item and last for a passive.
        match request {
            CompareRequest::Item { .. } => std::iter::once(tip).chain(lines.clone()).collect(),
            CompareRequest::Node(_) => lines.iter().cloned().chain([tip]).collect(),
        }
    }

    /// The next comparison to work out.
    pub fn next(&self) -> Option<&CompareRequest> {
        self.wanted.first()
    }

    pub fn add(&mut self, request: CompareRequest, lines: Vec<String>) {
        self.done.insert(request, lines);
    }
}

/// Whether Ctrl+D (Cmd+D on a Mac), PoB's switch for stat differences, was pressed this frame.
pub fn toggle_pressed(ui: &egui::Ui) -> bool {
    ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::D))
}

/// Works out a request's lines for the build in `xml`. A calculation that fails gives none.
pub fn work_out(
    ctx: &pob_build::model::LoadContext<'_>,
    xml: &str,
    request: &CompareRequest,
) -> Vec<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let build = pob_build::model::load_build(xml, ctx).ok()?;
        let calculator = pob_calc::output::MiscCalculator::new(&build, ctx);
        let nf = pob_calc::sidebar::NumberFormat::default();
        match request {
            CompareRequest::Item { id, text, slot } => {
                let own = id.and_then(|id| build.items.items.get(&id)).cloned();
                let item = match own {
                    Some(item) => item,
                    None => pob_items::load_item_checked(text, None, false, &ctx.items).ok()?,
                };
                Some(pob_calc::compare::compare_item(&calculator, &item, slot.as_deref(), &nf))
            }
            CompareRequest::Node(id) => {
                Some(pob_calc::compare::compare_node(&calculator, *id, None, &nf))
            }
        }
    }))
    .ok()
    .flatten()
    .unwrap_or_default()
}
