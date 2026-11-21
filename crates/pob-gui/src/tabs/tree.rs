//! Tree tab: the passive tree drawn with upstream's sprite art (port of the drawing parts of
//! upstream `Classes/PassiveTreeView.lua`).

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use pob_data::GameData;
use pob_tree::{ConnectorShape, NodeKind, TreeLayout, TreeNode};

use super::tree_art::{Sprite, TreeArt};

/// Upstream draws a sprite `w` pixels wide across `2 * 1.33 * w` tree units (`DrawAsset`).
const ART_SCALE: f32 = 1.33;

pub struct TreeView {
    layouts: BTreeMap<String, TreeLayout>,
    art: BTreeMap<String, TreeArt>,
    version: String,
    // screen = (tree - center) * zoom + rect.center
    zoom: f32,
    center: Vec2,
    fitted: bool,
    search: String,
}

/// What the sidebar selection means for drawing (selected class/ascendancy).
pub struct Selection<'a> {
    pub ascendancy_id: Option<&'a str>,
}

impl TreeView {
    pub fn new(data: &GameData, version: &str) -> Self {
        let layouts =
            data.trees.iter().map(|(v, t)| (v.clone(), TreeLayout::from_raw(t))).collect();
        let mut art = BTreeMap::new();
        art.insert(
            version.to_string(),
            TreeArt::load(crate::data::data_dir(), crate::data::assets_dir(), version),
        );
        let mut view = Self {
            layouts,
            art,
            version: version.to_string(),
            zoom: 0.05,
            center: Vec2::ZERO,
            fitted: false,
            search: String::new(),
        };
        // Debug hook (see debug.rs): start centred on a tree position.
        if let Ok(spec) = std::env::var("POB_GUI_TREE_VIEW") {
            let v: Vec<f32> = spec.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if let [x, y, zoom] = v[..] {
                view.center = vec2(x, y);
                view.zoom = zoom;
                view.fitted = true;
            }
        }
        view
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, selection: &Selection<'_>) {
        if let Some(art) = self.art.get_mut(&self.version) {
            if art.poll(ui.ctx()) {
                ui.ctx().request_repaint();
            }
        }
        let Some(layout) = self.layouts.get(&self.version) else {
            ui.label(format!("No tree data for version {}", self.version));
            return;
        };

        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let (x0, y0, x1, y1) = layout.bounds;
        if !self.fitted {
            self.center = vec2(((x0 + x1) / 2.0) as f32, ((y0 + y1) / 2.0) as f32);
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
                self.zoom = (self.zoom * (1.0 + scroll * 0.002)).clamp(0.02, 1.5);
                let after = to_tree(pointer, rect, self.center, self.zoom);
                self.center += before - after;
            }
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(0x0b, 0x0a, 0x09));
        let view = View { rect, center: self.center, zoom: self.zoom };
        let art = self.art.get(&self.version).filter(|a| a.ready());
        let query = self.search.trim().to_lowercase();
        let hovered = response.hover_pos().and_then(|p| {
            let t = to_tree(p, rect, self.center, self.zoom);
            node_at(layout, t.x as f64, t.y as f64)
        });

        draw_groups(&painter, &view, layout, art, selection);
        draw_connectors(&painter, &view, layout);
        for (i, n) in layout.nodes.iter().enumerate() {
            let p = view.to_screen(n.x, n.y);
            if !view.visible(p, hit_radius(n.kind) * view.zoom) {
                continue;
            }
            draw_node(&painter, &view, n, art);
            let matched = !query.is_empty()
                && (n.name.to_lowercase().contains(&query)
                    || n.stats.iter().any(|s| s.to_lowercase().contains(&query)));
            let r = hit_radius(n.kind) * view.zoom;
            if matched {
                painter.circle_stroke(
                    p,
                    r + 4.0,
                    Stroke::new(3.0, Color32::from_rgb(0xff, 0xd8, 0x40)),
                );
            }
            if Some(i) == hovered {
                painter.circle_stroke(p, r + 2.0, Stroke::new(2.0, Color32::WHITE));
            }
        }

        // Search box over the canvas.
        let search_rect =
            Rect::from_min_size(rect.left_top() + vec2(10.0, 10.0), vec2(260.0, 24.0));
        ui.put(search_rect, egui::TextEdit::singleline(&mut self.search).hint_text("Search nodes"));
        if !query.is_empty() {
            let count = layout
                .nodes
                .iter()
                .filter(|n| {
                    n.name.to_lowercase().contains(&query)
                        || n.stats.iter().any(|s| s.to_lowercase().contains(&query))
                })
                .count();
            painter.text(
                search_rect.right_center() + vec2(8.0, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("{count} matches"),
                egui::FontId::proportional(13.0),
                Color32::from_gray(200),
            );
        }
        if art.is_none() {
            painter.text(
                rect.left_bottom() + vec2(10.0, -10.0),
                egui::Align2::LEFT_BOTTOM,
                "Loading tree art...",
                egui::FontId::proportional(13.0),
                Color32::from_gray(160),
            );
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

struct View {
    rect: Rect,
    center: Vec2,
    zoom: f32,
}

impl View {
    fn to_screen(&self, x: f64, y: f64) -> Pos2 {
        self.rect.center() + (vec2(x as f32, y as f32) - self.center) * self.zoom
    }

    fn visible(&self, p: Pos2, radius: f32) -> bool {
        self.rect.expand(radius).contains(p)
    }

    /// Draws a sprite centred on a tree position, sized like upstream's `DrawAsset`.
    fn draw_sprite(&self, painter: &egui::Painter, s: Sprite, x: f64, y: f64, tint: Color32) {
        let half = vec2(s.width, s.height) * ART_SCALE * self.zoom;
        let c = self.to_screen(x, y);
        if self.visible(c, half.max_elem()) {
            painter.image(s.texture, Rect::from_center_size(c, half * 2.0), s.uv, tint);
        }
    }

    /// Upstream's half images (the largest group background): the sprite is the top half; the
    /// bottom half is the same image flipped vertically.
    fn draw_half_sprite(&self, painter: &egui::Painter, s: Sprite, x: f64, y: f64) {
        let half = vec2(s.width, s.height) * ART_SCALE * self.zoom;
        let c = self.to_screen(x, y);
        if !self.visible(c, half.x.max(half.y * 2.0)) {
            return;
        }
        let top =
            Rect::from_min_size(c - vec2(half.x, half.y * 2.0), vec2(half.x * 2.0, half.y * 2.0));
        let bottom = Rect::from_min_size(c - vec2(half.x, 0.0), vec2(half.x * 2.0, half.y * 2.0));
        painter.image(s.texture, top, s.uv, Color32::WHITE);
        let flipped =
            Rect::from_min_max(pos2(s.uv.min.x, s.uv.max.y), pos2(s.uv.max.x, s.uv.min.y));
        painter.image(s.texture, bottom, flipped, Color32::WHITE);
    }
}

fn to_tree(screen: Pos2, rect: Rect, center: Vec2, zoom: f32) -> Vec2 {
    (screen - rect.center()) / zoom + center
}

/// Group backgrounds and ascendancy emblems (upstream `renderGroup`).
fn draw_groups(
    painter: &egui::Painter,
    view: &View,
    layout: &TreeLayout,
    art: Option<&TreeArt>,
    sel: &Selection<'_>,
) {
    let Some(art) = art else { return };
    for g in layout.groups.values() {
        if g.is_proxy {
            continue;
        }
        if let Some(asc) = &g.ascendancy {
            if g.is_ascendancy_start {
                if let Some(s) = art.sprite("ascendancy", &format!("Classes{asc}")) {
                    let selected = sel.ascendancy_id == Some(asc.as_str());
                    let tint =
                        if selected { Color32::WHITE } else { Color32::from_white_alpha(128) };
                    view.draw_sprite(painter, s, g.x, g.y, tint);
                }
            }
            continue;
        }
        if g.orbits.contains(&3) {
            if let Some(s) = art.sprite("groupBackground", "PSGroupBackground3") {
                view.draw_half_sprite(painter, s, g.x, g.y);
            }
        } else if g.orbits.contains(&2) {
            if let Some(s) = art.sprite("groupBackground", "PSGroupBackground2") {
                view.draw_sprite(painter, s, g.x, g.y, Color32::WHITE);
            }
        } else if g.orbits.contains(&1) {
            if let Some(s) = art.sprite("groupBackground", "PSGroupBackground1") {
                view.draw_sprite(painter, s, g.x, g.y, Color32::WHITE);
            }
        }
    }
}

/// Connections: straight lines, or arcs along the orbit (upstream `BuildConnector`).
fn draw_connectors(painter: &egui::Painter, view: &View, layout: &TreeLayout) {
    let stroke = Stroke::new((14.0 * view.zoom).max(1.0), Color32::from_rgb(0x5c, 0x50, 0x3c));
    for &(a, b) in &layout.edges {
        let (na, nb) = (&layout.nodes[a], &layout.nodes[b]);
        let (pa, pb) = (view.to_screen(na.x, na.y), view.to_screen(nb.x, nb.y));
        match layout.connector(a, b) {
            ConnectorShape::Line => {
                if view.visible(pa, 50.0) || view.visible(pb, 50.0) {
                    painter.line_segment([pa, pb], stroke);
                }
            }
            ConnectorShape::Arc { cx, cy, radius, start, sweep } => {
                let centre = view.to_screen(cx, cy);
                let r = radius as f32 * view.zoom;
                if !view.visible(centre, r + 50.0) {
                    continue;
                }
                let steps = ((sweep as f32 * r / 6.0).ceil() as usize).clamp(2, 64);
                let points: Vec<Pos2> = (0..=steps)
                    .map(|i| {
                        let ang = (start + sweep * i as f64 / steps as f64) as f32;
                        centre + vec2(ang.sin(), -ang.cos()) * r
                    })
                    .collect();
                painter.add(egui::Shape::line(points, stroke));
            }
        }
    }
}

/// A node: icon, then its frame (upstream node `base` + `overlay`, unallocated state).
fn draw_node(painter: &egui::Painter, view: &View, n: &TreeNode, art: Option<&TreeArt>) {
    let Some(art) = art else {
        let p = view.to_screen(n.x, n.y);
        painter.circle_filled(
            p,
            (hit_radius(n.kind) * 0.5 * view.zoom).max(1.5),
            fallback_color(n.kind),
        );
        return;
    };
    let icon = n.icon.as_deref().unwrap_or_default();
    let asc = n.ascendancy.is_some();
    let (base, frame): (Option<Sprite>, Option<Sprite>) = match n.kind {
        NodeKind::Normal => (
            art.sprite("normalInactive", icon),
            if asc {
                art.sprite("ascendancy", "AscendancyFrameSmallNormal")
            } else {
                art.sprite("frame", "PSSkillFrame")
            },
        ),
        NodeKind::Notable => (
            art.sprite("notableInactive", icon),
            if asc {
                art.sprite("ascendancy", "AscendancyFrameLargeNormal")
            } else if n.is_blighted {
                art.sprite("frame", "BlightedNotableFrameUnallocated")
            } else {
                art.sprite("frame", "NotableFrameUnallocated")
            },
        ),
        NodeKind::Keystone => {
            (art.sprite("keystoneInactive", icon), art.sprite("frame", "KeystoneFrameUnallocated"))
        }
        NodeKind::Mastery => {
            (art.sprite("masteryInactive", n.inactive_icon.as_deref().unwrap_or(icon)), None)
        }
        NodeKind::JewelSocket => (None, art.sprite("frame", "JewelFrameUnallocated")),
        NodeKind::ClassStart => (art.sprite("startNode", "PSStartNodeBackgroundInactive"), None),
        NodeKind::AscendancyStart => (None, art.sprite("ascendancy", "AscendancyMiddle")),
    };
    if let Some(s) = base {
        view.draw_sprite(painter, s, n.x, n.y, Color32::WHITE);
    }
    if let Some(s) = frame {
        view.draw_sprite(painter, s, n.x, n.y, Color32::WHITE);
    }
    if base.is_none() && frame.is_none() {
        let p = view.to_screen(n.x, n.y);
        painter.circle_filled(
            p,
            (hit_radius(n.kind) * 0.5 * view.zoom).max(1.5),
            fallback_color(n.kind),
        );
    }
}

/// Hover radius in tree units: upstream `nodeOverlay[type].size = artWidth * 1.33`.
fn hit_radius(kind: NodeKind) -> f32 {
    let art_width = match kind {
        NodeKind::Normal | NodeKind::AscendancyStart => 40.0,
        NodeKind::Notable | NodeKind::JewelSocket => 58.0,
        NodeKind::Keystone => 84.0,
        NodeKind::Mastery => 65.0,
        NodeKind::ClassStart => 84.0,
    };
    art_width * ART_SCALE
}

fn fallback_color(kind: NodeKind) -> Color32 {
    match kind {
        NodeKind::Normal => Color32::from_rgb(0x9a, 0x8f, 0x7a),
        NodeKind::Notable => Color32::from_rgb(0xd4, 0xb0, 0x5a),
        NodeKind::Keystone => Color32::from_rgb(0xe8, 0x6a, 0x3a),
        NodeKind::Mastery => Color32::from_rgb(0x5a, 0x8f, 0x6a),
        NodeKind::JewelSocket => Color32::from_rgb(0x5a, 0x9f, 0xd8),
        NodeKind::ClassStart => Color32::from_rgb(0x60, 0x60, 0x60),
        NodeKind::AscendancyStart => Color32::from_rgb(0xb0, 0x7a, 0xd8),
    }
}

/// Index of the node under a tree position (upstream hover test: distance² < rsq).
fn node_at(layout: &TreeLayout, x: f64, y: f64) -> Option<usize> {
    layout
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (i, (n.x - x).powi(2) + (n.y - y).powi(2), hit_radius(n.kind) as f64))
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
