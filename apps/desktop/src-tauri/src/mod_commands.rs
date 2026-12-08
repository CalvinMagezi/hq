//! The commands the Terminals window calls for desktop mods. Each is a thin call into
//! `hq_desktop::mods`. Listed in `build.rs` and `capabilities/terminals.json` like the others.

use hq_desktop::mods::{Mods, View};
use std::sync::Arc;
use tauri::State;

type Reply<T> = Result<T, String>;

/// The mods in `~/.hq/desktop/mods/`, how each stands, and what to apply now.
#[tauri::command]
pub async fn mods_view(mods: State<'_, Arc<Mods>>) -> Reply<View> {
    let mods = mods.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mods.view())
        .await
        .map_err(|e| e.to_string())
}

/// The owner's Turn on, Turn off or Not now for one mod, pressed in the window.
#[tauri::command]
pub async fn mods_set(mods: State<'_, Arc<Mods>>, id: String, on: bool) -> Reply<View> {
    let mods = mods.inner().clone();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    tauri::async_runtime::spawn_blocking(move || mods.set(&id, on, now))
        .await
        .map_err(|e| e.to_string())?
}
