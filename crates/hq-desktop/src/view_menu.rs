//! The View menu's items for HQ's web view that the web page does not already own: a reload that
//! also clears the app's saved copy, zoom, and back and forward. As data, like `menu`, so the
//! keys and what each does are tested here and the shell only builds the menu.
//!
//! They act on the HQ web view (Chat, Needs you, Notes). While the Terminals page is in front the
//! three zoom keys change the terminals' text size instead (`Command::terminals_name`): a menu key
//! never reaches the page, so the page cannot hear them any other way.

/// What choosing an item does in the HQ web view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Reload after throwing away the page's saved copy of itself.
    HardReload,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub id: &'static str,
    pub label: &'static str,
    /// Tauri's accelerator spelling.
    pub accelerator: &'static str,
    pub command: Command,
}

/// The items, in the order they appear after Reload. None of the keys is used by another menu
/// (a test reads every menu source and checks), and Alt+Shift+Cmd R is in `hq_mods::RESERVED`.
pub fn items() -> Vec<Item> {
    let item = |id, label, accelerator, command| Item {
        id,
        label,
        accelerator,
        command,
    };
    vec![
        item(
            "view-hard-reload",
            "Reload and Clear Saved Copy",
            "Alt+Shift+CmdOrCtrl+R",
            Command::HardReload,
        ),
        item("view-zoom-in", "Zoom In", "CmdOrCtrl+=", Command::ZoomIn),
        item("view-zoom-out", "Zoom Out", "CmdOrCtrl+-", Command::ZoomOut),
        item(
            "view-zoom-reset",
            "Actual Size",
            "CmdOrCtrl+0",
            Command::ZoomReset,
        ),
        item("view-back", "Back", "CmdOrCtrl+[", Command::Back),
        item("view-forward", "Forward", "CmdOrCtrl+]", Command::Forward),
    ]
}

impl Command {
    /// What the Terminals page is told when the key is pressed while it is in front. The menu takes
    /// Cmd =, Cmd - and Cmd 0 before any page sees them, so the page's own text size can only
    /// hear them from here; the other items mean nothing to it.
    pub fn terminals_name(self) -> Option<&'static str> {
        match self {
            Command::ZoomIn => Some("zoom_in"),
            Command::ZoomOut => Some("zoom_out"),
            Command::ZoomReset => Some("zoom_reset"),
            _ => None,
        }
    }
}

pub fn find(id: &str) -> Option<Item> {
    items().into_iter().find(|i| i.id == id)
}

/// What a reload that clears the saved copy runs in the HQ view: a fixed script.
///
/// The web app keeps its own shell and files in the browser's Cache Storage and a service worker,
/// and answers a slow load from them. When that copy is stale, a plain reload can bring it back.
/// This removes the worker and every cache entry first, then reloads the way Reload does (the page
/// writes its unsent text down, or the script reloads at once on a page that does not listen).
/// Drafts, settings and the outbox live in localStorage and IndexedDB and are left alone.
pub const HARD_RELOAD_SCRIPT: &str = "(async () => {\
  try {\
    const regs = navigator.serviceWorker ? await navigator.serviceWorker.getRegistrations() : [];\
    await Promise.all(regs.map((r) => r.unregister()));\
  } catch (e) {}\
  try {\
    if (window.caches) await Promise.all((await caches.keys()).map((k) => caches.delete(k)));\
  } catch (e) {}\
  if (window.dispatchEvent(new Event('hq:reload', { cancelable: true }))) window.location.reload();\
})()";

pub const BACK_SCRIPT: &str = "window.history.back()";
pub const FORWARD_SCRIPT: &str = "window.history.forward()";

/// The smallest and largest page zoom, and the step of one key press.
pub const ZOOM_MIN: f64 = 0.5;
pub const ZOOM_MAX: f64 = 3.0;
pub const ZOOM_STEP: f64 = 0.1;

/// The zoom after one step up or down, kept on whole tenths so repeated steps never drift, and
/// inside the range. A value that is not a number (a hand-edited file) means actual size.
pub fn zoom_step(current: f64, up: bool) -> f64 {
    let current = clean_zoom(current);
    let tenths = (current * 10.0).round() + if up { 1.0 } else { -1.0 };
    clean_zoom(tenths / 10.0)
}

/// A zoom made usable: finite, inside the range, on whole hundredths.
pub fn clean_zoom(value: f64) -> f64 {
    if !value.is_finite() {
        return 1.0;
    }
    ((value.clamp(ZOOM_MIN, ZOOM_MAX)) * 100.0).round() / 100.0
}

/// What the zoom becomes for a command, or none when the command is not about zoom.
pub fn zoom_for(command: Command, current: f64) -> Option<f64> {
    match command {
        Command::ZoomIn => Some(zoom_step(current, true)),
        Command::ZoomOut => Some(zoom_step(current, false)),
        Command::ZoomReset => Some(1.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_and_keys_are_each_used_once() {
        let all = items();
        assert_eq!(
            all.iter().map(|i| i.id).collect::<HashSet<_>>().len(),
            all.len()
        );
        assert_eq!(
            all.iter()
                .map(|i| i.accelerator)
                .collect::<HashSet<_>>()
                .len(),
            all.len()
        );
    }

    #[test]
    fn only_the_zoom_keys_reach_the_terminals_page() {
        let names: Vec<_> = items()
            .iter()
            .filter_map(|i| i.command.terminals_name())
            .collect();
        assert_eq!(names, ["zoom_in", "zoom_out", "zoom_reset"]);
    }

    #[test]
    fn the_terminals_keys_stay_the_terminals() {
        // Cmd 1 to 9 pick a terminal and Shift Cmd [ ] move between them: zoom reset and back and
        // forward sit beside them without taking one.
        for item in items() {
            assert!(
                !item.accelerator.starts_with("Shift+CmdOrCtrl+"),
                "{} would be easy to mistake for a Terminals key",
                item.id
            );
        }
        assert_eq!(find("view-zoom-reset").unwrap().accelerator, "CmdOrCtrl+0");
    }

    #[test]
    fn zoom_steps_by_a_tenth_and_stays_in_range() {
        assert_eq!(zoom_step(1.0, true), 1.1);
        assert_eq!(zoom_step(1.1, true), 1.2);
        assert_eq!(zoom_step(1.0, false), 0.9);
        // Repeated steps do not drift off the tenths.
        let mut z = 1.0;
        for _ in 0..7 {
            z = zoom_step(z, true);
        }
        assert_eq!(z, 1.7);
        for _ in 0..40 {
            z = zoom_step(z, true);
        }
        assert_eq!(z, ZOOM_MAX);
        for _ in 0..60 {
            z = zoom_step(z, false);
        }
        assert_eq!(z, ZOOM_MIN);
    }

    #[test]
    fn a_bad_saved_zoom_means_actual_size() {
        assert_eq!(clean_zoom(f64::NAN), 1.0);
        assert_eq!(clean_zoom(f64::INFINITY), 1.0);
        assert_eq!(clean_zoom(0.0), ZOOM_MIN);
        assert_eq!(clean_zoom(99.0), ZOOM_MAX);
        assert_eq!(zoom_step(f64::NAN, true), 1.1);
    }

    #[test]
    fn only_the_zoom_items_change_the_zoom() {
        assert_eq!(zoom_for(Command::ZoomReset, 1.7), Some(1.0));
        assert_eq!(zoom_for(Command::ZoomIn, 1.0), Some(1.1));
        assert_eq!(zoom_for(Command::ZoomOut, 1.0), Some(0.9));
        assert_eq!(zoom_for(Command::Back, 1.0), None);
        assert_eq!(zoom_for(Command::HardReload, 1.0), None);
    }

    #[test]
    fn a_hard_reload_clears_the_worker_and_caches_and_keeps_the_drafts() {
        let s = HARD_RELOAD_SCRIPT;
        assert!(s.contains("unregister()"));
        assert!(s.contains("caches.delete"));
        // The page's drafts are written down by the same reload event Reload uses.
        assert!(s.contains("'hq:reload'"));
        assert!(!s.contains("localStorage") && !s.contains("indexedDB"));
        assert!(!s.contains("clear()"));
    }
}
