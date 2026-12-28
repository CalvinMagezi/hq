//! The menu bar items for HQ's web pages, as data: which items there are, their keys, and what each
//! does. They act on the web view of the one app window.
//!
//! Inside a desktop window there are no browser tabs, so these keys are free here. A menu item
//! with a key takes the key before the page sees it, so every item does what the page's own key
//! would: it opens a place, or sends the page the same event the page's key sends. Building the real
//! menu from this model is the shell's job (`apps/desktop`); what each item may do is decided here
//! and tested.

use crate::words::word;
use crate::workspace::View;

/// What choosing an item does in the HQ window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Opens a place of the web app. Only an address `main_path_allowed` accepts.
    Go(&'static str),
    /// Sends the page a window event, the one its own key sends. Only names in `WEB_EVENTS`.
    Web(&'static str),
    /// Loads the page again and hands over to a newer build waiting in its service worker. The
    /// shell runs [`RELOAD_SCRIPT`], which works on a page of any age, even one from before this
    /// item existed.
    Reload,
}

/// The event a page that can keep its unsent text first listens for. Cancelling it means the page
/// reloads itself (`reloadForNewer` in the web app).
pub const RELOAD_EVENT: &str = "hq:reload";

/// What Reload runs in the HQ window: a fixed script, so the menu can never run anything else.
///
/// A page that knows `hq:reload` cancels it and reloads itself after writing its drafts down. An
/// older page does not listen, so the script does the same thing itself: it tells a newer service
/// worker that is waiting to take over, then reloads. Without that hand-over a plain reload keeps
/// the old worker, which may answer a slow load with the old build again.
pub const RELOAD_SCRIPT: &str = "(() => {\
  if (!window.dispatchEvent(new Event('hq:reload', { cancelable: true }))) return;\
  const reload = () => window.location.reload();\
  const sw = navigator.serviceWorker;\
  if (!sw) return reload();\
  sw.getRegistration()\
    .then((reg) => reg && reg.waiting && reg.waiting.postMessage({ type: 'SKIP_WAITING' }))\
    .catch(() => undefined)\
    .then(reload);\
})()";

/// Where a key that means something to a web page goes, given what the window shows. A menu key
/// works whatever is in front, and one that acts on a page out of sight changes what the person
/// finds there later (a search box left open, a page loaded again) and nothing they can see now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// To the web page, which is in front.
    Page,
    /// To the web page, after it is brought to the front at this place.
    Open(&'static str),
    /// To the Terminals page, as this command: the key has a meaning of its own there.
    Terminals(&'static str),
    Nothing,
}

/// Where `action` goes while `showing` is in front. A place to go to is always gone to.
pub fn route(action: Action, showing: &View) -> Route {
    match (action, showing) {
        (Action::Go(path), _) => Route::Open(path),
        (_, View::Web(_)) => Route::Page,
        // Cmd K clears a terminal, as it does in Terminal and iTerm.
        (Action::Web("hq:open-search"), View::Terminals) => Route::Terminals("clear_scrollback"),
        (Action::Web("hq:open-search" | "hq:new-chat"), _) => Route::Open("/chat"),
        (Action::Web("hq:open-quick-note"), _) => Route::Open("/notes"),
        (Action::Web(_) | Action::Reload, _) => Route::Nothing,
    }
}

/// Offers Cmd B to the web page before it folds the sidebar, and answers whether the page took it:
/// in a note it makes the selected words bold. The menu has the key first, so the page never hears
/// it any other way. Only a text field is asked.
pub const BOLD_SCRIPT: &str = "(() => {\
  const at = document.activeElement;\
  if (!at || !(at.isContentEditable || at.tagName === 'TEXTAREA')) return false;\
  return !at.dispatchEvent(new KeyboardEvent('keydown', \
    { key: 'b', code: 'KeyB', metaKey: true, bubbles: true, cancelable: true }));\
})()";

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
                    accelerator: "Alt+CmdOrCtrl+1",
                    action: Action::Go("/notes"),
                },
                Item {
                    id: "go-chat",
                    label: "hub_menu_chat",
                    accelerator: "Alt+CmdOrCtrl+2",
                    action: Action::Go("/chat"),
                },
                Item {
                    id: "go-inbox",
                    label: "hub_menu_inbox",
                    accelerator: "Alt+CmdOrCtrl+3",
                    action: Action::Go("/inbox"),
                },
                Item {
                    id: "go-screens",
                    label: "hub_menu_screens",
                    accelerator: "Alt+CmdOrCtrl+4",
                    action: Action::Go("/screen"),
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
            items: vec![
                Item {
                    id: "reload",
                    label: "hub_menu_reload",
                    accelerator: "CmdOrCtrl+R",
                    action: Action::Reload,
                },
                Item {
                    id: "pane",
                    label: "hub_menu_pane",
                    accelerator: "CmdOrCtrl+.",
                    action: Action::Web("hq:toggle-pane"),
                },
            ],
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

/// The script that sends the page one of the menu's events. `None` for any other name, so a menu item
/// can never run anything else in the window.
pub fn web_event_script(event: &str) -> Option<String> {
    WEB_EVENTS
        .contains(&event)
        .then(|| format!("window.dispatchEvent(new Event('{event}'))"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::main_path_allowed;
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn a_key_never_acts_on_a_page_out_of_sight() {
        let web = View::Web("/notes".into());
        for item in sections().into_iter().flat_map(|s| s.items) {
            let is_go = matches!(item.action, Action::Go(_));
            let expected = if is_go {
                route(item.action, &View::Hub)
            } else {
                Route::Page
            };
            assert_eq!(route(item.action, &web), expected, "{}", item.id);
            for hidden in [View::Terminals, View::Hub] {
                let to = route(item.action, &hidden);
                assert_ne!(to, Route::Page, "{} with {hidden:?} in front", item.id);
                if let Route::Open(path) = to {
                    assert!(main_path_allowed(path).is_some(), "{path}");
                }
            }
        }
    }

    #[test]
    fn the_search_key_clears_a_terminal_and_searches_everywhere_else() {
        let search = find("palette").unwrap().action;
        assert_eq!(
            route(search, &View::Terminals),
            Route::Terminals("clear_scrollback")
        );
        assert_eq!(route(search, &View::Hub), Route::Open("/chat"));
        assert_eq!(route(Action::Reload, &View::Terminals), Route::Nothing);
    }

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
    fn the_places_take_option_command_and_a_number() {
        // Cmd 1 to 9 pick a terminal (`terminals::menu`), so the places sit one modifier over.
        let key = |id: &str| find(id).unwrap().accelerator;
        assert_eq!(key("go-vault"), "Alt+CmdOrCtrl+1");
        assert_eq!(key("go-chat"), "Alt+CmdOrCtrl+2");
        assert_eq!(key("go-inbox"), "Alt+CmdOrCtrl+3");
        assert_eq!(key("go-screens"), "Alt+CmdOrCtrl+4");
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
    fn a_web_item_sends_only_an_event_the_page_listens_for() {
        for item in sections().into_iter().flat_map(|s| s.items) {
            if let Action::Web(event) = item.action {
                assert!(web_event_script(event).is_some(), "{event}");
            }
        }
        assert!(web_event_script("hq:anything-else").is_none());
        assert!(web_event_script("x');alert(1);//").is_none());
    }

    #[test]
    fn command_r_reloads() {
        assert_eq!(find("reload").unwrap().accelerator, "CmdOrCtrl+R");
        assert_eq!(find("reload").unwrap().action, Action::Reload);
    }

    #[test]
    fn reload_hands_over_to_a_waiting_worker_and_lets_a_new_page_go_first() {
        assert!(RELOAD_SCRIPT.contains(&format!("'{RELOAD_EVENT}'")));
        assert!(RELOAD_SCRIPT.contains("cancelable: true"));
        // The same message the worker in apps/hq-web/src/sw.ts acts on.
        assert!(RELOAD_SCRIPT.contains("{ type: 'SKIP_WAITING' }"));
        let sw = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/hq-web/src/sw.ts"),
        )
        .unwrap();
        assert!(sw.contains("'SKIP_WAITING'"));
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/hq-web/src");
        let version = std::fs::read_to_string(web.join("lib/version.ts")).unwrap();
        assert!(
            version.contains(&format!("MENU_RELOAD_EVENT = '{RELOAD_EVENT}'")),
            "the page names another reload event than {RELOAD_EVENT}"
        );
        let root = std::fs::read_to_string(web.join("routes/__root.tsx")).unwrap();
        assert!(
            root.contains("listenForMenuReload(window)"),
            "the page does not listen for {RELOAD_EVENT}"
        );
    }

    #[test]
    fn the_page_really_listens_for_each_event() {
        let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/hq-web/src");
        let mut all = String::new();
        for rel in [
            "components/SearchOverlay.tsx",
            "components/QuickNoteOverlay.tsx",
            "components/chat/ChatView.tsx",
            "components/chat/useChatPane.ts",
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
