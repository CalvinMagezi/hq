//! The one app window. It holds three web views: the Terminals page (always, filling the window,
//! with the sidebar), the control page and HQ's web app. The last two are made when first shown and
//! sit on top of the stage, the part right of the sidebar, one at a time. Each view keeps the rules
//! it had as a window of its own: the app's pages may only show app pages and can call only their
//! own commands, and the web app may only show the proxy's origin and can call nothing.

use hq_desktop::Desktop;
use hq_desktop::workspace::{self as model, View};
use std::sync::{Arc, Mutex};
use tauri::webview::{DownloadEvent, NewWindowResponse, Webview, WebviewBuilder};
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
    let window = WindowBuilder::new(app, WINDOW)
        .title(model::TITLE)
        .inner_size(SIZE.0, SIZE.1)
        .min_inner_size(MIN.0, MIN.1)
        .build()?;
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

/// Shows one view of the stage and hides the other covering view. Opens the window first when it
/// is closed. A web page the app does not allow, and a proxy that is not up, come back as text.
pub async fn show_view(app: &AppHandle, desktop: &Desktop, view: View) -> Result<(), String> {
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
            show_main_page(app, &window, desktop, path).await?;
            reveal(app, MAIN, CONTROL);
        }
    }
    *app.state::<Current>().0.lock().unwrap() = view.clone();
    let _ = app.emit_to(TERMINALS, "view-changed", view.name());
    Ok(())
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

/// Shows HQ's web app at one page, or brings its view forward and takes it there.
pub async fn show_main(app: &AppHandle, desktop: &Desktop, path: &str) -> Result<(), String> {
    let path =
        hq_desktop::window::main_path_allowed(path).ok_or("that page is not one HQ opens")?;
    show_view(app, desktop, View::Web(path)).await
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

async fn show_main_page(
    app: &AppHandle,
    window: &Window,
    desktop: &Desktop,
    path: &str,
) -> Result<(), String> {
    let origin = desktop.proxy_origin().await.map_err(|e| format!("{e:#}"))?;
    if let Some(view) = overlay(app, MAIN) {
        if path != "/" && !move_within(&view, &origin, path) {
            let url = desktop
                .main_window_url_at(path)
                .await
                .map_err(|e| format!("{e:#}"))?;
            let parsed: tauri::Url = url
                .parse()
                .map_err(|_| "the proxy address is not a URL".to_string())?;
            view.navigate(parsed).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let url = desktop
        .main_window_url_at(path)
        .await
        .map_err(|e| format!("{e:#}"))?;
    let parsed: tauri::Url = url
        .parse()
        .map_err(|_| "the proxy address is not a URL".to_string())?;
    let download_origin = origin.clone();
    let pending = Arc::new(hq_desktop::downloads::PendingDownloads::default());
    let size = logical_size(window).map_err(|e| e.to_string())?;
    let r = model::stage(sidebar(app), size.width, size.height);
    window
        .add_child(
            WebviewBuilder::new(MAIN, WebviewUrl::External(parsed))
                .on_navigation(move |url| {
                    hq_desktop::window::navigation_allowed(url.as_str(), &origin)
                })
                .on_new_window(|_, _| NewWindowResponse::Deny)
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
    Ok(())
}
