//! A desktop mod may never take a key the window uses. `hq-mods` refuses Cmd alone outright and
//! keeps a list of the window's Shift and Option keys; this keeps that list in step with the menus.

use std::collections::BTreeSet;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every quoted accelerator in a menu source, such as `"Shift+CmdOrCtrl+T"`.
fn accelerators(text: &str) -> BTreeSet<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .filter(|s| s.contains("CmdOrCtrl+"))
        .map(str::to_string)
        .collect()
}

#[test]
fn every_window_key_with_shift_or_option_is_reserved_for_the_window() {
    let mut found = BTreeSet::new();
    for file in [
        "crates/hq-desktop/src/terminals/menu.rs",
        "crates/hq-desktop/src/menu.rs",
        "crates/hq-desktop/src/view_menu.rs",
        "apps/desktop/src-tauri/src/menu.rs",
    ] {
        let text = std::fs::read_to_string(root().join(file)).unwrap_or_default();
        found.extend(accelerators(&text));
    }
    assert!(
        found.contains("CmdOrCtrl+T"),
        "the menus were not read: {found:?}"
    );
    for acc in &found {
        let last = acc.rsplit('+').next().unwrap_or("");
        // Only a letter or digit can clash: a mod key is always one of those.
        let one_key = last.len() == 1 && last.as_bytes()[0].is_ascii_alphanumeric();
        let with_modifier = acc.contains("Shift+") || acc.contains("Alt+");
        if one_key && with_modifier {
            assert!(
                hq_mods::RESERVED.contains(&acc.as_str()),
                "{acc} is a window key a mod could take: add it to hq_mods::RESERVED"
            );
        }
    }
}

/// Two menu items with one key would leave one of them dead: the menu gives the key to whichever
/// it built last. Every key the app defines, across the HQ, Terminals and View menus.
#[test]
fn no_two_menu_items_share_a_key() {
    use hq_desktop::terminals::menu as terminals;
    let mut keys: Vec<(String, String)> = Vec::new();
    for item in hq_desktop::menu::sections()
        .into_iter()
        .flat_map(|s| s.items)
    {
        keys.push((item.accelerator.to_string(), item.id.to_string()));
    }
    for item in terminals::items() {
        keys.push((item.accelerator.to_string(), item.id.to_string()));
    }
    for item in hq_desktop::view_menu::items() {
        keys.push((item.accelerator.to_string(), item.id.to_string()));
    }
    keys.push((
        terminals::CLOSE_ACCELERATOR.into(),
        terminals::CLOSE_ID.into(),
    ));
    keys.push((
        terminals::SHOW_ACCELERATOR.into(),
        terminals::SHOW_ID.into(),
    ));
    // The system items the shell adds (Quit, Hide, Minimize, Full Screen and the Edit menu).
    for system in [
        "CmdOrCtrl+Q",
        "CmdOrCtrl+H",
        "Alt+CmdOrCtrl+H",
        "CmdOrCtrl+M",
        "Ctrl+CmdOrCtrl+F",
        "CmdOrCtrl+Z",
        "Shift+CmdOrCtrl+Z",
        "CmdOrCtrl+X",
        "CmdOrCtrl+C",
        "CmdOrCtrl+V",
        "CmdOrCtrl+A",
    ] {
        keys.push((system.into(), "system".into()));
    }
    for (i, (key, id)) in keys.iter().enumerate() {
        if id == "system" {
            continue;
        }
        for (other_key, other) in &keys[i + 1..] {
            assert!(key != other_key, "{id} and {other} both take {key}");
        }
    }
}
