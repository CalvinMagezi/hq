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

/// A direction on the screen, for moving a pane towards a neighbour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
    Up,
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
    #[error("{0} is the only pane in its terminal")]
    Alone(String),
    #[error("a terminal cannot be combined with itself")]
    SameTab,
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

    /// Where each pane sits, as fractions of the tab (x, y, width, height), the way the window places them.
    fn rects(&self, at: [f32; 4], out: &mut Vec<(String, [f32; 4])>) {
        match self {
            Node::Pane(p) => out.push((p.id.clone(), at)),
            Node::Split {
                dir, ratio, a, b, ..
            } => {
                let [x, y, w, h] = at;
                match dir {
                    Dir::Right => {
                        a.rects([x, y, w * ratio, h], out);
                        b.rects([x + w * ratio, y, w - w * ratio, h], out);
                    }
                    Dir::Down => {
                        a.rects([x, y, w, h * ratio], out);
                        b.rects([x, y + h * ratio, w, h - h * ratio], out);
                    }
                }
            }
        }
    }

    /// Swaps what two panes are, so each ends up where the other was.
    fn swap_panes(&mut self, one: &str, other: &str) {
        let first = self.find_pane_mut(one).map(|p| p.clone());
        let second = self.find_pane_mut(other).map(|p| p.clone());
        if let (Some(first), Some(second)) = (first, second) {
            self.put_panes(one, &second, other, &first);
        }
    }

    /// Puts `a_new` where the pane `a` is and `b_new` where `b` is, in one walk.
    fn put_panes(&mut self, a: &str, a_new: &PaneSpec, b: &str, b_new: &PaneSpec) {
        match self {
            Node::Pane(p) if p.id == a => *p = a_new.clone(),
            Node::Pane(p) if p.id == b => *p = b_new.clone(),
            Node::Pane(_) => {}
            Node::Split { a: x, b: y, .. } => {
                x.put_panes(a, a_new, b, b_new);
                y.put_panes(a, a_new, b, b_new);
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

    /// The pane next to `id` in the half that grows when `id` goes: where the person's eye already is,
    /// so where the keyboard lands. None when `id` is the only pane, or not here.
    fn heir(&self, id: &str) -> Option<&str> {
        let Node::Split { a, b, .. } = self else {
            return None;
        };
        let is = |n: &Node| matches!(n, Node::Pane(p) if p.id == id);
        let next = if is(a) {
            b.panes().first().copied()
        } else if is(b) {
            a.panes().last().copied()
        } else {
            return a.heir(id).or_else(|| b.heir(id));
        };
        next.map(|p| p.id.as_str())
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

    /// Shows a shell the host already runs as a tab of the space for its folder, or of a new one.
    /// What is on screen stays on screen: the person did not ask for this a moment ago.
    pub fn adopt(&mut self, id: &str, folder: PathBuf, name: &str) -> Result<(), LayoutError> {
        if !folder.is_absolute() {
            return Err(LayoutError::RelativeFolder(folder));
        }
        if self.pane(id).is_some() {
            return Ok(());
        }
        self.check_room()?;
        let pane = PaneSpec {
            id: id.to_string(),
            folder: folder.clone(),
            argv: None,
        };
        let tab_id = self.fresh("b");
        let tab = Tab {
            id: tab_id.clone(),
            name: Some(name.to_string()),
            root: Node::Pane(pane),
            focus: id.to_string(),
        };
        match self.spaces.iter().position(|s| s.folder == folder) {
            Some(at) => self.spaces[at].tabs.push(tab),
            None => {
                let space_id = self.fresh("s");
                self.spaces.push(Space {
                    id: space_id.clone(),
                    name: None,
                    folder,
                    tabs: vec![tab],
                    active_tab: tab_id,
                });
                if self.active.is_none() {
                    self.active = Some(space_id);
                }
            }
        }
        Ok(())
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
                let heir = tab.root.heir(pane).map(str::to_owned);
                let (rest, _) = tab.root.clone().remove_pane(pane);
                match rest {
                    Some(root) => {
                        let focus = heir
                            .filter(|_| tab.focus == pane)
                            .unwrap_or_else(|| tab.focus.clone());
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
                                // The one that moved up into its place, as with tabs.
                                let next = si.min(self.spaces.len().saturating_sub(1));
                                self.active = self.spaces.get(next).map(|s| s.id.clone());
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

    /// The pane next to `pane` on this side, in its tab: the one whose edge touches it there, the
    /// one sharing the most of that edge when several do.
    pub fn pane_towards(&self, pane: &str, side: Side) -> Option<String> {
        let tab = self
            .spaces
            .iter()
            .flat_map(|s| s.tabs.iter())
            .find(|t| t.root.panes().iter().any(|p| p.id == pane))?;
        let mut all = Vec::new();
        tab.root.rects([0.0, 0.0, 1.0, 1.0], &mut all);
        let (_, [x, y, w, h]) = all.iter().find(|(id, _)| id == pane)?.clone();
        const EPS: f32 = 1e-3;
        let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| (a1.min(b1) - a0.max(b0)).max(0.0);
        all.iter()
            .filter(|(id, _)| id != pane)
            .filter_map(|(id, [ox, oy, ow, oh])| {
                let (touches, shared) = match side {
                    Side::Left => ((ox + ow - x).abs() < EPS, overlap(y, y + h, *oy, oy + oh)),
                    Side::Right => ((ox - (x + w)).abs() < EPS, overlap(y, y + h, *oy, oy + oh)),
                    Side::Up => ((oy + oh - y).abs() < EPS, overlap(x, x + w, *ox, ox + ow)),
                    Side::Down => ((oy - (y + h)).abs() < EPS, overlap(x, x + w, *ox, ox + ow)),
                };
                (touches && shared > EPS).then(|| (id.clone(), shared))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    /// Moves `pane` one place on this side by trading places with the pane there. The layout keeps
    /// its shape and the pane keeps the keyboard. Nothing happens when it is already at that edge.
    /// Returns whether it moved.
    pub fn move_pane(&mut self, pane: &str, side: Side) -> Result<bool, LayoutError> {
        self.pane(pane).ok_or_else(|| missing(pane))?;
        let Some(other) = self.pane_towards(pane, side) else {
            return Ok(false);
        };
        for tab in self.spaces.iter_mut().flat_map(|s| s.tabs.iter_mut()) {
            if tab.root.panes().iter().any(|p| p.id == pane) {
                tab.root.swap_panes(pane, &other);
                tab.focus = pane.to_string();
                break;
            }
        }
        Ok(true)
    }

    /// Takes a pane out of a split terminal into a terminal of its own, right after the one it left.
    pub fn break_pane(&mut self, pane: &str) -> Result<(), LayoutError> {
        for si in 0..self.spaces.len() {
            for ti in 0..self.spaces[si].tabs.len() {
                let tab = &self.spaces[si].tabs[ti];
                let Some(spec) = tab.root.panes().into_iter().find(|p| p.id == pane).cloned()
                else {
                    continue;
                };
                if tab.root.panes().len() < 2 {
                    return Err(LayoutError::Alone(pane.to_string()));
                }
                let heir = tab.root.heir(pane).map(str::to_owned);
                let (rest, _) = tab.root.clone().remove_pane(pane);
                let rest = rest.expect("a tab with two panes keeps one");
                let tab_id = self.fresh("b");
                let space = &mut self.spaces[si];
                let old = &mut space.tabs[ti];
                if old.focus == pane {
                    old.focus = heir.unwrap_or_else(|| rest.panes()[0].id.clone());
                }
                old.root = rest;
                space.tabs.insert(
                    ti + 1,
                    Tab {
                        id: tab_id.clone(),
                        name: None,
                        root: Node::Pane(spec),
                        focus: pane.to_string(),
                    },
                );
                space.active_tab = tab_id;
                self.active = Some(space.id.clone());
                return Ok(());
            }
        }
        Err(missing(pane))
    }

    /// Puts the whole of terminal `tab` inside terminal `into`, beside it (`Dir::Right`) or under
    /// it (`Dir::Down`). The shells keep running; `into` is shown with the moved pane focused. A
    /// space left with no terminal goes away.
    pub fn merge_tab(&mut self, tab: &str, into: &str, dir: Dir) -> Result<(), LayoutError> {
        if tab == into {
            return Err(LayoutError::SameTab);
        }
        let find = |l: &Layout, id: &str| {
            l.spaces
                .iter()
                .enumerate()
                .find_map(|(si, s)| s.tabs.iter().position(|t| t.id == id).map(|ti| (si, ti)))
                .ok_or_else(|| missing(id))
        };
        let (ss, st) = find(self, tab)?;
        find(self, into)?;
        let source = self.spaces[ss].tabs.remove(st);
        if self.spaces[ss].tabs.is_empty() {
            self.spaces.remove(ss);
        } else if self.spaces[ss].active_tab == source.id {
            let s = &mut self.spaces[ss];
            s.active_tab = s.tabs[st.min(s.tabs.len() - 1)].id.clone();
        }
        let split_id = self.fresh("x");
        let space = self
            .spaces
            .iter_mut()
            .find(|s| s.tabs.iter().any(|t| t.id == into))
            .expect("the target tab was found before the source left");
        let target = space
            .tabs
            .iter_mut()
            .find(|t| t.id == into)
            .expect("the target tab was found before the source left");
        let held = std::mem::replace(
            &mut target.root,
            Node::Pane(PaneSpec {
                id: String::new(),
                folder: PathBuf::new(),
                argv: None,
            }),
        );
        target.root = Node::Split {
            id: split_id,
            dir,
            ratio: 0.5,
            a: Box::new(held),
            b: Box::new(source.root),
        };
        target.focus = source.focus;
        space.active_tab = target.id.clone();
        self.active = Some(space.id.clone());
        Ok(())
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
    fn an_adopted_shell_gets_a_tab_without_taking_the_screen() {
        let mut l = Layout::default();
        let mine = l.new_space(dir("/work"), None, None).unwrap();
        let shown = l.active.clone();
        l.adopt("ag-1", dir("/work"), "Opened by an agent").unwrap();
        l.adopt("ag-2", dir("/other"), "Opened by an agent")
            .unwrap();
        l.adopt("ag-2", dir("/other"), "Opened by an agent")
            .unwrap();
        assert_eq!(ids(&l), [mine.id.as_str(), "ag-1", "ag-2"]);
        assert_eq!((l.spaces.len(), l.active.clone()), (2, shown));
        assert_eq!(l.spaces[0].tabs[0].focus, mine.id);
        assert_eq!(l.spaces[0].active_tab, l.spaces[0].tabs[0].id);
        l.repair();
        assert_eq!(ids(&l).len(), 3);
        assert!(l.adopt("ag-3", dir("relative"), "x").is_err());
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
    fn closing_a_pane_gives_the_keyboard_to_the_one_beside_it() {
        // [a | [b / [c | d]]]
        let mut l = Layout::default();
        let a = l.new_space(dir("/w/one"), None, None).unwrap();
        let b = l.split(&a.id, Dir::Right, None).unwrap();
        let c = l.split(&b.id, Dir::Down, None).unwrap();
        let d = l.split(&c.id, Dir::Right, None).unwrap();
        let focus = |l: &Layout| l.spaces[0].tabs[0].focus.clone();
        l.close_pane(&d.id).unwrap();
        assert_eq!(focus(&l), c.id, "not the first pane of the tab");
        l.close_pane(&c.id).unwrap();
        assert_eq!(focus(&l), b.id);
        // One that did not have the keyboard takes nothing with it.
        l.close_pane(&a.id).unwrap();
        assert_eq!(focus(&l), b.id);
    }

    #[test]
    fn closing_a_space_shows_the_one_that_takes_its_place() {
        let mut l = Layout::default();
        for name in ["/w/one", "/w/two", "/w/three"] {
            l.new_space(dir(name), None, None).unwrap();
        }
        let id = |l: &Layout, at: usize| l.spaces[at].id.clone();
        let (one, two, three) = (id(&l, 0), id(&l, 1), id(&l, 2));
        l.show_space(&two).unwrap();
        l.close_space(&two).unwrap();
        assert_eq!(l.active.as_ref(), Some(&three));
        l.close_space(&three).unwrap();
        assert_eq!(l.active.as_ref(), Some(&one), "the last one goes back");
        l.close_space(&one).unwrap();
        assert_eq!(l.active, None);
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

    /// `a` on the left, `b` over `c` on the right (b is the taller of the two).
    fn three() -> (Layout, String, String, String) {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        let b = l.split(&a.id, Dir::Right, None).unwrap();
        let c = l.split(&b.id, Dir::Down, None).unwrap();
        let inner = match &l.spaces[0].tabs[0].root {
            Node::Split { b, .. } => match &**b {
                Node::Split { id, .. } => id.clone(),
                _ => unreachable!(),
            },
            _ => unreachable!(),
        };
        l.set_ratio(&inner, 0.7).unwrap();
        (l, a.id, b.id, c.id)
    }

    #[test]
    fn the_pane_towards_a_side_is_the_one_that_touches_it() {
        let (l, a, b, c) = three();
        assert_eq!(l.pane_towards(&a, Side::Right), Some(b.clone()));
        assert_eq!(l.pane_towards(&b, Side::Left), Some(a.clone()));
        assert_eq!(l.pane_towards(&c, Side::Left), Some(a.clone()));
        assert_eq!(l.pane_towards(&b, Side::Down), Some(c.clone()));
        assert_eq!(l.pane_towards(&c, Side::Up), Some(b));
        assert_eq!(l.pane_towards(&a, Side::Left), None);
        assert_eq!(l.pane_towards(&c, Side::Down), None);
        assert_eq!(l.pane_towards(&c, Side::Right), None);
    }

    #[test]
    fn moving_a_pane_trades_places_and_keeps_the_shape_and_the_keyboard() {
        let (mut l, a, b, c) = three();
        assert!(l.move_pane(&c, Side::Up).unwrap());
        assert_eq!(ids(&l), [a.clone(), c.clone(), b.clone()]);
        assert_eq!(l.spaces[0].tabs[0].focus, c);
        // The divider stays where it was: the pane now on top is the tall one's place.
        assert!(l.move_pane(&a, Side::Right).unwrap());
        assert_eq!(ids(&l), [c.clone(), a.clone(), b.clone()]);
        // At the edge nothing moves, and that is not an error.
        assert!(!l.move_pane(&c, Side::Left).unwrap());
        assert_eq!(ids(&l), [c, a, b]);
        assert_eq!(
            l.move_pane("t99", Side::Left).unwrap_err(),
            LayoutError::Missing("t99".into())
        );
    }

    #[test]
    fn a_pane_breaks_out_into_a_terminal_of_its_own_after_the_one_it_left() {
        let (mut l, a, b, c) = three();
        let other = l.new_tab(&l.spaces[0].id.clone(), None, None).unwrap();
        l.focus(&b).unwrap();
        l.break_pane(&b).unwrap();
        let tabs = &l.spaces[0].tabs;
        assert_eq!(tabs.len(), 3);
        assert_eq!(
            tabs[0]
                .root
                .panes()
                .iter()
                .map(|p| &p.id)
                .collect::<Vec<_>>(),
            [&a, &c]
        );
        assert_eq!(tabs[0].focus, c, "the pane beside the one that left");
        assert_eq!(tabs[1].root.panes()[0].id, b);
        assert_eq!(tabs[2].root.panes()[0].id, other.id);
        assert_eq!(l.spaces[0].active_tab, tabs[1].id);
        assert_eq!(l.break_pane(&b).unwrap_err(), LayoutError::Alone(b.clone()));
        assert_eq!(l.panes().len(), 4);
    }

    #[test]
    fn a_terminal_merges_into_another_beside_or_under_it() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/w"), None, None).unwrap();
        let space = l.spaces[0].id.clone();
        let b = l.new_tab(&space, None, None).unwrap();
        let (t1, t2) = (
            l.spaces[0].tabs[0].id.clone(),
            l.spaces[0].tabs[1].id.clone(),
        );
        assert_eq!(
            l.merge_tab(&t1, &t1, Dir::Right).unwrap_err(),
            LayoutError::SameTab
        );
        assert_eq!(
            l.merge_tab("b99", &t1, Dir::Right).unwrap_err(),
            LayoutError::Missing("b99".into())
        );
        l.merge_tab(&t2, &t1, Dir::Down).unwrap();
        assert_eq!(l.spaces[0].tabs.len(), 1);
        assert_eq!(ids(&l), [a.id.clone(), b.id.clone()]);
        let tab = &l.spaces[0].tabs[0];
        assert!(matches!(tab.root, Node::Split { dir: Dir::Down, .. }));
        assert_eq!(tab.focus, b.id);
        assert_eq!(l.spaces[0].active_tab, t1);
        // The merged terminal can be taken apart again.
        l.break_pane(&b.id).unwrap();
        assert_eq!(l.spaces[0].tabs.len(), 2);
    }

    #[test]
    fn merging_across_spaces_removes_the_space_it_empties() {
        let mut l = Layout::default();
        let a = l.new_space(dir("/one"), None, None).unwrap();
        let b = l.new_space(dir("/two"), None, None).unwrap();
        let (t1, t2) = (
            l.spaces[0].tabs[0].id.clone(),
            l.spaces[1].tabs[0].id.clone(),
        );
        l.merge_tab(&t2, &t1, Dir::Right).unwrap();
        assert_eq!(l.spaces.len(), 1);
        assert_eq!(l.active.as_deref(), Some(l.spaces[0].id.as_str()));
        assert_eq!(ids(&l), [a.id, b.id.clone()]);
        // Each pane keeps the folder it started in.
        assert_eq!(l.pane(&b.id).unwrap().folder, dir("/two"));
    }

    #[test]
    fn merging_the_shown_terminal_shows_a_neighbour_in_the_space_it_left() {
        let mut l = Layout::default();
        l.new_space(dir("/w"), None, None).unwrap();
        let space = l.spaces[0].id.clone();
        l.new_tab(&space, None, None).unwrap();
        l.new_tab(&space, None, None).unwrap();
        let tabs: Vec<String> = l.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
        l.show_tab(&tabs[1]).unwrap();
        l.merge_tab(&tabs[1], &tabs[0], Dir::Right).unwrap();
        // The target is shown now; merging the other way round leaves a valid active tab too.
        assert_eq!(l.spaces[0].active_tab, tabs[0]);
        l.merge_tab(&tabs[2], &tabs[0], Dir::Right).unwrap();
        assert_eq!(l.spaces[0].tabs.len(), 1);
        let before = serde_json::to_string(&l).unwrap();
        l.repair();
        assert_eq!(serde_json::to_string(&l).unwrap(), before);
    }
}
