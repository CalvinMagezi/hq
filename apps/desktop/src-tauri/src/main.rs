//! The macOS app: a control window of its own (bundled files, strict CSP, with access to the
//! commands in `commands.rs`), a Terminals window of its own (bundled files, the commands in
//! `terminal_commands.rs`), and a window that shows HQ's web app through the app's loopback proxy,
//! with no way to call the app and nowhere to navigate but that proxy.
//! All logic lives in `hq-desktop`; this file only turns its calls into commands and windows.

mod commands;
mod menu;
#[cfg(target_os = "macos")]
mod native;
mod terminal_commands;

use hq_core::config::HqConfig;
use hq_desktop::terminals::app::App as Terminals;
use hq_desktop::terminals::wire::wire;
use hq_desktop::{Desktop, DesktopInit};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{
    Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder,
    webview::{DownloadEvent, NewWindowResponse},
};

// Where the app is in closing, so a second quit never cuts the first one short.
const RUNNING: u8 = 0;
const CLOSING: u8 = 1;
const CLOSED: u8 = 2;

pub const CONTROL: &str = "control";
pub const MAIN: &str = "hq";
pub const TERMINALS: &str = "terminals";
const TERMINALS_SIZE: (f64, f64) = (1280.0, 800.0);
const TERMINALS_MIN: (f64, f64) = (640.0, 400.0);

/// Where pane output is sent. Set once the app exists; the terminals are made before it does.
static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

/// The terminal logic, which sends each pane's output to the Terminals window.
fn open_terminals() -> Arc<Terminals> {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let sink: hq_desktop::terminals::session::Sink = Arc::new(|pane, event| {
        if let Some(handle) = APP_HANDLE.get() {
            let _ = handle.emit_to(TERMINALS, "terminal-event", wire(pane, &event));
        }
    });
    Arc::new(Terminals::new(home.join(".hq").join("desktop"), home, sink))
}
const CONTROL_SIZE: (f64, f64) = (940.0, 700.0);
const CONTROL_MIN: (f64, f64) = (640.0, 480.0);

/// What the control window reads when it loads: a problem found while opening the app or a link.
pub struct Startup {
    pub warning: Mutex<Option<String>>,
}

/// Tells the person why the app cannot open. A double-clicked app has no terminal to print to.
fn fatal(message: &str) -> ! {
    eprintln!("{message}");
    let escaped = message.replace('\\', "\\\\").replace('"', "\\\"");
    let _ = std::process::Command::new("osascript")
        .args([
            "-e",
            &format!("display alert \"HQ could not start\" message \"{escaped}\""),
        ])
        .status();
    std::process::exit(1);
}

fn open_desktop() -> (Arc<Desktop>, Startup) {
    let (config, warning) = match HqConfig::load() {
        Ok(config) => (config, None),
        Err(e) => (
            HqConfig::default(),
            Some(format!(
                "Could not read the HQ config, using defaults: {e:#}"
            )),
        ),
    };
    let init = match DesktopInit::from_environment(config) {
        Ok(init) => init,
        Err(e) => fatal(&format!("{e:#}")),
    };
    let desktop = match Desktop::open(init) {
        Ok(desktop) => desktop,
        Err(e) => fatal(&format!("{e:#}")),
    };
    // A missing hq is not a warning: the This computer tab shows a card for choosing one.
    let startup = Startup {
        warning: Mutex::new(warning),
    };
    (Arc::new(desktop), startup)
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,hq_desktop=info".into()),
        )
        .init();
    let (desktop, startup) = open_desktop();
    let terminals = open_terminals();
    let for_setup = desktop.clone();
    let terminals_for_setup = terminals.clone();
    let phase = Arc::new(AtomicU8::new(RUNNING));
    let phase_for_setup = phase.clone();
    let app = tauri::Builder::default()
        .manage(desktop.clone())
        .manage(terminals.clone())
        .manage(startup)
        .invoke_handler(commands::handler())
        .menu(menu::build)
        .on_menu_event(menu::handle)
        .setup(move |app| {
            let _ = APP_HANDLE.set(app.handle().clone());
            build_control(app.handle())?;
            // The person's terminals come back where they left them.
            if terminals_for_setup.has_spaces() {
                show_terminals(app.handle())?;
            }
            let handle = app.handle().clone();
            let mut changed = for_setup.pairing.subscribe();
            tauri::async_runtime::spawn(async move {
                while changed.changed().await.is_ok() {
                    let _ = handle.emit_to(CONTROL, "state-changed", ());
                }
            });
            let launch = for_setup.clone();
            let renamed = for_setup.clone();
            let renamed_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let changed = renamed.rewrite_after_rename().await;
                if !changed.is_empty() {
                    let _ = renamed_handle.emit_to(CONTROL, "claude-entries-moved", changed);
                }
            });
            tauri::async_runtime::spawn(async move { launch.on_launch().await });
            // A plain kill (SIGTERM, ctrl-c) closes what the app opened too.
            let (handle, desktop, phase) = (
                app.handle().clone(),
                for_setup.clone(),
                phase_for_setup.clone(),
            );
            tauri::async_runtime::spawn(async move {
                hq_desktop::desktop::wait_for_termination().await;
                close_then_exit(handle, desktop, phase).await;
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("could not build the app");

    app.run(move |app, event| match event {
        // macOS hands an `hq://` link to the one running app, or starts it first.
        #[cfg(target_os = "macos")]
        RunEvent::Opened { urls } => {
            for url in urls {
                tauri::async_runtime::spawn(open_link(app.clone(), desktop.clone(), url));
            }
        }
        // Closing the window only ends the views: every shell keeps running in its own host.
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Destroyed,
            ..
        } if label == TERMINALS => terminals.detach_all(),
        RunEvent::ExitRequested { api, .. } => {
            // Close what the app opened, including a host it started, before the process ends.
            // Until that is done every quit request is held, so a second one cannot skip it.
            if phase.load(Ordering::SeqCst) != CLOSED {
                api.prevent_exit();
                tauri::async_runtime::spawn(close_then_exit(
                    app.clone(),
                    desktop.clone(),
                    phase.clone(),
                ));
            }
        }
        // On macOS, Cmd-Q and logout end the loop without asking first, so the request above never
        // comes. Close here too, with the windows already gone.
        RunEvent::Exit if phase.load(Ordering::SeqCst) != CLOSED => {
            tauri::async_runtime::block_on(close_all(desktop.clone()));
        }
        _ => {}
    });
}

fn build_control(app: &tauri::AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, CONTROL, WebviewUrl::App("index.html".into()))
        .title(hq_desktop::window::CONTROL_TITLE)
        .inner_size(CONTROL_SIZE.0, CONTROL_SIZE.1)
        .min_inner_size(CONTROL_MIN.0, CONTROL_MIN.1)
        .on_navigation(|url| hq_desktop::window::app_page_allowed(url.as_str()))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()?;
    Ok(())
}

/// Shows the Terminals window, or brings it forward when it is open.
pub fn show_terminals(app: &tauri::AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(TERMINALS) {
        return bring_forward(&window);
    }
    WebviewWindowBuilder::new(app, TERMINALS, WebviewUrl::App("terminals.html".into()))
        .title("HQ Terminals")
        .inner_size(TERMINALS_SIZE.0, TERMINALS_SIZE.1)
        .min_inner_size(TERMINALS_MIN.0, TERMINALS_MIN.1)
        .on_navigation(|url| hq_desktop::window::app_page_allowed(url.as_str()))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()?;
    Ok(())
}

fn bring_forward(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    window.unminimize()?;
    window.set_focus()
}

/// Opens the page a link names. Anything else only brings the app forward, and no link starts the
/// host or switches pairing on. When the page cannot open, the Hub window says why.
async fn open_link(app: tauri::AppHandle, desktop: Arc<Desktop>, url: tauri::Url) {
    let Some(path) = hq_desktop::window::link_path(url.as_str()) else {
        let window = app
            .get_webview_window(MAIN)
            .or_else(|| app.get_webview_window(CONTROL));
        if let Some(Err(e)) = window.as_ref().map(bring_forward) {
            eprintln!("link: could not bring the app forward: {e}");
        }
        return;
    };
    let Err(reason) = show_main(&app, &desktop, &path).await else {
        return;
    };
    eprintln!("link: could not open it: {reason}");
    if let Ok(mut warning) = app.state::<Startup>().warning.lock() {
        *warning = Some(reason.clone());
    }
    let shown = match app.get_webview_window(CONTROL) {
        Some(window) => bring_forward(&window),
        None => build_control(&app),
    };
    if let Err(e) = shown {
        eprintln!("link: could not show the Hub window: {e}");
    }
    let _ = app.emit_to(CONTROL, "link-failed", reason);
}

/// Closes everything the app opened; `Desktop::shutdown` is bounded.
async fn close_all(desktop: Arc<Desktop>) {
    desktop.shutdown().await;
}

/// Closes everything once, then ends the app. Later calls while it runs do nothing.
async fn close_then_exit(app: tauri::AppHandle, desktop: Arc<Desktop>, phase: Arc<AtomicU8>) {
    if phase
        .compare_exchange(RUNNING, CLOSING, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        // In a task of its own, so a panic inside cannot leave the phase at CLOSING for good.
        let _ = tauri::async_runtime::spawn(close_all(desktop)).await;
        phase.store(CLOSED, Ordering::SeqCst);
        app.exit(0);
    }
}

/// The file chosen in the open panel, or none when it was closed.
pub async fn choose_program_file(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    #[cfg(target_os = "macos")]
    app.run_on_main_thread(move || {
        let picked = objc2::MainThreadMarker::new().and_then(native::choose_file);
        let _ = tx.send(picked);
    })
    .ok()?;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, tx);
    }
    rx.await.ok().flatten()
}

/// Takes the open window to `path` inside the page it already shows. False when it shows anything
/// else, which only a fresh load can fix.
fn move_within(window: &tauri::WebviewWindow, origin: &str, path: &str) -> bool {
    let showing_hq = window
        .url()
        .is_ok_and(|u| hq_desktop::window::main_page_allowed(u.as_str(), origin));
    showing_hq
        && hq_desktop::window::move_script(path).is_some_and(|script| window.eval(script).is_ok())
}

/// Shows HQ's web app at one page, or brings its window forward and takes it there.
pub async fn show_main(
    app: &tauri::AppHandle,
    desktop: &Desktop,
    path: &str,
) -> Result<(), String> {
    let origin = desktop.proxy_origin().await.map_err(|e| format!("{e:#}"))?;
    if let Some(window) = app.get_webview_window(MAIN) {
        if path != "/" && !move_within(&window, &origin, path) {
            let url = desktop
                .main_window_url_at(path)
                .await
                .map_err(|e| format!("{e:#}"))?;
            let parsed: tauri::Url = url
                .parse()
                .map_err(|_| "the proxy address is not a URL".to_string())?;
            window.navigate(parsed).map_err(|e| e.to_string())?;
        }
        return bring_forward(&window).map_err(|e| e.to_string());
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
    WebviewWindowBuilder::new(app, MAIN, WebviewUrl::External(parsed))
        .title(hq_desktop::window::main_title(desktop.hub_web_active()))
        .inner_size(1200.0, 800.0)
        .on_navigation(move |url| hq_desktop::window::navigation_allowed(url.as_str(), &origin))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        // The page's own files (a blob it made, or something the proxy served) go to Downloads and
        // the page is told how it ended. The page learns it through a DOM event the shell
        // evaluates, not through a command: this window still cannot call the app.
        .on_download(move |webview, event| match event {
            DownloadEvent::Requested { url, destination } => {
                if !hq_desktop::downloads::download_allowed(url.as_str(), &download_origin) {
                    return false;
                }
                let dir = hq_desktop::downloads::downloads_dir();
                match hq_desktop::downloads::destination_for(destination, dir.as_deref(), |p| {
                    p.exists()
                }) {
                    Some(path) => {
                        pending.remember(url.as_str(), &path);
                        *destination = path;
                        true
                    }
                    None => {
                        let _ = webview.eval(hq_desktop::downloads::finished_script(None, false));
                        false
                    }
                }
            }
            DownloadEvent::Finished { url, path, success } => {
                let path = pending.resolve(url.as_str(), path);
                let script = hq_desktop::downloads::finished_script(path.as_deref(), success);
                let _ = webview.eval(script);
                true
            }
            _ => true,
        })
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}
