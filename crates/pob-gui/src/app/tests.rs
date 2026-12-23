//! Runs the whole app without a window: frames are drawn into nothing, with keys pressed as a user
//! would.

use std::io::Read;

use eframe::App as _;
use eframe::egui::{Event, Key, Modifiers, PointerButton, RawInput, pos2, vec2};
use pob_build::character::{ItemImportOptions, TreeImportOptions};
use pob_build::model::ConfigValue;
use pob_build::sets::{SetChange, SetInfo};

use super::*;
use crate::tabs::sets::SetAction;

/// The app with a way to run its frames.
struct Window {
    app: App,
    ctx: egui::Context,
    frame: eframe::Frame,
}

const REDO: (Key, Modifiers) = (Key::Y, Modifiers::COMMAND);
const UNDO: (Key, Modifiers) = (Key::Z, Modifiers::COMMAND);

impl Window {
    /// Opens the sample character of PoB's own tests: a full build with cluster jewels, a
    /// bloodline and tattoos.
    fn open() -> Window {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let file = root.join("crates/pob-build/tests/fixtures/character_import.json.gz");
        let mut json = String::new();
        let file = std::fs::File::open(file).unwrap();
        flate2::read::GzDecoder::new(file).read_to_string(&mut json).unwrap();
        let fixture: serde_json::Value = serde_json::from_str(&json).unwrap();
        let character = &fixture["characters"]["sample"];

        let ctx = egui::Context::default();
        let data = Arc::new(GameData::load(&root.join("data/poe1")).unwrap());
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = App::new(&cc, data, Instant::now(), None);
        let load = app.load_ctx();
        let xml = "<PathOfBuilding><Build/></PathOfBuilding>";
        let mut build = pob_build::model::load_build(xml, load).unwrap();
        build.import_passive_tree(character, TreeImportOptions::default(), load).unwrap();
        build.import_items_and_skills(character, ItemImportOptions::default(), load).unwrap();
        let code = pob_build::code::encode(&pob_build::save::to_pob_xml(&build, load));
        app.import_code(&code, "");
        let mut window = Window { app, ctx, frame: eframe::Frame::_new_kittest() };
        window.run(vec![]);
        window
    }

    /// Draws a frame with these events.
    fn run(&mut self, events: Vec<Event>) {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1500.0, 950.0));
        // Graphics cards take textures of this size; the tree's pictures need it.
        let max_texture_side = Some(16384);
        let screen_rect = Some(screen);
        let input = RawInput { screen_rect, max_texture_side, events, ..Default::default() };
        let (app, frame) = (&mut self.app, &mut self.frame);
        let mut output = self.ctx.run_ui(input, |ui| app.ui(ui, frame));
        output.textures_delta.clear(); // There is no graphics card to send them to.
    }

    fn press(&mut self, (key, modifiers): (Key, Modifiers)) {
        let event =
            |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.run(vec![event(true), event(false)]);
    }

    /// The lines of the build as Save would write it, but for the open tab.
    fn saved(&mut self) -> Vec<String> {
        let data = BuildData { view_mode: "TREE".into(), ..self.app.build_data() };
        self.app.file.to_xml(&data, &self.app.data).lines().map(String::from).collect()
    }

    /// Checks that the build is `expected`; shows the first line that isn't.
    fn assert_saved(&mut self, expected: &[String], when: &str) {
        let saved = self.saved();
        if let Some(i) =
            (0..saved.len().max(expected.len())).find(|i| saved.get(*i) != expected.get(*i))
        {
            panic!("{when}, line {i}:\n  {:?}\nis not\n  {:?}", saved.get(i), expected.get(i));
        }
    }

    /// Makes a change on a tab, then undoes and redoes it: the build file must be the one from
    /// before and after it to the letter.
    fn check(&mut self, tab: Tab, what: &str, change: impl FnOnce(&mut App)) {
        self.app.tab = tab;
        self.run(vec![]);
        let before = self.saved();
        change(&mut self.app);
        self.run(vec![]);
        let after = self.saved();
        assert!(before != after, "{what}");
        for round in 0..2 {
            self.press(UNDO);
            self.assert_saved(&before, &format!("{what} undone, round {round}"));
            self.run(vec![]); // A later frame changes nothing.
            self.press(REDO);
            self.assert_saved(&after, &format!("{what} redone, round {round}"));
        }
        self.press(UNDO);
        self.assert_saved(&before, &format!("{what} undone"));
    }
}

#[test]
fn a_build_just_opened_has_nothing_to_undo() {
    let mut w = Window::open();
    let opened = w.saved();
    for tab in [Tab::Tree, Tab::Skills, Tab::Items, Tab::Config] {
        w.app.tab = tab;
        w.press(UNDO);
        w.press(REDO);
        w.assert_saved(&opened, "undone and redone");
    }
}

#[test]
fn undo_on_the_tree_tab() {
    let mut w = Window::open();
    w.check(Tab::Tree, "a tree reset", |app| {
        let graph = tree_graph(&app.graphs, &app.clusters, &app.build.tree_version).unwrap();
        app.build.spec.reset_nodes(graph);
    });
    w.check(Tab::Tree, "another class", |app| {
        let graph = tree_graph(&app.graphs, &app.clusters, &app.build.tree_version).unwrap();
        app.build.spec.select_class(graph, 1);
        assert!(drop_unconnected(&mut app.build.spec, graph).is_some());
    });
}

#[test]
fn undo_another_tree_version() {
    let mut w = Window::open();
    let old = w.app.graphs.keys().next().unwrap().clone();
    assert_ne!(old, w.app.build.tree_version);
    w.check(Tab::Tree, "another tree version", |app| app.convert_tree(&old));
}

#[test]
fn undo_on_the_skills_tab() {
    let mut w = Window::open();
    w.check(Tab::Skills, "deleted socket groups", |app| {
        app.build.skills.groups.drain(..2);
        app.build.main_socket_group = 0;
    });
    w.check(Tab::Skills, "a gem's level", |app| app.build.skills.groups[0].gems[0].level += 1);
}

#[test]
fn undo_on_the_items_and_configuration_tabs() {
    let mut w = Window::open();
    let opened = w.saved();
    w.check(Tab::Items, "a deleted helmet", |app| {
        let gone = app.build.items.set.slots["Helmet"];
        app.build.items.items.retain(|item| item.id != gone);
        app.build.items.set.slots.retain(|_, id| *id != gone);
    });
    w.check(Tab::Config, "a config option", |app| {
        let on = pob_build::model::ConfigValue::Bool(true);
        app.build.config.insert("conditionFullLife".into(), on);
    });
    w.assert_saved(&opened, "everything undone");
}
/// Taking a jewel out also drops the passives it held or added. The Items tab brings back the
/// jewel, the Tree tab then the passives, as each has its own history.
#[test]
fn a_jewel_and_its_passives() {
    let mut w = Window::open();
    w.app.tab = Tab::Items;
    w.run(vec![]);
    let passives = |w: &Window| w.app.build.spec.alloc.clone();
    let all = passives(&w);
    let rings = w.app.clusters.as_ref().unwrap().jewels.len();
    let (socket, _) = w.app.clusters.as_ref().unwrap().jewels.iter().next().unwrap();
    let socket = *socket;
    let jewel = w.app.build.items.jewels.remove(&socket).unwrap();
    w.run(vec![]);
    assert!(passives(&w).len() < all.len());
    w.press(UNDO);
    assert_eq!(w.app.build.items.jewels.get(&socket), Some(&jewel));
    w.app.tab = Tab::Tree;
    if passives(&w) != all {
        w.press(UNDO);
    }
    assert_eq!(passives(&w), all);
    assert_eq!(w.app.clusters.as_ref().unwrap().jewels.len(), rings);
}

/// Dragging something changes it in every frame, but is one step.
#[test]
fn a_drag_is_one_step() {
    let mut w = Window::open();
    w.app.tab = Tab::Skills;
    let level = |w: &Window| w.app.build.skills.groups[0].gems[0].level;
    let before = level(&w);
    // A place without a control.
    let button = |pressed| Event::PointerButton {
        pos: pos2(1450.0, 900.0),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    w.run(vec![Event::PointerMoved(pos2(1450.0, 900.0)), button(true)]);
    for _ in 0..3 {
        w.app.build.skills.groups[0].gems[0].level += 1;
        w.run(vec![]);
    }
    w.run(vec![button(false)]);
    w.run(vec![]);
    w.press(UNDO);
    assert_eq!(level(&w), before);
    w.press((Key::Z, Modifiers::COMMAND | Modifiers::SHIFT));
    assert_eq!(level(&w), before + 3, "Ctrl+Shift+Z redoes as well");
}

/// Makes a change to the list of sets, as its window would.
fn change(w: &mut Window, kind: SetKind, change: SetChange) {
    w.app.change_sets(kind, &change);
    w.run(vec![]);
}

fn titles(w: &Window, kind: SetKind) -> String {
    let name = |s: SetInfo| if s.active { format!("[{}]", s.title) } else { s.title };
    w.app.file.sets(kind).into_iter().map(name).collect::<Vec<_>>().join(" ")
}

/// The build saved and opened again.
fn reopen(w: &mut Window) {
    let code = pob_build::code::encode(&w.saved().join("\n"));
    let before = w.saved();
    w.app.import_code(&code, "");
    w.run(vec![]);
    w.assert_saved(&before, "saved and opened again");
}

#[test]
fn skill_item_and_config_sets() {
    let mut w = Window::open();
    let full_life = || ("conditionFullLife".to_string(), ConfigValue::Bool(true));
    w.app.build.config.extend([full_life()]);
    w.run(vec![]);
    let first = |w: &Window| {
        let build = &w.app.build;
        let (skills, slots) = (build.skills.groups.clone(), build.items.set.slots.clone());
        (skills, slots, build.config.clone(), build.custom_mods.clone())
    };
    let before = first(&w);
    for (kind, tab) in [
        (SetKind::Skills, Tab::Skills),
        (SetKind::Items, Tab::Items),
        (SetKind::Config, Tab::Config),
    ] {
        w.app.tab = tab;
        w.run(vec![]);
        change(&mut w, kind, SetChange::New { title: "Two".into() });
        assert_eq!(titles(&w, kind), "Default [Two]");
        // The new set is empty; what changes in it stays there.
        match kind {
            SetKind::Skills => {
                assert!(w.app.build.skills.groups.is_empty());
                w.app.build.skills.groups.push(before.0[1].clone());
            }
            SetKind::Items => {
                assert!(w.app.build.items.set.slots.is_empty());
                w.app.build.items.set.slots.insert("Helmet".into(), before.1["Helmet"]);
            }
            _ => {
                assert!(w.app.build.config.is_empty());
                w.app.build.custom_mods[0].text = "+50 to maximum Life".into();
            }
        }
        w.run(vec![]);
        change(&mut w, kind, SetChange::Select(0));
        assert_eq!(first(&w), before, "{kind:?}: the first set is as it was");
        change(&mut w, kind, SetChange::Select(1));
        change(&mut w, kind, SetChange::Copy { index: 1, title: "Three".into() });
        change(&mut w, kind, SetChange::Rename { index: 0, title: "One".into() });
        change(&mut w, kind, SetChange::Delete(1));
        assert_eq!(titles(&w, kind), "One [Three]");
        reopen(&mut w);
        assert_eq!(titles(&w, kind), "One [Three]");
        match kind {
            SetKind::Skills => assert_eq!(w.app.build.skills.groups, before.0[1..2]),
            SetKind::Items => assert_eq!(w.app.build.items.set.slots.len(), 1),
            _ => assert_eq!(w.app.build.custom_mods[0].text, "+50 to maximum Life"),
        }
        change(&mut w, kind, SetChange::Select(0));
        assert_eq!(first(&w), before);
    }
}

/// Every change to the sets is a step, but for passive trees.
#[test]
fn undo_changes_to_sets() {
    let mut w = Window::open();
    let tabs = [
        (SetKind::Skills, Tab::Skills),
        (SetKind::Items, Tab::Items),
        (SetKind::Config, Tab::Config),
    ];
    for (kind, tab) in tabs {
        w.check(tab, "a new set", |app| {
            app.change_sets(kind, &SetChange::New { title: "Two".into() });
        });
        w.press(REDO);
        w.check(tab, "a set's name", |app| {
            app.change_sets(kind, &SetChange::Rename { index: 0, title: "One".into() });
        });
        w.check(tab, "another set", |app| app.change_sets(kind, &SetChange::Select(0)));
        w.check(tab, "a deleted set", |app| app.change_sets(kind, &SetChange::Delete(1)));
    }
    w.check(Tab::Config, "a group of modifiers", |app| {
        app.build.custom_mods[0].text = "+50 to maximum Life".into();
    });
}

#[test]
fn several_trees() {
    let mut w = Window::open();
    let tree = |w: &Window| {
        let build = &w.app.build;
        let sockets: Vec<u32> = w.app.socket_jewels.keys().copied().collect();
        (build.spec.alloc.clone(), build.items.jewels.clone(), sockets)
    };
    w.app.tab = Tab::Tree;
    w.run(vec![]);
    let first = tree(&w);
    let rings = w.app.clusters.as_ref().unwrap().jewels.len();
    change(&mut w, SetKind::Tree, SetChange::Copy { index: 0, title: "Copy".into() });
    assert_eq!(titles(&w, SetKind::Tree), "[Default] Copy", "a new tree isn't opened");
    w.press((Key::ArrowDown, Modifiers::NONE));
    assert_eq!(titles(&w, SetKind::Tree), "Default [Copy]");
    assert_eq!(tree(&w), first);

    // Each tree has its own passives, jewels and history.
    let graph = tree_graph(&w.app.graphs, &w.app.clusters, &w.app.build.tree_version).unwrap();
    w.app.build.spec.reset_nodes(graph);
    w.app.build.items.jewels.clear();
    w.run(vec![]);
    let second = tree(&w);
    assert!(w.app.clusters.as_ref().is_none_or(|c| c.jewels.is_empty()));
    w.press((Key::ArrowUp, Modifiers::NONE));
    assert_eq!(tree(&w), first);
    assert_eq!(w.app.clusters.as_ref().unwrap().jewels.len(), rings);
    let shown = w.saved();
    w.press(UNDO);
    w.assert_saved(&shown, "the first tree has nothing to undo");
    w.app.tab = Tab::Items;
    w.press(UNDO);
    assert_eq!(tree(&w), first, "undoing on the Items tab leaves this tree's jewels");
    w.app.tab = Tab::Tree;
    w.press((Key::ArrowDown, Modifiers::NONE));
    assert_eq!(tree(&w), second);
    w.press(UNDO);
    assert!(w.app.build.spec.alloc.len() > second.0.len());
    w.press(REDO);
    assert_eq!(tree(&w), second);

    reopen(&mut w);
    assert_eq!(titles(&w, SetKind::Tree), "Default [Copy]");
    assert_eq!(tree(&w), second);
    change(&mut w, SetKind::Tree, SetChange::Delete(1));
    assert_eq!(titles(&w, SetKind::Tree), "[Default]");
    assert_eq!(tree(&w), first);
}

#[test]
fn converting_a_copy_of_the_tree() {
    let mut w = Window::open();
    let (old, new) =
        (w.app.graphs.keys().next().unwrap().clone(), w.app.build.tree_version.clone());
    let passives = w.app.build.spec.alloc.clone();
    w.app.convert(&old, true);
    w.run(vec![]);
    assert_eq!(titles(&w, SetKind::Tree), "Default [Default]");
    assert_eq!(w.app.build.tree_version, old);
    change(&mut w, SetKind::Tree, SetChange::Select(0));
    assert_eq!((&w.app.build.tree_version, &w.app.build.spec.alloc), (&new, &passives));
}

/// What the list says about the trees, and what another one of the same class costs.
#[test]
fn what_the_tree_list_says() {
    let mut w = Window::open();
    change(&mut w, SetKind::Tree, SetChange::New { title: "New".into() });
    w.app.read_tree_infos();
    let infos = w.app.tree_infos.clone().unwrap().1;
    let graph = tree_graph(&w.app.graphs, &w.app.clusters, &w.app.build.tree_version).unwrap();
    let (used, ascendancy) = w.app.build.spec.count_alloc(graph);
    assert_eq!((infos[0].used, infos[0].refund), (used, (0, 0)));
    assert!(infos[0].sockets > 0);
    assert_eq!((&infos[1].class, &infos[1].ascendancy), (&infos[0].class, &infos[0].ascendancy));
    assert_eq!((infos[1].used, infos[1].sockets), (0, 0));
    let (passives, refunded) = infos[1].refund;
    // The passives of cluster jewels go with the jewel; bloodline passives can be free choices.
    assert!(passives > 0 && passives < used && refunded >= ascendancy);
    let prices = &w.app.data.tables["misc.json"]["goldRespecPrices"];
    let price = prices[w.app.build.level as usize - 1].as_u64().unwrap();
    assert_eq!(infos[1].gold, price * u64::from(passives + 5 * refunded));
}

/// An item deleted from the build leaves the other sets and trees too.
#[test]
fn items_of_other_sets() {
    let mut w = Window::open();
    w.app.tab = Tab::Items;
    w.run(vec![]);
    let helmet = w.app.build.items.set.slots["Helmet"];
    let (&socket, &jewel) = w.app.build.items.jewels.iter().next().unwrap();
    change(&mut w, SetKind::Items, SetChange::New { title: "Two".into() });
    change(&mut w, SetKind::Tree, SetChange::New { title: "New".into() });
    change(&mut w, SetKind::Tree, SetChange::Select(1));
    let used = w.app.file.used_elsewhere();
    assert_eq!((used[&helmet].as_str(), used[&jewel].as_str()), ("Default", "Default"));
    w.app.build.items.items.retain(|item| ![helmet, jewel].contains(&item.id));
    w.app.forget_items(&[helmet, jewel]);
    w.run(vec![]);
    change(&mut w, SetKind::Items, SetChange::Select(0));
    change(&mut w, SetKind::Tree, SetChange::Select(0));
    assert!(!w.app.build.items.set.slots.contains_key("Helmet"));
    assert!(!w.app.build.items.jewels.contains_key(&socket));
    assert!(!w.app.build.spec.alloc.contains(&socket), "PoB unallocates the socket as well");
}

/// The "Manage..." window with the keyboard alone: Ctrl+M, a row, F2, a name, Enter.
#[test]
fn the_window_with_the_trees() {
    let mut w = Window::open();
    let key = |key| (key, Modifiers::NONE);
    w.app.tab = Tab::Tree;
    w.run(vec![]);
    w.press((Key::M, Modifiers::COMMAND));
    w.press(key(Key::ArrowDown));
    w.press(key(Key::F2));
    for _ in 0..2 {
        w.run(vec![]);
    }
    w.press(key(Key::Enter));
    assert_eq!(titles(&w, SetKind::Tree), "[Default]", "saving needs an edit");
    w.run(vec![]);
    w.run(vec![Event::Text(" 2".into())]);
    w.press(key(Key::Enter));
    w.run(vec![]);
    let title = titles(&w, SetKind::Tree);
    assert!(title.contains(" 2") && title.contains("Default"), "{title}");
    assert!(w.app.set_manager.is_some(), "the list is there again");
    w.press(key(Key::Delete));
    w.press(key(Key::Escape));
    assert!(w.app.set_manager.is_none(), "the only tree can't be deleted");
}

/// The rows of the "Manage..." window with the mouse: one is dragged to another place, one
/// double-clicked to open it.
#[test]
fn rows_of_the_window_with_the_sets() {
    let mut w = Window::open();
    w.app.tab = Tab::Skills;
    for title in ["Two", "Three"] {
        change(&mut w, SetKind::Skills, SetChange::New { title: title.into() });
    }
    assert_eq!(titles(&w, SetKind::Skills), "Default Two [Three]");
    let ctx = w.ctx.clone();
    w.app.set_action(SetKind::Skills, SetAction::Manage, &ctx);
    for _ in 0..3 {
        w.run(vec![]);
    }
    // The window is in the middle of the screen, with rows 16 points high.
    let row = |i: usize| pos2(620.0, 399.0 + 16.0 * i as f32);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    w.run(vec![Event::PointerMoved(row(0))]);
    w.run(vec![button(row(0), true)]);
    w.run(vec![Event::PointerMoved(row(1))]);
    w.run(vec![Event::PointerMoved(row(2))]);
    w.run(vec![button(row(2), false)]);
    assert_eq!(titles(&w, SetKind::Skills), "Two [Three] Default");
    for _ in 0..60 {
        w.run(vec![]); // Long enough not to be a double click with the drag.
    }
    for pressed in [true, false, true, false] {
        w.run(vec![Event::PointerMoved(row(2)), button(row(2), pressed)]);
    }
    assert_eq!(titles(&w, SetKind::Skills), "Two Three [Default]");
    assert!(!w.app.build.skills.groups.is_empty());
}

/// A party member's build made with "Export Support" is pasted into the Party tab: the build gets
/// its auras, and loses them with "Clear".
#[test]
fn a_party_member_changes_the_build() {
    let mut w = Window::open();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let member = root.join("crates/pob-calc/tests/fixtures/party/01-party-support.xml");
    let own = pob_build::code::encode(&w.saved().join("\n"));
    let stats = |w: &Window| w.app.calculated.as_ref().unwrap().sidebar.lines.clone();
    let copied = |w: &mut Window| {
        w.app.handle_import_export(tabs::import_export::Action::GenerateCode, &w.ctx.clone());
        w.app.import_export.generated.clone()
    };

    // The member's code, without and with "Export Support".
    let xml = std::fs::read_to_string(member).unwrap();
    w.app.import_code(&pob_build::code::encode(&xml), "");
    w.run(vec![]);
    let without = copied(&mut w);
    w.app.build.export_party = true;
    w.run(vec![]);
    let with = copied(&mut w);
    assert!(pob_build::code::decode(&with).unwrap().contains("<ExportedBuffs"));

    w.app.import_code(&own, "");
    w.app.tab = Tab::Party;
    w.run(vec![]);
    assert!(!w.app.build.export_party && w.app.build.party.texts.is_empty());
    let alone = stats(&w);
    w.app.import_party(&without);
    w.run(vec![]);
    assert!(w.app.party_tab.message.as_ref().unwrap().1, "it says that there is nothing");
    assert_eq!(stats(&w), alone);

    // Pasted into the box and confirmed with Enter, as a user does.
    let click = |pressed| Event::PointerButton {
        pos: pos2(400.0, 178.0),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    w.run(vec![Event::PointerMoved(pos2(400.0, 178.0))]);
    w.run(vec![click(true)]);
    w.run(vec![click(false)]);
    w.run(vec![Event::Paste(with)]);
    w.press((Key::Enter, Modifiers::NONE));
    w.run(vec![]);
    assert_eq!(w.app.party_tab.message, Some(("Party member imported".into(), false)));
    let in_party = stats(&w);
    assert_ne!(in_party, alone);
    reopen(&mut w);
    assert_eq!(stats(&w), in_party, "saved with the build");

    // "Disable Party Effects" keeps the texts, and they are saved.
    w.app.party_tab.effects_off = true;
    w.run(vec![]);
    assert_eq!(stats(&w), alone);
    assert!(w.app.saved_xml().contains("Determination"));
    w.app.party_tab.effects_off = false;
    w.app.build.party.show_advanced = true;
    w.app.tab = Tab::Party;
    w.run(vec![]);
    assert_eq!(stats(&w), in_party);
    w.app.build.party.show_advanced = false;
    w.app.build.party.clear();
    w.run(vec![]);
    assert_eq!(stats(&w), alone);
}

/// Two builds next to each other on the Compare tab: every page is drawn, and items, trees and
/// options go from the other build into the open one.
#[test]
fn compare_with_another_build() {
    let mut w = Window::open();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sample = |name: &str| root.join(name).to_string_lossy().into_owned();
    let settle = |w: &mut Window| {
        // The comparison comes from another thread.
        for _ in 0..3000 {
            w.run(vec![]);
            let other = w.app.compare_tab.build().unwrap();
            let xml = other.file.to_xml(&other.data, &w.app.data);
            let open = &w.app.calculated.as_ref().unwrap().xml;
            if w.app.compared.as_ref().is_some_and(|(a, b)| a == open && *b == xml) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no comparison");
    };
    let click = |w: &mut Window, x: f32, y: f32| {
        let pos = pos2(x, y);
        let (button, modifiers) = (PointerButton::Primary, Modifiers::NONE);
        w.run(vec![Event::PointerMoved(pos)]);
        w.run(vec![Event::PointerButton { pos, button, pressed: true, modifiers }]);
        w.run(vec![Event::PointerButton { pos, button, pressed: false, modifiers }]);
    };

    w.app.tab = Tab::Compare;
    w.run(vec![]);
    w.app.import_comparison(&sample("no such build.xml"), String::new());
    assert!(w.app.compare_tab.message.as_ref().unwrap().1, "it says why");
    assert!(w.app.compare_tab.build().is_none());

    let before = w.saved();
    let other = sample("crates/pob-calc/tests/fixtures/builds/80-two-timeless-ranger.xml");
    w.app.import_comparison(&other, String::new());
    settle(&mut w);
    let result = w.app.compare_tab.result.as_ref().unwrap();
    assert!(result.failed.is_none() && !result.comparison.stats.is_empty());
    assert_eq!(w.app.compare_tab.build().unwrap().label, "80-two-timeless-ranger");
    for page in 0..6 {
        click(&mut w, 350.0 + 76.0 * page as f32, 138.0);
        settle(&mut w);
    }
    w.assert_saved(&before, "looking changes nothing");

    // "Buy" on the Items page. Enter would open the browser, so the window is only closed again.
    click(&mut w, 580.0, 138.0);
    w.app.compare_tab.report().choose("Life");
    // The names of the build's slots decide how far right the button is.
    for x in (1240..1480).step_by(20) {
        if w.app.buy_similar.search().is_none() {
            click(&mut w, x as f32, 340.0);
        }
    }
    let search = w.app.buy_similar.search().expect("the window is open");
    assert!(!search.unique && search.heading.contains("Helmet"), "{}", search.heading);
    w.press((Key::Escape, Modifiers::NONE));
    assert!(w.app.buy_similar.search().is_none());

    // The power report starts when its page is open.
    assert!(w.app.compare_tab.report().rows().is_none());
    click(&mut w, 350.0, 138.0);
    let mut report = |stat: &str| {
        w.app.compare_tab.report().choose(stat);
        assert_eq!(w.app.compare_tab.report().stat(), Some(stat));
        w.run(vec![]);
        for _ in 0..3000 {
            w.run(vec![]);
            if let Some(rows) = w.app.compare_tab.report().rows() {
                return rows.len();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no report");
    };
    assert_eq!(report("Life"), 0, "nothing changes it with Chaos Inoculation");
    assert!(report("Evasion") > 0, "another stat makes another report");
    w.app.compare_tab.report().choose("");
    w.run(vec![]);
    assert!(w.app.compare_tab.report().rows().is_none(), "no stat, no report");
    w.assert_saved(&before, "nor do the report and the search");

    // An item, put in its slot and then undone.
    let bow = "Rarity: RARE\nTest Bow\nImperial Bow\n+80 to maximum Life";
    w.app.copy_item(bow, Some("Weapon 1"));
    w.run(vec![]);
    let id = w.app.build.items.set.slots["Weapon 1"];
    assert!(w.app.build.items.items.iter().any(|i| i.id == id && i.text.contains("Test Bow")));
    w.app.tab = Tab::Items;
    w.press(UNDO);
    w.assert_saved(&before, "the item is undone");
    w.app.tab = Tab::Compare;

    // The tree: added, then added and used.
    let trees = w.app.file.sets(SetKind::Tree).len();
    w.app.copy_tree(false);
    w.run(vec![]);
    let sets = w.app.file.sets(SetKind::Tree);
    assert_eq!((sets.len(), sets[0].active), (trees + 1, true));
    assert_eq!(sets[trees].title, "Default (Compared)");
    w.app.copy_tree(true);
    settle(&mut w);
    let theirs = &w.app.compare_tab.tree.as_ref().unwrap().1;
    assert_eq!(w.app.build.spec.alloc, theirs.spec.alloc);
    assert!(w.app.build.items.jewels.is_empty(), "the jewels stay with the other build");
    let sets = w.app.file.sets(SetKind::Tree);
    assert!(sets.len() == trees + 2 && sets[trees + 1].active);

    // The options, with the button on the Config page.
    let full_life = ("conditionFullLife".to_string(), ConfigValue::Bool(true));
    w.app.compare_tab.build().unwrap().data.config.extend([full_life]);
    click(&mut w, 732.0, 138.0);
    settle(&mut w);
    click(&mut w, 440.0, 174.0);
    assert_eq!(w.app.build.config.get("conditionFullLife"), Some(&ConfigValue::Bool(true)));

    // "Remove" takes the build away again.
    click(&mut w, 936.0, 48.0);
    w.run(vec![]);
    assert!(w.app.compare_tab.build().is_none() && w.app.compare_tab.result.is_none());
}

/// The Import/Export tab's "Import as comparison" leaves the open build alone.
#[test]
fn import_as_comparison() {
    use tabs::import_export::{Action, ImportMode};
    let mut w = Window::open();
    let before = w.saved();
    let code = pob_build::code::encode("<PathOfBuilding><Build level=\"7\"/></PathOfBuilding>");
    let ctx = w.ctx.clone();
    w.app.tab = Tab::ImportExport;
    w.app.handle_import_export(Action::ImportCode(code, ImportMode::Compare), &ctx);
    w.run(vec![]);
    assert_eq!(w.app.tab, Tab::Compare);
    w.assert_saved(&before, "the open build is the same");
    let other = w.app.compare_tab.build().unwrap();
    assert_eq!((other.label.as_str(), other.data.level), ("Imported comparison", 7));
}

/// "Re-import Current" brings back the character's tree, items and skills, one after the other.
#[test]
fn import_the_character_again() {
    let mut w = Window::open();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let file = root.join("crates/pob-build/tests/fixtures/character_import.json.gz");
    let file = std::fs::File::open(file).unwrap();
    let file = flate2::read::GzDecoder::new(file);
    let fixture: serde_json::Value = serde_json::from_reader(file).unwrap();
    let character = &fixture["characters"]["sample"];
    // The site's three answers.
    let folder = std::env::temp_dir().join(format!("pob-gui-character-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let list = serde_json::json!([{
        "name": "Someone", "class": character["class"],
        "league": character["league"], "level": character["level"],
    }]);
    let mut passives = character["passives"].clone();
    passives["items"] = character["jewels"].clone();
    let items = serde_json::json!({ "items": character["equipment"] });
    for (name, answer) in
        [("get-characters", list), ("get-passive-skills", passives), ("get-items", items)]
    {
        std::fs::write(folder.join(format!("{name}.json")), answer.to_string()).unwrap();
    }
    w.app.import_export.account = tabs::account_import::AccountImport::opened(folder.clone());
    assert!(w.app.import_export.account.chosen().is_some());

    let kept = |w: &Window| {
        let build = &w.app.build;
        (build.spec.alloc.clone(), build.items.items.len(), build.skills.groups.len())
    };
    let character = kept(&w);
    w.app.build.items.items.clear();
    w.app.build.skills.groups.clear();
    w.app.build.spec.alloc.clear();
    w.app.tab = Tab::Compare;
    w.run(vec![]);
    w.app.import_export.account.reimport();
    for _ in 0..1000 {
        w.run(vec![]);
        if w.app.import_export.account.chosen().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(kept(&w), character);
    assert_eq!(
        w.app.import_export.account.status(),
        "^x33FF77Items and skills successfully imported."
    );
    assert_eq!(w.app.tab, Tab::Compare);
}
