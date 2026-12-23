//! The sets a build can have several of: passive trees, skill sets, item sets and config sets.
//!
//! The build document holds them all, and one of each kind is *active*: the one the app edits
//! ([`crate::BuildData`]). [`BuildFile::sets`] lists them and [`BuildFile::change_sets`] makes,
//! copies, renames, deletes, reorders and chooses them, following Path of Building (its
//! `ItemSetService`, `SkillsSetService`, `ConfigSetService` and `PassiveSpecListControl`).
//!
//! The changes work on the document, so write the edited build into it first
//! ([`BuildFile::to_xml`]), and read it again ([`BuildFile::read`]) when the active set changed.

use std::collections::BTreeMap;

use pob_data::GameData;

use crate::model::{DEFAULT_TREE_VERSION, item_slot_names, limits};
use crate::xml::{Element, Node};
use crate::{
    BuildFile, TreeSpecData, read_linked_spec, read_slots, read_sockets, read_spec, write_sockets,
    write_spec,
};

/// What a set is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetKind {
    /// Passive trees (`<Spec>`). They have no id: the active one is given by its place.
    Tree,
    Skills,
    Items,
    Config,
}

impl SetKind {
    /// The section with the sets.
    fn section(self) -> &'static str {
        match self {
            SetKind::Tree => "Tree",
            SetKind::Skills => "Skills",
            SetKind::Items => "Items",
            SetKind::Config => "Config",
        }
    }

    /// The name of a set's element.
    fn element(self) -> &'static str {
        match self {
            SetKind::Tree => "Spec",
            SetKind::Skills => "SkillSet",
            SetKind::Items => "ItemSet",
            SetKind::Config => "ConfigSet",
        }
    }

    /// The section's attribute that says which set is active.
    fn active_attr(self) -> &'static str {
        match self {
            SetKind::Tree => "activeSpec",
            SetKind::Skills => "activeSkillSet",
            SetKind::Items => "activeItemSet",
            SetKind::Config => "activeConfigSet",
        }
    }

    /// The most sets a build file may have.
    fn limit(self) -> usize {
        if self == SetKind::Tree { limits::SPECS } else { limits::SETS }
    }
}

/// A set in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetInfo {
    /// PoB shows "Default" for a set without a title.
    pub title: String,
    pub active: bool,
    /// The tree version (`3_30`); empty for the other kinds.
    pub tree_version: String,
}

/// A change to the list of sets. Places count from 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetChange {
    /// Makes a set the active one.
    Select(usize),
    /// Adds an empty set. It becomes the active one, unless it is a tree: a new tree only joins the
    /// list, with the class of the active one.
    New {
        title: String,
    },
    /// Adds a copy of a set, active or not like a new one.
    Copy {
        index: usize,
        title: String,
    },
    Rename {
        index: usize,
        title: String,
    },
    /// Takes a set out, but never the last one. The set before the active one takes its place.
    Delete(usize),
    /// Moves a set to another place in the list.
    Move {
        from: usize,
        to: usize,
    },
}

/// Where the sets of `kind` are among the section's children.
fn places(section: &Element, kind: SetKind) -> Vec<usize> {
    let name = kind.element();
    let is_set = |c: &Node| matches!(c, Node::Element(e) if e.name == name);
    section.children.iter().enumerate().filter(|(_, c)| is_set(c)).map(|(i, _)| i).collect()
}

fn element(section: &Element, place: usize) -> &Element {
    match &section.children[place] {
        Node::Element(e) => e,
        Node::Text(_) => unreachable!("a set's place is an element"),
    }
}

fn element_mut(section: &mut Element, place: usize) -> &mut Element {
    match &mut section.children[place] {
        Node::Element(e) => e,
        Node::Text(_) => unreachable!("a set's place is an element"),
    }
}

/// The sets' ids. PoB gives a set without one the lowest that is free.
fn ids(section: &Element, places: &[usize]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(places.len());
    for place in places {
        let id = element(section, *place).attr("id").and_then(|id| id.trim().parse().ok());
        out.push(id.unwrap_or_else(|| lowest_free(&out)));
    }
    out
}

fn lowest_free(ids: &[u32]) -> u32 {
    (1..).find(|id| !ids.contains(id)).unwrap_or(1)
}

/// The place of the active set in `places`: the one the section names, or else the first.
fn active_of(section: &Element, kind: SetKind, places: &[usize]) -> Option<usize> {
    let last = places.len().checked_sub(1)?;
    let active = section.attr(kind.active_attr()).and_then(|v| v.trim().parse().ok()).unwrap_or(1);
    if kind == SetKind::Tree {
        return Some((active as usize).saturating_sub(1).min(last));
    }
    // PoB keeps the last of two sets with the same id.
    Some(ids(section, places).iter().rposition(|id| *id == active).unwrap_or(0))
}

/// The active set of a section, or `None` when it has no sets.
pub(crate) fn active(section: Option<&Element>, kind: SetKind) -> Option<&Element> {
    let section = section?;
    let places = places(section, kind);
    active_of(section, kind, &places).map(|i| element(section, places[i]))
}

/// The active set of a section, to change it. Adds a first one when there is none.
pub(crate) fn active_mut(section: &mut Element, kind: SetKind) -> &mut Element {
    let mut all = places(section, kind);
    if all.is_empty() {
        let mut set = Element::new(kind.element());
        if kind != SetKind::Tree {
            set.set_attr("id", "1");
        }
        all.push(section.children.len());
        section.children.push(Node::Element(set));
        section.set_attr(kind.active_attr(), "1");
    }
    let i = active_of(section, kind, &all).unwrap_or(0);
    element_mut(section, all[i])
}

/// Puts what old files keep straight in the section (`<Skill>`, `<Slot>`, `<Input>`) into a set of
/// its own, as PoB does when it saves such a build.
pub(crate) fn into_set(section: &mut Element, kind: SetKind) {
    let sets = places(section, kind);
    // Next to config sets, loose inputs are a first set, if none has its id.
    let loose_config = kind == SetKind::Config
        && section.elements().any(|e| e.name == "Input")
        && !ids(section, &sets).contains(&1);
    if !sets.is_empty() && !loose_config {
        return;
    }
    let mut set = Element::new(kind.element());
    set.set_attr("id", "1");
    let loose: &[&str] = match kind {
        SetKind::Tree => return,
        SetKind::Skills => &["Skill"],
        SetKind::Items => {
            let second = section.attr("useSecondWeaponSet") == Some("true");
            set.set_attr("title", "Default");
            set.set_attr("useSecondWeaponSet", second.to_string());
            &["Slot"]
        }
        SetKind::Config => {
            set.set_attr("title", "Default");
            &["Input", "Placeholder", "CustomModifierBlock"]
        }
    };
    section.children.retain(|child| match child {
        Node::Element(e) if loose.contains(&e.name.as_str()) => {
            set.children.push(child.clone());
            false
        }
        _ => true,
    });
    if sets.is_empty() {
        section.set_attr(kind.active_attr(), "1");
    }
    let place = places(section, kind).first().copied().unwrap_or(section.children.len());
    section.children.insert(place, Node::Element(set));
}

impl BuildFile {
    /// The build's sets of a kind, in order. There is always at least one.
    pub fn sets(&self, kind: SetKind) -> Vec<SetInfo> {
        let default =
            |active| SetInfo { title: "Default".into(), active, tree_version: String::new() };
        let Some(section) = self.root.child(kind.section()) else { return vec![default(true)] };
        let places = places(section, kind);
        let active = active_of(section, kind, &places);
        let mut out: Vec<SetInfo> = Vec::with_capacity(places.len().max(1));
        for (i, place) in places.iter().enumerate() {
            let set = element(section, *place);
            let mut info = default(Some(i) == active);
            if let Some(title) = set.attr("title") {
                info.title = title.to_string();
            }
            if kind == SetKind::Tree {
                info.tree_version = set.attr("treeVersion").unwrap_or(DEFAULT_TREE_VERSION).into();
            }
            out.push(info);
        }
        if out.is_empty() {
            out.push(default(true));
        }
        out
    }

    /// The active set's place in the list.
    pub fn active_set(&self, kind: SetKind) -> usize {
        self.sets(kind).iter().position(|set| set.active).unwrap_or(0)
    }

    /// Changes the list of sets. Returns whether another set is active now, so that the app has to
    /// read the build again. A change that can't be made (a place that isn't there, deleting the
    /// last set, more sets than a file may have) does nothing.
    pub fn change_sets(&mut self, kind: SetKind, change: &SetChange, data: &GameData) -> bool {
        let section = self.root.child_or_insert(kind.section());
        into_set(section, kind);
        let places = places(section, kind);
        let Some(active) = active_of(section, kind, &places) else { return false };
        let ids = ids(section, &places);
        let full = places.len() >= kind.limit();
        // The sets are taken out and put back in the new order; the rest stays where it is.
        let mut sets: Vec<(u32, Element)> =
            ids.iter().zip(&places).map(|(id, p)| (*id, element(section, *p).clone())).collect();
        // One more than the highest id, as PoB numbers copies.
        let next = |ids: &[u32]| {
            let highest = ids.iter().max().copied().unwrap_or(0);
            highest.checked_add(1).unwrap_or_else(|| lowest_free(ids))
        };
        // Adding a tree doesn't choose it.
        let added = |sets: &Vec<(u32, Element)>| match kind {
            SetKind::Tree => active,
            _ => sets.len() - 1,
        };
        let new_active = match change {
            SetChange::Select(i) if *i < sets.len() => *i,
            SetChange::New { title } if !full => {
                let id = if kind == SetKind::Items { lowest_free(&ids) } else { next(&ids) };
                let set = match kind {
                    SetKind::Tree => new_tree(&sets[active].1, data),
                    _ => Element::new(kind.element()),
                };
                sets.push((id, set));
                set_title(sets.last_mut().map(|s| &mut s.1), title);
                added(&sets)
            }
            SetChange::Copy { index, title } if *index < sets.len() && !full => {
                sets.push((next(&ids), sets[*index].1.clone()));
                set_title(sets.last_mut().map(|s| &mut s.1), title);
                added(&sets)
            }
            SetChange::Rename { index, title } => {
                set_title(sets.get_mut(*index).map(|s| &mut s.1), title);
                active
            }
            SetChange::Delete(i) if *i < sets.len() && sets.len() > 1 => {
                sets.remove(*i);
                if active < *i { active } else { active.saturating_sub(1) }
            }
            SetChange::Move { from, to } if *from < sets.len() && *to < sets.len() => {
                let set = sets.remove(*from);
                sets.insert(*to, set);
                // The active set is still the same one, wherever it is now.
                match active {
                    a if a == *from => *to,
                    a if a > *from && a <= *to => a - 1,
                    a if a < *from && a >= *to => a + 1,
                    a => a,
                }
            }
            _ => return false,
        };
        let changed = match change {
            SetChange::Select(i) => *i != active,
            SetChange::New { .. } | SetChange::Copy { .. } => kind != SetKind::Tree,
            SetChange::Delete(i) => *i == active,
            SetChange::Rename { .. } | SetChange::Move { .. } => false,
        };
        let active_attr = match kind {
            SetKind::Tree => new_active as u32 + 1,
            _ => sets[new_active].0,
        };
        section.set_attr(kind.active_attr(), active_attr.to_string());

        let first = places[0];
        section.children = std::mem::take(&mut section.children)
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !places.contains(i))
            .map(|(_, child)| child)
            .collect();
        let sets = sets.into_iter().map(|(id, mut set)| {
            if kind != SetKind::Tree {
                set.set_attr("id", id.to_string());
            }
            Node::Element(set)
        });
        // Nothing before the first set was taken out, so its place is still right.
        section.children.splice(first..first, sets);
        changed
    }

    /// A passive tree of the build by its place in the list.
    pub fn tree(&self, index: usize, data: &GameData) -> Option<TreeSpecData> {
        let section = self.root.child("Tree")?;
        let place = *places(section, SetKind::Tree).get(index)?;
        Some(read_linked_spec(element(section, place), data))
    }

    /// The item in each slot of an item set, by the set's place in the list.
    pub fn item_set(&self, index: usize) -> BTreeMap<String, u32> {
        let slots = |section: &Element| {
            let place = *places(section, SetKind::Items).get(index)?;
            Some(read_slots(element(section, place)))
        };
        self.root.child("Items").and_then(slots).unwrap_or_default()
    }

    /// Writes a passive tree that isn't the active one (that one is written with the build).
    pub fn set_tree(&mut self, index: usize, tree: &TreeSpecData) {
        let Some(section) = self.root.child_mut("Tree") else { return };
        let Some(place) = places(section, SetKind::Tree).get(index).copied() else { return };
        write_spec(element_mut(section, place), tree);
    }

    /// Adds a copy of another build's active passive tree at the end of the list, without its jewels:
    /// those are items of the other build. Returns its place, or `None` when the list is full.
    pub fn add_tree_of(&mut self, other: &BuildFile, title: &str) -> Option<usize> {
        let mut tree = active(other.root.child("Tree"), SetKind::Tree)?.clone();
        tree.children.retain(|child| !matches!(child, Node::Element(e) if e.name == "Sockets"));
        tree.set_attr("title", title);
        let section = self.root.child_or_insert("Tree");
        let places = places(section, SetKind::Tree);
        if places.len() >= SetKind::Tree.limit() {
            return None;
        }
        let after = places.last().map_or(section.children.len(), |last| last + 1);
        section.children.insert(after, Node::Element(tree));
        Some(places.len())
    }

    /// A copy of the active passive tree, as the last [`BuildFile::to_xml`] wrote it.
    pub fn active_tree(&self) -> crate::FileSection {
        crate::FileSection(active(self.root.child("Tree"), SetKind::Tree).cloned())
    }

    /// Puts the active passive tree back. Its name isn't part of what is undone, as in PoB.
    pub fn restore_active_tree(&mut self, tree: &crate::FileSection) {
        let (Some(old), Some(section)) = (&tree.0, self.root.child_mut("Tree")) else { return };
        let spec = active_mut(section, SetKind::Tree);
        let title = spec.attr("title").map(str::to_string);
        *spec = old.clone();
        spec.attrs.retain(|(k, _)| k != "title");
        if let Some(title) = title {
            spec.set_attr("title", title);
        }
    }

    /// The items that item sets and trees other than the active ones hold, each with the title of
    /// one that does. A jewel counts where its socket is allocated.
    pub fn used_elsewhere(&self) -> BTreeMap<u32, String> {
        let mut out = BTreeMap::new();
        let title = |set: &Element| set.attr("title").unwrap_or("Default").to_string();
        let slots = item_slot_names();
        for set in self.inactive(SetKind::Items) {
            for slot in set.elements().filter(|e| e.name == "Slot") {
                let known = slot.attr("name").is_some_and(|name| slots.iter().any(|s| s == name));
                let item = slot.attr("itemId").and_then(|id| id.trim().parse().ok());
                if let Some(item) = item.filter(|id: &u32| known && *id > 0) {
                    out.entry(item).or_insert_with(|| title(set));
                }
            }
        }
        for spec in self.inactive(SetKind::Tree) {
            let jewels = read_sockets(spec);
            if jewels.is_empty() {
                continue;
            }
            let nodes = read_spec(spec).nodes;
            for (node, item) in jewels {
                if nodes.contains(&node) {
                    out.entry(item).or_insert_with(|| title(spec));
                }
            }
        }
        out
    }

    /// Takes deleted items out of the sets that aren't active. Returns the places of the trees that
    /// had one in an allocated socket: PoB also unallocates those sockets there.
    pub fn forget_items(&mut self, deleted: &[u32]) -> Vec<(usize, Vec<u32>)> {
        let is_deleted = |e: &Element, key: &str| {
            e.attr(key)
                .and_then(|id| id.trim().parse().ok())
                .is_some_and(|id| deleted.contains(&id))
        };
        if let Some(items) = self.root.child_mut("Items") {
            let places = places(items, SetKind::Items);
            let active = active_of(items, SetKind::Items, &places);
            for (_, place) in places.iter().enumerate().filter(|(i, _)| Some(*i) != active) {
                for slot in &mut element_mut(items, *place).children {
                    if let Node::Element(e) = slot
                        && e.name == "Slot"
                        && is_deleted(e, "itemId")
                    {
                        e.set_attr("itemId", "0");
                    }
                }
            }
        }
        let mut found = Vec::new();
        if let Some(section) = self.root.child_mut("Tree") {
            let places = places(section, SetKind::Tree);
            let active = active_of(section, SetKind::Tree, &places);
            for (i, place) in places.iter().enumerate().filter(|(i, _)| Some(*i) != active) {
                let spec = element_mut(section, *place);
                let mut jewels = read_sockets(spec);
                let sockets: Vec<u32> = jewels
                    .iter()
                    .filter(|(_, item)| deleted.contains(item))
                    .map(|(node, _)| *node)
                    .collect();
                if sockets.is_empty() {
                    continue;
                }
                jewels.retain(|_, item| !deleted.contains(item));
                write_sockets(spec, &jewels);
                found.push((i, sockets));
            }
        }
        found
    }

    /// The sets of a kind that aren't active.
    fn inactive(&self, kind: SetKind) -> impl Iterator<Item = &Element> {
        self.root.child(kind.section()).into_iter().flat_map(move |section| {
            let places = places(section, kind);
            let active = active_of(section, kind, &places);
            places
                .into_iter()
                .enumerate()
                .filter(move |(i, _)| Some(*i) != active)
                .map(move |(_, place)| element(section, place))
        })
    }
}

fn set_title(set: Option<&mut Element>, title: &str) {
    if let Some(set) = set {
        set.set_attr("title", title);
    }
}

/// An empty tree of the newest version, with the class of `current`.
fn new_tree(current: &Element, data: &GameData) -> Element {
    let mut spec = Element::new("Spec");
    spec.set_attr("title", "");
    let current = read_spec(current);
    write_spec(
        &mut spec,
        &TreeSpecData {
            tree_version: data.trees.keys().next_back().cloned().unwrap_or(current.tree_version),
            class_id: current.class_id,
            ascend_id: current.ascend_id,
            secondary_ascend_id: current.secondary_ascend_id,
            ..TreeSpecData::default()
        },
    );
    spec
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> GameData {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/poe1");
        GameData::load(&dir).unwrap()
    }

    /// The titles, the active one in brackets.
    fn list(file: &BuildFile, kind: SetKind) -> String {
        let name = |s: SetInfo| if s.active { format!("[{}]", s.title) } else { s.title };
        file.sets(kind).into_iter().map(name).collect::<Vec<_>>().join(" ")
    }

    /// The active tree goes by its place, for reading and for writing. Trees have no id.
    #[test]
    fn the_active_tree_is_the_one_edited() {
        let data = data();
        let xml = r#"<PathOfBuilding><Build level="1"/><Tree activeSpec="2">
            <Spec title="First" treeVersion="3_30" classId="1" nodes="" masteryEffects=""/>
            <Spec title="Second" treeVersion="3_30" classId="4" nodes="" masteryEffects=""/>
            </Tree></PathOfBuilding>"#;
        let (mut file, mut build) = BuildFile::parse(xml, &data).unwrap();
        assert_eq!(build.tree.class_id, 4);
        build.tree.class_id = 5;
        file.to_xml(&build, &data);
        assert_eq!(file.tree(0, &data).unwrap().class_id, 1);
        assert_eq!(file.tree(1, &data).unwrap().class_id, 5);
        assert_eq!(list(&file, SetKind::Tree), "First [Second]");
    }

    #[test]
    fn which_set_is_active_after_a_change() {
        let data = data();
        let mut file = BuildFile::new_empty();
        let mut run = |kind, change: SetChange| {
            let changed = file.change_sets(kind, &change, &data);
            (list(&file, kind), changed)
        };
        let new = |title: &str| SetChange::New { title: title.into() };
        let copy = |index, title: &str| SetChange::Copy { index, title: title.into() };
        let skills = SetKind::Skills;
        assert_eq!(run(skills, new("B")), ("Default [B]".into(), true));
        assert_eq!(run(skills, copy(0, "C")), ("Default B [C]".into(), true));
        assert_eq!(run(skills, SetChange::Move { from: 2, to: 0 }).0, "[C] Default B");
        assert_eq!(run(skills, SetChange::Move { from: 1, to: 2 }).0, "[C] B Default");
        assert_eq!(run(skills, SetChange::Select(2)), ("C B [Default]".into(), true));
        assert_eq!(run(skills, SetChange::Select(2)), ("C B [Default]".into(), false));
        assert_eq!(run(skills, SetChange::Delete(0)), ("B [Default]".into(), false));
        let rename = SetChange::Rename { index: 1, title: "D".into() };
        assert_eq!(run(skills, rename), ("B [D]".into(), false));
        assert_eq!(run(skills, SetChange::Delete(1)), ("[B]".into(), true));
        assert_eq!(run(skills, SetChange::Delete(0)), ("[B]".into(), false), "the last one stays");
        assert_eq!(run(skills, SetChange::Select(7)), ("[B]".into(), false));
    }

    /// Groups of custom modifiers are kept per config set. Old builds have their text in an input,
    /// which becomes a group once the set is written.
    #[test]
    fn custom_modifier_groups() {
        use crate::model::{ConfigValue, CustomModBlock};
        let data = data();
        let xml = r#"<PathOfBuilding><Build level="1"/><Config activeConfigSet="1">
            <ConfigSet id="1"><Input name="customMods" string="+10 to Strength"/></ConfigSet>
            <ConfigSet id="2" title="Two"><CustomModifierBlock title="A" enabled="false">+1 to
Dexterity</CustomModifierBlock><CustomModifierBlock title="B" enabled="true"/></ConfigSet>
            </Config></PathOfBuilding>"#;
        let (mut file, mut build) = BuildFile::parse(xml, &data).unwrap();
        assert_eq!(build.custom_mods, [CustomModBlock::first("+10 to Strength")]);
        assert!(build.config.is_empty(), "the old input isn't an option");
        assert!(file.to_xml(&build, &data).contains("customMods"), "nothing changed yet");
        build.config.insert("conditionFullLife".into(), ConfigValue::Bool(true));
        let written = file.to_xml(&build, &data);
        assert!(!written.contains("customMods"));
        let again = BuildFile::parse(&written, &data).unwrap().1;
        assert_eq!((&again.custom_mods, &again.config), (&build.custom_mods, &build.config));

        assert!(file.change_sets(SetKind::Config, &SetChange::Select(1), &data));
        let mut two = file.read(&data).unwrap();
        let group = |title: &str, enabled, text: &str| CustomModBlock {
            title: title.into(),
            enabled,
            text: text.into(),
        };
        assert_eq!(two.custom_mods, [group("A", false, "+1 to\nDexterity"), group("B", true, "")]);
        two.custom_mods = vec![group("C", true, "+5 to Intelligence")];
        file.to_xml(&two, &data);
        assert_eq!(file.read(&data).unwrap().custom_mods, two.custom_mods);
        file.change_sets(SetKind::Config, &SetChange::Select(0), &data);
        assert_eq!(file.read(&data).unwrap().custom_mods, build.custom_mods, "the other set's");
    }

    /// Items deleted from the build leave the other sets as well.
    #[test]
    fn items_of_other_sets() {
        let xml = r#"<PathOfBuilding><Build level="1"/><Tree activeSpec="1">
            <Spec title="A" nodes="1,2" masteryEffects=""/>
            <Spec title="Bossing" nodes="1,7" masteryEffects=""><Sockets>
              <Socket nodeId="7" itemId="3"/><Socket nodeId="8" itemId="4"/></Sockets></Spec></Tree>
            <Items activeItemSet="1"><ItemSet id="1"><Slot name="Helmet" itemId="1"/></ItemSet>
              <ItemSet id="2" title="Maps"><Slot name="Helmet" itemId="2"/></ItemSet></Items>
            </PathOfBuilding>"#;
        let data = data();
        let (mut file, _) = BuildFile::parse(xml, &data).unwrap();
        let used = [(2, "Maps".to_string()), (3, "Bossing".to_string())];
        assert_eq!(file.used_elsewhere(), used.into());
        assert_eq!(file.forget_items(&[1, 2, 4]), [(1, vec![8])]);
        assert_eq!(file.used_elsewhere(), [(3, "Bossing".to_string())].into());
        assert_eq!(file.tree(1, &data).unwrap().jewels, [(7, 3)].into());
    }
}
