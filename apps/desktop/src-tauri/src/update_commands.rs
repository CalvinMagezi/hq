//! The Update control's commands (in the Terminals window's sidebar, which is always on screen).
//! All the work is in `hq_desktop::update`; the list is mirrored in `build.rs` and
//! `capabilities/terminals.json`.

use hq_desktop::Desktop;
use hq_desktop::update::versions::Versions;
use hq_desktop::update::{Status, Tapped, Updater};
use std::sync::Arc;
use tauri::{AppHandle, State};

type Reply<T> = Result<T, String>;

/// What the window shows: this build, whether an update is staged, the last error.
#[tauri::command]
pub async fn update_status(updater: State<'_, Arc<Updater>>) -> Reply<Status> {
    Ok(updater.status())
}

/// Check for updates now rather than at the next hour.
#[tauri::command]
pub async fn update_check(updater: State<'_, Arc<Updater>>) -> Reply<()> {
    updater.check_now();
    Ok(())
}

/// The window has shown "Updated to ...".
#[tauri::command]
pub async fn update_seen(updater: State<'_, Arc<Updater>>) -> Reply<()> {
    updater.seen_updated();
    Ok(())
}

/// Which build each piece on this Mac is on (app, `hq` copies, the two hosts, MCP connections).
#[tauri::command]
pub async fn update_versions(
    desktop: State<'_, Arc<Desktop>>,
    updater: State<'_, Arc<Updater>>,
) -> Reply<Versions> {
    let program = desktop.program();
    let updater = updater.inner().clone();
    tauri::async_runtime::spawn_blocking(move || updater.versions(Some(&program)))
        .await
        .map_err(|e| e.to_string())
}

/// Moves the terminal host onto the installed build and brings every shell back, resuming each
/// agent that was running (the window asks the owner first). Says what came back.
#[tauri::command]
pub async fn update_restart_host(
    desktop: State<'_, Arc<Desktop>>,
    terminals: State<'_, Arc<hq_desktop::terminals::app::App>>,
) -> Reply<hq_desktop::terminals::handover::Moved> {
    let program = desktop.program();
    let terminals = terminals.inner().clone();
    tauri::async_runtime::spawn_blocking(move || terminals.move_host(&program))
        .await
        .map_err(|e| e.to_string())?
}

/// The tap: installs the staged update and reopens the app. When helpers are working it asks
/// first (`force` is the second tap). The terminal host is moved by the reopened app, which starts
/// it on the new build and resumes every agent that was running (`terminals::handover`).
/// Installs what `tap` (or a waiting install) agreed to, then reopens the app and quits.
fn reopen_after(app: &AppHandle, outcome: &Tapped, bundle: Option<&std::path::Path>) -> Reply<()> {
    if let Tapped::Reopening { .. } = outcome {
        if let Some(bundle) = bundle {
            hq_desktop::update::files::relaunch(bundle)?;
        }
        // The usual quit: closes what the app opened (its helper host, which the new app starts
        // again and whose helpers resume), never the terminal host.
        let quit = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            quit.exit(0);
        });
    }
    Ok(())
}

/// The tap: installs the staged update and reopens the app. When helpers are working it asks
/// first (`force` is the second tap, `when_idle` waits until nothing is working). The terminal
/// host is moved by the reopened app, which starts it on the new build and resumes every agent
/// that was running (`terminals::handover`).
#[tauri::command]
pub async fn update_apply(
    app: AppHandle,
    desktop: State<'_, Arc<Desktop>>,
    updater: State<'_, Arc<Updater>>,
    force: Option<bool>,
    when_idle: Option<bool>,
) -> Reply<Tapped> {
    let program = desktop.program();
    let updater = updater.inner().clone();
    let bundle = updater.bundle().map(std::path::Path::to_path_buf);
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let hosts = hq_core::config::native_host_dir();
        if when_idle.unwrap_or(false) {
            return updater.tap_when_idle(Some(&program), &hosts);
        }
        updater.tap(Some(&program), &hosts, force.unwrap_or(false))
    })
    .await
    .map_err(|e| e.to_string())??;
    reopen_after(&app, &outcome, bundle.as_deref())?;
    Ok(outcome)
}

/// Stops waiting to install once desks are idle.
#[tauri::command]
pub async fn update_cancel_idle(updater: State<'_, Arc<Updater>>) -> Reply<()> {
    updater.set_when_idle(false);
    Ok(())
}

/// How often a waiting install looks whether every desk and helper has finished.
const IDLE_LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

/// Installs a waiting update the first time nothing is working.
pub fn watch_when_idle(app: AppHandle, desktop: Arc<Desktop>, updater: Arc<Updater>) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(IDLE_LOOK_EVERY).await;
            let (u, program) = (updater.clone(), desktop.program());
            let bundle = u.bundle().map(std::path::Path::to_path_buf);
            let went = tauri::async_runtime::spawn_blocking(move || {
                let hosts = hq_core::config::native_host_dir();
                if !u.due_when_idle(&hosts) {
                    return None;
                }
                Some(u.tap(Some(&program), &hosts, true))
            })
            .await;
            match went {
                Ok(Some(Ok(outcome))) => {
                    if let Err(e) = reopen_after(&app, &outcome, bundle.as_deref()) {
                        eprintln!("waiting update could not reopen the app: {e}");
                    }
                }
                Ok(Some(Err(e))) => eprintln!("waiting update could not install: {e}"),
                _ => {}
            }
        }
    });
}
