//! The menu bar of the HQ window, as data: which items it has, their keys, and what each does.
//!
//! Inside a desktop window there are no browser tabs, so Cmd 1, 2 and 3 are free here. A menu item
//! with a key takes the key before the page sees it, so every item does what the page's own key
//! would: it opens a place, or sends the page the same event the page's key sends. Building the real
//! menu from this model is the shell's job (`apps/desktop`); what each item may do is decided here
//! and tested.

use crate::words::word;

/// What choosing an item does in the HQ window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Opens a place of the web app. Only an address `main_path_allowed` accepts.
    Go(&'static str),
    /// Sends the page a window event, the one its own key sends. Only names in `WEB_EVENTS`.
    Web(&'static str),
}

/// The events the page listens for on behalf of the menu.
pub const WEB_EVENTS: [&str; 4] = [
    "hq:open-search",
    "hq:open-quick-note",
    "hq:new-chat",
    "hq:toggle-pane",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub id: &'static str,
    /// The catalogue key of the item's name.
    pub label: &'static str,
    /// In Tauri's accelerator spelling, so one string serves the menu.
    pub accelerator: &'static str,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The catalogue key of the menu's name.
    pub title: &'static str,
    pub items: Vec<Item>,
}

/// The menus after the app's own, in order. Every item is also in the palette.
pub fn sections() -> Vec<Section> {
    vec![
        Section {
            title: "hub_menu_file",
            items: vec![
                Item {
                    id: "new-note",
                    label: "hub_menu_new_note",
                    accelerator: "Alt+CmdOrCtrl+N",
                    action: Action::Web("hq:open-quick-note"),
                },
                Item {
                    id: "new-chat",
                    label: "hub_menu_new_chat",
                    accelerator: "Shift+CmdOrCtrl+O",
                    action: Action::Web("hq:new-chat"),
                },
            ],
        },
        Section {
            title: "hub_menu_go",
            items: vec![
                Item {
                    id: "go-vault",
                    label: "hub_menu_vault",
                    accelerator: "CmdOrCtrl+1",
                    action: Action::Go("/notes"),
                },
                Item {
                    id: "go-chat",
                    label: "hub_menu_chat",
                    accelerator: "CmdOrCtrl+2",
                    action: Action::Go("/chat"),
                },
                Item {
                    id: "go-inbox",
                    label: "hub_menu_inbox",
                    accelerator: "CmdOrCtrl+3",
                    action: Action::Go("/inbox"),
                },
                Item {
                    id: "palette",
                    label: "hub_menu_palette",
                    accelerator: "CmdOrCtrl+K",
                    action: Action::Web("hq:open-search"),
                },
            ],
        },
        Section {
            title: "hub_menu_view",
            items: vec![Item {
                id: "pane",
                label: "hub_menu_pane",
                accelerator: "CmdOrCtrl+.",
                action: Action::Web("hq:toggle-pane"),
            }],
        },
    ]
}

/// The name of an item or menu, from the shared catalogue.
pub fn name(key: &str) -> String {
    word(key)
}

/// The item with this id, for the shell's menu handler.
pub fn find(id: &str) -> Option<Item> {
    sections()
        .into_iter()
        .flat_map(|s| s.items)
        .find(|i| i.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::main_path_allowed;
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn every_place_an_item_opens_is_one_the_window_allows() {
        for item in sections().into_iter().flat_map(|s| s.items) {
            if let Action::Go(path) = item.action {
                assert!(
                    main_path_allowed(path).is_some(),
                    "{} opens {path}",
                    item.id
                );
            }
        }
    }

    #[test]
    fn ids_and_keys_are_each_used_once() {
        let items: Vec<Item> = sections().into_iter().flat_map(|s| s.items).collect();
        assert_eq!(
            items.iter().map(|i| i.id).collect::<HashSet<_>>().len(),
            items.len()
        );
        assert_eq!(
            items
                .iter()
                .map(|i| i.accelerator)
                .collect::<HashSet<_>>()
                .len(),
            items.len()
        );
    }

    #[test]
    fn the_three_places_take_command_1_2_and_3() {
        let key = |id: &str| find(id).unwrap().accelerator;
        assert_eq!(key("go-vault"), "CmdOrCtrl+1");
        assert_eq!(key("go-chat"), "CmdOrCtrl+2");
        assert_eq!(key("go-inbox"), "CmdOrCtrl+3");
    }

    #[test]
    fn every_name_is_in_the_catalogue() {
        for section in sections() {
            assert!(!name(section.title).is_empty());
            for item in section.items {
                assert!(!name(item.label).is_empty(), "{}", item.id);
            }
        }
    }

    #[test]
    fn the_page_really_listens_for_each_event() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/hq-web/src");
        let mut all = String::new();
        for rel in [
            "components/SearchOverlay.tsx",
            "components/QuickNoteOverlay.tsx",
            "components/chat/ChatView.tsx",
        ] {
            all.push_str(&std::fs::read_to_string(web.join(rel)).unwrap_or_default());
        }
        for event in WEB_EVENTS {
            assert!(
                all.contains(&format!("'{event}'")),
                "no listener for {event}"
            );
        }
    }
}
