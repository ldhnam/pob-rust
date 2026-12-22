//! Jewels in the tree's sockets checked against Path of Building.
//!
//! The fixture `tests/fixtures/tree_sockets.json.gz` holds, for the jewel sockets of some calc
//! test builds, what PoB's tree view draws and says: the tooltip's threshold jewel lines, the
//! distance to the start, the socketed jewel's picture and rings, and the radius rings under the
//! pointer; and which jewel base fits which socket. Regenerate it with
//! `cargo run -p pob-export -- export --only tree_sockets`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use pob_build::model::{LoadContext, load_build};
use pob_build::sockets::{jewel_fits, jewel_ring, socket_art, tree_sockets};
use pob_calc::compare::socket_lines;
use pob_calc::output::MiscCalculator;
use pob_data::GameData;
use pob_tree::{TreeLayout, radii_of};
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture() -> Value {
    let path = root().join("crates/pob-calc/tests/fixtures/tree_sockets.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// PoB's field for each ring picture (the timeless ones are named after the faction).
fn field(picture: &str) -> String {
    match picture.strip_prefix("PassiveSkillScreen").and_then(|p| p.split_once("JewelCircle")) {
        Some(("EternalEmpire", n)) => format!("eternal{n}"),
        Some(("Kalguuran", n)) => format!("kalguur{n}"),
        Some((faction, n)) => format!("{}{n}", faction.to_lowercase()),
        None => format!("jewel{picture}"),
    }
}

/// `[(picture or colour, radius)]` with radii rounded, as PoB's come from screen positions.
fn rounded(list: &Value, key: &str) -> Vec<(Value, f64)> {
    let round = |v: &Value| (v.as_f64().unwrap() * 1e3).round() / 1e3;
    list.as_array().into_iter().flatten().map(|r| (r[key].clone(), round(&r["radius"]))).collect()
}

#[test]
fn sockets_match_pob() {
    let game = GameData::load(&root().join("data/poe1")).unwrap();
    let ctx = LoadContext::new(&game);
    let fixture = fixture();

    // Which jewel fits which socket.
    let tree = ctx.tree(fixture["treeVersion"].as_str().unwrap()).unwrap();
    let sockets = tree_sockets(&tree.raw);
    assert_eq!(sockets.len() as u64, fixture["socketCount"].as_u64().unwrap());
    let fits = fixture["fits"].as_array().unwrap();
    assert!(fits.len() >= 15, "too few jewel bases");
    for case in fits {
        let name = case["base"].as_str().unwrap();
        let base = &game.bases[name];
        let ours: Vec<u32> =
            sockets.iter().copied().filter(|s| jewel_fits(&tree.raw, *s, name, base)).collect();
        let pob: Vec<u32> = serde_json::from_value(case["sockets"].clone()).unwrap_or_default();
        assert_eq!(ours, pob, "sockets {name} fits in");
    }

    // The sockets of each build.
    let mut by_file: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for case in fixture["sockets"].as_array().unwrap() {
        by_file.entry(case["file"].as_str().unwrap()).or_default().push(case);
    }
    let (mut lines, mut art, mut rings) = (0, 0, 0);
    for (file, cases) in by_file {
        let xml = std::fs::read_to_string(root().join(file)).unwrap();
        let build = load_build(&xml, &ctx).unwrap();
        let calc = MiscCalculator::new(&build, &ctx);
        let spec = &build.tree.specs[build.tree.active_spec - 1];
        let tree = ctx.tree(&spec.tree_version).unwrap();
        let layout = TreeLayout::from_raw(&tree.raw);
        for case in cases {
            let id = case["id"].as_u64().unwrap() as u32;
            let what = format!("{file}, socket {id}");
            let node = layout.node(id).unwrap_or_else(|| panic!("{what}: not in the layout"));
            let pob: Vec<String> =
                serde_json::from_value(case["lines"].clone()).unwrap_or_default();
            assert_eq!(socket_lines(&calc, id), pob, "{what}: tooltip");
            lines += pob.len();
            let distance = spec.spec.distance_to_class_start(&tree.graph, id);
            assert_eq!(u64::from(distance), case["distance"].as_u64().unwrap(), "{what}: distance");

            let allocated = case["alloc"] == json!(true);
            assert_eq!(spec.spec.alloc.contains(&id), allocated, "{what}: allocated");
            let jewel = spec.jewels.get(&id).and_then(|i| build.items.items.get(i));
            let shown = jewel.filter(|_| allocated);
            assert_eq!(
                shown.and_then(|i| i.id).map(u64::from),
                case["jewel"].as_u64(),
                "{what}: jewel"
            );
            let picture = shown.and_then(|item| {
                let name = item.base_name.as_deref()?;
                socket_art(name, &game.bases[name], node.expansion_size.is_some())
            });
            // PoB's name for it differs from its file's in one letter's case.
            let picture = picture.map(|p| p.replace("BlightCore", "Blightcore"));
            assert_eq!(picture.as_deref(), case["art"].as_str(), "{what}: picture");
            art += usize::from(picture.is_some());

            // The rings around the socket (Impossible Escape has none there).
            let ring = shown.and_then(|item| jewel_ring(&tree.raw, item));
            let mut ours = Vec::new();
            if let Some(r) = ring.filter(|r| {
                r.keystones.is_empty()
                    && node.name != "Charm Socket"
                    && node.expansion_size.is_none_or(|s| s == 2)
            }) {
                let inner = r.inner_art.into_iter().flatten().map(|a| (a, r.inner_radius));
                for (a, radius) in r.outer_art.map(|a| (a, r.radius.outer)).into_iter().chain(inner)
                {
                    ours.push(json!({ "art": field(a), "radius": radius }));
                }
            }
            rings += usize::from(!ours.is_empty());
            assert_eq!(
                rounded(&Value::Array(ours), "art"),
                rounded(&case["rings"], "art"),
                "{what}: rings"
            );

            // The radius sizes shown under the pointer.
            let variable =
                jewel.is_some_and(|j| j.jewel_radius_label.as_deref() == Some("Variable"));
            let mut ours = Vec::new();
            if node.name != "Charm Socket" && node.expansion_size.is_none_or(|s| s == 2) {
                for r in radii_of(&tree.raw).iter().filter(|r| (r.inner > 0.0) == variable) {
                    let [red, green, blue] = r.colour;
                    let colour = format!("^x{red:02X}{green:02X}{blue:02X}");
                    ours.push(json!({ "colour": colour, "radius": r.outer }));
                    if variable {
                        ours.push(json!({ "colour": colour, "radius": r.inner }));
                    }
                }
            }
            assert_eq!(
                rounded(&Value::Array(ours), "colour"),
                rounded(&case["hover"], "colour"),
                "{what}: radius sizes"
            );
        }
    }
    assert!(lines >= 20 && art >= 15 && rings >= 8, "{lines} lines, {art} pictures, {rings} rings");
}
