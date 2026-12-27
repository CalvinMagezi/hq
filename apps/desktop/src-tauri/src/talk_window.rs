//! The talk window: a small one that stays on top while the person talks with HQ, and the commands
//! its page may call. Each is a thin call into `hq_desktop::talk`; the page is bundled with the app
//! and shows nothing from outside. Closing the window ends the talk, so the microphone is never on
//! with nothing to show for it. `docs/LIVE_TALK.md`, `docs/security/DESKTOP.md`.

use hq_desktop::Desktop;
use hq_desktop::deskbar::screen_at;
use hq_desktop::talk::{self, Act, EarsKind, LABEL, Listening, NoTalk, Push, Status, Talks};
use hq_desktop::window_place::Rect;
use std::path::Path;
use std::sync::Arc;
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

type Reply<T> = Result<T, String>;

fn shown(e: impl std::fmt::Display) -> String {
    hq_desktop::plain::words(&format!("{e:#}"))
}

/// The talks of this app, whose news goes to the talk window.
pub fn talks(dir: &Path) -> Arc<Talks> {
    let app_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let sink: talk::Sink = Arc::new(|push: Push| {
        if let Some(app) = crate::APP_HANDLE.get() {
            let _ = app.emit_to(LABEL, "talk-event", push);
        }
    });
    Arc::new(Talks::new(dir, app_dir, sink))
}

/// Shows the window, making it the first time, and loads the model so the first answer is quick.
/// The microphone stays off until its button is pressed.
pub fn open(app: &AppHandle) {
    let window = match app.get_webview_window(LABEL) {
        Some(window) => Ok(window),
        None => build(app),
    };
    let opened = window.and_then(|w| {
        w.show()?;
        w.unminimize()?;
        w.set_focus()
    });
    if let Err(e) = opened {
        eprintln!("talk: could not open the window: {e}");
        return;
    }
    let _ = app.emit_to(LABEL, "talk-event", Push::Look { look: true });
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    let talks = app.state::<Arc<Talks>>().inner().clone();
    tauri::async_runtime::spawn(async move { talks.warm(&desktop).await });
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("talk.html".into()))
        .title(hq_desktop::words::word("talk_title"))
        .inner_size(talk::SIZE.0, talk::SIZE.1)
        .min_inner_size(340.0, 360.0)
        .always_on_top(true)
        .maximizable(false)
        .visible_on_all_workspaces(true)
        .visible(false)
        .on_navigation(|url| hq_desktop::window::app_page_allowed(url.as_str()))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, event| !matches!(event, DownloadEvent::Requested { .. }))
        .build()?;
    if let Some(at) = spot(app, window.scale_factor()?) {
        window.set_size(PhysicalSize::new(at.w, at.h))?;
        window.set_position(PhysicalPosition::new(at.x, at.y))?;
    }
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            close(&handle);
        }
    });
    Ok(window)
}

/// Ends the talk, if there is one, and puts the window away for the next.
fn close(app: &AppHandle) {
    app.state::<Arc<Talks>>().act(Act::End);
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
}

/// Cmd W over the talk window closes it. False when another window has the keyboard.
pub fn close_if_in_front(app: &AppHandle) -> bool {
    let in_front = app
        .get_webview_window(LABEL)
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    if in_front {
        close(app);
    }
    in_front
}

fn spot(app: &AppHandle, scale: f64) -> Option<Rect> {
    let screens: Vec<Rect> = app
        .available_monitors()
        .ok()?
        .iter()
        .map(|m| Rect {
            x: f64::from(m.position().x),
            y: f64::from(m.position().y),
            w: f64::from(m.size().width),
            h: f64::from(m.size().height),
        })
        .collect();
    let mouse = app.cursor_position().ok()?;
    Some(talk::place_on(
        screen_at(&screens, mouse.x, mouse.y)?,
        scale,
    ))
}

/// What a talk needs and whether it is here.
#[tauri::command]
pub async fn talk_status(
    talks: State<'_, Arc<Talks>>,
    desktop: State<'_, Arc<Desktop>>,
) -> Reply<Status> {
    Ok(talks.status(&desktop).await)
}

/// Fetches the ears and the voice, or goes on where it stopped.
#[tauri::command]
pub async fn talk_fetch(talks: State<'_, Arc<Talks>>) -> Reply<()> {
    talks.fetch();
    Ok(())
}

#[tauri::command]
pub async fn talk_stop_fetching(talks: State<'_, Arc<Talks>>) -> Reply<()> {
    talks.stop_fetching();
    Ok(())
}

#[tauri::command]
pub async fn talk_choose(
    talks: State<'_, Arc<Talks>>,
    voice: i32,
    ears: EarsKind,
    listening: Listening,
) -> Reply<()> {
    talks.choose(voice, ears, listening).map_err(shown)
}

/// Lets talks on the owner's phone think with this Mac's model, or stops it.
#[tauri::command]
pub async fn talk_lend(
    talks: State<'_, Arc<Talks>>,
    desktop: State<'_, Arc<Desktop>>,
    on: bool,
) -> Reply<()> {
    talks.lend(&desktop, on).map_err(shown)
}

/// Opens the microphone and begins. An error is one of the reasons the page has words for.
#[tauri::command]
pub async fn talk_begin(
    talks: State<'_, Arc<Talks>>,
    desktop: State<'_, Arc<Desktop>>,
) -> Result<(), NoTalk> {
    talks.begin(&desktop).await
}

/// A press of one of the talk's buttons, or typed words.
#[tauri::command]
pub async fn talk_act(talks: State<'_, Arc<Talks>>, act: Act) -> Reply<bool> {
    Ok(talks.act(act))
}

/// Has HQ forget the words of the talk that just ended.
#[tauri::command]
pub async fn talk_forget(talks: State<'_, Arc<Talks>>) -> Reply<()> {
    talks.forget_last().await.map_err(shown)
}

/// Shows the main chat, or what waits for the person, in the main window.
#[tauri::command]
pub async fn talk_open_hq(
    app: AppHandle,
    desktop: State<'_, Arc<Desktop>>,
    waiting: bool,
) -> Reply<()> {
    let path = if waiting { "/inbox" } else { "/chat" };
    crate::workspace::show_main(&app, &desktop, path).await
}
