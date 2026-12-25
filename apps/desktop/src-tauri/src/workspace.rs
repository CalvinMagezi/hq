//! The one app window. It holds three web views: the Terminals page (always, filling the window,
//! with the sidebar), the control page and HQ's web app. The last two are made when first shown and
//! sit on top of the stage, the part right of the sidebar, one at a time. Each view keeps the rules
//! it had as a window of its own: the app's pages may only show app pages and can call only their
//! own commands, and the web app may only show the proxy's origin and can call nothing.

use hq_desktop::Desktop;
use hq_desktop::window_place::{self as place, Place, Rect};
use hq_desktop::workspace::{self as model, View};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::webview::{DownloadEvent, NewWindowResponse, PageLoadEvent, Webview, WebviewBuilder};
use tauri::window::WindowBuilder;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, Window};

pub const WINDOW: &str = "workspace";
pub const CONTROL: &str = "control";
pub const MAIN: &str = "hq";
pub const TERMINALS: &str = "terminals";
const SIZE: (f64, f64) = (1280.0, 800.0);
const MIN: (f64, f64) = (760.0, 480.0);

/// Which view the stage shows now.
pub struct Current(pub Mutex<View>);

impl Default for Current {
    fn default() -> Self {
        Self(Mutex::new(View::Terminals))
    }
}

pub fn current(app: &AppHandle) -> View {
    app.state::<Current>().0.lock().unwrap().clone()
}

/// How wide the sidebar is now, which is where the covering views start. The Terminals page owns
/// the sidebar and tells the shell when the person drags or collapses it.
pub struct Sidebar(pub Mutex<f64>);

impl Default for Sidebar {
    fn default() -> Self {
        Self(Mutex::new(model::SIDEBAR))
    }
}

fn sidebar(app: &AppHandle) -> f64 {
    *app.state::<Sidebar>().0.lock().unwrap()
}

/// Takes the sidebar to `width` (made usable first) and moves the covering views to match. Returns
/// the width that was used.
pub fn set_sidebar(app: &AppHandle, width: f64) -> f64 {
    let width = model::clamp_sidebar(width);
    *app.state::<Sidebar>().0.lock().unwrap() = width;
    lay_out(app);
    width
}

fn window(app: &AppHandle) -> Option<Window> {
    app.get_window(WINDOW)
}

/// Makes the window and its Terminals page, or brings the window forward when it is open.
pub fn build(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = window(app) {
        return bring_forward(&window);
    }
    // It opens where it was: size, place, full screen or zoomed (`window_place`).
    let saved = place::load(&place_file());
    let builder = WindowBuilder::new(app, WINDOW)
        .title(model::TITLE)
        .min_inner_size(MIN.0, MIN.1);
    let builder = match saved.frame.and_then(|f| place::fit(f, &screens(app), MIN)) {
        Some(r) => builder.inner_size(r.w, r.h).position(r.x, r.y),
        None => builder.inner_size(SIZE.0, SIZE.1).center(),
    };
    let window = builder.build()?;
    if saved.maximized {
        let _ = window.maximize();
    }
    if saved.fullscreen {
        let _ = window.set_fullscreen(true);
    }
    let size = logical_size(&window)?;
    window.add_child(
        WebviewBuilder::new(TERMINALS, WebviewUrl::App("terminals.html".into()))
            .auto_resize()
            .on_navigation(|url| hq_desktop::window::app_page_allowed(url.as_str()))
            .on_new_window(|_, _| NewWindowResponse::Deny),
        LogicalPosition::new(0.0, 0.0),
        size,
    )?;
    *app.state::<Current>().0.lock().unwrap() = View::Terminals;
    Ok(())
}

pub fn bring_forward(window: &Window) -> tauri::Result<()> {
    window.unminimize()?;
    window.show()?;
    window.set_focus()
}

fn logical_size(window: &Window) -> tauri::Result<LogicalSize<f64>> {
    let scale = window.scale_factor()?;
    Ok(window.inner_size()?.to_logical(scale))
}

/// Puts the two covering views where the stage is. Called when the window changes size and
/// whenever a view is made or shown.
pub fn lay_out(app: &AppHandle) {
    let Some(window) = window(app) else { return };
    let Ok(size) = logical_size(&window) else {
        return;
    };
    let r = model::stage(sidebar(app), size.width, size.height);
    for label in [CONTROL, MAIN] {
        if let Some(view) = app.get_webview(label) {
            let _ = view.set_position(LogicalPosition::new(r.x, r.y));
            let _ = view.set_size(LogicalSize::new(r.w, r.h));
        }
    }
}

fn overlay(app: &AppHandle, label: &str) -> Option<Webview> {
    app.get_webview(label)
}

/// How many times a view was asked for, so a slow one can tell that it is no longer the last.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// Shows one view of the stage and hides the other covering view. Opens the window first when it
/// is closed. A web page the app does not allow, and a proxy that is not up, come back as text.
pub async fn show_view(app: &AppHandle, desktop: &Desktop, view: View) -> Result<(), String> {
    let asked = ASKED.fetch_add(1, Ordering::SeqCst) + 1;
    if window(app).is_none() {
        build(app).map_err(|e| e.to_string())?;
    }
    let window = window(app).ok_or("the window did not open")?;
    bring_forward(&window).map_err(|e| e.to_string())?;
    match &view {
        View::Terminals => {
            for label in [CONTROL, MAIN] {
                if let Some(v) = overlay(app, label) {
                    let _ = v.hide();
                }
            }
            if let Some(v) = app.get_webview(TERMINALS) {
                let _ = v.set_focus();
            }
        }
        View::Hub => {
            if overlay(app, CONTROL).is_none() {
                build_control(app, &window).map_err(|e| e.to_string())?;
            }
            reveal(app, CONTROL, MAIN);
        }
        View::Web(path) => {
            // A view just made is still blank; it reveals itself once its page has loaded.
            let page = show_main_page(app, &window, desktop, path).await?;
            // HQ can take a moment to answer. Somewhere else was asked for meanwhile: the page stays
            // out of sight, ready, instead of covering what the person went to.
            if ASKED.load(Ordering::SeqCst) != asked {
                keep_main_behind(app, &window);
                return Ok(());
            }
            if page == MainView::Ready {
                reveal(app, MAIN, CONTROL);
            }
        }
    }
    *app.state::<Current>().0.lock().unwrap() = view.clone();
    let _ = app.emit_to(TERMINALS, "view-changed", view.name());
    remember_view(&view);
    Ok(())
}

/// `~/.hq/desktop/window.json`.
fn place_file() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    place::path(&home.join(".hq").join("desktop"))
}

/// The screens attached now, in logical pixels.
fn screens(app: &AppHandle) -> Vec<Rect> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let scale = m.scale_factor();
            let at = m.position().to_logical::<f64>(scale);
            let size = m.size().to_logical::<f64>(scale);
            Rect {
                x: at.x,
                y: at.y,
                w: size.width,
                h: size.height,
            }
        })
        .collect()
}

fn update_place(change: impl FnOnce(&mut Place)) {
    let file = place_file();
    let mut saved = place::load(&file);
    change(&mut saved);
    if let Err(e) = place::save(&file, &saved) {
        eprintln!("could not keep the window's place: {e}");
    }
}

fn remember_view(view: &View) {
    let name = view.name();
    update_place(|p| p.view = Some(name));
}

/// The page that covered the stage when the app last closed, when it was not the Terminals page.
pub fn saved_view() -> Option<View> {
    let name = place::load(&place_file()).view?;
    View::parse(&name).filter(|v| *v != View::Terminals)
}

/// Bumped by every move or resize, so only the last of a drag is written.
static PLACE_CHANGES: AtomicU64 = AtomicU64::new(0);

/// Keeps the window's place, half a second after it stops moving. Full screen and zoom are kept
/// as flags; the frame stays the last ordinary one, so leaving full screen goes back there.
pub fn remember_place(app: &AppHandle) {
    let n = PLACE_CHANGES.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if PLACE_CHANGES.load(Ordering::SeqCst) != n {
            return;
        }
        let Some(w) = window(&app) else { return };
        if w.is_minimized().unwrap_or(false) {
            return;
        }
        let fullscreen = w.is_fullscreen().unwrap_or(false);
        let maximized = w.is_maximized().unwrap_or(false);
        let frame = (!fullscreen && !maximized)
            .then(|| {
                let scale = w.scale_factor().ok()?;
                let at = w.outer_position().ok()?.to_logical::<f64>(scale);
                let size = w.inner_size().ok()?.to_logical::<f64>(scale);
                Some(Rect {
                    x: at.x,
                    y: at.y,
                    w: size.width,
                    h: size.height,
                })
            })
            .flatten();
        update_place(|p| {
            p.fullscreen = fullscreen;
            p.maximized = maximized;
            if frame.is_some() {
                p.frame = frame;
            }
        });
    });
}

/// macOS ended a view's page process (it does so when memory runs out), which leaves the view blank.
/// Loads it again; the shells and HQ itself never noticed.
#[cfg(target_os = "macos")]
pub fn revive(view: &Webview) {
    static REVIVALS: Mutex<Option<model::Revivals>> = Mutex::new(None);
    let label = view.label();
    let may = REVIVALS.lock().is_ok_and(|mut kept| {
        kept.get_or_insert_default()
            .allow(label, std::time::Instant::now())
    });
    if !may {
        eprintln!("the {label} page keeps ending; not loading it again");
        return;
    }
    if let Err(e) = view.reload() {
        eprintln!("could not load the {label} page again: {e}");
    }
}

/// Gives the keyboard to the view that is in front, for when the window becomes active again.
pub fn refocus(app: &AppHandle) {
    let label = match current(app) {
        View::Terminals => TERMINALS,
        View::Hub => CONTROL,
        View::Web(_) => MAIN,
    };
    if let Some(view) = app.get_webview(label) {
        let _ = view.set_focus();
    }
}

/// Shows `label` over the stage, hides `other`, and gives the keyboard to what is shown.
fn reveal(app: &AppHandle, label: &str, other: &str) {
    lay_out(app);
    if let Some(v) = overlay(app, other) {
        let _ = v.hide();
    }
    if let Some(v) = overlay(app, label) {
        let _ = v.show();
        let _ = v.set_focus();
    }
}

fn build_control(app: &AppHandle, window: &Window) -> tauri::Result<()> {
    let size = logical_size(window)?;
    let r = model::stage(sidebar(app), size.width, size.height);
    window.add_child(
        WebviewBuilder::new(CONTROL, WebviewUrl::App("index.html".into()))
            .on_navigation(|url| hq_desktop::window::app_page_allowed(url.as_str()))
            .on_new_window(|_, _| NewWindowResponse::Deny),
        LogicalPosition::new(r.x, r.y),
        LogicalSize::new(r.w, r.h),
    )?;
    Ok(())
}

/// The page zoom the HQ web view is kept at, from the saved place.
pub fn main_zoom() -> f64 {
    place::load(&place_file())
        .zoom
        .map_or(1.0, hq_desktop::view_menu::clean_zoom)
}

/// Zooms the HQ web view one step (or back to actual size) and keeps it for the next start.
pub fn zoom_main(app: &AppHandle, command: hq_desktop::view_menu::Command) {
    let Some(next) = hq_desktop::view_menu::zoom_for(command, main_zoom()) else {
        return;
    };
    if let Some(view) = app.get_webview(MAIN)
        && view.set_zoom(next).is_ok()
    {
        update_place(|p| p.zoom = (next != 1.0).then_some(next));
    }
}

/// Makes HQ's web view out of sight when it is not there yet, so a paired hub's sign-in is known
/// before the person opens a page. Does nothing while the window is closed.
pub async fn preload_main(app: &AppHandle, desktop: &Desktop) -> Result<(), String> {
    let Some(window) = window(app) else {
        return Ok(());
    };
    if overlay(app, MAIN).is_some() {
        return Ok(());
    }
    show_main_page(app, &window, desktop, "/").await?;
    keep_main_behind(app, &window);
    Ok(())
}

/// Hides HQ's web view when another view is in front: a view just made is shown at once and takes
/// the keyboard.
fn keep_main_behind(app: &AppHandle, window: &Window) {
    if !matches!(current(app), View::Web(_))
        && let Some(view) = overlay(app, MAIN)
    {
        let _ = view.hide();
        if window.is_focused().unwrap_or(false) {
            refocus(app);
        }
    }
}

/// Shows HQ's web app at one page, or brings its view forward and takes it there.
pub async fn show_main(app: &AppHandle, desktop: &Desktop, path: &str) -> Result<(), String> {
    let path =
        hq_desktop::window::main_path_allowed(path).ok_or("that page is not one HQ opens")?;
    show_view(app, desktop, View::Web(path)).await
}

/// The web page moved by itself to `path`'s place: the stage still shows the web view, so only what
/// the shell says is in front changes, and the sidebar is told. Nothing moves and nothing is kept
/// for the next start (that is for a place the person chose). Does nothing when the web view is not
/// the one in front, or the page is still inside the place the shell last named.
fn follow_page(app: &AppHandle, path: &str) {
    {
        let current = app.state::<Current>();
        let mut shown = current.0.lock().unwrap();
        let View::Web(now) = &*shown else {
            return;
        };
        if hq_desktop::window::same_page(now, path) {
            return;
        }
        *shown = View::Web(path.to_string());
    }
    let _ = app.emit_to(TERMINALS, "view-changed", format!("web:{path}"));
}

/// Takes the web view to `path` inside the page it already shows. False when it shows anything
/// else, which only a fresh load can fix.
fn move_within(view: &Webview, origin: &str, path: &str) -> bool {
    let showing_hq = view
        .url()
        .is_ok_and(|u| hq_desktop::window::main_page_allowed(u.as_str(), origin));
    showing_hq
        && hq_desktop::window::move_script(path).is_some_and(|script| view.eval(script).is_ok())
}

#[derive(PartialEq)]
enum MainView {
    Ready,
    Loading,
}

async fn show_main_page(
    app: &AppHandle,
    window: &Window,
    desktop: &Desktop,
    path: &str,
) -> Result<MainView, String> {
    let origin = desktop
        .proxy_origin()
        .await
        .map_err(|e| hq_desktop::plain::words(&format!("{e:#}")))?;
    if let Some(view) = overlay(app, MAIN) {
        if path != "/" && !move_within(&view, &origin, path) {
            let url = desktop
                .main_window_url_at(path)
                .await
                .map_err(|e| hq_desktop::plain::words(&format!("{e:#}")))?;
            let parsed: tauri::Url = url
                .parse()
                .map_err(|_| "the proxy address is not a URL".to_string())?;
            view.navigate(parsed).map_err(|e| e.to_string())?;
        }
        return Ok(MainView::Ready);
    }
    let url = desktop
        .main_window_url_at(path)
        .await
        .map_err(|e| hq_desktop::plain::words(&format!("{e:#}")))?;
    let parsed: tauri::Url = url
        .parse()
        .map_err(|_| "the proxy address is not a URL".to_string())?;
    let download_origin = origin.clone();
    let link_key = hq_desktop::outside_links::key();
    let pending = Arc::new(hq_desktop::downloads::PendingDownloads::default());
    let saved_files = pending.clone();
    let size = logical_size(window).map_err(|e| e.to_string())?;
    let r = model::stage(sidebar(app), size.width, size.height);
    let loaded = app.clone();
    let view = window
        .add_child(
            WebviewBuilder::new(MAIN, WebviewUrl::External(parsed))
                // The web app leads its title with how many things wait for the person, "(3) Chat
                // · HQ"; the Dock icon adds that to the terminals waiting.
                .on_document_title_changed(|webview, title| {
                    crate::notify::web_waiting(
                        webview.app_handle(),
                        hq_desktop::window::title_waiting(&title),
                    );
                    // The page also moves by itself (the gear, a link inside a note): the sidebar
                    // follows what the title says is in front.
                    if let Some(path) = hq_desktop::window::title_page(&title) {
                        follow_page(webview.app_handle(), path);
                    }
                })
                // The window's sidebar is the one navigation: hide the page's own rail and bottom bar.
                .initialization_script(hq_desktop::window::ONE_NAVIGATION_SCRIPT)
                .initialization_script(hq_desktop::outside_links::script(&link_key))
                .on_page_load(move |_, payload| {
                    let finished = payload.event() == PageLoadEvent::Finished;
                    // A new page in this view starts at actual size on some systems.
                    if finished && let Some(v) = loaded.get_webview(MAIN) {
                        let _ = v.set_zoom(main_zoom());
                    }
                    if finished && matches!(current(&loaded), View::Web(_)) {
                        reveal(&loaded, MAIN, CONTROL);
                    }
                })
                .on_navigation(move |url| {
                    // The page asks to open or show a file it downloaded by moving the window to
                    // `hq-desktop://open?path=...`. The move is never followed, and only a file
                    // this shell saved is touched.
                    if let Some((action, path)) =
                        hq_desktop::downloads::parse_file_action(url.as_str())
                    {
                        if saved_files.is_saved(&path) {
                            open_saved_file(action, &path);
                        }
                        return false;
                    }
                    // A link to somewhere else: the system browser opens it.
                    if let Some(link) =
                        hq_desktop::outside_links::target(url.as_str(), &link_key, &origin)
                    {
                        open_link_outside(&link);
                        return false;
                    }
                    hq_desktop::window::navigation_allowed(url.as_str(), &origin)
                })
                .on_new_window(|_, _| NewWindowResponse::Deny)
                // A file dropped on the chat reaches the page as a normal browser drop, so it can
                // attach to the message. With the shell's own handler on, the drop was swallowed.
                .disable_drag_drop_handler()
                // The page's own files (a blob it made, or something the proxy served) go to
                // Downloads and the page is told how it ended. The page learns it through a DOM
                // event the shell evaluates, not through a command: this view still cannot call the
                // app.
                .on_download(move |webview, event| match event {
                    DownloadEvent::Requested { url, destination } => {
                        if !hq_desktop::downloads::download_allowed(url.as_str(), &download_origin)
                        {
                            return false;
                        }
                        let dir = hq_desktop::downloads::downloads_dir();
                        match hq_desktop::downloads::destination_for(
                            destination,
                            dir.as_deref(),
                            |p| p.exists(),
                        ) {
                            Some(path) => {
                                pending.remember(url.as_str(), &path);
                                *destination = path;
                                true
                            }
                            None => {
                                let _ = webview
                                    .eval(hq_desktop::downloads::finished_script(None, false));
                                false
                            }
                        }
                    }
                    DownloadEvent::Finished { url, path, success } => {
                        let path = pending.resolve(url.as_str(), path);
                        if let (true, Some(saved)) = (success, path.as_deref()) {
                            pending.mark_saved(saved);
                        }
                        let script =
                            hq_desktop::downloads::finished_script(path.as_deref(), success);
                        let _ = webview.eval(script);
                        true
                    }
                    _ => true,
                }),
            LogicalPosition::new(r.x, r.y),
            LogicalSize::new(r.w, r.h),
        )
        .map_err(|e| e.to_string())?;
    view.hide().map_err(|e| e.to_string())?;
    Ok(MainView::Loading)
}

/// Opens a checked web or mail address in the default browser. Only macOS has `open`.
fn open_link_outside(link: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(link).spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = link;
    }
}

/// Hands a file the shell saved to the system: Finder shows it, or the program for its kind opens
/// it. Only macOS has `open`; elsewhere this does nothing.
fn open_saved_file(action: hq_desktop::downloads::FileAction, path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .args(hq_desktop::downloads::open_args(action, path))
            .spawn();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (action, path);
    }
}
