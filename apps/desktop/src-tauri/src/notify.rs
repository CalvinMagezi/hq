//! Tells the person an agent needs them, when the app is not in front of them. The words come from
//! `hq_desktop::terminals::notices` (an agent's name and the space's name, never what it printed).
//! In the installed app the notice is posted as HQ itself (`notify_mac`), so it carries HQ's name and
//! icon. Where that cannot work (a bare binary from `cargo run`, or macOS refusing it) it is shown
//! by `osascript`, which can only ever appear as Script Editor. Nothing leaves the computer.

#[cfg(target_os = "macos")]
#[path = "notify_mac.rs"]
mod mac;

use hq_desktop::Desktop;
use hq_desktop::approval_notices::ApprovalNotices;
#[cfg(target_os = "macos")]
use hq_desktop::approval_notices::{INBOX_PANE, ONE_PREFIX};
use hq_desktop::hub_read::HubRead;
use hq_desktop::terminals::app::App as Terminals;
use hq_desktop::terminals::notice_prefs::Permission;
use hq_desktop::terminals::notices::Notice;
use hq_desktop::workspace::View;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const EVERY: Duration = Duration::from_secs(3);
/// Approvals are looked at on every second look, so about every six seconds.
const APPROVAL_EVERY: u32 = 2;

/// Looks at the agents now and then for as long as the app runs.
pub fn watch(app: AppHandle, terminals: Arc<Terminals>) {
    #[cfg(target_os = "macos")]
    if mac::native_available() {
        let handle = app.clone();
        mac::install(move |pane| clicked(&handle, pane));
    }
    tauri::async_runtime::spawn(async move {
        let mut approvals = ApprovalNotices::default();
        let mut tick: u32 = 0;
        loop {
            tokio::time::sleep(EVERY).await;
            tick = tick.wrapping_add(1);
            // Every other look: what waits for the person in HQ itself, from this computer's own HQ.
            if tick.is_multiple_of(APPROVAL_EVERY) {
                look_at_approvals(&app, &terminals, &mut approvals).await;
            }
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
            TERMINALS_WAITING.store(found.blocked, Ordering::Relaxed);
            badge(&app);
        }
    });
}

/// Says that an approval waits for the person, as a macOS notice, when HQ's own window is not in front. The words are HQ's
/// general ones (`hq_desktop::approval_notices`); a click opens that approval in HQ. A look that fails (no local HQ, a
/// paired hub, a server that did not prove it is HQ) says nothing.
async fn look_at_approvals(
    app: &AppHandle,
    terminals: &Arc<Terminals>,
    approvals: &mut ApprovalNotices,
) {
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    let Ok(inbox) = desktop.hub_read(&HubRead::Pending).await else {
        return;
    };
    let prefs = terminals.notice_prefs();
    let focused = app
        .get_window(crate::workspace::WINDOW)
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    let round = approvals.look_now(&inbox, prefs.level, focused);
    withdraw(&round.settled);
    for notice in &round.notices {
        show(notice, prefs.sound);
    }
}

/// A click on a notice shows the pane it was about, or the terminals when it was from before.
#[cfg(target_os = "macos")]
fn clicked(app: &AppHandle, pane: Option<String>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let desktop = app.state::<Arc<Desktop>>().inner().clone();
        match pane {
            // An approval waiting in HQ: its page, or the Inbox for a group.
            Some(pane) if pane == INBOX_PANE || pane.starts_with(ONE_PREFIX) => {
                let path = match pane.strip_prefix(ONE_PREFIX) {
                    Some(id) => format!("/inbox/{id}"),
                    None => "/inbox".to_string(),
                };
                if let Err(e) = crate::workspace::show_main(&app, &desktop, &path).await {
                    eprintln!("notice: could not show the approval: {e}");
                }
            }
            Some(pane) => crate::show_pane(&app, &desktop, &pane).await,
            None => {
                if let Err(e) = crate::workspace::show_view(&app, &desktop, View::Terminals).await {
                    eprintln!("notice: could not show the terminals: {e}");
                }
            }
        }
    });
}

/// Terminals of the person's own that wait for them, and what the web app's page title says waits
/// in HQ (its Needs you). The Dock icon shows the two together.
static TERMINALS_WAITING: AtomicUsize = AtomicUsize::new(0);
static WEB_WAITING: AtomicUsize = AtomicUsize::new(0);

/// The web app's title changed: remember what it says waits, and show it.
pub fn web_waiting(app: &AppHandle, waiting: usize) {
    if WEB_WAITING.swap(waiting, Ordering::Relaxed) != waiting {
        badge(app);
        tell_sidebar(app);
    }
}

/// Tells the sidebar how many things the web app says wait (the number on its Needs you row). Also
/// answered when the page asks where things stand, since it may have started after the last change.
pub fn tell_sidebar(app: &AppHandle) {
    let _ = app.emit_to(
        crate::workspace::TERMINALS,
        "web-waiting",
        WEB_WAITING.load(Ordering::Relaxed),
    );
}

/// The Dock icon's number, none when nothing waits.
#[cfg(target_os = "macos")]
fn badge(app: &AppHandle) {
    let waiting = TERMINALS_WAITING.load(Ordering::Relaxed) + WEB_WAITING.load(Ordering::Relaxed);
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
fn badge(_app: &AppHandle) {}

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
