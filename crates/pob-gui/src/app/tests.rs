//! Runs the whole app without a window: frames are drawn into nothing, with keys pressed as a user
//! would.

use std::io::Read;

use eframe::App as _;
use eframe::egui::{Event, Key, Modifiers, PointerButton, RawInput, pos2, vec2};
use pob_build::character::{ItemImportOptions, TreeImportOptions};

use super::*;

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
