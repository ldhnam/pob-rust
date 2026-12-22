//! Jewels in the passive tree's sockets: which jewel fits which socket, and how the tree shows a
//! socketed one. Ports parts of Path of Building's (PoB's) `ItemsTab.lua` (`IsItemValidForSlot`)
//! and `PassiveTreeView.lua` (`GetJewelSocketOverlay`, `drawJewelRadius`).

use pob_data::raw::{RawItemBase, RawTree};
use pob_items::ParsedItem;
use pob_tree::layout::{is_legacy_alternate, node_kind};
use pob_tree::{JewelRadius, NodeKind, radii_of};

/// Whether a jewel fits a socket of the tree: charms only in charm sockets, cluster jewels only in
/// outer sockets that are large enough.
pub fn jewel_fits(tree: &RawTree, socket: u32, base_name: &str, base: &RawItemBase) -> bool {
    let Some(node) = tree.nodes.get(&socket.to_string()) else { return false };
    if base.item_type != "Jewel" {
        return false;
    }
    let sub_type = base.sub_type.as_deref();
    let (charm_socket, charm) =
        (node.name.as_deref() == Some("Charm Socket"), sub_type == Some("Charm"));
    if charm_socket || charm {
        return charm_socket && charm;
    }
    let size = node.expansion_jewel.as_ref().map(|e| e.size);
    if sub_type == Some("Blightcore") {
        return size == Some(2);
    }
    let jewel_size = match base_name {
        "Small Cluster Jewel" => 0,
        "Medium Cluster Jewel" => 1,
        "Large Cluster Jewel" => 2,
        _ => return true,
    };
    size.is_some_and(|s| jewel_size <= s)
}

/// The picture of a jewel in a socket, by its name in
/// [`pob_data::raw::JEWEL_PICTURES`]. `outer` is for the sockets
/// that take cluster jewels, which look different. `None` when PoB has no picture for the jewel.
pub fn socket_art(base_name: &str, base: &RawItemBase, outer: bool) -> Option<&'static str> {
    let pick = |inner, alt| Some(if outer { alt } else { inner });
    match (base_name, base.sub_type.as_deref()) {
        ("Crimson Jewel", _) => pick("JewelSocketActiveRed", "JewelSocketActiveRedAlt"),
        ("Viridian Jewel", _) => pick("JewelSocketActiveGreen", "JewelSocketActiveGreenAlt"),
        ("Cobalt Jewel", _) => pick("JewelSocketActiveBlue", "JewelSocketActiveBlueAlt"),
        ("Prismatic Jewel", _) => {
            pick("JewelSocketActivePrismatic", "JewelSocketActivePrismaticAlt")
        }
        (_, Some("Abyss")) => pick("JewelSocketActiveAbyss", "JewelSocketActiveAbyssAlt"),
        (_, Some("Blightcore")) => Some("JewelSocketActiveBlightCore"),
        ("Ursine Charm", _) => Some("CharmSocketActiveStr"),
        ("Corvine Charm", _) => Some("CharmSocketActiveInt"),
        ("Lupine Charm", _) => Some("CharmSocketActiveDex"),
        ("Timeless Jewel", _) => pick("JewelSocketActiveLegion", "JewelSocketActiveLegionAlt"),
        ("Large Cluster Jewel", _) => Some("JewelSocketActiveAltPurple"),
        ("Medium Cluster Jewel", _) => Some("JewelSocketActiveAltBlue"),
        ("Small Cluster Jewel", _) => Some("JewelSocketActiveAltRed"),
        _ => None,
    }
}

/// The ring drawn around a socketed jewel's area.
#[derive(Debug, Clone, PartialEq)]
pub struct JewelRing {
    pub radius: JewelRadius,
    /// The two pictures drawn over each other at the outer radius (named as in
    /// [`pob_data::raw::JEWEL_PICTURES`]).
    pub outer_art: [&'static str; 2],
    /// The same for the inner radius; timeless jewels have none.
    pub inner_art: Option<[&'static str; 2]>,
    /// How far in the inner pictures are drawn, in tree units (0 for a full circle).
    pub inner_radius: f64,
    /// Impossible Escape: the ring is around these keystones (in lower case), not the socket.
    pub keystones: Vec<String>,
}

/// The ring of a jewel, if it has a radius. The abyss jewels that conquer passives show none, as
/// in the game.
pub fn jewel_ring(tree: &RawTree, item: &ParsedItem) -> Option<JewelRing> {
    let title = item.title.as_deref().unwrap_or_default();
    let radius = *radii_of(tree).get(item.jewel_radius_index?.checked_sub(1)?)?;
    let data = item.mods.as_ref().and_then(|m| m.jewel_data.as_ref());
    let conqueror = data.and_then(|d| d.values.get("conqueredBy")?.get("conqueror")?.get("type"));
    if conqueror.and_then(|t| t.as_str()).is_some_and(|t| t.starts_with("abyss_")) {
        return None;
    }
    // The timeless jewels' own circles, by the start of the jewel's name.
    let timeless = match title {
        t if t.starts_with("Brutal Restraint") => Some([
            "PassiveSkillScreenMarakethJewelCircle1",
            "PassiveSkillScreenMarakethJewelCircle2",
        ]),
        t if t.starts_with("Elegant Hubris") => Some([
            "PassiveSkillScreenEternalEmpireJewelCircle1",
            "PassiveSkillScreenEternalEmpireJewelCircle2",
        ]),
        t if t.starts_with("Glorious Vanity") => {
            Some(["PassiveSkillScreenVaalJewelCircle1", "PassiveSkillScreenVaalJewelCircle2"])
        }
        t if t.starts_with("Lethal Pride") => {
            Some(["PassiveSkillScreenKaruiJewelCircle1", "PassiveSkillScreenKaruiJewelCircle2"])
        }
        t if t.starts_with("Militant Faith") => {
            Some(["PassiveSkillScreenTemplarJewelCircle1", "PassiveSkillScreenTemplarJewelCircle2"])
        }
        t if t.starts_with("Heroic Tragedy") => Some([
            "PassiveSkillScreenKalguuranJewelCircle1",
            "PassiveSkillScreenKalguuranJewelCircle2",
        ]),
        _ => None,
    };
    let shaded_inner = Some(["ShadedInnerRing", "ShadedInnerRingFlipped"]);
    let escape = title.contains("Impossible Escape");
    Some(JewelRing {
        radius,
        outer_art: timeless.unwrap_or(["ShadedOuterRing", "ShadedOuterRingFlipped"]),
        inner_art: if timeless.is_some() { None } else { shaded_inner },
        inner_radius: if escape { 150.0 } else { radius.inner * 1.06 },
        keystones: data
            .filter(|_| escape)
            .map(|d| d.impossible_escape_keystones.keys().cloned().collect())
            .unwrap_or_default(),
    })
}

/// The ids of a tree's jewel sockets, in order: PoB has a slot for each, which it shows as
/// "Socket #1", "Socket #2", ... once the passive is allocated.
pub fn tree_sockets(tree: &RawTree) -> Vec<u32> {
    // PoB takes the old alternate ascendancies, which had charm sockets, out of newer trees.
    let hides_old = !tree.alternate_ascendancies.is_empty();
    let mut sockets: Vec<u32> = tree
        .nodes
        .iter()
        .filter(|(_, n)| node_kind(n) == NodeKind::JewelSocket)
        .filter(|(_, n)| !(hides_old && is_legacy_alternate(n)))
        .filter_map(|(k, _)| k.parse().ok())
        .collect();
    sockets.sort_unstable();
    sockets
}
