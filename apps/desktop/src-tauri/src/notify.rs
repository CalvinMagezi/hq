//! Tells the person an agent needs them, when the app is not in front of them. The words come from
//! `hq_desktop::terminals::notices` (an agent's name and the space's name, never what it printed).
//! In the installed app the notice is posted as HQ itself (`notify_mac`), so it carries HQ's name and
//! icon. Where that cannot work (a bare binary from `cargo run`, or macOS refusing it) it is shown
//! by `osascript`, which can only ever appear as Script Editor. Nothing leaves the computer.

#[cfg(target_os = "macos")]
#[path = "notify_mac.rs"]
mod mac;

use hq_desktop::Desktop;
use hq_desktop::terminals::app::App as Terminals;
use hq_desktop::terminals::notice_prefs::Permission;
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
        let handle = app.clone();
        mac::install(move |pane| clicked(&handle, pane));
    }
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            let watching = in_front(&app);
            let looking = terminals.clone();
            let found = tauri::async_runtime::spawn_blocking(move || looking.notices(watching))
                .await
                .unwrap_or_default();
            let sound = terminals.notice_prefs().sound;
            withdraw(&found.settled);
            for notice in &found.notices {
                show(notice, sound);
            }
            badge(&app, found.blocked);
        }
    });
}

/// A click on a notice shows the pane it was about, or the terminals when it was from before.
#[cfg(target_os = "macos")]
fn clicked(app: &AppHandle, pane: Option<String>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let desktop = app.state::<Arc<Desktop>>().inner().clone();
        match pane {
            Some(pane) => crate::show_pane(&app, &desktop, &pane).await,
            None => {
                if let Err(e) = crate::workspace::show_view(&app, &desktop, View::Terminals).await {
                    eprintln!("notice: could not show the terminals: {e}");
                }
            }
        }
    });
}

/// The Dock icon's number: the terminals waiting for the person, none when none do.
#[cfg(target_os = "macos")]
fn badge(app: &AppHandle, waiting: usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SHOWN: AtomicUsize = AtomicUsize::new(usize::MAX);
    if SHOWN.swap(waiting, Ordering::Relaxed) == waiting {
        return;
    }
    let _ = app.run_on_main_thread(move || {
        if let Some(mtm) = objc2::MainThreadMarker::new() {
            mac::set_badge(mtm, waiting);
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn badge(_app: &AppHandle, _waiting: usize) {}

/// Takes notices that no longer need saying off the screen.
fn withdraw(ids: &[String]) {
    #[cfg(target_os = "macos")]
    if mac::native_available() {
        mac::withdraw(ids);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = ids;
}

/// What macOS says about showing notices. Asks again first, so the answer is fresh a moment later.
#[cfg(target_os = "macos")]
pub async fn permission() -> Permission {
    if !mac::native_available() {
        return Permission::Bare;
    }
    mac::refresh_permission();
    tokio::time::sleep(Duration::from_millis(200)).await;
    match mac::permission() {
        mac::Permission::Unknown => Permission::Unknown,
        mac::Permission::NotAsked => Permission::NotAsked,
        mac::Permission::Denied => Permission::Denied,
        mac::Permission::Allowed => Permission::Allowed,
    }
}

#[cfg(not(target_os = "macos"))]
pub async fn permission() -> Permission {
    Permission::Unknown
}

/// Opens System Settings at the Notifications list, where the person can allow HQ.
pub fn open_settings() {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.Notifications-Settings.extension")
        .status();
}

/// Whether the person has the terminals in front of them.
fn in_front(app: &AppHandle) -> bool {
    let focused = app
        .get_window(crate::workspace::WINDOW)
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    focused && crate::workspace::current(app) == View::Terminals
}

#[cfg(target_os = "macos")]
fn show(notice: &Notice, sound: bool) {
    if mac::native_available() {
        let (title, body) = (notice.title.clone(), notice.body.clone());
        mac::post(
            &notice.id,
            notice.pane.as_deref(),
            &notice.title,
            &notice.body,
            sound,
            move || show_with_osascript(&title, &body),
        );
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
fn show(notice: &Notice, _sound: bool) {
    eprintln!("notice: {} {}", notice.title, notice.body);
}
