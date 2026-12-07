//! What the Terminals window arranges: spaces (one folder each), tabs inside them, and panes split
//! inside a tab. Pure data and the edits on it, so every rule is tested without a window. Each pane
//! is one process in the terminals host, named by the pane's id.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const VERSION: u32 = 1;
const MIN_RATIO: f32 = 0.1;
const MAX_RATIO: f32 = 0.9;
/// Most panes the window keeps. Each is a process and a screen in the host.
pub const MAX_PANES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    /// Side by side: the first pane is on the left.
    Right,
    /// One above the other: the first pane is on top.
    Down,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneSpec {
    /// The pane's name in the host (`t7`). Never reused.
    pub id: String,
    /// Where it started, and where it starts again after a restart.
    pub folder: PathBuf,
    /// What it runs; `None` is the person's login shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Node {
    Pane(PaneSpec),
    Split {
        id: String,
        dir: Dir,
        /// How much of the width or height the first child gets, between 0.1 and 0.9.
        ratio: f32,
        a: Box<Node>,
        b: Box<Node>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub root: Node,
    /// The pane that has the keyboard in this tab.
    pub focus: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub folder: PathBuf,
    pub tabs: Vec<Tab>,
    pub active_tab: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub version: u32,
    pub spaces: Vec<Space>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    /// The next number for an id. Only goes up, so a closed pane's name is never reused.
    next: u64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LayoutError {
    #[error("no such space, tab or pane: {0}")]
    Missing(String),
    #[error("a folder must be an absolute path, not {0:?}")]
    RelativeFolder(PathBuf),
    #[error("the window keeps at most {MAX_PANES} panes")]
    TooMany,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            version: VERSION,
            spaces: Vec::new(),
            active: None,
            next: 1,
        }
    }
}

fn missing(id: &str) -> LayoutError {
    LayoutError::Missing(id.to_string())
}

impl Node {
    pub fn panes(&self) -> Vec<&PaneSpec> {
        match self {
            Node::Pane(p) => vec![p],
            Node::Split { a, b, .. } => {
                let mut all = a.panes();
                all.extend(b.panes());
                all
            }
        }
    }

    fn find_pane_mut(&mut self, id: &str) -> Option<&mut PaneSpec> {
        match self {
            Node::Pane(p) => (p.id == id).then_some(p),
            Node::Split { a, b, .. } => a.find_pane_mut(id).or_else(|| b.find_pane_mut(id)),
        }
    }

    fn find_split_mut(&mut self, id: &str) -> Option<&mut f32> {
        match self {
            Node::Pane(_) => None,
            Node::Split {
                id: own,
                ratio,
                a,
                b,
                ..
            } => {
                if own == id {
                    Some(ratio)
                } else {
                    a.find_split_mut(id).or_else(|| b.find_split_mut(id))
                }
            }
        }
    }

    /// Replaces the pane `id` by a split of it and `new`; false when it is not in this tree.
    fn split_pane(&mut self, id: &str, split_id: &str, dir: Dir, new: PaneSpec) -> bool {
        match self {
            Node::Pane(p) if p.id == id => {
                let old = std::mem::replace(
                    self,
                    Node::Split {
                        id: split_id.to_string(),
                        dir,
                        ratio: 0.5,
                        a: Box::new(Node::Pane(PaneSpec {
                            id: String::new(),
                            folder: PathBuf::new(),
                            argv: None,
                        })),
                        b: Box::new(Node::Pane(new)),
                    },
                );
                if let Node::Split { a, .. } = self {
                    **a = old;
                }
                true
            }
            Node::Pane(_) => false,
            Node::Split { a, b, .. } => {
                a.split_pane(id, split_id, dir, new.clone()) || b.split_pane(id, split_id, dir, new)
            }
        }
    }

    /// Removes the pane `id`; its sibling takes the split's place. `None` when the tree held only
    /// that pane (the tab is empty), `Some(false)` when the pane is not here.
    fn remove_pane(self, id: &str) -> (Option<Node>, bool) {
        match self {
            Node::Pane(p) if p.id == id => (None, true),
            Node::Pane(p) => (Some(Node::Pane(p)), false),
            Node::Split {
                id: sid,
                dir,
                ratio,
                a,
                b,
            } => {
                let (a, found) = a.remove_pane(id);
                if found {
                    return (
                        Some(match a {
                            Some(a) => Node::Split {
                                id: sid,
                                dir,
                                ratio,
                                a: Box::new(a),
                                b,
                            },
                            None => *b,
                        }),
                        true,
                    );
                }
                let a = a.expect("a pane that was not removed leaves its tree");
                let (b, found) = b.remove_pane(id);
                (
                    Some(match b {
                        Some(b) => Node::Split {
                            id: sid,
                            dir,
                            ratio,
                            a: Box::new(a),
                            b: Box::new(b),
                        },
                        None => a,
                    }),
                    found,
                )
            }
        }
    }
}

impl Layout {
    fn fresh(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}{}", self.next);
        self.next += 1;
        id
    }

    /// Every pane in the window, in reading order.
    pub fn panes(&self) -> Vec<&PaneSpec> {
        self.spaces
            .iter()
            .flat_map(|s| s.tabs.iter())
            .flat_map(|t| t.root.panes())
            .collect()
    }

    pub fn pane(&self, id: &str) -> Option<&PaneSpec> {
        self.panes().into_iter().find(|p| p.id == id)
    }

    fn check_room(&self) -> Result<(), LayoutError> {
        if self.panes().len() >= MAX_PANES {
            Err(LayoutError::TooMany)
        } else {
            Ok(())
        }
    }

    fn new_pane(
        &mut self,
        folder: PathBuf,
        argv: Option<Vec<String>>,
    ) -> Result<PaneSpec, LayoutError> {
        if !folder.is_absolute() {
            return Err(LayoutError::RelativeFolder(folder));
        }
        self.check_room()?;
        Ok(PaneSpec {
            id: self.fresh("t"),
            folder,
            argv,
        })
    }

    /// A space for `folder` with one tab and one pane, shown at once. Returns the pane.
    pub fn new_space(
        &mut self,
        folder: PathBuf,
        name: Option<String>,
        argv: Option<Vec<String>>,
    ) -> Result<PaneSpec, LayoutError> {
        let pane = self.new_pane(folder.clone(), argv)?;
        let (space_id, tab_id) = (self.fresh("s"), self.fresh("b"));
        self.spaces.push(Space {
            id: space_id.clone(),
            name,
            folder,
            tabs: vec![Tab {
                id: tab_id.clone(),
                name: None,
                root: Node::Pane(pane.clone()),
                focus: pane.id.clone(),
            }],
            active_tab: tab_id,
        });
        self.active = Some(space_id);
        Ok(pane)
    }

    /// A tab in the space, in `folder` (the space's own when none), shown at once.
    pub fn new_tab(
        &mut self,
        space: &str,
        folder: Option<PathBuf>,
        argv: Option<Vec<String>>,
    ) -> Result<PaneSpec, LayoutError> {
        let at = self
            .spaces
            .iter()
            .position(|s| s.id == space)
            .ok_or_else(|| missing(space))?;
        let folder = folder.unwrap_or_else(|| self.spaces[at].folder.clone());
        let pane = self.new_pane(folder, argv)?;
        let tab_id = self.fresh("b");
        let s = &mut self.spaces[at];
        s.tabs.push(Tab {
            id: tab_id.clone(),
            name: None,
            root: Node::Pane(pane.clone()),
            focus: pane.id.clone(),
        });
        s.active_tab = tab_id;
        self.active = Some(space.to_string());
        Ok(pane)
    }

    /// Splits `pane` in two. The new pane starts in the same folder and gets the keyboard.
    pub fn split(
        &mut self,
        pane: &str,
        dir: Dir,
        argv: Option<Vec<String>>,
    ) -> Result<PaneSpec, LayoutError> {
        let folder = self.pane(pane).ok_or_else(|| missing(pane))?.folder.clone();
        let new = self.new_pane(folder, argv)?;
        let split_id = self.fresh("x");
        for space in &mut self.spaces {
            for tab in &mut space.tabs {
                if tab.root.split_pane(pane, &split_id, dir, new.clone()) {
                    tab.focus = new.id.clone();
                    space.active_tab = tab.id.clone();
                    self.active = Some(space.id.clone());
                    return Ok(new);
                }
            }
        }
        Err(missing(pane))
    }

    /// Takes the pane out. Its sibling grows into the space; an empty tab and an empty space go
    /// with it. The caller stops the pane's process.
    pub fn close_pane(&mut self, pane: &str) -> Result<(), LayoutError> {
        for si in 0..self.spaces.len() {
            for ti in 0..self.spaces[si].tabs.len() {
                if !self.spaces[si].tabs[ti]
                    .root
                    .panes()
                    .iter()
                    .any(|p| p.id == pane)
                {
                    continue;
                }
                let tab = self.spaces[si].tabs.remove(ti);
                let (rest, _) = tab.root.clone().remove_pane(pane);
                match rest {
                    Some(root) => {
                        let focus = if tab.focus == pane {
                            root.panes()[0].id.clone()
                        } else {
                            tab.focus.clone()
                        };
                        self.spaces[si].tabs.insert(ti, Tab { root, focus, ..tab });
                    }
                    None => {
                        let s = &mut self.spaces[si];
                        if s.active_tab == tab.id
                            && let Some(next) = s.tabs.get(ti.min(s.tabs.len().saturating_sub(1)))
                        {
                            s.active_tab = next.id.clone();
                        }
                        if s.tabs.is_empty() {
                            let gone = self.spaces.remove(si);
                            if self.active.as_deref() == Some(gone.id.as_str()) {
                                self.active = self.spaces.first().map(|s| s.id.clone());
                            }
                        }
                    }
                }
                return Ok(());
            }
        }
        Err(missing(pane))
    }

    /// The panes of a tab, for the caller to stop before it removes the tab.
    pub fn tab_panes(&self, tab: &str) -> Result<Vec<String>, LayoutError> {
        self.spaces
            .iter()
            .flat_map(|s| s.tabs.iter())
            .find(|t| t.id == tab)
            .map(|t| t.root.panes().iter().map(|p| p.id.clone()).collect())
            .ok_or_else(|| missing(tab))
    }

    pub fn space_panes(&self, space: &str) -> Result<Vec<String>, LayoutError> {
        self.spaces
            .iter()
            .find(|s| s.id == space)
            .map(|s| {
                s.tabs
                    .iter()
                    .flat_map(|t| t.root.panes().into_iter().map(|p| p.id.clone()))
                    .collect()
            })
            .ok_or_else(|| missing(space))
    }

    /// Closes every pane of a tab. Returns the pane ids to stop.
    pub fn close_tab(&mut self, tab: &str) -> Result<Vec<String>, LayoutError> {
        let panes = self.tab_panes(tab)?;
        for p in &panes {
            self.close_pane(p)?;
        }
        Ok(panes)
    }

    pub fn close_space(&mut self, space: &str) -> Result<Vec<String>, LayoutError> {
        let panes = self.space_panes(space)?;
        for p in &panes {
            self.close_pane(p)?;
        }
        Ok(panes)
    }

    /// Gives the keyboard to a pane, showing its tab and space.
    pub fn focus(&mut self, pane: &str) -> Result<(), LayoutError> {
        for space in &mut self.spaces {
            for tab in &mut space.tabs {
                if tab.root.panes().iter().any(|p| p.id == pane) {
                    tab.focus = pane.to_string();
                    space.active_tab = tab.id.clone();
                    self.active = Some(space.id.clone());
                    return Ok(());
                }
            }
        }
        Err(missing(pane))
    }

    pub fn show_space(&mut self, space: &str) -> Result<(), LayoutError> {
        if self.spaces.iter().any(|s| s.id == space) {
            self.active = Some(space.to_string());
            Ok(())
        } else {
            Err(missing(space))
        }
    }

    pub fn show_tab(&mut self, tab: &str) -> Result<(), LayoutError> {
        for space in &mut self.spaces {
            if space.tabs.iter().any(|t| t.id == tab) {
                space.active_tab = tab.to_string();
                self.active = Some(space.id.clone());
                return Ok(());
            }
        }
        Err(missing(tab))
    }

    /// Moves the divider of a split.
    pub fn set_ratio(&mut self, split: &str, ratio: f32) -> Result<(), LayoutError> {
        let ratio = if ratio.is_finite() {
            ratio.clamp(MIN_RATIO, MAX_RATIO)
        } else {
            0.5
        };
        for space in &mut self.spaces {
            for tab in &mut space.tabs {
                if let Some(r) = tab.root.find_split_mut(split) {
                    *r = ratio;
                    return Ok(());
                }
            }
        }
        Err(missing(split))
    }

    /// Records where a pane is now, so it starts there again after a restart.
    pub fn set_pane_folder(&mut self, pane: &str, folder: &Path) -> Result<(), LayoutError> {
        if !folder.is_absolute() {
            return Err(LayoutError::RelativeFolder(folder.to_path_buf()));
        }
        for space in &mut self.spaces {
            for tab in &mut space.tabs {
                if let Some(p) = tab.root.find_pane_mut(pane) {
                    p.folder = folder.to_path_buf();
                    return Ok(());
                }
            }
        }
        Err(missing(pane))
    }

    pub fn rename_space(&mut self, space: &str, name: Option<String>) -> Result<(), LayoutError> {
        let s = self
            .spaces
            .iter_mut()
            .find(|s| s.id == space)
            .ok_or_else(|| missing(space))?;
        s.name = clean(name);
        Ok(())
    }

    pub fn rename_tab(&mut self, tab: &str, name: Option<String>) -> Result<(), LayoutError> {
        let t = self
            .spaces
            .iter_mut()
            .flat_map(|s| s.tabs.iter_mut())
            .find(|t| t.id == tab)
            .ok_or_else(|| missing(tab))?;
        t.name = clean(name);
        Ok(())
    }

    /// Puts a space at a position (0 is first).
    pub fn move_space(&mut self, space: &str, to: usize) -> Result<(), LayoutError> {
        let from = self
            .spaces
            .iter()
            .position(|s| s.id == space)
            .ok_or_else(|| missing(space))?;
        let s = self.spaces.remove(from);
        self.spaces.insert(to.min(self.spaces.len()), s);
        Ok(())
    }

    /// Puts a tab at a position inside its space.
    pub fn move_tab(&mut self, tab: &str, to: usize) -> Result<(), LayoutError> {
        for space in &mut self.spaces {
            if let Some(from) = space.tabs.iter().position(|t| t.id == tab) {
                let t = space.tabs.remove(from);
                space.tabs.insert(to.min(space.tabs.len()), t);
                return Ok(());
            }
        }
        Err(missing(tab))
    }

    /// The pane after (or before) `pane` in its tab, wrapping round. For the next-pane key.
    pub fn neighbour(&self, pane: &str, forward: bool) -> Option<String> {
        let tab = self
            .spaces
            .iter()
            .flat_map(|s| s.tabs.iter())
            .find(|t| t.root.panes().iter().any(|p| p.id == pane))?;
        let ids: Vec<&str> = tab.root.panes().iter().map(|p| p.id.as_str()).collect();
        let at = ids.iter().position(|id| *id == pane)?;
        let n = ids.len();
        Some(
            ids[if forward {
                (at + 1) % n
            } else {
                (at + n - 1) % n
            }]
            .to_string(),
        )
    }

    /// Brings a loaded layout back to a state the edits can rely on: every tab's focus is one of its
    /// panes, every space's active tab exists, and the id counter is past every id in use.
    pub fn repair(&mut self) {
        let mut highest = 0u64;
        let mut note = |id: &str| {
            if let Some(n) = id.get(1..).and_then(|n| n.parse::<u64>().ok()) {
                highest = highest.max(n);
            }
        };
        fn walk(node: &Node, note: &mut impl FnMut(&str)) {
            match node {
                Node::Pane(p) => note(&p.id),
                Node::Split { id, a, b, .. } => {
                    note(id);
                    walk(a, note);
                    walk(b, note);
                }
            }
        }
        self.spaces.retain(|s| !s.tabs.is_empty());
        for space in &mut self.spaces {
            note(&space.id);
            for tab in &mut space.tabs {
                note(&tab.id);
                walk(&tab.root, &mut note);
                if !tab.root.panes().iter().any(|p| p.id == tab.focus) {
                    tab.focus = tab.root.panes()[0].id.clone();
                }
            }
            if !space.tabs.iter().any(|t| t.id == space.active_tab) {
                space.active_tab = space.tabs[0].id.clone();
            }
        }
        self.next = self.next.max(highest + 1);
        if !self
            .spaces
            .iter()
            .any(|s| Some(&s.id) == self.active.as_ref())
        {
            self.active = self.spaces.first().map(|s| s.id.clone());
        }
        self.version = VERSION;
    }
}

fn clean(name: Option<String>) -> Option<String> {
    name.map(|n| n.trim().chars().take(60).collect::<String>())
        .filter(|n| !n.is_empty())
}

impl Space {
    /// What the sidebar calls it: the name, else the folder's own name.
    pub fn title(&self) -> String {
        self.name.clone().unwrap_or_else(|| {
            self.folder
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.folder.display().to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(p: &str) -> PathBuf {
        PathBuf::from(p)
    }

    fn ids(layout: &Layout) -> Vec<String> {
        layout.panes().iter().map(|p| p.id.clone()).collect()
    }

    #[test]
    fn a_new_space_has_one_tab_with_one_pane_and_is_shown() {
        let mut l = Layout::default();
        let p = l.new_space(dir("/work/api"), None, None).unwrap();
        assert_eq!(ids(&l), std::slice::from_ref(&p.id));
        assert_eq!(l.active.as_deref(), Some(l.spaces[0].id.as_str()));
        assert_eq!(l.spaces[0].tabs[0].focus, p.id);
        assert_eq!(l.spaces[0].title(), "api");
    }

    #[test]
    fn a_relative_folder_is_refused() {
        let mut l = Layout::default();
        assert_eq!(
            l.new_space(dir("work"), None, None).unwrap_err(),
            LayoutError::RelativeFolder(dir("work"))
        );
    }

    #[test]
    fn splitting_puts_the_new_pane_beside_the_old_one_and_gives_it_the_keyboard() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        let b = l.split(&a.id, Dir::Right, None).unwrap();
        assert_eq!(ids(&l), [a.id.clone(), b.id.clone()]);
        assert_eq!(l.spaces[0].tabs[0].focus, b.id);
        let c = l.split(&a.id, Dir::Down, None).unwrap();
        assert_eq!(ids(&l), [a.id, c.id, b.id]);
    }

    #[test]
    fn closing_one_of_two_panes_lets_the_other_fill_the_tab() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        let b = l.split(&a.id, Dir::Right, None).unwrap();
        l.close_pane(&b.id).unwrap();
        assert!(matches!(l.spaces[0].tabs[0].root, Node::Pane(_)));
        assert_eq!(l.spaces[0].tabs[0].focus, a.id);
    }

    #[test]
    fn closing_a_pane_in_a_deeper_tree_keeps_the_rest_of_the_shape() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        let b = l.split(&a.id, Dir::Right, None).unwrap();
        let c = l.split(&b.id, Dir::Down, None).unwrap();
        l.close_pane(&b.id).unwrap();
        assert_eq!(ids(&l), [a.id, c.id]);
    }

    #[test]
    fn closing_the_last_pane_removes_its_tab_then_its_space() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        let t = l.new_tab(&l.spaces[0].id.clone(), None, None).unwrap();
        l.close_pane(&t.id).unwrap();
        assert_eq!(l.spaces[0].tabs.len(), 1);
        assert_eq!(l.spaces[0].active_tab, l.spaces[0].tabs[0].id);
        l.close_pane(&a.id).unwrap();
        assert!(l.spaces.is_empty());
        assert_eq!(l.active, None);
    }

    #[test]
    fn closing_the_first_space_shows_another_one() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/a"), None, None).unwrap();
        let b = l.new_space(dir("/b"), None, None).unwrap();
        l.show_space(&l.spaces[0].id.clone()).unwrap();
        l.close_pane(&a.id).unwrap();
        assert_eq!(l.active.as_deref(), Some(l.spaces[0].id.as_str()));
        assert_eq!(ids(&l), [b.id]);
    }

    #[test]
    fn a_pane_name_is_never_used_twice() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        l.close_pane(&a.id).unwrap();
        let b = l.new_space(dir("/w"), None, None).unwrap();
        assert_ne!(a.id, b.id);
    }

    #[test]
    fn a_new_tab_starts_in_the_spaces_folder_unless_told_otherwise() {
        let mut l = Layout::default();
        l.new_space(dir("/w"), None, None).unwrap();
        let sid = l.spaces[0].id.clone();
        assert_eq!(l.new_tab(&sid, None, None).unwrap().folder, dir("/w"));
        assert_eq!(
            l.new_tab(&sid, Some(dir("/x")), None).unwrap().folder,
            dir("/x")
        );
        assert_eq!(l.spaces[0].active_tab, l.spaces[0].tabs[2].id);
    }

    #[test]
    fn the_divider_stays_inside_its_limits() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        l.split(&a.id, Dir::Right, None).unwrap();
        let Node::Split { id, .. } = l.spaces[0].tabs[0].root.clone() else {
            panic!("not split")
        };
        l.set_ratio(&id, 5.0).unwrap();
        assert!(
            matches!(l.spaces[0].tabs[0].root, Node::Split { ratio, .. } if ratio == MAX_RATIO)
        );
        l.set_ratio(&id, f32::NAN).unwrap();
        assert!(matches!(l.spaces[0].tabs[0].root, Node::Split { ratio, .. } if ratio == 0.5));
    }

    #[test]
    fn the_next_pane_key_wraps_round_the_tab() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        let b = l.split(&a.id, Dir::Right, None).unwrap();
        assert_eq!(l.neighbour(&a.id, true), Some(b.id.clone()));
        assert_eq!(l.neighbour(&b.id, true), Some(a.id.clone()));
        assert_eq!(l.neighbour(&a.id, false), Some(b.id));
    }

    #[test]
    fn closing_a_space_gives_back_every_pane_to_stop() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        let b = l.split(&a.id, Dir::Right, None).unwrap();
        let sid = l.spaces[0].id.clone();
        let c = l.new_tab(&sid, None, None).unwrap();
        let mut gone = l.close_space(&sid).unwrap();
        gone.sort();
        let mut want = vec![a.id, b.id, c.id];
        want.sort();
        assert_eq!(gone, want);
        assert!(l.spaces.is_empty());
    }

    #[test]
    fn spaces_and_tabs_move_and_rename() {
        let mut l = Layout::default();
        l.new_space(dir("/a"), None, None).unwrap();
        l.new_space(dir("/b"), None, None).unwrap();
        let (first, second) = (l.spaces[0].id.clone(), l.spaces[1].id.clone());
        l.move_space(&second, 0).unwrap();
        assert_eq!(l.spaces[0].id, second);
        l.rename_space(&first, Some("  api  ".into())).unwrap();
        assert_eq!(l.spaces[1].title(), "api");
        l.rename_space(&first, Some("   ".into())).unwrap();
        assert_eq!(l.spaces[1].title(), "a");
    }

    #[test]
    fn the_window_keeps_a_limited_number_of_panes() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        for _ in 1..MAX_PANES {
            l.split(&a.id, Dir::Right, None).unwrap();
        }
        assert_eq!(
            l.split(&a.id, Dir::Right, None).unwrap_err(),
            LayoutError::TooMany
        );
    }

    #[test]
    fn a_layout_survives_a_round_trip_and_repair_fixes_a_damaged_one() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), Some("api".into()), None).unwrap();
        l.split(&a.id, Dir::Down, Some(vec!["claude".into()]))
            .unwrap();
        let text = serde_json::to_string(&l).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), l);

        let mut broken: Layout = serde_json::from_str(&text).unwrap();
        broken.spaces[0].tabs[0].focus = "gone".into();
        broken.spaces[0].active_tab = "gone".into();
        broken.active = Some("gone".into());
        broken.next = 1;
        broken.repair();
        assert_eq!(broken.spaces[0].tabs[0].focus, a.id);
        assert_eq!(broken.spaces[0].active_tab, broken.spaces[0].tabs[0].id);
        assert_eq!(broken.active.as_deref(), Some(broken.spaces[0].id.as_str()));
        assert!(broken.next > 4, "{}", broken.next);
    }
}
