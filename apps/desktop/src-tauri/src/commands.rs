//! The commands the control window can call, and the handler for every window's commands (the
//! Terminals window's are in `terminal_commands.rs`, the talk window's in `talk_window.rs`). Each is a thin call into `hq-desktop`; the
//! list is mirrored in `build.rs` and the capabilities, and a test in `hq-desktop` checks that they
//! agree.

use crate::Startup;
use hq_desktop::{
    Desktop, Revoked,
    agents::AgentsView,
    chooser::Picked,
    claude::HubView,
    desktop::{HelpersReport, HostLog, HubReport},
    helpers::TryOutcome,
    host::HostStatus,
    pairing::{PairingSnapshot, Submitted, TicketView},
    settings::Settings,
    share::ShareView,
};
use std::sync::Arc;
use tauri::{AppHandle, State};

type App<'a> = State<'a, Arc<Desktop>>;
type Reply<T> = Result<T, String>;

fn shown(e: impl std::fmt::Display) -> String {
    hq_desktop::plain::words(&format!("{e:#}"))
}

pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        startup_warning,
        host_status,
        host_start,
        host_stop,
        host_agents,
        host_log,
        host_unlock,
        pick_program,
        settings_get,
        settings_save,
        open_main_window,
        pairing_start,
        pairing_stop,
        pairing_begin,
        pairing_cancel,
        pairing_snapshot,
        pairing_submit,
        pairing_decline,
        pairing_revoke,
        helpers_list,
        helpers_check,
        helper_try,
        helper_try_stop,
        helper_connect,
        helper_disconnect,
        helper_restore,
        helper_signin,
        share_status,
        share_set,
        reachable_status,
        reachable_set,
        reachable_setup,
        awareness_status,
        awareness_set,
        notices_status,
        notices_set,
        notices_open_settings,
        crate::terminal_commands::terminals_start,
        crate::terminal_commands::terminals_view,
        crate::terminal_commands::terminals_act,
        crate::terminal_commands::terminal_open,
        crate::terminal_commands::terminal_input,
        crate::terminal_commands::terminal_resize,
        crate::terminal_commands::terminal_detach,
        crate::terminal_commands::terminals_complete,
        crate::terminal_commands::terminals_choose_folder,
        crate::terminal_commands::terminals_reveal,
        crate::terminal_commands::terminals_open_url,
        crate::terminal_commands::desk_changes,
        crate::terminal_commands::agent_usage,
        crate::terminal_commands::workspace_show,
        crate::terminal_commands::workspace_sidebar,
        crate::terminal_commands::workspace_current,
        crate::terminal_commands::hub_read,
        crate::terminal_commands::hub_ask,
        crate::mod_commands::mods_view,
        crate::mod_commands::mods_set,
        crate::update_commands::update_status,
        crate::update_commands::update_check,
        crate::update_commands::update_seen,
        crate::update_commands::update_apply,
        crate::update_commands::update_cancel_idle,
        crate::update_commands::update_versions,
        crate::update_commands::update_restart_host,
        crate::talk_window::talk_status,
        crate::talk_window::talk_fetch,
        crate::talk_window::talk_stop_fetching,
        crate::talk_window::talk_choose,
        crate::talk_window::talk_lend,
        crate::talk_window::talk_begin,
        crate::talk_window::talk_act,
        crate::talk_window::talk_forget,
        crate::talk_window::talk_open_hq,
    ]
}

#[tauri::command]
fn startup_warning(startup: State<'_, Startup>) -> Option<String> {
    startup.warning.lock().ok().and_then(|w| w.clone())
}

#[tauri::command]
async fn host_status(app: App<'_>) -> Reply<HubReport> {
    Ok(app.report().await)
}

#[tauri::command]
async fn host_start(app: App<'_>, restart: Option<bool>) -> Reply<HostStatus> {
    app.host
        .start_with(restart.unwrap_or(false))
        .await
        .map_err(shown)
}

#[tauri::command]
async fn host_stop(app: App<'_>) -> Reply<HostStatus> {
    app.host.stop().await.map_err(shown)
}

#[tauri::command]
async fn host_agents(app: App<'_>) -> Reply<AgentsView> {
    Ok(app.agents().await)
}

/// The last lines of the host's log with keys hidden, for the log sheet and Copy details.
#[tauri::command]
async fn host_log(app: App<'_>) -> Reply<HostLog> {
    Ok(app.host_log().await)
}

/// Lets coding helpers start again after a lockdown, by running `hq host unlock`.
#[tauri::command]
async fn host_unlock(app: App<'_>) -> Reply<()> {
    app.host_unlock().await.map_err(shown)
}

/// Chooses the `hq` program: an open panel, or a pasted path when `path` is given. The pick is
/// checked before it is used; the error is `refused`, `not_hq` or `not_found`, and `cancelled`
/// when the panel was closed.
#[tauri::command]
async fn pick_program(handle: AppHandle, app: App<'_>, path: Option<String>) -> Reply<Picked> {
    let path = match path {
        Some(path) => std::path::PathBuf::from(path),
        None => crate::choose_program_file(&handle)
            .await
            .ok_or_else(|| "cancelled".to_string())?,
    };
    app.pick_program(path).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn settings_get(app: App<'_>) -> Settings {
    app.settings()
}

#[tauri::command]
fn settings_save(app: App<'_>, settings: Settings) -> Reply<()> {
    // What the app learned on its own is not the page's to set.
    let settings = settings.keeping_app_fields(&app.settings());
    app.save_settings(settings).map_err(shown)
}

#[tauri::command]
async fn open_main_window(handle: AppHandle, app: App<'_>, path: Option<String>) -> Reply<()> {
    crate::workspace::show_main(&handle, &app, path.as_deref().unwrap_or("/")).await
}

#[tauri::command]
async fn pairing_start(app: App<'_>) -> Reply<()> {
    app.pairing.start().await.map_err(shown)
}

#[tauri::command]
async fn pairing_stop(app: App<'_>) -> Reply<()> {
    app.pairing.stop().await;
    Ok(())
}

#[tauri::command]
async fn pairing_begin(app: App<'_>) -> Reply<TicketView> {
    app.pairing.begin().await.map_err(shown)
}

#[tauri::command]
fn pairing_cancel(app: App<'_>) {
    app.pairing.cancel_ticket();
}

#[tauri::command]
async fn pairing_snapshot(app: App<'_>) -> Reply<PairingSnapshot> {
    Ok(app.pairing.snapshot().await)
}

#[tauri::command]
fn pairing_submit(app: App<'_>, id: u64, typed: String) -> Submitted {
    app.pairing.submit_digits(id, &typed)
}

#[tauri::command]
fn pairing_decline(app: App<'_>, id: u64) -> bool {
    app.pairing.decline(id)
}

#[tauri::command]
async fn pairing_revoke(app: App<'_>, id: String) -> Reply<Revoked> {
    app.revoke(&id).await.map_err(shown)
}

/// Every helper and where it stands. Reads state and runs nothing.
#[tauri::command]
async fn helpers_list(app: App<'_>) -> Reply<HelpersReport> {
    Ok(app.helpers_list().await)
}

/// Checks one helper (or all found) in a sandbox; `again` forgets earlier answers first.
#[tauri::command]
async fn helpers_check(
    app: App<'_>,
    id: Option<String>,
    again: Option<bool>,
) -> Reply<HelpersReport> {
    Ok(app.helpers_check(id, again.unwrap_or(false)).await)
}

/// Starts a helper in the Try it folder. `confirmed` is required for general-purpose helpers.
#[tauri::command]
async fn helper_try(
    app: App<'_>,
    id: String,
    confirmed: Option<bool>,
    signin: Option<bool>,
) -> Reply<TryOutcome> {
    app.helper_try(&id, confirmed.unwrap_or(false), signin.unwrap_or(false))
        .await
        .map_err(shown)
}

#[tauri::command]
async fn helper_try_stop(app: App<'_>) -> Reply<()> {
    app.helper_try_stop().await.map_err(shown)
}

/// Connects a helper to HQ on this computer, or (Claude only) to a paired hub.
#[tauri::command]
async fn helper_connect(app: App<'_>, id: String, hub: Option<String>) -> Reply<Option<HubView>> {
    app.helper_connect(&id, hub, true).await.map_err(shown)
}

#[tauri::command]
async fn helper_disconnect(
    app: App<'_>,
    id: String,
    hub: Option<String>,
) -> Reply<Option<HubView>> {
    app.helper_connect(&id, hub, false).await.map_err(shown)
}

/// Undoes the last disconnect of this helper, within ten minutes.
#[tauri::command]
fn helper_restore(app: App<'_>, id: String) -> Reply<()> {
    app.helper_restore(&id).map_err(shown)
}

/// Copies a helper's held sign-in link, or opens it when `open` and it is on the helper's own site.
#[tauri::command]
fn helper_signin(app: App<'_>, id: String, open: Option<bool>) -> Reply<()> {
    app.helper_signin(&id, open.unwrap_or(false)).map_err(shown)
}

/// Whether this Mac is held awake, and whether it wakes when the charger is back.
#[tauri::command]
async fn reachable_status(app: App<'_>) -> Reply<hq_desktop::reachable::View> {
    Ok(app.reachable_view().await)
}

#[tauri::command]
async fn reachable_set(app: App<'_>, on: Option<bool>, floor: Option<u8>) -> Reply<()> {
    let desktop = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || desktop.set_reachable(on, floor))
        .await
        .map_err(shown)?
        .map_err(shown)
}

/// Shows macOS's password dialog. The error is `cancelled` when it is closed.
#[tauri::command]
async fn reachable_setup(app: App<'_>) -> Reply<()> {
    app.set_up_wake().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn share_status(app: App<'_>) -> Reply<ShareView> {
    Ok(app.share_status().await)
}

/// Whether each supported coding agent's config carries the hooks that tell its sessions about
/// the other agents in their space.
#[tauri::command]
fn awareness_status(app: App<'_>) -> Reply<hq_desktop::awareness::AwarenessView> {
    Ok(app.awareness_status())
}

/// Turns those hooks on or off for `agent` (defaults to Claude Code) when the person presses the
/// switch.
#[tauri::command]
fn awareness_set(
    app: App<'_>,
    on: bool,
    agent: Option<hq_desktop::awareness::AgentKind>,
) -> Reply<()> {
    app.set_awareness(
        agent.unwrap_or(hq_desktop::awareness::AgentKind::Claude),
        on,
    )
    .map_err(shown)
}

/// Lends this computer's model to its hubs, or stops at once.
#[tauri::command]
fn share_set(app: App<'_>, on: bool, model: Option<String>) -> Reply<()> {
    app.set_share(on, model).map_err(shown)
}

/// How notices are set, what macOS says about showing them, and how many terminals wait.
#[tauri::command]
async fn notices_status(
    terminals: State<'_, Arc<hq_desktop::terminals::app::App>>,
) -> Reply<hq_desktop::terminals::notice_prefs::View> {
    let permission = crate::notify::permission().await;
    Ok(terminals.notice_view(permission))
}

/// The person's choice of how much to hear and whether a notice makes a sound.
#[tauri::command]
fn notices_set(
    terminals: State<'_, Arc<hq_desktop::terminals::app::App>>,
    level: hq_desktop::terminals::notices::Level,
    sound: bool,
) -> Reply<()> {
    terminals
        .set_notice_prefs(hq_desktop::terminals::notice_prefs::Prefs { level, sound })
        .map_err(shown)
}

/// Opens System Settings where notices are allowed.
#[tauri::command]
fn notices_open_settings() {
    crate::notify::open_settings();
}
