//! Build files: Path of Building's build XML and share codes.
//!
//! A PoB build is an XML document. [`BuildFile`] keeps the whole document, and [`BuildData`] is
//! the part the app edits (level, class, tree, skills, items, notes, config inputs). Saving
//! writes `BuildData` back into the kept document, so sections and attributes we don't model
//! yet (calcs, config placeholders, party, ...) survive untouched. The [`xml`] module is the small XML tree, and [`code`] turns
//! XML into a share code and back.

pub mod character;
pub mod code;
pub mod config_mods;
pub mod json;
pub mod model;
pub mod party;
pub mod save;
pub mod sets;
pub mod sockets;
pub mod trade;
pub mod xml;

use std::collections::BTreeMap;

use pob_data::GameData;
use pob_items::{Item, ItemSet};
use pob_skills::{GemInstance, SkillSet, SocketGroup};
use sets::SetKind;
use xml::Element;

/// Errors from loading a build. `thiserror` builds the `Display` text from `#[error(...)]`.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    #[error("invalid build XML: {0}")]
    Xml(String),
    #[error("not a Path of Building build (missing <{0}>)")]
    Missing(&'static str),
    #[error("build is too large")]
    TooLarge,
    #[error("invalid build code")]
    BadCode,
    #[error("the build uses an unknown passive tree version ({0})")]
    UnknownTreeVersion(String),
    #[error("invalid build: {0}")]
    Invalid(&'static str),
    #[error("build has too many {0} (see pob_build::model::limits)")]
    TooMany(&'static str),
}

/// The parts of a build the app edits.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BuildData {
    pub level: u32,
    pub class_name: String,
    pub ascend_class_name: String,
    /// 1-based index of the main socket group (PoB's `mainSocketGroup`).
    pub main_socket_group: usize,
    /// The tab the build was saved on (PoB's `viewMode`: `TREE`, `SKILLS`, `ITEMS`, `CALCS`,
    /// `CONFIG`, `IMPORT`, `NOTES`, `PARTY`, ...).
    pub view_mode: String,
    pub tree: TreeSpecData,
    pub skills: SkillSet,
    pub items: Vec<Item>,
    pub item_set: ItemSet,
    pub notes: String,
    /// The active config set's inputs as the file has them (`<Input>` elements: name and a
    /// number, text or true/false). Options without an input take PoB's defaults.
    pub config: BTreeMap<String, model::ConfigValue>,
    /// The active config set's groups of custom modifiers: there is always one ("Default").
    pub custom_mods: Vec<model::CustomModBlock>,
    /// The timeless jewel search's settings; `None` leaves the file's as they are.
    pub timeless: Option<model::TimelessData>,
    /// The party tab: what the party members give to this build.
    pub party: party::PartyTab,
    /// "Export Support": the file also holds what this build gives to its party.
    pub export_party: bool,
}

/// The active passive tree spec.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TreeSpecData {
    pub tree_version: String,
    pub class_id: u8,
    pub ascend_id: u8,
    pub secondary_ascend_id: u8,
    /// Allocated node ids (as PoB saves them: start nodes included).
    pub nodes: Vec<u32>,
    /// The nodes and jewels of cluster jewels have the numbers old versions of PoB gave them (see
    /// `PassiveSpec::convert_cluster_graphs`).
    pub old_cluster_numbers: bool,
    /// Selected effect id of each mastery node, by node id.
    pub mastery_effects: BTreeMap<u32, u32>,
    /// The item id of the jewel in each socket, by the socket's node id.
    pub jewels: BTreeMap<u32, u32>,
    /// The official tree URL saved alongside (informational; `nodes` is authoritative).
    pub url: Option<String>,
}

/// One section of a build document (`<Tree>`, `<Skills>`, ...) as it was at some moment, with what
/// we don't model. The app keeps them to undo changes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FileSection(Option<Element>);

/// A loaded build document: the full XML tree, including the parts we don't model.
#[derive(Debug, Clone)]
pub struct BuildFile {
    root: Element,
}

impl BuildFile {
    /// Parses build XML into the document and the editable data.
    pub fn parse(xml: &str, data: &GameData) -> Result<(BuildFile, BuildData), BuildError> {
        let root = xml::parse(xml)?;
        if root.name != "PathOfBuilding" {
            return Err(BuildError::Missing("PathOfBuilding"));
        }
        let file = BuildFile { root };
        let build_data = file.read(data)?;
        Ok((file, build_data))
    }

    /// Decodes a share code and parses the build.
    pub fn from_code(code: &str, data: &GameData) -> Result<(BuildFile, BuildData), BuildError> {
        BuildFile::parse(&code::decode(code)?, data)
    }

    /// A new, empty build document (what PoB's "new build" saves, minus the calc caches).
    pub fn new_empty() -> BuildFile {
        let mut root = Element::new("PathOfBuilding");
        for name in ["Build", "Tree", "Skills", "Items", "Notes", "Config"] {
            root.child_or_insert(name);
        }
        BuildFile { root }
    }

    /// A copy of a section, as the last [`BuildFile::to_xml`] wrote it.
    pub fn section(&self, name: &str) -> FileSection {
        FileSection(self.root.child(name).cloned())
    }

    /// Puts a section back.
    pub fn restore_section(&mut self, name: &str, section: &FileSection) {
        match &section.0 {
            Some(old) => *self.root.child_or_insert(name) = old.clone(),
            None => drop(self.root.take_children(name)),
        }
    }

    /// Writes `build` into the document and returns the XML.
    pub fn to_xml(&mut self, build: &BuildData, data: &GameData) -> String {
        self.write(build, data);
        self.xml()
    }

    /// The document as it is.
    pub fn xml(&self) -> String {
        xml::write(&self.root)
    }

    /// Writes `build` into the document and returns a share code.
    pub fn to_code(&mut self, build: &BuildData, data: &GameData) -> String {
        code::encode(&self.to_xml(build, data))
    }

    /// Reads the editable parts out of the document: what is in the active tree and sets. Missing
    /// or unparsable values fall back to PoB's defaults.
    pub fn read(&self, data: &GameData) -> Result<BuildData, BuildError> {
        let root = &self.root;
        let build = root.child("Build").ok_or(BuildError::Missing("Build"))?;
        // Closure that reads a number attribute, or `default` if it's missing or not a number.
        let num = |e: &Element, k: &str, default: u32| {
            e.attr(k).and_then(|v| v.trim().parse().ok()).unwrap_or(default)
        };

        let mut out = BuildData {
            level: num(build, "level", 1),
            class_name: build.attr("className").unwrap_or("Scion").to_string(),
            ascend_class_name: build.attr("ascendClassName").unwrap_or("None").to_string(),
            main_socket_group: num(build, "mainSocketGroup", 1) as usize,
            view_mode: build.attr("viewMode").unwrap_or("TREE").to_string(),
            // Struct update syntax: every other field comes from `BuildData::default()`.
            ..Default::default()
        };

        if let Some(spec) = sets::active(root.child("Tree"), SetKind::Tree) {
            out.tree = read_linked_spec(spec, data);
        }

        if let Some(set) = sets::active(root.child("Skills"), SetKind::Skills) {
            out.skills = read_skill_set(set, data, num(set, "id", 1));
        } else if let Some(skills) = root.child("Skills") {
            // Older builds put <Skill> directly under <Skills>.
            out.skills = read_skill_set(skills, data, 1);
        }
        if let Some(items) = root.child("Items") {
            for item in items.elements().filter(|e| e.name == "Item") {
                let id = num(item, "id", 0);
                // Item text, with each line trimmed and blank lines dropped.
                let text = item
                    .text()
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                out.items.push(Item { id, text });
            }
            // Older builds put <Slot> directly under <Items>.
            let set = sets::active(Some(items), SetKind::Items).unwrap_or(items);
            out.item_set.id = num(set, "id", 1);
            out.item_set.title = set.attr("title").unwrap_or_default().to_string();
            out.item_set.slots = read_slots(set);
        }

        out.notes = root.child("Notes").map(|n| n.text().trim().to_string()).unwrap_or_default();
        out.config = config_inputs(config_set(root));
        out.custom_mods = custom_groups(config_set(root));
        out.timeless = build.child("TimelessData").map(model::TimelessData::read);
        out.party = self.read_party();
        out.export_party = self.exports_party();
        Ok(out)
    }

    /// Writes the editable parts into the document, updating existing elements in place so
    /// unknown attributes and children are kept.
    fn write(&mut self, build: &BuildData, data: &GameData) {
        self.write_party(&build.party);
        self.set_exports_party(build.export_party);
        let root = &mut self.root;
        let b = root.child_or_insert("Build");
        b.set_attr("level", build.level.to_string());
        b.set_attr("className", &build.class_name);
        b.set_attr("ascendClassName", &build.ascend_class_name);
        b.set_attr("mainSocketGroup", build.main_socket_group.to_string());
        if !build.view_mode.is_empty() {
            b.set_attr("viewMode", &build.view_mode);
        }
        // Add `targetVersion="3_0"` only if it's missing. `bool::then` runs the closure only
        // when the condition is true.
        b.attrs
            .iter()
            .position(|(k, _)| k == "targetVersion")
            .is_none()
            .then(|| b.set_attr("targetVersion", "3_0"));

        if let Some(timeless) = &build.timeless {
            b.take_children("TimelessData");
            b.children.push(xml::Node::Element(save::timeless_element(timeless)));
        }

        // Tree: update the active spec in place.
        let tree = root.child_or_insert("Tree");
        write_spec(sets::active_mut(tree, SetKind::Tree), &build.tree);
        // Skills: rewrite the active set's groups. The n-th group (and gem) reuses the n-th old
        // element, so its unknown attributes are kept.
        let skills = root.child_or_insert("Skills");
        sets::into_set(skills, SetKind::Skills);
        let set = sets::active_mut(skills, SetKind::Skills);
        set.set_attr("id", build.skills.id.max(1).to_string());
        let old_groups = set.take_children("Skill");
        for (i, group) in build.skills.groups.iter().enumerate() {
            let mut el = old_groups.get(i).cloned().unwrap_or_else(|| Element::new("Skill"));
            let old_gems = el.take_children("Gem");
            write_group(&mut el, group);
            for (j, gem) in group.gems.iter().enumerate() {
                let mut g = old_gems.get(j).cloned().unwrap_or_else(|| Element::new("Gem"));
                write_gem(&mut g, gem, data);
                el.children.push(xml::Node::Element(g));
            }
            set.children.push(xml::Node::Element(el));
        }

        // Items: rewrite the <Item> elements (reusing the old element with the same id), placed
        // before the first <ItemSet>. Then update the active item set's slots in place.
        let items = root.child_or_insert("Items");
        let old_items = items.take_children("Item");
        let insert_at = items
            .children
            .iter()
            .position(|c| matches!(c, xml::Node::Element(e) if e.name == "ItemSet"))
            .unwrap_or(items.children.len());
        for (k, item) in build.items.iter().enumerate() {
            let mut el = old_items
                .iter()
                .find(|e| e.attr("id") == Some(item.id.to_string().as_str()))
                .cloned()
                .unwrap_or_else(|| Element::new("Item"));
            el.set_attr("id", item.id.to_string());
            el.set_text(&format!("\n{}\n", item.text));
            items.children.insert(insert_at + k, xml::Node::Element(el));
        }
        sets::into_set(items, SetKind::Items);
        let set = sets::active_mut(items, SetKind::Items);
        set.set_attr("id", build.item_set.id.max(1).to_string());
        for slot in set.children.iter_mut() {
            if let xml::Node::Element(e) = slot {
                if e.name == "Slot" {
                    let name = e.attr("name").unwrap_or_default().to_string();
                    let id = build.item_set.slots.get(&name).copied().unwrap_or(0);
                    e.set_attr("itemId", id.to_string());
                }
            }
        }
        // Add slots that the document doesn't have yet.
        for (name, id) in &build.item_set.slots {
            if !set.elements().any(|e| e.name == "Slot" && e.attr("name") == Some(name.as_str())) {
                let mut e = Element::new("Slot");
                e.set_attr("name", name);
                e.set_attr("itemId", id.to_string());
                set.children.push(xml::Node::Element(e));
            }
        }

        root.child_or_insert("Notes").set_text(&build.notes);

        // Config: only when the inputs changed, so an untouched file keeps its exact layout.
        // Existing <Input>s are updated or removed in place; new ones go at the end.
        let groups = custom_groups(config_set(root));
        // A build made without the groups (`BuildData::default()`) has none to write.
        let new_groups = !build.custom_mods.is_empty() && groups != build.custom_mods;
        if new_groups || config_inputs(config_set(root)) != build.config {
            let config = root.child_or_insert("Config");
            let has_sets = config.elements().any(|e| e.name == "ConfigSet");
            let set = if has_sets {
                sets::active_mut(config, SetKind::Config)
            } else {
                // Old files keep their inputs directly under <Config>.
                config
            };
            // The loop below drops the old `customMods` input: its text moves into a group.
            let old_mods = set.elements().any(|e| e.attr("name") == Some(OLD_CUSTOM_MODS));
            if new_groups || old_mods {
                set.take_children("CustomModifierBlock");
                for group in if new_groups { &build.custom_mods } else { &groups } {
                    let mut e = Element::new("CustomModifierBlock");
                    e.set_attr("title", &group.title);
                    e.set_attr("enabled", group.enabled.to_string());
                    if !group.text.is_empty() {
                        e.set_text(&group.text);
                    }
                    set.children.push(xml::Node::Element(e));
                }
            }
            let mut written = std::collections::BTreeSet::new();
            set.children.retain_mut(|child| {
                let xml::Node::Element(e) = child else { return true };
                if e.name != "Input" {
                    return true;
                }
                let name = e.attr("name").unwrap_or_default().to_string();
                match build.config.get(&name) {
                    Some(value) if written.insert(name) => {
                        set_input_value(e, value);
                        true
                    }
                    _ => false,
                }
            });
            for (name, value) in &build.config {
                if !written.contains(name) {
                    let mut e = Element::new("Input");
                    e.set_attr("name", name);
                    set_input_value(&mut e, value);
                    set.children.push(xml::Node::Element(e));
                }
            }
        }
    }
}

/// Reads a `<Spec>`.
fn read_spec(spec: &Element) -> TreeSpecData {
    let num = |k: &str| spec.attr(k).and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(0) as u8;
    TreeSpecData {
        tree_version: spec.attr("treeVersion").unwrap_or_default().to_string(),
        class_id: num("classId"),
        ascend_id: num("ascendClassId"),
        secondary_ascend_id: num("secondaryAscendClassId"),
        nodes: spec
            .attr("nodes")
            .unwrap_or_default()
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect(),
        old_cluster_numbers: spec
            .attr("clusterHashFormatVersion")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .map_or(spec.attr("nodes").is_some(), |version| version < 2.0),
        mastery_effects: parse_mastery_effects(spec.attr("masteryEffects").unwrap_or_default()),
        jewels: read_sockets(spec),
        url: spec.child("URL").map(|u| u.text().trim().to_string()).filter(|u| !u.is_empty()),
    }
}

/// The item in each slot of an item set; empty slots are left out.
fn read_slots(set: &Element) -> BTreeMap<String, u32> {
    let slots = set.elements().filter(|e| e.name == "Slot");
    let read = |slot: &Element| {
        let id: u32 = slot.attr("itemId")?.trim().parse().ok()?;
        Some((slot.attr("name")?.to_string(), id))
    };
    slots.filter_map(read).filter(|(_, id)| *id != 0).collect()
}

/// [`read_spec`], also for old builds that keep a tree only as its link.
fn read_linked_spec(spec: &Element, data: &GameData) -> TreeSpecData {
    let mut tree = read_spec(spec);
    if spec.attr("nodes").is_some() {
        return tree;
    }
    let raw = data.trees.get(&tree.tree_version);
    if let (Some(url), Some(raw)) = (&tree.url, raw)
        && let Ok(linked) =
            pob_tree::PassiveSpec::decode_url(&pob_tree::TreeGraph::from_raw(raw), url)
    {
        tree.class_id = linked.class_id;
        tree.ascend_id = linked.ascend_id;
        tree.secondary_ascend_id = linked.secondary_ascend_id;
        tree.nodes = linked.alloc.iter().chain(&linked.subgraph_nodes).copied().collect();
        tree.mastery_effects = linked.mastery_effects;
    }
    tree
}

/// Writes a tree into its `<Spec>`; what we don't model stays.
fn write_spec(spec: &mut Element, t: &TreeSpecData) {
    spec.set_attr("treeVersion", &t.tree_version);
    spec.set_attr("classId", t.class_id.to_string());
    spec.set_attr("ascendClassId", t.ascend_id.to_string());
    spec.set_attr("secondaryAscendClassId", t.secondary_ascend_id.to_string());
    if !t.old_cluster_numbers {
        // Without it, PoB takes the numbers for old ones.
        spec.set_attr("clusterHashFormatVersion", "2");
    }
    let mut nodes = t.nodes.clone();
    nodes.sort_unstable();
    spec.set_attr("nodes", nodes.iter().map(u32::to_string).collect::<Vec<_>>().join(","));
    spec.set_attr(
        "masteryEffects",
        t.mastery_effects.iter().map(|(n, e)| format!("{{{n},{e}}}")).collect::<Vec<_>>().join(","),
    );
    if let Some(url) = &t.url {
        spec.child_or_insert("URL").set_text(url);
    }
    // Only when they changed, so an untouched file keeps its exact layout.
    if read_sockets(spec) != t.jewels {
        write_sockets(spec, &t.jewels);
    }
}

fn write_sockets(spec: &mut Element, jewels: &BTreeMap<u32, u32>) {
    let sockets = spec.child_or_insert("Sockets");
    sockets.take_children("Socket");
    for (node, item) in jewels {
        let mut e = Element::new("Socket");
        e.set_attr("nodeId", node.to_string());
        e.set_attr("itemId", item.to_string());
        sockets.children.push(xml::Node::Element(e));
    }
}

/// The jewels in a `<Spec>`'s sockets: item id by node id. PoB writes empty sockets as item 0.
fn read_sockets(spec: &Element) -> BTreeMap<u32, u32> {
    let number = |e: &Element, key: &str| e.attr(key).and_then(|v| v.trim().parse::<u32>().ok());
    spec.child("Sockets")
        .into_iter()
        .flat_map(Element::elements)
        .filter(|e| e.name == "Socket")
        .filter_map(|e| Some((number(e, "nodeId")?, number(e, "itemId").filter(|i| *i > 0)?)))
        .collect()
}

/// The element holding the active config set's inputs: the active `<ConfigSet>`, or `<Config>`
/// itself in old files.
fn config_set(root: &Element) -> Option<&Element> {
    let config = root.child("Config")?;
    sets::active(Some(config), SetKind::Config).or(Some(config))
}

/// The input in which old builds keep their custom modifiers. PoB moves them into a group.
const OLD_CUSTOM_MODS: &str = "customMods";

/// The config set's groups of custom modifiers.
fn custom_groups(set: Option<&Element>) -> Vec<model::CustomModBlock> {
    let elements = || set.into_iter().flat_map(Element::elements);
    let groups =
        elements().filter(|e| e.name == "CustomModifierBlock").map(model::custom_block).collect();
    let old = elements().filter(|e| e.name == "Input" && e.attr("name") == Some(OLD_CUSTOM_MODS));
    model::with_old_custom_mods(groups, old.last().and_then(|e| e.attr("string")))
}

/// The `<Input>` values under `set`, as written (PoB fixes some old values when it loads them;
/// the calculation's loader does that).
fn config_inputs(set: Option<&Element>) -> BTreeMap<String, model::ConfigValue> {
    use model::ConfigValue;
    let mut out = BTreeMap::new();
    for e in set.into_iter().flat_map(Element::elements).filter(|e| e.name == "Input") {
        // The old custom modifiers are read as a group.
        let Some(name) = e.attr("name").filter(|name| *name != OLD_CUSTOM_MODS) else { continue };
        let value = if let Some(n) = e.attr("number") {
            n.trim().parse().ok().map(ConfigValue::Number)
        } else if let Some(s) = e.attr("string") {
            Some(ConfigValue::String(s.to_string()))
        } else {
            e.attr("boolean").map(|b| ConfigValue::Bool(b == "true"))
        };
        if let Some(v) = value {
            out.insert(name.to_string(), v);
        }
    }
    out
}

/// Sets an `<Input>`'s value attribute (`number`, `string` or `boolean`), dropping the others.
fn set_input_value(e: &mut Element, value: &model::ConfigValue) {
    use model::ConfigValue;
    e.attrs.retain(|(k, _)| !matches!(k.as_str(), "number" | "string" | "boolean"));
    match value {
        ConfigValue::Number(n) => e.set_attr("number", pob_modparser::lua_rt::fmt_num(*n)),
        ConfigValue::String(s) => e.set_attr("string", s),
        ConfigValue::Bool(b) => e.set_attr("boolean", b.to_string()),
    }
}

/// Reads the socket groups (`<Skill>`) and their gems from a skill set element.
///
/// Missing attributes, and PoB's literal `"nil"` values, fall back to defaults.
fn read_skill_set(set: &Element, data: &GameData, id: u32) -> SkillSet {
    let flag = |e: &Element, k: &str, default: bool| e.attr(k).map_or(default, |v| v == "true");
    let num = |e: &Element, k: &str, default: u32| {
        e.attr(k).and_then(|v| v.parse().ok()).unwrap_or(default)
    };
    let groups = set
        .elements()
        .filter(|e| e.name == "Skill")
        .map(|s| SocketGroup {
            label: s.attr("label").unwrap_or_default().to_string(),
            slot: s.attr("slot").unwrap_or_default().to_string(),
            enabled: flag(s, "enabled", true),
            include_in_full_dps: flag(s, "includeInFullDPS", false),
            main_active_skill: num(s, "mainActiveSkill", 1) as usize,
            gems: s
                .elements()
                .filter(|e| e.name == "Gem")
                .map(|g| {
                    let skill_id = g.attr("skillId").unwrap_or_default();
                    let gem_id = resolve_gem(data, g.attr("gemId"), g.attr("variantId"), skill_id);
                    let gem_name =
                        gem_id.as_ref().and_then(|k| data.gems.get(k)).map(|d| d.name.clone());
                    // PoB saves skills granted by items or the tree with `nameSpec=""` and no
                    // `gemId`, so keep an empty `nameSpec` as it is.
                    let name_spec =
                        g.attr("nameSpec").map(str::to_string).or_else(|| gem_name.clone());
                    let skill_name = data
                        .skills
                        .get(skill_id)
                        .map(|s| s.name.clone())
                        .or(gem_name)
                        .unwrap_or_default();
                    GemInstance {
                        gem_id: gem_id.unwrap_or_default(),
                        skill_id: skill_id.to_string(),
                        name_spec: name_spec.unwrap_or_default(),
                        skill_name,
                        level: num(g, "level", 20),
                        quality: num(g, "quality", 0),
                        quality_id: g.attr("qualityId").unwrap_or("Default").to_string(),
                        enabled: flag(g, "enabled", true),
                        enable_global1: flag(g, "enableGlobal1", true),
                        enable_global2: flag(g, "enableGlobal2", false),
                        count: num(g, "count", 1),
                    }
                })
                .collect(),
        })
        .collect();
    SkillSet { id, title: set.attr("title").unwrap_or_default().to_string(), groups }
}

/// Finds the gem data key the way PoB's skills tab does when it loads a build.
///
/// It tries the game id plus variant id, then the game id plus the granted skill (builds from
/// before the variant id was saved), then the game id alone, then the granted skill id. The game
/// id may also match the gem's key directly.
fn resolve_gem(
    data: &GameData,
    game_id: Option<&str>,
    variant_id: Option<&str>,
    skill_id: &str,
) -> Option<String> {
    let of_game = |key: &str, g: &pob_data::raw::RawGem| {
        game_id.is_some_and(|id| g.game_id == id || key == id)
    };
    let find = |matches: &dyn Fn(&pob_data::raw::RawGem) -> bool| {
        data.gems.iter().find(|(key, g)| of_game(key, g) && matches(g))
    };
    find(&|g| variant_id.is_some_and(|v| g.variant_id == v))
        .or_else(|| find(&|g| g.granted_effect_id == skill_id))
        .or_else(|| find(&|_| true))
        .or_else(|| data.gems.iter().find(|(_, g)| g.granted_effect_id == skill_id))
        .map(|(k, _)| k.clone())
}
/// Writes a socket group's attributes. Without a label or slot, it has no such attribute.
fn write_group(el: &mut Element, g: &SocketGroup) {
    el.set_attr("enabled", g.enabled.to_string());
    for (name, value) in [("label", &g.label), ("slot", &g.slot)] {
        if value.is_empty() {
            el.attrs.retain(|(k, _)| k != name);
        } else {
            el.set_attr(name, value);
        }
    }
    el.set_attr("mainActiveSkill", g.main_active_skill.to_string());
    el.set_attr("includeInFullDPS", g.include_in_full_dps.to_string());
}

/// Writes a gem's attributes.
fn write_gem(el: &mut Element, g: &GemInstance, data: &GameData) {
    el.set_attr("nameSpec", &g.name_spec);
    el.set_attr("skillId", &g.skill_id);
    // Skills granted by items or the tree have no gem: leave out gemId/variantId, as PoB does.
    if let Some(d) = data.gems.get(&g.gem_id) {
        el.set_attr("gemId", &d.game_id);
        el.set_attr("variantId", &d.variant_id);
    }
    el.set_attr("level", g.level.to_string());
    el.set_attr("quality", g.quality.to_string());
    el.set_attr("qualityId", &g.quality_id);
    el.set_attr("enabled", g.enabled.to_string());
    el.set_attr("enableGlobal1", g.enable_global1.to_string());
    el.set_attr("enableGlobal2", g.enable_global2.to_string());
    el.set_attr("count", g.count.to_string());
}

/// Parses `{nodeId,effectId},{nodeId,effectId}`, skipping malformed pairs.
fn parse_mastery_effects(s: &str) -> BTreeMap<u32, u32> {
    s.split('}')
        .filter_map(|part| {
            let inner = part.trim_start_matches([',', '{', ' ']);
            let (n, e) = inner.split_once(',')?;
            Some((n.trim().parse().ok()?, e.trim().parse().ok()?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PoB writes skills granted by items or the tree with `nameSpec=""` and no `gemId`, and
    /// writes the literal string "nil" for unset numbers and flags.
    #[test]
    fn granted_skills_and_nil_attributes() {
        let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
        let data = GameData::load(&data_dir).unwrap();
        let xml = r#"<PathOfBuilding><Build level="100" className="Ranger" ascendClassName="Warden" mainSocketGroup="1"/>
            <Skills activeSkillSet="1"><SkillSet id="1">
              <Skill enabled="true" includeInFullDPS="nil" label="" mainActiveSkill="1" source="Tree:55509">
                <Gem count="nil" enableGlobal1="true" enabled="true" level="20" nameSpec="" quality="0" skillId="AilmentBearer"/>
              </Skill>
            </SkillSet></Skills></PathOfBuilding>"#;
        let (mut file, build) = BuildFile::parse(xml, &data).unwrap();
        let gem = &build.skills.groups[0].gems[0];
        assert_eq!(gem.name_spec, "");
        assert_eq!(gem.count, 1, "\"nil\" falls back to the default");
        assert!(!build.skills.groups[0].include_in_full_dps);
        assert_eq!(gem.display_name(), data.skills["AilmentBearer"].name);

        // Saving keeps it as PoB wrote it: empty nameSpec, no gemId, source kept.
        let saved = file.to_xml(&build, &data);
        let root = xml::parse(&saved).unwrap();
        let skill =
            root.child("Skills").unwrap().child("SkillSet").unwrap().child("Skill").unwrap();
        assert_eq!(skill.attr("source"), Some("Tree:55509"));
        let g = skill.child("Gem").unwrap();
        assert_eq!(g.attr("nameSpec"), Some(""));
        assert_eq!(g.attr("gemId"), None);
    }

    #[test]
    fn mastery_effects() {
        let m = parse_mastery_effects("{1234,5678},{42,7}");
        assert_eq!(m.get(&1234), Some(&5678));
        assert_eq!(m.get(&42), Some(&7));
        assert!(parse_mastery_effects("").is_empty());
    }

    /// The timeless jewel search's settings are saved, its lists line by line, and stay as they
    /// are when they aren't given.
    #[test]
    fn timeless_search_settings() {
        let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
        let data = GameData::load(&data_dir).unwrap();
        let xml =
            r#"<PathOfBuilding><Build level="1"><Spectre id="kept"/></Build></PathOfBuilding>"#;
        let (mut file, mut build) = BuildFile::parse(xml, &data).unwrap();
        assert_eq!(build.timeless, None);
        let settings = model::TimelessData {
            jewel_type_id: Some(4.0),
            socket_filter: Some(true),
            socket_allocate: Some(false),
            socket_filter_distance: Some(2.0),
            search_list: Some("total_devotion, 1, 0, 0\nx, 2, 0, required".into()),
            ..Default::default()
        };
        build.timeless = Some(settings.clone());
        let saved = file.to_xml(&build, &data);
        let (mut file, mut build) = BuildFile::parse(&saved, &data).unwrap();
        assert_eq!(build.timeless, Some(settings));
        assert!(saved.contains("id=\"kept\""));
        build.timeless = None;
        assert_eq!(file.to_xml(&build, &data), saved);
    }
}
