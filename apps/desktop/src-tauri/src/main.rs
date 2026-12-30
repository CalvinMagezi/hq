//! The macOS app: one window (`workspace.rs`) with three web views in it: the Terminals page
//! (bundled files, the commands in `terminal_commands.rs`), the control page (bundled files, the
//! commands in `commands.rs`) and HQ's web app through the app's loopback proxy, which has no way
//! to call the app and nowhere to navigate but that proxy.
//! A second small window, the desk bar (`deskbar.rs`), shows one page of that web app.
//! A third, the talk window (`talk_window.rs`), shows a bundled page while the person talks with HQ.
//! All logic lives in `hq-desktop`; this file only turns its calls into commands and windows.

mod commands;
mod deskbar;
#[cfg(target_os = "macos")]
mod hotkeys;
mod menu;
mod mod_commands;
#[cfg(target_os = "macos")]
mod native;
mod notify;
mod talk_window;
mod terminal_commands;
mod tray;
mod update_commands;
mod workspace;

use hq_core::config::HqConfig;
use hq_desktop::talk::Talks;
use hq_desktop::terminals::app::{Action, App as Terminals};
use hq_desktop::terminals::wire::wire;
use hq_desktop::{Desktop, DesktopInit};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{Emitter, Manager, RunEvent};
use workspace::{CONTROL, TERMINALS};

// Where the app is in closing, so a second quit never cuts the first one short.
const RUNNING: u8 = 0;
const CLOSING: u8 = 1;
const CLOSED: u8 = 2;

/// Where pane output is sent. Set once the app exists; the terminals are made before it does.
static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

/// Finishes a terminal-host move an earlier run began, or moves a host that is still on the old
/// build right after an update. The gate is taken here, before the window opens its panes, and
/// released when the move is over.
fn start_handover(
    terminals: &Arc<Terminals>,
    desktop: &Arc<hq_desktop::Desktop>,
    updater: &Arc<hq_desktop::update::Updater>,
) {
    let guard = terminals.begin_move();
    let (terminals, program, updater) = (terminals.clone(), desktop.program(), updater.clone());
    std::thread::spawn(move || {
        let after_update = updater.status().updated.is_some();
        let moved = terminals.startup_handover(&program, after_update, updater.build());
        drop(guard);
        if let Some(m) = moved {
            updater.add_notes(m.summary(), m.failed);
        }
    });
}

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
    // A flood of output (a build, a long diff) reaches the window in few large events, not
    // thousands of small ones; a typed key's echo is never held.
    let sink = hq_desktop::terminals::batch::batched(sink);
    // The same folder `native_host_dir` refuses to follow, so the two cannot disagree.
    let desktop_dir = hq_core::config::HqConfig::hq_dir().join("desktop");
    Arc::new(Terminals::new(desktop_dir, home, sink))
}

/// The app's own updates (`hq_desktop::update`): checks the signed release channel in the
/// background and stages a newer build, so the Update control installs it with one tap.
fn open_updater(desktop: &Desktop) -> Arc<hq_desktop::update::Updater> {
    use hq_desktop::update::{Options, Updater, fetch::Http, files::System};
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let opts = Options::for_app(
        home,
        std::env::current_exe().ok(),
        desktop.release_repo(),
        option_env!("HQ_BUILD_VERSION"),
        option_env!("HQ_GIT_SHA"),
    );
    let fetch: Arc<dyn hq_desktop::update::fetch::Fetch> = match Http::new() {
        Ok(http) => Arc::new(http),
        Err(e) => fatal(&format!("could not set up downloads: {e}")),
    };
    Arc::new(Updater::new(opts, fetch, Arc::new(System)))
}

/// What the control window reads when it loads: a problem found while opening the app or a link.
pub struct Startup {
    pub warning: Mutex<Option<String>>,
}

/// Tells the person why the app cannot open. A double-clicked app has no terminal to print to.
fn fatal(message: &str) -> ! {
    let message = format!(
        "{}. Quit HQ and open it again. If this keeps happening, restart your Mac.",
        hq_desktop::plain::words(message).trim_end_matches('.')
    );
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
                "Could not read the HQ config, using defaults: {}",
                hq_desktop::plain::words(&format!("{e:#}"))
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
    let mods = Arc::new(hq_desktop::mods::Mods::new(
        &std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
            .join(".hq")
            .join("desktop"),
    ));
    let talks = talk_window::talks(&hq_core::config::HqConfig::hq_dir().join("desktop"));
    let talks_for_setup = talks.clone();
    let updater = open_updater(&desktop);
    let updater_for_setup = updater.clone();
    let for_setup = desktop.clone();
    let terminals_for_setup = terminals.clone();
    let phase = Arc::new(AtomicU8::new(RUNNING));
    let phase_for_setup = phase.clone();
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.on_web_content_process_terminate(workspace::revive);
    let app = builder
        .manage(desktop.clone())
        .manage(terminals.clone())
        .manage(mods)
        .manage(updater.clone())
        .manage(talks.clone())
        .manage(startup)
        .manage(workspace::Current::default())
        .manage(workspace::Sidebar::default())
        .invoke_handler(commands::handler())
        .menu(menu::build)
        .on_menu_event(menu::handle)
        .setup(move |app| {
            let _ = APP_HANDLE.set(app.handle().clone());
            // The person's terminals come back where they left them. A first start, with no
            // terminal yet, opens on the control page, where this computer is set up.
            // Right after an update the terminal host may still be the old build: the panes wait
            // (the gate) while it is moved and each agent that was running is resumed.
            start_handover(&terminals_for_setup, &for_setup, &updater_for_setup);
            workspace::build(app.handle())?;
            #[cfg(target_os = "macos")]
            hotkeys::register(app.handle());
            notify::watch(app.handle().clone(), terminals_for_setup.clone());
            tauri::async_runtime::spawn(updater_for_setup.clone().run_forever());
            crate::update_commands::watch_when_idle(
                app.handle().clone(),
                for_setup.clone(),
                updater_for_setup.clone(),
            );
            // Otherwise the page that was in front when the app last closed comes back (Chat,
            // Needs you, Notes), so a relaunch after an update lands where you were.
            show_first_page(app.handle(), &for_setup, &terminals_for_setup);
            let handle = app.handle().clone();
            let mut changed = for_setup.pairing.subscribe();
            tauri::async_runtime::spawn(async move {
                while changed.changed().await.is_ok() {
                    let _ = handle.emit_to(CONTROL, "state-changed", ());
                }
            });
            // Holds off sleep while the app is open, unless that switch is off.
            tauri::async_runtime::spawn(for_setup.clone().watch_power());
            let launch = for_setup.clone();
            let (lender, lends) = (talks_for_setup.clone(), for_setup.clone());
            tauri::async_runtime::spawn(async move { lender.lend_as_before(&lends) });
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
        } if label == workspace::WINDOW => terminals.detach_all(),
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Resized(_) | tauri::WindowEvent::ScaleFactorChanged { .. },
            ..
        } if label == workspace::WINDOW => {
            workspace::lay_out(app);
            workspace::remember_place(app);
        }
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Moved(_),
            ..
        } if label == workspace::WINDOW => workspace::remember_place(app),
        // A click outside the desk bar takes the keyboard from it, which hides it.
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Focused(false),
            ..
        } if label == hq_desktop::deskbar::LABEL => deskbar::on_focus_lost(app),
        // Coming back to the app (Cmd Tab, a click on the Dock, a Space switch) leaves the keyboard
        // with no web view in a window that holds several. Give it back to the one in front.
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Focused(front),
            ..
        } if label == workspace::WINDOW => {
            if front {
                workspace::refocus(app);
            }
            // The Terminals page tells time away from the window from time in another of its views.
            let _ = app.emit_to(TERMINALS, "window-front", front);
        }
        // The Dock icon brings the window back after it was closed; the app (and the phone's link
        // to it) kept running meanwhile.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => {
            if let Err(e) = workspace::build(app) {
                eprintln!("could not reopen the window: {e}");
            }
            show_first_page(app, &desktop, &terminals);
        }
        // Closing the last window does not end the app: it stays for the phone and the shells.
        // Quitting does (Cmd-Q reaches `Exit` below, and the menu's Quit asks with a code).
        RunEvent::ExitRequested {
            api, code: None, ..
        } => api.prevent_exit(),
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
            tauri::async_runtime::block_on(close_all(desktop.clone(), talks.clone()));
        }
        _ => {}
    });
}

/// Brings back the page that was in front when the window last closed, or the control page while
/// there is no terminal yet. The Terminals page is there already.
fn show_first_page(app: &tauri::AppHandle, desktop: &Arc<Desktop>, terminals: &Terminals) {
    let first = if terminals.has_spaces() {
        workspace::saved_view()
    } else {
        Some(hq_desktop::workspace::View::Hub)
    };
    let Some(view) = first else { return };
    let (app, desktop) = (app.clone(), desktop.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = workspace::show_view(&app, &desktop, view).await {
            eprintln!("could not open the page shown last: {e}");
        }
    });
}

/// Shows the terminal pane a link names. A pane that has gone leaves the terminals as they were.
async fn show_pane(app: &tauri::AppHandle, desktop: &Desktop, pane: &str) {
    let action = Action::Focus {
        pane: pane.to_string(),
    };
    if let Err(e) = app.state::<Arc<Terminals>>().act(action) {
        eprintln!("link: could not show that pane: {e}");
    }
    if let Err(e) = workspace::show_view(app, desktop, hq_desktop::workspace::View::Terminals).await
    {
        eprintln!("link: could not show the terminals: {e}");
    }
}

/// Opens the page or pane a link names. Anything else only brings the app forward, and no link
/// starts the host or switches pairing on. When the page cannot open, the Hub window says why.
async fn open_link(app: tauri::AppHandle, desktop: Arc<Desktop>, url: tauri::Url) {
    if let Some(pane) = hq_desktop::window::link_pane(url.as_str()) {
        return show_pane(&app, &desktop, pane).await;
    }
    let Some(path) = hq_desktop::window::link_path(url.as_str()) else {
        if let Err(e) = workspace::build(&app) {
            eprintln!("link: could not bring the app forward: {e}");
        }
        return;
    };
    let Err(reason) = workspace::show_main(&app, &desktop, &path).await else {
        return;
    };
    eprintln!("link: could not open it: {reason}");
    if let Ok(mut warning) = app.state::<Startup>().warning.lock() {
        *warning = Some(reason.clone());
    }
    if let Err(e) = workspace::show_view(&app, &desktop, hq_desktop::workspace::View::Hub).await {
        eprintln!("link: could not show the control page: {e}");
    }
    let _ = app.emit_to(CONTROL, "link-failed", reason);
}

/// Closes everything the app opened; `Desktop::shutdown` is bounded.
async fn close_all(desktop: Arc<Desktop>, talks: Arc<Talks>) {
    // First, while this computer's own HQ still runs to save it.
    talks.finish().await;
    desktop.shutdown().await;
}

/// Closes everything once, then ends the app. Later calls while it runs do nothing.
async fn close_then_exit(app: tauri::AppHandle, desktop: Arc<Desktop>, phase: Arc<AtomicU8>) {
    let talks = app.state::<Arc<Talks>>().inner().clone();
    if phase
        .compare_exchange(RUNNING, CLOSING, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        // In a task of its own, so a panic inside cannot leave the phase at CLOSING for good.
        let _ = tauri::async_runtime::spawn(close_all(desktop, talks)).await;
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
