//! Tree tab: the passive tree (simple shapes for now; real art in T9.3).

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};
use pob_data::GameData;
use pob_tree::{NodeKind, TreeLayout, TreeNode};

pub struct TreeView {
    layouts: BTreeMap<String, TreeLayout>,
    version: String,
    // screen = (tree - center) * zoom + rect.center
    zoom: f32,
    center: Vec2,
    fitted: bool,
}

impl TreeView {
    pub fn new(data: &GameData, version: &str) -> Self {
        let layouts =
            data.trees.iter().map(|(v, t)| (v.clone(), TreeLayout::from_raw(t))).collect();
        Self {
            layouts,
            version: version.to_string(),
            zoom: 0.05,
            center: Vec2::ZERO,
            fitted: false,
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let Some(layout) = self.layouts.get(&self.version) else {
            ui.label(format!("No tree data for version {}", self.version));
            return;
        };
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let (x0, y0, x1, y1) = layout.bounds;
        if !self.fitted {
            self.center = Vec2::new(((x0 + x1) / 2.0) as f32, ((y0 + y1) / 2.0) as f32);
            self.zoom =
                (rect.width() / (x1 - x0) as f32).min(rect.height() / (y1 - y0) as f32) * 0.95;
            self.fitted = true;
        }
        if response.dragged() {
            self.center -= response.drag_delta() / self.zoom;
        }
        if let Some(pointer) = response.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let before = to_tree(pointer, rect, self.center, self.zoom);
                self.zoom = (self.zoom * (1.0 + scroll * 0.002)).clamp(0.01, 2.0);
                let after = to_tree(pointer, rect, self.center, self.zoom);
                self.center += before - after;
            }
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(0x10, 0x0e, 0x0c));
        let (center, zoom) = (self.center, self.zoom);
        let to_screen =
            |x: f64, y: f64| rect.center() + (Vec2::new(x as f32, y as f32) - center) * zoom;
        let visible = rect.expand(100.0);
        let edge = Stroke::new((6.0 * zoom).max(1.0), Color32::from_rgb(0x5a, 0x52, 0x46));
        for &(a, b) in &layout.edges {
            let (pa, pb) = (
                to_screen(layout.nodes[a].x, layout.nodes[a].y),
                to_screen(layout.nodes[b].x, layout.nodes[b].y),
            );
            if visible.contains(pa) || visible.contains(pb) {
                painter.line_segment([pa, pb], edge);
            }
        }
        let hovered = response.hover_pos().and_then(|p| {
            let t = to_tree(p, rect, center, zoom);
            node_at(layout, t.x as f64, t.y as f64)
        });
        for (i, n) in layout.nodes.iter().enumerate() {
            let p = to_screen(n.x, n.y);
            if !visible.contains(p) {
                continue;
            }
            let (r, color) = node_style(n.kind);
            let radius = (r * zoom).max(1.5);
            painter.circle_filled(p, radius, color);
            if Some(i) == hovered {
                painter.circle_stroke(p, radius + 2.0, Stroke::new(2.0, Color32::WHITE));
            }
        }
        if let Some(i) = hovered {
            let text = tooltip(&layout.nodes[i]);
            response.on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(420.0);
                ui.label(crate::text::job(&text, 14.0));
            });
        }
    }
}

fn to_tree(screen: Pos2, rect: Rect, center: Vec2, zoom: f32) -> Vec2 {
    (screen - rect.center()) / zoom + center
}

fn node_style(kind: NodeKind) -> (f32, Color32) {
    match kind {
        NodeKind::Normal => (28.0, Color32::from_rgb(0x9a, 0x8f, 0x7a)),
        NodeKind::Notable => (44.0, Color32::from_rgb(0xd4, 0xb0, 0x5a)),
        NodeKind::Keystone => (62.0, Color32::from_rgb(0xe8, 0x6a, 0x3a)),
        NodeKind::Mastery => (40.0, Color32::from_rgb(0x5a, 0x8f, 0x6a)),
        NodeKind::JewelSocket => (40.0, Color32::from_rgb(0x5a, 0x9f, 0xd8)),
        NodeKind::ClassStart => (90.0, Color32::from_rgb(0x60, 0x60, 0x60)),
        NodeKind::AscendancyStart => (40.0, Color32::from_rgb(0xb0, 0x7a, 0xd8)),
    }
}

/// Index of the node under a tree position, if any.
fn node_at(layout: &TreeLayout, x: f64, y: f64) -> Option<usize> {
    layout
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (i, (n.x - x).powi(2) + (n.y - y).powi(2), node_style(n.kind).0 as f64))
        .filter(|(_, d2, r)| *d2 <= r * r)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _, _)| i)
}

/// Tooltip text with PoB colour codes.
fn tooltip(node: &TreeNode) -> String {
    let mut s = format!("^xFFD27F{}", node.name);
    for stat in &node.stats {
        s.push_str(&format!("\n^x8888FF{stat}"));
    }
    for r in &node.reminder_text {
        s.push_str(&format!("\n^9{r}"));
    }
    s
}
