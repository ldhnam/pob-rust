//! Jewels in the passive tree's sockets, as the Tree tab shows them: the jewel's picture in its
//! socket, the ring around the passives it reaches, and the radius sizes around the socket under
//! the pointer. What fits and which picture to use is in `pob_build::sockets`.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Rect, Vec2, pos2};
use pob_build::model::{LoadContext, cluster_jewel_data, radius_jewel};
use pob_build::sockets::{JewelRing, jewel_ring, socket_art};
use pob_items::{Item, ItemHeader};
use pob_tree::{ClusterJewelData, JewelRadius, RadiusJewel, TreeGraph, TreeLayout, TreeNode};

use super::tree::View;
use super::tree_art::TreeArt;

/// A jewel in a socket, read from its item text.
pub struct SocketJewel {
    /// The build's item: its id and text.
    pub item: Item,
    /// What it does to which passives can be allocated (Intuitive Leap and the like).
    pub radius: RadiusJewel,
    /// Its name and base, for the tooltip.
    pub header: Option<ItemHeader>,
    /// Its picture in an inner socket, and in one that takes cluster jewels.
    art: [Option<&'static str>; 2],
    /// A Putrid Seed keeps the frame of an ordinary socket.
    blightcore: bool,
    /// What a cluster jewel adds to the tree.
    pub cluster: Option<ClusterJewelData>,
    ring: Option<JewelRing>,
    /// Its radius is a ring between two distances (Thread of Hope).
    variable: bool,
}

/// The jewels in the sockets, by socket.
pub type SocketJewels = BTreeMap<u32, SocketJewel>;

/// Reads the jewels in the sockets (item id by socket) of a tree. Items that are missing or can't
/// be read are left out.
pub fn read_jewels(
    ctx: &LoadContext<'_>,
    tree_version: &str,
    sockets: &BTreeMap<u32, u32>,
    items: &[Item],
) -> SocketJewels {
    let Some(tree) = ctx.tree(tree_version) else { return SocketJewels::new() };
    let read = |(socket, id): (&u32, &u32)| {
        let item = items.iter().find(|i| i.id == *id)?;
        let parsed = pob_items::load_item_checked(&item.text, None, false, &ctx.items).ok()?;
        let name = parsed.base_name.as_deref()?;
        let base = ctx.items.bases.get(name)?;
        let jewel = SocketJewel {
            item: item.clone(),
            radius: radius_jewel(&parsed),
            header: pob_items::parse_header(&item.text, std::iter::once(name)),
            art: [false, true].map(|outer| socket_art(name, base, outer)),
            blightcore: base.sub_type.as_deref() == Some("Blightcore"),
            cluster: cluster_jewel_data(&parsed),
            ring: jewel_ring(&tree.raw, &parsed),
            variable: parsed.jewel_radius_label.as_deref() == Some("Variable"),
        };
        Some((*socket, jewel))
    };
    sockets.iter().filter_map(read).collect()
}

/// Whether PoB draws rings around a socket: not for charms, nor inside cluster jewels.
fn has_rings(socket: &TreeNode) -> bool {
    socket.name != "Charm Socket" && socket.expansion_size.is_none_or(|size| size == 2)
}

/// Whether a socket is drawn with the frame of the sockets that take cluster jewels.
pub fn outer_frame(socket: &TreeNode, jewel: Option<&SocketJewel>) -> bool {
    socket.expansion_size.is_some() && !jewel.is_some_and(|j| j.blightcore)
}

/// Draws a jewel in its socket. `tint` is white, or the colour of the radius size it's in.
pub fn draw_jewel(
    painter: &egui::Painter,
    view: &View,
    pictures: &TreeArt,
    socket: &TreeNode,
    jewel: &SocketJewel,
    tint: Color32,
) {
    let art = jewel.art[usize::from(outer_frame(socket, Some(jewel)))];
    if let Some(sprite) = art.and_then(|name| pictures.picture(name)) {
        view.draw_sprite(painter, sprite, socket.x, socket.y, tint);
    }
}

/// The radius sizes PoB shows around a socket: the ones of a Thread of Hope if one is in it, else
/// the full circles. Each with its number in the lists of `RadiusSets`.
fn sizes<'r>(
    radii: &'r [JewelRadius],
    jewel: Option<&SocketJewel>,
) -> impl Iterator<Item = (usize, &'r JewelRadius)> {
    let variable = jewel.is_some_and(|j| j.variable);
    radii.iter().enumerate().filter(move |(_, r)| (r.inner > 0.0) == variable)
}

fn colour(radius: &JewelRadius) -> Color32 {
    let [r, g, b] = radius.colour;
    Color32::from_rgb(r, g, b)
}

/// The colour of a passive's frame while the pointer is on `socket`: that of the smallest radius
/// size it's in.
pub fn radius_tint(
    graph: &TreeGraph,
    radii: &[JewelRadius],
    socket: u32,
    jewel: Option<&SocketJewel>,
    passive: u32,
) -> Option<Color32> {
    let near = graph.radius.sockets.get(&socket)?;
    sizes(radii, jewel)
        .find(|(i, _)| near.get(*i).is_some_and(|nodes| nodes.contains(&passive)))
        .map(|(_, r)| colour(r))
}

/// Draws a picture as a circle of `radius` tree units around a tree position.
fn draw_circle(
    painter: &egui::Painter,
    view: &View,
    pictures: &TreeArt,
    name: &str,
    (x, y): (f64, f64),
    radius: f64,
    tint: Color32,
) {
    let centre = view.to_screen(x, y);
    let half = radius as f32 * view.zoom;
    if half <= 0.0 || !view.rect.intersects(Rect::from_center_size(centre, Vec2::splat(half * 2.0)))
    {
        return;
    }
    if let Some(s) = pictures.picture(name) {
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(
            s.texture,
            Rect::from_center_size(centre, Vec2::splat(half * 2.0)),
            whole,
            tint,
        );
    }
}

/// Draws the radius sizes around the socket under the pointer, in PoB's colours.
pub fn draw_sizes(
    painter: &egui::Painter,
    view: &View,
    pictures: &TreeArt,
    radii: &[JewelRadius],
    socket: &TreeNode,
    jewel: Option<&SocketJewel>,
) {
    if !has_rings(socket) {
        return;
    }
    let at = (socket.x, socket.y);
    for (_, r) in sizes(radii, jewel) {
        for radius in [r.outer, r.inner] {
            draw_circle(painter, view, pictures, "ring", at, radius, colour(r));
        }
    }
}

/// Draws the ring of a jewel in an allocated socket: around the socket, or around its keystones
/// for Impossible Escape.
///
/// PoB turns the pictures very slowly, unless its animations are off. Here they keep still, as
/// turning them would redraw the window all the time.
pub fn draw_ring(
    painter: &egui::Painter,
    view: &View,
    pictures: &TreeArt,
    layout: &TreeLayout,
    graph: &TreeGraph,
    socket: &TreeNode,
    jewel: &SocketJewel,
) {
    let Some(ring) = jewel.ring.as_ref().filter(|_| has_rings(socket)) else { return };
    let keystones = ring.keystones.iter().filter_map(|name| {
        let (id, _) = graph.radius.keystones.get(name)?;
        layout.node(*id).map(|n| (n.x, n.y))
    });
    let centres: Vec<(f64, f64)> =
        if ring.keystones.is_empty() { vec![(socket.x, socket.y)] } else { keystones.collect() };
    let tint = Color32::from_white_alpha(179); // PoB's 0.7
    for at in centres {
        for art in ring.outer_art {
            draw_circle(painter, view, pictures, art, at, ring.radius.outer, tint);
        }
        for art in ring.inner_art.iter().flatten() {
            draw_circle(painter, view, pictures, art, at, ring.inner_radius, tint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pob_data::GameData;

    /// A jewel put in a socket is read with its picture and ring; the passives near the socket
    /// take the colour of the smallest size they're in.
    #[test]
    fn jewels_are_read_from_their_items() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
        let game = GameData::load(&dir).unwrap();
        let ctx = LoadContext::new(&game);
        let leap = "Rarity: UNIQUE\nIntuitive Leap\nViridian Jewel\nRadius: Small\nImplicits: 0\n\
                    Passive Skills in Radius can be Allocated without being connected to your tree";
        let items = [Item { id: 7, text: leap.into() }];
        let tree = ctx.tree("3_30").unwrap();
        let socket = 41263; // an inner one, near the Witch
        let near = &tree.graph.radius.sockets[&socket];
        // The second socket's item doesn't exist.
        let sockets = BTreeMap::from([(socket, 7), (socket + 1, 8)]);
        let jewels = read_jewels(&ctx, "3_30", &sockets, &items);
        assert_eq!(jewels.keys().copied().collect::<Vec<_>>(), [socket]);
        let jewel = &jewels[&socket];
        assert!(jewel.radius.intuitive_leap_like);
        assert_eq!(jewel.art[0], Some("JewelSocketActiveGreen"));
        assert_eq!(jewel.ring.as_ref().unwrap().radius.label, "Small");

        let radii = pob_tree::radii_of(&tree.raw);
        let tint = |passive| radius_tint(&tree.graph, radii, socket, Some(jewel), passive);
        let small = *near[0].iter().next().unwrap();
        let large = *near[2].iter().find(|id| !near[1].contains(id)).unwrap();
        assert_eq!(tint(small), Some(Color32::from_rgb(0xbb, 0x66, 0x00)));
        assert_eq!(tint(large), Some(Color32::from_rgb(0x22, 0x22, 0xcc)));
        assert_eq!(tint(u32::MAX), None);
    }
}
