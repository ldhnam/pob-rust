//! Undo and redo, as Path of Building's `UndoHandler` does it: the Tree, Skills, Items and
//! Configuration tabs each have a history of their own.
//!
//! PoB's controls tell the history about every change. Ours don't have to: the app compares the
//! build with the last step after each frame ([`History::note`]), so no change can be missed.
//! Taking a step back is up to `app.rs`, which owns the build.

use std::collections::{BTreeMap, BTreeSet};

use pob_build::FileSection;
use pob_build::model::{ConfigValue, CustomModBlock};
use pob_build::sets::{SetChange, SetInfo};
use pob_skills::SkillSet;

use crate::app::Tab;
use crate::tabs::items::BuildItems;

/// The steps kept, the current state included: 100 can be undone, as in PoB.
const MOST_STEPS: usize = 101;

/// A state to go back to: `data` decides whether something changed, `extra` comes along.
struct Step<D, E> {
    data: D,
    extra: E,
}

/// How a state came about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The user changed something.
    Change,
    /// It was undone or redone. The app may have adjusted the state (say, dropped passives that a
    /// jewel no longer holds), so it takes the step's place.
    Restored,
    /// Another build was opened.
    Opened,
}

/// The history of one tab. The last of `undo` is the current state.
pub struct History<D, E> {
    undo: Vec<Step<D, E>>,
    redo: Vec<Step<D, E>>,
}

// Written out because `derive` would ask for `D: Default` and `E: Default` too.
impl<D, E> Default for History<D, E> {
    fn default() -> Self {
        Self { undo: Vec::new(), redo: Vec::new() }
    }
}

impl<D: Clone + PartialEq, E> History<D, E> {
    /// Looks at the current state. `extra` is only made when the state is kept.
    pub fn note(&mut self, data: &D, extra: impl FnOnce() -> E, cause: Cause) {
        if cause == Cause::Change && self.undo.last().is_some_and(|step| step.data == *data) {
            return;
        }
        match cause {
            Cause::Change => {
                self.redo.clear();
                if self.undo.len() >= MOST_STEPS {
                    self.undo.remove(0);
                }
            }
            Cause::Restored => {
                self.undo.pop();
            }
            Cause::Opened => {
                self.undo.clear();
                self.redo.clear();
            }
        }
        self.undo.push(Step { data: data.clone(), extra: extra() });
    }

    /// Steps back; returns the state to restore, if there is one.
    pub fn undo(&mut self) -> Option<(&D, &E)> {
        if self.undo.len() < 2 {
            return None;
        }
        self.redo.extend(self.undo.pop());
        self.undo.last().map(|step| (&step.data, &step.extra))
    }

    /// Steps forward again; returns the state to restore, if there is one.
    pub fn redo(&mut self) -> Option<(&D, &E)> {
        self.undo.push(self.redo.pop()?);
        self.undo.last().map(|step| (&step.data, &step.extra))
    }
}

/// What the tree's history keeps of a passive tree (PoB's `PassiveSpec:CreateUndoState`). The
/// jewels in it belong to the Items tab's history.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeState {
    pub version: String,
    pub class_id: u8,
    pub ascend_id: u8,
    pub secondary_ascend_id: u8,
    /// Those of cluster jewels included.
    pub nodes: BTreeSet<u32>,
    pub mastery_effects: BTreeMap<u32, u32>,
}

/// The history of one of the build's passive trees.
#[derive(Default)]
pub struct TreeHistory {
    /// Tells the trees apart: they have no id of their own, and their places change.
    pub id: u32,
    pub steps: History<TreeState, FileSection>,
}

/// What the Configuration tab's history keeps: the options and the custom modifiers.
pub type ConfigState = (BTreeMap<String, ConfigValue>, Vec<CustomModBlock>);

/// The history of each tab. With each step goes the tab's section of the build file, as it has
/// things that the app doesn't show (a skill's chosen part, tattoos), and the sets that aren't
/// active. Making, renaming or choosing a set is a step too; for passive trees it isn't, as in PoB:
/// each tree has a history of its own.
#[derive(Default)]
pub struct Histories {
    /// In the order of the build's trees.
    pub trees: Vec<TreeHistory>,
    /// The id the last new tree got.
    pub last_tree: u32,
    /// The main socket group comes along, but choosing another one is no step, as in PoB.
    pub skills: History<(SkillSet, Vec<SetInfo>), (usize, FileSection)>,
    /// With the id of the tree that the jewels were in.
    pub items: History<(BuildItems, Vec<SetInfo>), (u32, FileSection)>,
    pub config: History<(ConfigState, Vec<SetInfo>), FileSection>,
    /// The tab whose history went a step back or forward in this frame.
    pub restored: Option<Tab>,
    /// Another passive tree was chosen in this frame.
    pub other_tree: bool,
    /// Another build was opened in this frame.
    pub opened: bool,
}

impl Histories {
    fn new_tree(&mut self) -> TreeHistory {
        self.last_tree += 1;
        TreeHistory { id: self.last_tree, ..Default::default() }
    }

    /// Makes sure that there is a history for each of the build's trees; after opening another build
    /// (`new_build`) they all start again.
    pub fn match_trees(&mut self, trees: usize, new_build: bool) {
        self.trees.truncate(if new_build { 0 } else { trees });
        while self.trees.len() < trees {
            let tree = self.new_tree();
            self.trees.push(tree);
        }
    }

    /// Follows a change to the list of trees, which has `trees` of them now.
    pub fn trees_changed(&mut self, change: &SetChange, trees: usize) {
        match *change {
            SetChange::Delete(i) if trees < self.trees.len() => drop(self.trees.remove(i)),
            SetChange::Move { from, to } if from.max(to) < self.trees.len() => {
                let tree = self.trees.remove(from);
                self.trees.insert(to, tree);
            }
            _ => {}
        }
        // New trees are added at the end.
        self.match_trees(trees, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A history with these states as the user's changes.
    fn history(states: impl IntoIterator<Item = u32>) -> History<u32, String> {
        let mut history = History::default();
        for n in states {
            history.note(&n, || format!("extra {n}"), Cause::Change);
        }
        history
    }

    fn undo(h: &mut History<u32, String>) -> Option<u32> {
        h.undo().map(|(n, _)| *n)
    }

    fn redo(h: &mut History<u32, String>) -> Option<u32> {
        h.redo().map(|(n, _)| *n)
    }

    #[test]
    fn back_and_forward() {
        let mut h = history([1, 2, 2, 3]);
        assert_eq!(h.undo(), Some((&2, &"extra 2".to_string())));
        assert_eq!(undo(&mut h), Some(1));
        assert_eq!(undo(&mut h), None, "the first state is where it began");
        assert_eq!((redo(&mut h), redo(&mut h), redo(&mut h)), (Some(2), Some(3), None));
        // A change after an undo: there is nothing to redo any more.
        assert_eq!(undo(&mut h), Some(2));
        h.note(&9, String::new, Cause::Change);
        assert_eq!((redo(&mut h), undo(&mut h)), (None, Some(2)));
    }

    #[test]
    fn a_history_stays_with_its_tree() {
        let mut h = Histories::default();
        let ids = |h: &Histories| h.trees.iter().map(|t| t.id).collect::<Vec<_>>();
        h.match_trees(1, true);
        h.trees_changed(&SetChange::New { title: "B".into() }, 2);
        h.trees_changed(&SetChange::Copy { index: 0, title: "C".into() }, 3);
        assert_eq!(ids(&h), [1, 2, 3]);
        h.trees_changed(&SetChange::Move { from: 2, to: 0 }, 3);
        assert_eq!(ids(&h), [3, 1, 2]);
        h.trees_changed(&SetChange::Delete(1), 2);
        h.trees_changed(&SetChange::Rename { index: 0, title: "D".into() }, 2);
        assert_eq!(ids(&h), [3, 2]);
        h.match_trees(2, true);
        assert_eq!(ids(&h), [4, 5]);
    }

    #[test]
    fn a_restored_state_may_differ() {
        let mut h = history([1, 2, 3]);
        assert_eq!(undo(&mut h), Some(2));
        h.note(&20, String::new, Cause::Restored);
        h.note(&20, String::new, Cause::Change);
        assert_eq!((redo(&mut h), undo(&mut h), undo(&mut h)), (Some(3), Some(20), Some(1)));
    }

    #[test]
    fn a_hundred_steps_and_a_new_build() {
        let mut h = history(0..300);
        let last = std::iter::from_fn(|| undo(&mut h)).collect::<Vec<_>>();
        assert_eq!((last.len(), last.last()), (100, Some(&199)));
        h.note(&5, String::new, Cause::Opened);
        assert_eq!((undo(&mut h), redo(&mut h)), (None, None));
        assert_eq!(history([]).undo(), None);
    }
}
