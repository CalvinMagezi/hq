//! Tells the person an agent needs them, when the app is not in front of them. The words come from
//! `hq_desktop::terminals::notices` (an agent's name and the space's name, never what it printed).
//! In the installed app the notice is posted as HQ itself (`notify_mac`), so it carries HQ's name and
//! icon. Where that cannot work (a bare binary from `cargo run`, or macOS refusing it) it is shown
//! by `osascript`, which can only ever appear as Script Editor, with no buttons. What waits in HQ
//! also goes to the menu bar (`tray.rs`), from this computer's HQ or a paired hub.

#[cfg(target_os = "macos")]
#[path = "notify_mac.rs"]
mod mac;

use hq_desktop::Desktop;
use hq_desktop::approval_notices::{ApprovalNotices, Buttons};
#[cfg(target_os = "macos")]
use hq_desktop::approval_notices::{INBOX_PANE, ONE_PREFIX};
use hq_desktop::terminals::app::App as Terminals;
use hq_desktop::terminals::notice_prefs::Permission;
use hq_desktop::terminals::notices::Notice;
#[cfg(target_os = "macos")]
use hq_desktop::waiting::Answer;
use hq_desktop::waiting::tray_rows;
#[cfg(target_os = "macos")]
use hq_desktop::words::word;
use hq_desktop::workspace::View;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;

const EVERY: Duration = Duration::from_secs(3);
/// How often this computer's own HQ is asked what waits.
const WAITING_EVERY: Duration = Duration::from_secs(6);
/// A paired hub says when something changes (`follow_hub`), so it is only asked this often.
const HUB_WAITING_EVERY: Duration = Duration::from_secs(30);
/// Long enough for the window to have opened the page it shows first.
const AFTER_LAUNCH: Duration = Duration::from_secs(5);

/// Looks at the agents now and then for as long as the app runs.
pub fn watch(app: AppHandle, terminals: Arc<Terminals>) {
    #[cfg(target_os = "macos")]
    if mac::native_available() {
        let handle = app.clone();
        mac::install(
            move |pane, answer| clicked(&handle, pane, answer),
            [word("inbox_allow"), word("notice_action_decline")],
        );
    }
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    let changed = Arc::new(Notify::new());
    tauri::async_runtime::spawn(desktop.clone().follow_hub(changed.clone()));
    tauri::async_runtime::spawn(watch_waiting(
        app.clone(),
        desktop,
        terminals.clone(),
        changed,
    ));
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
            TERMINALS_WAITING.store(found.blocked, Ordering::Relaxed);
            badge(&app);
        }
    });
}

/// Says what waits for the person in HQ: a notice for what is new while HQ's window is not in
/// front (`hq_desktop::approval_notices`), and the menu bar's list. A look that fails (no HQ, no
/// sign-in yet, a server that did not prove it is HQ) says nothing and leaves the last list.
async fn watch_waiting(
    app: AppHandle,
    desktop: Arc<Desktop>,
    terminals: Arc<Terminals>,
    changed: Arc<Notify>,
) {
    let mut approvals = ApprovalNotices::default();
    tokio::time::sleep(AFTER_LAUNCH).await;
    loop {
        let on_hub = desktop.waits_on_a_hub();
        // The hub's sign-in comes from the web page, so make the page even before it is opened.
        if on_hub
            && desktop.hub_session().token().is_none()
            && let Err(e) = crate::workspace::preload_main(&app, &desktop).await
        {
            eprintln!("could not load HQ's page for the hub: {e}");
        }
        if let Ok(inbox) = desktop.waiting_list().await {
            let prefs = terminals.notice_prefs();
            let focused = app
                .get_window(crate::workspace::WINDOW)
                .is_some_and(|w| w.is_focused().unwrap_or(false));
            let round = approvals.look_now(&inbox, prefs.level, focused);
            withdraw(&round.settled);
            for notice in &round.notices {
                let buttons = round.buttons.iter().find(|b| b.0 == notice.id);
                show_with(notice, prefs.sound, buttons.map(|b| b.1));
            }
            let rows = tray_rows(&inbox);
            // With no web page open there is no title to count from.
            if app.get_webview(crate::workspace::MAIN).is_none() {
                web_waiting(&app, rows.len());
            }
            if rows.is_empty() {
                crate::deskbar::unpeek(&app);
            } else if !round.notices.is_empty() && desktop.settings().bar_on_wait {
                crate::deskbar::peek(&app, &desktop).await;
            }
            crate::tray::show(&app, &rows, desktop.settings().bar_on_wait);
        }
        let every = if on_hub {
            HUB_WAITING_EVERY
        } else {
            WAITING_EVERY
        };
        let _ = tokio::time::timeout(every, changed.notified()).await;
    }
}

/// A click on a notice shows the pane it was about, or the terminals when it was from before. A
/// press of Allow or Decline answers the one item the notice named.
#[cfg(target_os = "macos")]
fn clicked(app: &AppHandle, pane: Option<String>, answer: Option<Answer>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let desktop = app.state::<Arc<Desktop>>().inner().clone();
        if let Some(answer) = answer {
            let item = pane.as_deref().and_then(|p| p.strip_prefix(ONE_PREFIX));
            let Some(item) = item else {
                // A notice from before the app last started: show what waits, answer nothing.
                show_inbox(&app, &desktop, "/inbox").await;
                return;
            };
            if let Err(e) = desktop.answer_waiting(item, answer).await {
                eprintln!("notice: the answer did not go through: {e:#}");
                let failed = Notice {
                    title: word("hub_wait_failed"),
                    body: word("hub_wait_open"),
                    pane: Some(format!("{ONE_PREFIX}{item}")),
                    id: format!("answer-failed:{item}"),
                };
                show_with(&failed, false, None);
            }
            return;
        }
        match pane {
            // Something waiting in HQ: its page, or the Inbox for a group.
            Some(pane) if pane == INBOX_PANE || pane.starts_with(ONE_PREFIX) => {
                let path = match pane.strip_prefix(ONE_PREFIX) {
                    Some(id) => format!("/inbox/{id}"),
                    None => "/inbox".to_string(),
                };
                show_inbox(&app, &desktop, &path).await;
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

#[cfg(target_os = "macos")]
async fn show_inbox(app: &AppHandle, desktop: &Desktop, path: &str) {
    if let Err(e) = crate::workspace::show_main(app, desktop, path).await {
        eprintln!("notice: could not show what waits: {e}");
    }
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

fn show(notice: &Notice, sound: bool) {
    show_with(notice, sound, None);
}

#[cfg(target_os = "macos")]
fn show_with(notice: &Notice, sound: bool, buttons: Option<Buttons>) {
    if mac::native_available() {
        let (title, body) = (notice.title.clone(), notice.body.clone());
        mac::post(
            &notice.id,
            notice.pane.as_deref(),
            (&notice.title, &notice.body),
            sound,
            buttons,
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
fn show_with(notice: &Notice, _sound: bool, _buttons: Option<Buttons>) {
    eprintln!("notice: {} {}", notice.title, notice.body);
}
