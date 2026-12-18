//! The Terminals window's commands and the keys the menu bar gives them, as data. A menu item with
//! a key takes the key before the page sees it, so every Terminals key lives in the menu and the
//! window only hears which command was chosen (`terminals-command`, the id's `command` string).
//!
//! Cmd 1 to 9 pick a terminal, always. HQ's own places (Vault, Chat, Inbox) are Option Cmd 1 to 3.
//! Cmd W closes the pane while the Terminals view is showing, and the view otherwise:
//! [`for_hub_item`] says which command the HQ menu's Close becomes.

use super::layout::Side;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewTab,
    NewSpace,
    /// The tab at this position, counting from 1. 9 is the last tab, as in browsers and Terminal.
    Tab(u8),
    PrevTab,
    NextTab,
    PrevSpace,
    NextSpace,
    SplitRight,
    SplitDown,
    PrevPane,
    NextPane,
    ClosePane,
    /// Trades places with the pane on this side.
    MovePane(Side),
    /// Takes the pane out of a split terminal into a terminal of its own.
    BreakPane,
    /// Moves the shown terminal one place left or right in the strip.
    MoveTab {
        forward: bool,
    },
    /// Puts the shown terminal inside the one before it (the one after, for the first), side by side.
    MergeTab,
    RenameTab,
    RenameSpace,
    ToggleSidebar,
    /// Goes to HQ, or back to where the person was when they are already with HQ.
    ShowHq,
    /// Leaves the desk the person is at for HQ's conversation; the desk keeps working.
    StepOut,
}

impl Command {
    /// Whether the command is about the window itself, so it is done where the person is without
    /// bringing the terminals in front first.
    pub fn stays_in_view(self) -> bool {
        matches!(
            self,
            Command::ToggleSidebar | Command::ShowHq | Command::StepOut
        )
    }

    /// What the window is sent: `new_tab`, `tab:4`, `split_right` and so on.
    pub fn name(self) -> String {
        match self {
            Command::NewTab => "new_tab".into(),
            Command::NewSpace => "new_space".into(),
            Command::Tab(n) => format!("tab:{n}"),
            Command::PrevTab => "prev_tab".into(),
            Command::NextTab => "next_tab".into(),
            Command::PrevSpace => "prev_space".into(),
            Command::NextSpace => "next_space".into(),
            Command::SplitRight => "split_right".into(),
            Command::SplitDown => "split_down".into(),
            Command::PrevPane => "prev_pane".into(),
            Command::NextPane => "next_pane".into(),
            Command::ClosePane => "close_pane".into(),
            Command::MovePane(side) => format!("move_pane:{}", side_name(side)),
            Command::BreakPane => "break_pane".into(),
            Command::MoveTab { forward: true } => "move_tab_right".into(),
            Command::MoveTab { forward: false } => "move_tab_left".into(),
            Command::MergeTab => "merge_tab".into(),
            Command::RenameTab => "rename_tab".into(),
            Command::RenameSpace => "rename_space".into(),
            Command::ToggleSidebar => "toggle_sidebar".into(),
            Command::ShowHq => "show_hq".into(),
            Command::StepOut => "step_out".into(),
        }
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Left => "left",
        Side::Right => "right",
        Side::Up => "up",
        Side::Down => "down",
    }
}

/// The side a `move_pane:<side>` command names.
pub fn side_of(name: &str) -> Option<Side> {
    Some(match name {
        "left" => Side::Left,
        "right" => Side::Right,
        "up" => Side::Up,
        "down" => Side::Down,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub id: &'static str,
    pub label: &'static str,
    /// Tauri's accelerator spelling.
    pub accelerator: &'static str,
    pub command: Command,
}

/// The Terminals menu. Cmd W is not here: it is the Close item of the File menu (see
/// [`for_hub_item`]).
pub fn items() -> Vec<Item> {
    let item = |id, label, accelerator, command| Item {
        id,
        label,
        accelerator,
        command,
    };
    let mut all = vec![
        item(
            "term-new-tab",
            "New Terminal",
            "CmdOrCtrl+T",
            Command::NewTab,
        ),
        item(
            "term-new-space",
            "New Space…",
            "CmdOrCtrl+N",
            Command::NewSpace,
        ),
        item(
            "term-split-right",
            "Split Right",
            "CmdOrCtrl+D",
            Command::SplitRight,
        ),
        item(
            "term-split-down",
            "Split Down",
            "Shift+CmdOrCtrl+D",
            Command::SplitDown,
        ),
        item(
            "term-prev-tab",
            "Previous Terminal",
            "Shift+CmdOrCtrl+[",
            Command::PrevTab,
        ),
        item(
            "term-next-tab",
            "Next Terminal",
            "Shift+CmdOrCtrl+]",
            Command::NextTab,
        ),
        item(
            "term-prev-space",
            "Previous Space",
            "Alt+CmdOrCtrl+Up",
            Command::PrevSpace,
        ),
        item(
            "term-next-space",
            "Next Space",
            "Alt+CmdOrCtrl+Down",
            Command::NextSpace,
        ),
        item(
            "term-move-pane-left",
            "Move Pane Left",
            "Ctrl+CmdOrCtrl+Left",
            Command::MovePane(Side::Left),
        ),
        item(
            "term-move-pane-right",
            "Move Pane Right",
            "Ctrl+CmdOrCtrl+Right",
            Command::MovePane(Side::Right),
        ),
        item(
            "term-move-pane-up",
            "Move Pane Up",
            "Ctrl+CmdOrCtrl+Up",
            Command::MovePane(Side::Up),
        ),
        item(
            "term-move-pane-down",
            "Move Pane Down",
            "Ctrl+CmdOrCtrl+Down",
            Command::MovePane(Side::Down),
        ),
        item(
            "term-break-pane",
            "Move Pane to Its Own Terminal",
            "Shift+CmdOrCtrl+Enter",
            Command::BreakPane,
        ),
        item(
            "term-merge-tab",
            "Combine Terminal With Previous",
            "Alt+CmdOrCtrl+Enter",
            Command::MergeTab,
        ),
        item(
            "term-move-tab-left",
            "Move Terminal Left",
            "Alt+Shift+CmdOrCtrl+[",
            Command::MoveTab { forward: false },
        ),
        item(
            "term-move-tab-right",
            "Move Terminal Right",
            "Alt+Shift+CmdOrCtrl+]",
            Command::MoveTab { forward: true },
        ),
        item(
            "term-rename-tab",
            "Rename Terminal…",
            "Shift+CmdOrCtrl+R",
            Command::RenameTab,
        ),
        item(
            "term-rename-space",
            "Rename Space…",
            "Alt+CmdOrCtrl+R",
            Command::RenameSpace,
        ),
        item(
            "term-toggle-sidebar",
            "Toggle Sidebar",
            "CmdOrCtrl+B",
            Command::ToggleSidebar,
        ),
        item(
            "term-show-hq",
            "Go to HQ",
            "Alt+CmdOrCtrl+0",
            Command::ShowHq,
        ),
        item(
            "term-step-out",
            "Step Out to HQ",
            "CmdOrCtrl+Escape",
            Command::StepOut,
        ),
        item(
            "term-prev-pane",
            "Previous Pane",
            "Alt+CmdOrCtrl+Left",
            Command::PrevPane,
        ),
        item(
            "term-next-pane",
            "Next Pane",
            "Alt+CmdOrCtrl+Right",
            Command::NextPane,
        ),
    ];
    for (n, id, key) in [
        (1u8, "term-tab-1", "CmdOrCtrl+1"),
        (2, "term-tab-2", "CmdOrCtrl+2"),
        (3, "term-tab-3", "CmdOrCtrl+3"),
        (4, "term-tab-4", "CmdOrCtrl+4"),
        (5, "term-tab-5", "CmdOrCtrl+5"),
        (6, "term-tab-6", "CmdOrCtrl+6"),
        (7, "term-tab-7", "CmdOrCtrl+7"),
        (8, "term-tab-8", "CmdOrCtrl+8"),
        (9, "term-tab-9", "CmdOrCtrl+9"),
    ] {
        all.push(item(id, TAB_LABELS[n as usize - 1], key, Command::Tab(n)));
    }
    all
}

const TAB_LABELS: [&str; 9] = [
    "Terminal 1",
    "Terminal 2",
    "Terminal 3",
    "Terminal 4",
    "Terminal 5",
    "Terminal 6",
    "Terminal 7",
    "Terminal 8",
    "Last Terminal",
];

/// The item with this id.
pub fn find(id: &str) -> Option<Item> {
    items().into_iter().find(|i| i.id == id)
}

/// The command an item of the HQ menu stands for while the Terminals view is showing.
pub fn for_hub_item(id: &str) -> Option<Command> {
    match id {
        "close" => Some(Command::ClosePane),
        _ => None,
    }
}

/// The Window menu item that brings the Terminals window forward.
pub const SHOW_ID: &str = "show-terminals";
pub const SHOW_LABEL: &str = "Terminals";
pub const SHOW_ACCELERATOR: &str = "Shift+CmdOrCtrl+T";

/// The menu item that replaces the system's Close Window, which would otherwise take Cmd W.
pub const CLOSE_ID: &str = "close";
pub const CLOSE_LABEL: &str = "Close";
pub const CLOSE_ACCELERATOR: &str = "CmdOrCtrl+W";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu;
    use std::collections::HashSet;

    #[test]
    fn no_key_or_id_is_shared_with_the_hq_menu_or_inside_this_one() {
        let hub: Vec<(&str, &str)> = menu::sections()
            .into_iter()
            .flat_map(|s| s.items)
            .map(|i| (i.id, i.accelerator))
            .collect();
        let mut ids: HashSet<&str> = hub.iter().map(|(i, _)| *i).collect();
        let mut keys: HashSet<&str> = hub.iter().map(|(_, k)| *k).collect();
        ids.insert(CLOSE_ID);
        keys.insert(CLOSE_ACCELERATOR);
        assert!(ids.insert(SHOW_ID) && keys.insert(SHOW_ACCELERATOR));
        for item in items() {
            assert!(ids.insert(item.id), "id {} is used twice", item.id);
            assert!(
                keys.insert(item.accelerator),
                "key {} is used twice",
                item.accelerator
            );
        }
    }

    #[test]
    fn cmd_1_to_9_all_pick_a_terminal() {
        let mut tabs: Vec<u8> = items()
            .iter()
            .filter_map(|i| match i.command {
                Command::Tab(n) => Some(n),
                _ => None,
            })
            .collect();
        tabs.sort();
        assert_eq!(tabs, (1..=9).collect::<Vec<u8>>());
    }

    #[test]
    fn a_command_is_named_the_way_the_window_reads_it() {
        assert_eq!(Command::Tab(4).name(), "tab:4");
        assert_eq!(Command::SplitDown.name(), "split_down");
        assert_eq!(Command::StepOut.name(), "step_out");
        assert_eq!(Command::MovePane(Side::Up).name(), "move_pane:up");
        assert_eq!(side_of("up"), Some(Side::Up));
        assert_eq!(side_of("sideways"), None);
        assert_eq!(Command::MoveTab { forward: false }.name(), "move_tab_left");
        assert!(Command::StepOut.stays_in_view());
        assert_eq!(find("term-new-tab").unwrap().command, Command::NewTab);
        assert_eq!(for_hub_item("close"), Some(Command::ClosePane));
        assert_eq!(for_hub_item("reload"), None);
    }
}
