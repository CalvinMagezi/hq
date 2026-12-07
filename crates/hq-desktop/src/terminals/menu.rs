//! The Terminals window's commands and the keys the menu bar gives them, as data. A menu item with
//! a key takes the key before the page sees it, so every Terminals key lives in the menu and the
//! window only hears which command was chosen (`terminals-command`, the id's `command` string).
//!
//! Cmd 1, 2 and 3 already open the HQ window's Vault, Chat and Inbox, and Cmd W closes a window.
//! While the Terminals window has the keyboard those three keys mean tabs 1 to 3 and Cmd W closes
//! the pane: [`for_hub_item`] says which command each of them becomes there.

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
}

impl Command {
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
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub id: &'static str,
    pub label: &'static str,
    /// Tauri's accelerator spelling.
    pub accelerator: &'static str,
    pub command: Command,
}

/// The Terminals menu. Cmd 1 to 3 and Cmd W are not here: they belong to the HQ menu and are
/// redirected (see [`for_hub_item`]).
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
        (4u8, "term-tab-4", "CmdOrCtrl+4"),
        (5, "term-tab-5", "CmdOrCtrl+5"),
        (6, "term-tab-6", "CmdOrCtrl+6"),
        (7, "term-tab-7", "CmdOrCtrl+7"),
        (8, "term-tab-8", "CmdOrCtrl+8"),
        (9, "term-tab-9", "CmdOrCtrl+9"),
    ] {
        all.push(item(id, TAB_LABELS[n as usize - 4], key, Command::Tab(n)));
    }
    all
}

const TAB_LABELS: [&str; 6] = [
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

/// The command a key of the HQ menu stands for while the Terminals window has the keyboard.
pub fn for_hub_item(id: &str) -> Option<Command> {
    match id {
        "go-vault" => Some(Command::Tab(1)),
        "go-chat" => Some(Command::Tab(2)),
        "go-inbox" => Some(Command::Tab(3)),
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
        let mut tabs: Vec<u8> = ["go-vault", "go-chat", "go-inbox"]
            .iter()
            .filter_map(|id| for_hub_item(id))
            .filter_map(|c| match c {
                Command::Tab(n) => Some(n),
                _ => None,
            })
            .collect();
        tabs.extend(items().iter().filter_map(|i| match i.command {
            Command::Tab(n) => Some(n),
            _ => None,
        }));
        tabs.sort();
        assert_eq!(tabs, (1..=9).collect::<Vec<u8>>());
    }

    #[test]
    fn the_hq_keys_follow_the_hub_menu_ids() {
        // If the HQ menu renames an item, the redirect must follow.
        for id in ["go-vault", "go-chat", "go-inbox"] {
            assert!(menu::find(id).is_some(), "{id} is gone from the HQ menu");
        }
    }

    #[test]
    fn a_command_is_named_the_way_the_window_reads_it() {
        assert_eq!(Command::Tab(4).name(), "tab:4");
        assert_eq!(Command::SplitDown.name(), "split_down");
        assert_eq!(find("term-new-tab").unwrap().command, Command::NewTab);
        assert_eq!(for_hub_item("close"), Some(Command::ClosePane));
        assert_eq!(for_hub_item("reload"), None);
    }
}
