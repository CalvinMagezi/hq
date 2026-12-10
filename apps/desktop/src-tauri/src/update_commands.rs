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
#[tauri::command]
pub async fn update_apply(
    app: AppHandle,
    desktop: State<'_, Arc<Desktop>>,
    updater: State<'_, Arc<Updater>>,
    force: Option<bool>,
) -> Reply<Tapped> {
    let program = desktop.program();
    let updater = updater.inner().clone();
    let bundle = updater.bundle().map(std::path::Path::to_path_buf);
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        updater.tap(
            Some(&program),
            &hq_core::config::native_host_dir(),
            force.unwrap_or(false),
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Tapped::Reopening { .. } = &outcome {
        if let Some(bundle) = &bundle {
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
    Ok(outcome)
}
