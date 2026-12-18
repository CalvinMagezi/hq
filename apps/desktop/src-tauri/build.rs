// Every command a window may call is listed here, and each one needs a permission in the
// capability of the window that calls it (capabilities/control.json or terminals.json). With this manifest Tauri refuses any command that is not granted to
// the window asking, whatever page that window shows.
const COMMANDS: &[&str] = &[
    "startup_warning",
    "host_status",
    "host_start",
    "host_stop",
    "host_agents",
    "host_log",
    "host_unlock",
    "pick_program",
    "settings_get",
    "settings_save",
    "open_main_window",
    "pairing_start",
    "pairing_stop",
    "pairing_begin",
    "pairing_cancel",
    "pairing_snapshot",
    "pairing_submit",
    "pairing_decline",
    "pairing_revoke",
    "helpers_list",
    "helpers_check",
    "helper_try",
    "helper_try_stop",
    "helper_connect",
    "helper_disconnect",
    "helper_restore",
    "helper_signin",
    "share_status",
    "share_set",
    "awareness_status",
    "awareness_set",
    "notices_status",
    "notices_set",
    "notices_open_settings",
    "terminals_start",
    "terminals_view",
    "terminals_act",
    "terminal_open",
    "terminal_input",
    "terminal_resize",
    "terminal_detach",
    "terminals_complete",
    "terminals_choose_folder",
    "terminals_reveal",
    "terminals_open_url",
    "desk_changes",
    "agent_usage",
    "workspace_show",
    "workspace_sidebar",
    "workspace_current",
    "hub_read",
    "hub_ask",
    "mods_view",
    "mods_set",
    "update_status",
    "update_check",
    "update_seen",
    "update_apply",
    "update_cancel_idle",
    "update_versions",
    "update_restart_host",
];

fn main() {
    // The Release workflow sets these so the app knows which release it is (its Update control);
    // a build from source has neither.
    println!("cargo:rerun-if-env-changed=HQ_BUILD_VERSION");
    println!("cargo:rerun-if-env-changed=HQ_GIT_SHA");
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run the Tauri build step");
}
