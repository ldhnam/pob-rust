//! Tree tab: the passive tree drawn with upstream's sprite art (port of the drawing parts of
//! upstream `Classes/PassiveTreeView.lua`).

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, pos2, vec2};
use pob_data::GameData;
use std::collections::HashSet;

use pob_tree::{ConnectorShape, NodeKind, PassiveSpec, Paths, TreeGraph, TreeLayout, TreeNode};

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
    /// Tree URL import box.
    url_input: String,
    message: Option<(String, bool)>,
    /// Paths for the last seen allocation (recomputed when the spec changes).
    paths_cache: Option<(PassiveSpec, Paths)>,
}

/// Allocation state of a node, for picking art.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeState {
    Unallocated,
    /// On the hover path preview.
    Path,
    Allocated,
}

impl TreeView {
    pub fn new(data: &GameData, version: &str) -> Self {
        let layouts =
            data.trees.iter().map(|(v, t)| (v.clone(), TreeLayout::from_raw(t))).collect();
        let mut art = BTreeMap::new();
        art.insert(version.to_string(), TreeArt::load(version));
        let mut view = Self {
            layouts,
            art,
            version: version.to_string(),
            zoom: 0.05,
            center: Vec2::ZERO,
            fitted: false,
            search: String::new(),
            url_input: String::new(),
            message: None,
            paths_cache: None,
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

    /// Re-centres and refits the tree on the next frame (used when another build is loaded).
    pub fn reset_view(&mut self) {
        self.fitted = false;
        self.paths_cache = None;
    }

    /// Paths for `spec`, recomputed only when the allocation changed.
    fn paths<'c>(
        cache: &'c mut Option<(PassiveSpec, Paths)>,
        graph: &TreeGraph,
        spec: &PassiveSpec,
    ) -> &'c Paths {
        if cache.as_ref().is_none_or(|(s, _)| s != spec) {
            *cache = Some((spec.clone(), spec.paths(graph)));
        }
        &cache.as_ref().expect("just set").1
    }

    /// Toolbar above the tree: search, URL import, copy URL.
    fn toolbar(&mut self, ui: &mut egui::Ui, graph: &TreeGraph, spec: &mut PassiveSpec) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search nodes")
                    .desired_width(220.0),
            );
            ui.separator();
            ui.add(
                egui::TextEdit::singleline(&mut self.url_input)
                    .hint_text("Paste a passive tree link")
                    .desired_width(320.0),
            );
            if ui.button("Import tree").clicked() {
                match PassiveSpec::decode_url(graph, self.url_input.trim()) {
                    Ok(new_spec) => {
                        *spec = new_spec;
                        self.message = Some(("Tree imported".into(), false));
                    }
                    Err(e) => self.message = Some((e.to_string(), true)),
                }
            }
            if ui.button("Copy tree link").clicked() {
                let url = format!(
                    "https://www.pathofexile.com/passive-skill-tree/{}",
                    spec.encode_url(graph)
                );
                ui.ctx().copy_text(url);
                self.message = Some(("Tree link copied".into(), false));
            }
            if let Some((msg, is_error)) = &self.message {
                let color = if *is_error {
                    Color32::from_rgb(0xff, 0x70, 0x60)
                } else {
                    Color32::from_gray(180)
                };
                ui.colored_label(color, msg);
            }
        });
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        version: &str,
        graph: &TreeGraph,
        spec: &mut PassiveSpec,
    ) {
        if self.version != version {
            // Another tree version (a loaded build): load its art on first use and refit.
            self.version = version.to_string();
            self.art.entry(version.to_string()).or_insert_with(|| TreeArt::load(version));
            self.fitted = false;
            self.paths_cache = None;
        }
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| self.toolbar(ui, graph, spec));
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

        let hovered = response.hover_pos().and_then(|p| {
            let t = to_tree(p, rect, self.center, self.zoom);
            node_at(layout, t.x as f64, t.y as f64)
        });
        // Debug hook (see debug.rs): pretend a node is hovered.
        let hovered = std::env::var("POB_GUI_HOVER_NODE")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .and_then(|id| layout.index.get(&id).copied())
            .or(hovered);
        let hovered_id = hovered.map(|i| layout.nodes[i].id);

        // Click: allocate along the shortest path, or deallocate an allocated node.
        if response.clicked() {
            if let Some(id) = hovered_id {
                if spec.alloc.contains(&id) {
                    spec.dealloc_node(graph, id);
                } else {
                    spec.alloc_node(graph, id);
                }
            }
        }
        let paths = Self::paths(&mut self.paths_cache, graph, spec);
        let preview: HashSet<u32> = hovered_id
            .filter(|id| !spec.alloc.contains(id))
            .and_then(|id| paths.path.get(&id))
            .map(|p| p.iter().copied().collect())
            .unwrap_or_default();
        let state = |id: u32| {
            if spec.alloc.contains(&id) {
                NodeState::Allocated
            } else if preview.contains(&id) {
                NodeState::Path
            } else {
                NodeState::Unallocated
            }
        };

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(0x0b, 0x0a, 0x09));
        let view = View { rect, center: self.center, zoom: self.zoom };
        let art = self.art.get(&self.version).filter(|a| a.ready());
        let query = self.search.trim().to_lowercase();
        let matches = |n: &TreeNode| {
            !query.is_empty()
                && (n.name.to_lowercase().contains(&query)
                    || n.stats.iter().any(|s| s.to_lowercase().contains(&query)))
        };
        let selected_ascendancy = spec.ascendancy_id(graph).cloned();

        draw_groups(&painter, &view, layout, art, selected_ascendancy.as_deref());
        draw_connectors(&painter, &view, layout, &state);
        for (i, n) in layout.nodes.iter().enumerate() {
            let p = view.to_screen(n.x, n.y);
            let r = hit_radius(n.kind) * view.zoom;
            if !view.visible(p, r) {
                continue;
            }
            draw_node(&painter, &view, n, art, state(n.id));
            if matches(n) {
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
        if !query.is_empty() {
            let count = layout.nodes.iter().filter(|n| matches(n)).count();
            painter.text(
                rect.left_top() + vec2(10.0, 10.0),
                egui::Align2::LEFT_TOP,
                format!("{count} nodes match \"{}\"", self.search.trim()),
                egui::FontId::proportional(13.0),
                Color32::from_gray(210),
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
            let n = &layout.nodes[i];
            let mut text = tooltip(n);
            if spec.alloc.contains(&n.id) {
                if !matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart) {
                    text.push_str("\n\n^8Click to deallocate");
                }
            } else if let Some(d) = paths.dist.get(&n.id) {
                text.push_str(&format!(
                    "\n\n^8Click to allocate ({d} point{})",
                    if *d == 1 { "" } else { "s" }
                ));
            } else {
                text.push_str("\n\n^8Can't be reached from your tree");
            }
            show_node_tooltip(ui.ctx(), &view, n, hit_radius(n.kind), &text);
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

/// Draws a node tooltip right away, beside the node and kept inside the tree view, like upstream
/// (`PassiveTreeView.lua` draws the hovered node's tooltip every frame: no delay, and it stays
/// up while the mouse moves). egui's built-in tooltips wait for the pointer to rest instead.
fn show_node_tooltip(ctx: &egui::Context, view: &View, n: &TreeNode, radius: f32, text: &str) {
    let job = crate::text::job(text, 14.0);
    let galley = ctx.fonts_mut(|f| f.layout_job(job.clone()));
    let pad = vec2(10.0, 8.0);
    let size = galley.size().min(vec2(420.0, f32::INFINITY)) + pad * 2.0;
    let node = view.to_screen(n.x, n.y);
    let r = radius * view.zoom + 8.0;
    // To the right of the node; flip to the left if it would leave the view; keep inside vertically.
    let mut pos = pos2(node.x + r, node.y - size.y / 2.0);
    if pos.x + size.x > view.rect.right() {
        pos.x = node.x - r - size.x;
    }
    pos.x = pos.x.max(view.rect.left());
    pos.y = pos.y.clamp(view.rect.top(), (view.rect.bottom() - size.y).max(view.rect.top()));
    egui::Area::new(egui::Id::unique("tree_node_tooltip"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(10, 8)).show(
                ui,
                |ui| {
                    ui.set_max_width(420.0);
                    ui.label(job);
                },
            );
        });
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
    selected_ascendancy: Option<&str>,
) {
    let Some(art) = art else { return };
    for g in layout.groups.values() {
        if g.is_proxy {
            continue;
        }
        if let Some(asc) = &g.ascendancy {
            if g.is_ascendancy_start {
                if let Some(s) = art.sprite("ascendancy", &format!("Classes{asc}")) {
                    let selected = selected_ascendancy == Some(asc.as_str());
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
fn draw_connectors(
    painter: &egui::Painter,
    view: &View,
    layout: &TreeLayout,
    state: &dyn Fn(u32) -> NodeState,
) {
    let width = (14.0 * view.zoom).max(1.0);
    for &(a, b) in &layout.edges {
        let (na, nb) = (&layout.nodes[a], &layout.nodes[b]);
        let stroke = match (state(na.id), state(nb.id)) {
            (NodeState::Allocated, NodeState::Allocated) => {
                Stroke::new(width * 1.3, Color32::from_rgb(0xd8, 0xb8, 0x6a))
            }
            (NodeState::Unallocated, _) | (_, NodeState::Unallocated) => {
                Stroke::new(width, Color32::from_rgb(0x5c, 0x50, 0x3c))
            }
            _ => Stroke::new(width * 1.3, Color32::from_rgb(0x80, 0xc0, 0xff)),
        };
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

/// A node: icon, then its frame (upstream node `base` + `overlay`), by allocation state.
fn draw_node(
    painter: &egui::Painter,
    view: &View,
    n: &TreeNode,
    art: Option<&TreeArt>,
    state: NodeState,
) {
    let Some(art) = art else {
        let p = view.to_screen(n.x, n.y);
        let color =
            if state == NodeState::Allocated { Color32::WHITE } else { fallback_color(n.kind) };
        painter.circle_filled(p, (hit_radius(n.kind) * 0.5 * view.zoom).max(1.5), color);
        return;
    };
    let icon = n.icon.as_deref().unwrap_or_default();
    let asc = n.ascendancy.is_some();
    let active = state == NodeState::Allocated;
    // Frame name suffixes per state, as in upstream's nodeOverlay (alloc / path / unalloc).
    let pick = |alloc: &'static str, path: &'static str, unalloc: &'static str| match state {
        NodeState::Allocated => alloc,
        NodeState::Path => path,
        NodeState::Unallocated => unalloc,
    };
    let (base, frame): (Option<Sprite>, Option<Sprite>) = match n.kind {
        NodeKind::Normal => (
            art.sprite(if active { "normalActive" } else { "normalInactive" }, icon),
            if asc {
                art.sprite(
                    "ascendancy",
                    pick(
                        "AscendancyFrameSmallAllocated",
                        "AscendancyFrameSmallCanAllocate",
                        "AscendancyFrameSmallNormal",
                    ),
                )
            } else {
                art.sprite(
                    "frame",
                    pick("PSSkillFrameActive", "PSSkillFrameHighlighted", "PSSkillFrame"),
                )
            },
        ),
        NodeKind::Notable => (
            art.sprite(if active { "notableActive" } else { "notableInactive" }, icon),
            if asc {
                art.sprite(
                    "ascendancy",
                    pick(
                        "AscendancyFrameLargeAllocated",
                        "AscendancyFrameLargeCanAllocate",
                        "AscendancyFrameLargeNormal",
                    ),
                )
            } else if n.is_blighted {
                art.sprite(
                    "frame",
                    pick(
                        "BlightedNotableFrameAllocated",
                        "BlightedNotableFrameCanAllocate",
                        "BlightedNotableFrameUnallocated",
                    ),
                )
            } else {
                art.sprite(
                    "frame",
                    pick(
                        "NotableFrameAllocated",
                        "NotableFrameCanAllocate",
                        "NotableFrameUnallocated",
                    ),
                )
            },
        ),
        NodeKind::Keystone => (
            art.sprite(if active { "keystoneActive" } else { "keystoneInactive" }, icon),
            art.sprite(
                "frame",
                pick(
                    "KeystoneFrameAllocated",
                    "KeystoneFrameCanAllocate",
                    "KeystoneFrameUnallocated",
                ),
            ),
        ),
        NodeKind::Mastery => {
            (art.sprite("masteryInactive", n.inactive_icon.as_deref().unwrap_or(icon)), None)
        }
        NodeKind::JewelSocket => (
            None,
            art.sprite(
                "frame",
                pick("JewelFrameAllocated", "JewelFrameCanAllocate", "JewelFrameUnallocated"),
            ),
        ),
        NodeKind::ClassStart => (art.sprite("startNode", "PSStartNodeBackgroundInactive"), None),
        NodeKind::AscendancyStart => (None, art.sprite("ascendancy", "AscendancyMiddle")),
    };
    // Unallocated masteries are dimmed, allocated ones shown at full brightness.
    let tint = if n.kind == NodeKind::Mastery && !active {
        Color32::from_gray(150)
    } else {
        Color32::WHITE
    };
    if let Some(s) = base {
        view.draw_sprite(painter, s, n.x, n.y, tint);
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
    if active
        && matches!(n.kind, NodeKind::ClassStart | NodeKind::AscendancyStart | NodeKind::Mastery)
    {
        let p = view.to_screen(n.x, n.y);
        painter.circle_stroke(
            p,
            hit_radius(n.kind) * 0.6 * view.zoom,
            Stroke::new(2.0, Color32::from_rgb(0xd8, 0xb8, 0x6a)),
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
