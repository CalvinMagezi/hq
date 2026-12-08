//! Tells the person an agent needs them, when the app is not in front of them. The words come from
//! `hq_desktop::terminals::notices` (an agent's name and the space's name, never what it printed).
//! In the installed app the notice is posted as HQ itself (`notify_mac`), so it carries HQ's name and
//! icon. Where that cannot work (a bare binary from `cargo run`, or macOS refusing it) it is shown
//! by `osascript`, which can only ever appear as Script Editor. Nothing leaves the computer.

#[cfg(target_os = "macos")]
#[path = "notify_mac.rs"]
mod mac;

use hq_desktop::terminals::app::App as Terminals;
use hq_desktop::terminals::notices::Notice;
use hq_desktop::workspace::View;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager};

const EVERY: Duration = Duration::from_secs(3);

/// Looks at the agents now and then for as long as the app runs.
pub fn watch(app: AppHandle, terminals: Arc<Terminals>) {
    #[cfg(target_os = "macos")]
    if mac::native_available() {
        mac::install();
    }
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            let watching = in_front(&app);
            let terminals = terminals.clone();
            let found = tauri::async_runtime::spawn_blocking(move || terminals.notices(watching))
                .await
                .unwrap_or_default();
            for notice in found {
                show(&notice);
            }
        }
    });
}

/// Whether the person has the terminals in front of them.
fn in_front(app: &AppHandle) -> bool {
    let focused = app
        .get_window(crate::workspace::WINDOW)
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    focused && crate::workspace::current(app) == View::Terminals
}

#[cfg(target_os = "macos")]
fn show(notice: &Notice) {
    if mac::native_available() {
        let (title, body) = (notice.title.clone(), notice.body.clone());
        mac::post(&notice.title, &notice.body, move || {
            show_with_osascript(&title, &body)
        });
    } else {
        show_with_osascript(&notice.title, &notice.body);
    }
}

#[cfg(target_os = "macos")]
fn show_with_osascript(title: &str, body: &str) {
    // The words travel as arguments, never inside the script, so no folder name can change it.
    let _ = std::process::Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
            title,
            body,
        ])
        .status();
}

#[cfg(not(target_os = "macos"))]
fn show(notice: &Notice) {
    eprintln!("notice: {} {}", notice.title, notice.body);
}
