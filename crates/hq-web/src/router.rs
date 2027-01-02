//! The REST and socket router: every route, the CORS layer, the security headers and the shell.

use axum::{
    Router,
    routing::{get, patch, post, put},
};
use std::sync::Arc;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};

use crate::*;

/// Create the web router — vault-focused endpoints only.
/// The HQ Suite's routes, or none in a build without the `suite` feature.
pub(crate) fn suite_routes() -> Router<Arc<WsState>> {
    #[cfg(feature = "suite")]
    return suite_api::routes();
    #[cfg(not(feature = "suite"))]
    return Router::new();
}

/// The socket, health and status probes, device sign-in and the admin broadcast.
fn core_routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/ws", get(ws::ws_handler))
        .route("/health", get(api::health_handler))
        .route(hello::HELLO_PATH, get(hello::hello_handler))
        .route("/api/status/ai", get(status_ai::status_ai_handler))
        .route("/api/status/busy", get(status_ai::status_busy_handler))
        .route("/api/backup/status", get(status_ai::backup_status_handler))
        .route(
            backup_download::LATEST_PATH,
            get(backup_download::latest_handler),
        )
        .route(
            backup_download::FILE_PATH,
            get(backup_download::file_handler),
        )
        .route(backup_fresh::FRESH_PATH, post(backup_fresh::fresh_handler))
        .route("/api/vault-status", get(api::vault_status_handler))
        .route("/api/graph", get(crate::graph_api::graph_handler))
        .route("/api/ws-ticket", post(auth::ws_ticket_handler))
        .route(
            follow_upstream::FOLLOW_PATH,
            get(follow_upstream::status_handler)
                .put(follow_upstream::set_handler)
                .delete(follow_upstream::clear_handler),
        )
        .route(
            device_auth::DEVICE_CODE_PATH,
            post(device_auth::device_code_handler),
        )
        .route(
            device_auth::EXCHANGE_PATH,
            post(device_auth::exchange_handler),
        )
        .route(
            device_auth::devices::DEVICES_PATH,
            get(device_auth::devices::list_handler),
        )
        .route(
            device_auth::devices::CURRENT_DEVICE_PATH,
            axum::routing::delete(device_auth::devices::delete_current_handler),
        )
        .route(
            device_auth::devices::DEVICE_PATH,
            axum::routing::delete(device_auth::devices::delete_handler),
        )
        .route(
            device_auth::devices::KEEP_PATH,
            post(device_auth::devices::keep_handler),
        )
        .route(
            device_auth::devices::ROTATE_PATH,
            post(device_auth::devices::rotate_handler),
        )
        .route(
            "/api/admin/broadcast",
            axum::routing::post(api::admin_broadcast_handler),
        )
}

/// Notes, folders, the tree, search and what the vault reports about itself.
fn note_routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/search", get(api::search_handler))
        .route(
            "/api/note",
            get(api::note_read_handler)
                .put(vault_api::note_update_handler)
                .delete(note_trash::note_delete_handler),
        )
        .route("/api/note/trash", get(note_trash::trash_list_handler))
        .route("/api/note/trash/read", get(note_trash::trash_read_handler))
        .route(
            "/api/note/trash/restore",
            post(note_trash::trash_restore_handler),
        )
        .route(
            "/api/note/trash/purge",
            post(note_trash::trash_purge_handler),
        )
        .route(
            "/api/note/trash/empty",
            post(note_trash::trash_empty_handler),
        )
        .route("/api/note/import", note_import::route())
        .route("/api/note/version", get(note_undo::note_version_handler))
        .route(
            "/api/note/restore-version",
            post(note_undo::restore_version_handler),
        )
        .route(
            "/api/turn/undo",
            get(turn_undo::turn_undo_status_handler).post(turn_undo::turn_undo_handler),
        )
        .route("/api/note/create", post(vault_api::note_create_handler))
        .route("/api/meetings/new", post(meeting_new::new_meeting_handler))
        .route("/api/note/move", post(vault_api::note_move_handler))
        .route("/api/folder/move", post(vault_api::folder_move_handler))
        .route(
            "/api/prefs",
            get(prefs_api::prefs_get_handler).put(prefs_api::prefs_put_handler),
        )
        .route(
            "/api/reminders",
            get(reminders_api::list_handler).post(reminders_api::create_handler),
        )
        .route(
            "/api/reminders/{id}",
            patch(reminders_api::patch_handler).delete(reminders_api::delete_handler),
        )
        .route(
            "/api/reminders/{id}/done",
            post(reminders_api::done_handler),
        )
        .route(
            "/api/reminders/{id}/snooze",
            post(reminders_api::snooze_handler),
        )
        .route("/api/note/versions", get(vault_api::note_versions_handler))
        .route("/api/note/link", post(note_ids::note_link_handler))
        .route("/api/note/by-id/{id}", get(note_ids::note_by_id_handler))
        .route("/api/note/review", post(vault_api::note_review_handler))
        .route("/api/note/seen", post(vault_api::note_seen_handler))
        .route("/api/note/pdf", get(vault_api::note_pdf_handler))
        .route("/api/note/export", get(vault_api::note_export_handler))
        .route("/api/vault/folders", get(vault_api::folders_handler))
        .route("/api/vault/health", get(vault_health_api::health_handler))
        .route(
            "/api/vault/health/scan",
            post(vault_health_api::scan_handler),
        )
        .route(
            "/api/vault/health/ignore",
            post(vault_health_api::ignore_handler),
        )
        .route(
            "/api/vault/health/unignore",
            post(vault_health_api::unignore_handler),
        )
        .route(
            "/api/vault/health/set-aside",
            post(vault_health_api::set_aside_handler),
        )
        .route(
            "/api/vault/health/count-again",
            post(vault_health_api::count_again_handler),
        )
        .route(
            "/api/vault/health/apply",
            post(vault_health_api::apply_handler),
        )
        .route(
            "/api/vault/health/undo",
            post(vault_health_api::undo_handler),
        )
        .route("/api/vault-signals", get(vault_api::signals_handler))
        .route("/api/tree", get(api::tree_handler))
}

/// Settings, the HQ Suite, adoption and offers, first-run setup, usage and budgets.
fn settings_routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/settings", get(settings_api::settings_handler))
        .route("/api/machines", get(machines_api::machines_handler))
        .route(
            "/api/machines/{name}/access",
            post(machines_api::access_handler),
        )
        .route("/api/chatgpt", get(chatgpt_signin_api::status_handler))
        .route(
            "/api/chatgpt/signin",
            post(chatgpt_signin_api::start_handler).delete(chatgpt_signin_api::cancel_handler),
        )
        .route(
            "/api/chatgpt/signin/callback",
            post(chatgpt_signin_api::callback_handler),
        )
        .route(
            "/api/chatgpt/signout",
            post(chatgpt_signin_api::signout_handler),
        )
        .route(
            "/api/chatgpt/settings",
            post(chatgpt_signin_api::settings_handler),
        )
        .route(
            "/api/chatgpt/models",
            get(chatgpt_signin_api::models_handler),
        )
        .route(
            "/api/copilot/signin",
            get(copilot_signin_api::status_handler)
                .post(copilot_signin_api::start_handler)
                .delete(copilot_signin_api::cancel_handler),
        )
        .route(
            "/api/copilot/signout",
            post(copilot_signin_api::signout_handler),
        )
        .route("/api/models", get(model_api::list_handler))
        .route("/api/model", post(model_api::pick_handler))
        .route("/api/model/background", post(model_api::background_handler))
        .route(
            "/api/settings/cards/{id}",
            get(settings_cards::view_handler).post(settings_cards::change_handler),
        )
        .route(
            "/api/settings/provider-key",
            post(provider_keys::replace_handler),
        )
        .route(
            "/api/capabilities",
            get(capabilities_api::capabilities_handler),
        )
        .merge(suite_routes())
        .merge(app_notes::routes())
        .merge(app_keys_api::routes())
        .route("/api/adoption", get(adoption_api::adoption_handler))
        .route(
            "/api/tool-predictor/report",
            get(tool_predictor::report_handler),
        )
        .route("/api/offers/replay", get(adoption_api::replay_handler))
        .route("/api/suggestions/now", get(now_api::now_handler))
        .route("/api/suggestions/now/answer", post(now_api::answer_handler))
        .route("/api/offers/answer", post(offers_api::answer_handler))
        .route("/api/offers/never", post(offers_api::never_handler))
        .route("/api/offers/fewer", post(offers_api::fewer_handler))
        .route("/api/offers/summary", get(offers_api::summary_handler))
        .route("/api/offers/clear", post(offers_api::clear_handler))
        // What HQ remembers: the owner's own page. Owner-only, and Lite does not serve it.
        .route("/api/memory", get(memory_api::list_handler))
        .route("/api/memory/export", get(memory_api::export_handler))
        .route("/api/memory/saved", get(memory_api::saved_handler))
        .route("/api/memory/{id}", get(memory_api::get_handler))
        .route("/api/memory/{id}/edit", post(memory_api::edit_handler))
        .route("/api/memory/{id}/pin", post(memory_api::pin_handler))
        .route(
            "/api/memory/{id}/standing",
            post(memory_api::standing_handler),
        )
        .route(
            "/api/memory/{id}/not-useful",
            post(memory_api::not_useful_handler),
        )
        .route("/api/memory/{id}/forget", post(memory_api::forget_handler))
        .route(
            "/api/memory/changes/{new}/{old}",
            post(memory_api::change_handler),
        )
        .route("/api/setup/status", get(setup_api::status_handler))
        .route("/api/setup/test", post(setup_api::test_handler))
        .route("/api/setup/provider", post(setup_api::provider_handler))
        .route("/api/chat-apps", get(chat_apps::status_handler))
        .route(
            "/api/chat-apps/{platform}",
            post(chat_apps::save_handler).delete(chat_apps::delete_handler),
        )
        .route(
            "/api/chat-apps/{platform}/verify",
            post(chat_apps::verify_handler),
        )
        .route(
            "/api/chat-apps/{platform}/pair",
            post(chat_apps::pair_handler),
        )
        .route("/api/system/restart", post(restart_api::restart_handler))
        .route(
            "/api/copilot-usage",
            get(copilot_usage_api::copilot_usage_handler),
        )
        .route(
            "/api/lane-quotas",
            get(lane_quotas_api::lane_quotas_handler),
        )
        .route(
            "/api/openrouter-usage",
            get(openrouter_usage_api::openrouter_usage_handler),
        )
        .route(
            "/api/budgets",
            get(budgets_api::budgets_handler).put(budgets_api::put_budgets_handler),
        )
        .route(
            "/api/usage/forecast",
            get(usage_forecast_api::usage_forecast_handler),
        )
        .route(
            "/api/usage/providers",
            get(usage_providers_api::usage_providers_handler),
        )
}

/// Pins, vault assets, chat uploads and threads, coder sessions, helper setup and fetch sites.
fn chat_routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route("/api/pinned", get(api::pinned_handler))
        .route("/api/pin", axum::routing::post(api::pin_toggle_handler))
        .route("/api/vault-asset", get(api::vault_asset_handler))
        .route("/api/chat/uploads", chat_uploads::route())
        .route("/api/signature", signature_api::route())
        .route("/api/signature/photo", signature_api::photo_route())
        .route(
            "/api/threads",
            get(threads_api::list_threads_handler).post(threads_api::create_thread_handler),
        )
        .route("/api/shelf", get(shelf_api::shelf_handler))
        .route("/api/lock", get(app_lock_api::lock_status_handler))
        .route("/api/lock/unlock", post(app_lock_api::unlock_handler))
        .route("/api/lock/lock", post(app_lock_api::lock_handler))
        .route("/api/lock/pin", post(app_lock_api::set_pin_handler))
        .route("/api/lock/remove", post(app_lock_api::remove_pin_handler))
        .route(
            "/api/lock/reset/challenge",
            post(app_lock_reset::challenge_handler),
        )
        .route("/api/lock/reset", post(app_lock_reset::reset_handler))
        .route(
            "/api/threads/search",
            get(thread_search_api::search_threads_handler),
        )
        .route(
            "/api/threads/{thread_id}/messages",
            get(threads_api::get_thread_messages_handler),
        )
        .route("/api/work", get(work_api::list_handler))
        .route(
            "/api/topics/config",
            get(topics_api::config_handler).put(topics_api::set_config_handler),
        )
        .route(
            "/api/topics",
            get(topics_api::list_handler).post(topic_notes_api::create_handler),
        )
        .route(
            "/api/topics/cards/{message_id}",
            post(topic_cards_api::answer_handler),
        )
        .route("/api/topics/locate", get(topics_api::locate_handler))
        .route("/api/topics/fold", post(topics_api::fold_handler))
        .route(
            "/api/threads/{thread_id}/edit-impact",
            get(topic_send::impact_handler),
        )
        .route(
            "/api/topics/events/{event_id}/undo",
            post(topics_api::undo_handler),
        )
        .route("/api/topics/{id}", get(topics_api::detail_handler))
        .route("/api/topics/{id}/chat", post(topic_chat_api::open_handler))
        .route(
            "/api/topics/{id}/messages",
            get(topics_api::messages_handler),
        )
        .route("/api/topics/{id}/rename", post(topics_api::rename_handler))
        .route("/api/topics/{id}/merge", post(topics_api::merge_handler))
        .route("/api/topics/{id}/move", post(topics_api::move_handler))
        .route(
            "/api/topics/{id}/keep-open",
            post(topics_api::keep_open_handler),
        )
        .route(
            "/api/topics/{id}/notes",
            get(topic_notes_api::notes_handler),
        )
        .route(
            "/api/topics/{id}/notes/add",
            post(topic_notes_api::add_note_handler),
        )
        .route(
            "/api/topics/{id}/notes/remove",
            post(topic_notes_api::remove_note_handler),
        )
        .route(
            "/api/topics/{id}/folders/bind",
            post(topic_notes_api::bind_folder_handler),
        )
        .route(
            "/api/topics/{id}/folders/unbind",
            post(topic_notes_api::unbind_folder_handler),
        )
        .route("/api/topics/{id}/remove", post(topics_api::remove_handler))
        .route(
            "/api/topics/{id}/bring-back",
            post(topics_api::bring_back_handler),
        )
        .route(
            "/api/threads/{thread_id}/messages/{message_id}/star",
            post(star_api::star_handler),
        )
        .route(
            "/api/threads/{thread_id}/window",
            get(thread_search_api::thread_window_handler),
        )
        .route(
            "/api/threads/{thread_id}/timings",
            get(threads_api::thread_timings_handler),
        )
        .route(
            "/api/threads/{thread_id}/rename",
            axum::routing::post(threads_api::rename_thread_handler),
        )
        .route(
            "/api/threads/{thread_id}/private",
            axum::routing::post(threads_api::private_thread_handler),
        )
        .route(
            "/api/threads/{thread_id}/archive",
            axum::routing::post(threads_api::archive_thread_handler),
        )
        .route(
            "/api/threads/{thread_id}/unarchive",
            axum::routing::post(threads_api::unarchive_thread_handler),
        )
        .route(
            "/api/threads/{thread_id}/stop",
            axum::routing::post(threads_api::stop_thread_handler),
        )
        .route(
            "/api/threads/{thread_id}/send-now",
            axum::routing::post(threads_api::send_now_thread_handler),
        )
        // Owner only: cuts a pasted secret out of every stored copy (never takes the secret).
        .route(
            "/api/chat/messages/{id}/scrub-secret",
            post(chat_scrub_api::scrub_secret_handler),
        )
        .route(
            "/api/chat-folders/{thread}",
            get(chat_folders_api::list_handler),
        )
        .route(
            "/api/chat-folders/{thread}/{id}",
            axum::routing::delete(chat_folders_api::revoke_handler),
        )
        .route("/api/helper-setup", get(helper_setup_api::list_handler))
        .route(
            "/api/helper-setup/{host}/{action}",
            axum::routing::post(helper_setup_api::action_handler),
        )
        .route(
            "/api/fetch-sites",
            get(fetch_sites_api::list_handler).post(fetch_sites_api::add_domain_handler),
        )
        .route(
            "/api/fetch-sites/{host}",
            axum::routing::delete(fetch_sites_api::forget_handler),
        )
        .route("/api/approval-rules", get(approval_rules_api::list_handler))
        .route(
            "/api/approval-rules/{id}",
            axum::routing::delete(approval_rules_api::revoke_handler),
        )
}

/// The inbox: notifications, their actions, the tidy and web push.
fn notification_routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route(
            "/api/notifications",
            get(notifications_api::list_notifications_handler),
        )
        .route(
            "/api/notifications/{id}/action",
            axum::routing::post(notifications_api::notification_action_handler),
        )
        .route(
            "/api/notifications/{id}/restore",
            axum::routing::post(notifications_api::restore_notification_handler),
        )
        .route(
            "/api/notifications/{id}/answer",
            post(dialog_answer::answer_handler),
        )
        .route("/api/asks/{ask_id}/answer", post(ask_api::answer_handler))
        .route("/api/asks/{ask_id}/snooze", post(ask_api::snooze_handler))
        .route(
            "/api/notifications/mark-all-read",
            axum::routing::post(notifications_api::mark_all_read_handler),
        )
        .route(
            "/api/notifications/approve-low-risk",
            post(batch_approve::approve_low_risk_handler),
        )
        .route(
            "/api/notifications/archive-all",
            post(notifications_api::archive_all_handler),
        )
        .route(
            "/api/notifications/read-all",
            post(notifications_api::read_all_handler),
        )
        .route(
            "/api/notifications/clear-done",
            post(notifications_api::clear_done_handler),
        )
        .route(
            "/api/notifications/restore",
            post(notifications_api::restore_many_handler),
        )
        .route(
            "/api/notifications/restore-cleared",
            post(notifications_api::restore_cleared_handler),
        )
        .route(
            "/api/notifications/{id}/read",
            post(notifications_api::read_handler),
        )
        .route(
            "/api/notifications/silences",
            get(notifications_api::silences_handler).post(notifications_api::silence_handler),
        )
        .route(
            "/api/notifications/silences/{topic}",
            axum::routing::delete(notifications_api::unsilence_handler),
        )
        .route(
            "/api/notifications/push",
            get(web_push::api::status_handler),
        )
        .route(
            "/api/notifications/push/subscribe",
            post(web_push::api::subscribe_handler),
        )
        .route(
            "/api/notifications/push/unsubscribe",
            post(web_push::api::unsubscribe_handler),
        )
        .route(
            "/api/notifications/push/test",
            post(web_push::api::test_handler),
        )
}

/// Tasks and everything that hangs off them: initiatives, time, grants, session folders, verification.
fn task_routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route(
            "/api/spaces",
            get(tasks_api::list_spaces_handler).post(tasks_api::create_space_handler),
        )
        .route(
            "/api/folders",
            get(tasks_api::list_folders_handler).post(tasks_api::create_folder_handler),
        )
        .route(
            "/api/initiatives",
            get(tasks_api::list_initiatives_handler).post(tasks_api::create_initiative_handler),
        )
        .route(
            "/api/tasks",
            get(tasks_api::list_tasks_handler).post(tasks_api::create_task_handler),
        )
        .route(
            "/api/tasks/{id}",
            get(tasks_api::get_task_handler)
                .patch(tasks_api::update_task_handler)
                .delete(tasks_api::delete_task_handler),
        )
        .route(
            "/api/tasks/{id}/related",
            get(tasks_api::related_tasks_handler),
        )
        .route(
            "/api/tasks/shelve",
            axum::routing::post(tasks_api::shelve_tasks_handler),
        )
        .route(
            "/api/tasks/unshelve",
            axum::routing::post(tasks_api::unshelve_tasks_handler),
        )
        .route(
            "/api/tasks/shelve-completed",
            axum::routing::post(tasks_api::shelve_completed_handler),
        )
        .route(
            "/api/initiatives/{id}/shelf",
            axum::routing::post(tasks_api::shelve_initiative_handler),
        )
        .route(
            "/api/tasks/{id}/comments",
            get(tasks_api::list_comments_handler).post(tasks_api::add_comment_handler),
        )
        .route(
            "/api/tasks/{id}/work-sessions",
            get(tasks_api::list_work_sessions_handler),
        )
        .route("/api/tasks/{id}/time", get(tasks_api::task_time_handler))
        .route(
            "/api/tasks/{id}/links",
            get(tasks_api::list_task_links_handler),
        )
        .route(
            "/api/tasks/{id}/restore",
            axum::routing::post(tasks_api::restore_task_handler),
        )
        .route("/api/tasks/linked", get(tasks_api::tasks_linked_to_handler))
        .route(
            "/api/tasks/{id}/free",
            axum::routing::post(task_claims_api::free_task_handler),
        )
        // Folders the owner approved for connector and handoff-key sessions. Owner only.
        .route("/api/sandbox-grants", get(sandbox_grants_api::list_handler))
        .route(
            "/api/secrets/pending",
            get(secrets_api::list_pending_handler),
        )
        .route(
            "/api/secrets/fulfill/{id}",
            post(secrets_api::fulfill_handler),
        )
        .route(
            "/api/secrets/cancel/{id}",
            post(secrets_api::cancel_handler),
        )
        .route(
            "/api/sandbox-grants/summary",
            get(sandbox_grants_api::summary_handler),
        )
        .route(
            "/api/sandbox-grants/rules",
            get(sandbox_grants_api::rules_handler),
        )
        .route(
            "/api/sandbox-grants/starters",
            get(sandbox_grants_api::starters_handler),
        )
        .route(
            "/api/sandbox-grants/profiles",
            get(sandbox_grants_api::profiles_handler),
        )
        .route(
            "/api/sandbox-grants/profile",
            post(sandbox_grants_api::bind_handler),
        )
        .route(
            "/api/sandbox-grants/{id}/revoke",
            post(sandbox_grants_api::revoke_handler),
        )
        .route(
            "/api/session-folders",
            get(session_folders_api::list_handler),
        )
        .route(
            "/api/session-folders/{id}",
            axum::routing::delete(session_folders_api::revoke_handler),
        )
        // Task verification: the owner's side. The web credential is the owner's; /mcp keys never
        // reach these routes.
        .route(
            "/api/verification/status",
            get(verification_api::status_handler),
        )
        .route(
            "/api/verification/briefing",
            get(verification_api::briefing_handler),
        )
        .route(
            "/api/verification/sweeps",
            get(verification_api::list_sweeps_handler).post(verification_api::create_sweep_handler),
        )
        .route(
            "/api/verification/sweeps/{id}",
            get(verification_api::get_sweep_handler),
        )
        .route(
            "/api/verification/sweeps/{id}/run",
            post(verification_api::run_sweep_handler),
        )
        .route(
            "/api/verification/sweeps/{id}/pause",
            post(verification_api::pause_sweep_handler),
        )
        .route(
            "/api/verification/sweeps/{id}/cancel",
            post(verification_api::cancel_sweep_handler),
        )
        .route(
            "/api/verification/sweeps/{id}/apply",
            post(verification_api::apply_sweep_handler),
        )
        .route(
            "/api/verification/sweeps/{id}/undo",
            post(verification_api::undo_sweep_handler),
        )
        .route(
            "/api/verification/audits",
            get(verification_api::audits_handler),
        )
        .route(
            "/api/verification/audits/{id}",
            post(verification_api::answer_audit_handler),
        )
        .route(
            "/api/verification/holds",
            get(verification_api::holds_handler),
        )
        .route(
            "/api/verification/holds/{id}/veto",
            post(verification_api::veto_handler),
        )
        .route(
            "/api/tasks/{id}/verification",
            get(verification_api::task_verification_handler),
        )
        .route(
            "/api/tasks/{id}/reverify",
            post(verification_api::reverify_handler),
        )
        .route("/api/tasks/stale", get(tasks_api::stale_tasks_handler))
        .route(
            "/api/tasks/{id}/checkpoint",
            get(tasks_api::task_checkpoint_handler),
        )
        .route(
            "/api/tasks/{id}/activity",
            get(tasks_api::task_activity_handler),
        )
        .route(
            "/api/tasks/{id}/decisions",
            get(tasks_api::task_decisions_handler),
        )
        .route(
            "/api/initiatives/{id}/activity",
            get(tasks_api::initiative_activity_handler),
        )
        .route("/api/task-time-report", get(tasks_api::time_report_handler))
        .route(
            "/api/work-sessions",
            get(tasks_api::recent_work_sessions_handler),
        )
}

/// Work sessions, helper runs, the workbench and harness sessions.
fn session_routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route(
            "/api/threads/{thread_id}/helper-runs",
            get(helper_runs_api::list_thread_runs_handler),
        )
        .route(
            "/api/helper-runs",
            get(helper_runs_api::search_runs_handler),
        )
        .route(
            "/api/threads/{thread_id}/sessions",
            get(sessions_api::list_thread_sessions_handler),
        )
        .route(
            "/api/harness-sessions",
            get(sessions_api::list_all_handler).post(workbench_api::spawn_handler),
        )
        // Owner-only: teams of helpers, and one stop for a whole team. Lite does not serve them.
        .route("/api/teams", get(teams_api::list_handler))
        .route("/api/teams/{id}/stop", post(teams_api::stop_handler))
        // Owner-only: what agents did, and the agents that can reach HQ. Lite does not serve them.
        .route(
            "/api/agent-activity",
            get(agent_activity_api::activity_handler),
        )
        .route("/api/agents", get(agent_activity_api::agents_handler))
        .route(
            "/api/agents/{id}/pause",
            post(agent_activity_api::pause_handler),
        )
        .route(
            "/api/agents/{id}/resume",
            post(agent_activity_api::resume_handler),
        )
        // Owner-only: spend per desk and the owner's cap for one desk. Lite does not serve them.
        .route(
            "/api/harness-sessions/spend",
            get(desk_cap_api::spend_handler),
        )
        .route(
            "/api/harness-sessions/{id}/cap",
            put(desk_cap_api::set_cap_handler),
        )
        // Owner-only: the owner's goals (`docs/GOALS.md`). Lite does not serve them.
        .route("/api/goals", get(goals_api::list_handler))
        .route("/api/goals/{id}", get(goals_api::get_handler))
        .route("/api/goals/{id}/pause", post(goals_api::pause_handler))
        .route("/api/goals/{id}/drop", post(goals_api::drop_handler))
        .route("/api/goals/{id}/resume", post(goals_api::resume_handler))
        .route("/api/goals/{id}/steer", post(goals_api::steer_handler))
        // Owner-only: what waits for the owner's one tap (`docs/HANDOFFS.md`).
        .route("/api/handoffs", get(handoff_api::list_handler))
        .route(
            "/api/handoffs/file-safe",
            post(handoff_api::file_safe_handler),
        )
        // Owner-only: the morning, midday and evening briefs (`docs/BRIEFS.md`).
        .route("/api/briefs/current", get(briefs_api::current_handler))
        .route("/api/briefs/{id}/ack", post(briefs_api::ack_handler))
        .route("/api/briefs/{id}/skip", post(briefs_api::skip_handler))
        .route("/api/briefs/{id}/snooze", post(briefs_api::snooze_handler))
        .route("/api/briefs/{id}/undo", post(briefs_api::undo_handler))
        .route(
            "/api/briefs/{id}/row-act",
            post(briefs_api::row_act_handler),
        )
        .route(
            "/api/briefs/{id}/kickoff",
            post(briefs_api::kickoff_handler),
        )
        .route(
            "/api/briefs/{id}/suggestion",
            post(briefs_api::suggestion_handler),
        )
        // The desktop says a device waits for its digits; it only informs, nothing here pairs.
        .route(
            "/api/desktop/pairing-pending",
            post(pairing_pending::pending_handler),
        )
        // The owner sees a computer's screen and clicks and types on it. Owner-only; Lite does not
        // serve it.
        .route("/api/screen", get(screen_api::list_handler))
        .route("/api/screen/activity", get(screen_api::activity_handler))
        .route("/api/screen/{host}/stop", post(screen_api::stop_handler))
        .route("/api/screen/{host}/look", post(screen_api::look_handler))
        .route("/api/screen/{host}/act", post(screen_api::act_handler))
        .route(
            "/api/screen/{host}/clipboard",
            post(screen_api::clipboard_handler),
        )
        .route(
            "/api/screen/{host}/unlock",
            post(screen_api::unlock_handler),
        )
        .route(
            "/api/screen/{host}/phone",
            post(screen_api::add_phone_handler),
        )
        .route(
            "/api/screen/{host}/phone/restore",
            post(screen_api::restore_phone_handler),
        )
        .route(
            "/api/screen/{host}/keep-out",
            post(screen_api::keep_out_handler),
        )
        // A live terminal on the owner's computers. A shell, so owner-only like the screen.
        .route("/api/terminals", get(terminals_api::list_handler))
        .route(
            "/api/terminals/{host}/view",
            post(terminals_api::view_handler),
        )
        .route(
            "/api/terminals/{host}/input",
            post(terminals_api::input_handler),
        )
        .route(
            "/api/terminals/{host}/resize",
            post(terminals_api::resize_handler),
        )
        .route(
            "/api/terminals/{host}/open",
            post(terminals_api::open_handler),
        )
        .route("/api/workbench/hosts", get(workbench_api::hosts_handler))
        .route(
            "/api/workbench/lockdown",
            post(workbench_api::lockdown_handler),
        )
        // The owner's one control that takes everything back. Owner-only; Lite does not serve it.
        .route("/api/stop-everything", post(stop_everything::stop_handler))
        // Skip permissions: HQ asks nothing until the owner turns it off. Owner-only.
        .route(
            "/api/skip-permissions",
            get(skip_permissions_api::status_handler).post(skip_permissions_api::on_handler),
        )
        .route(
            "/api/skip-permissions/off",
            post(skip_permissions_api::off_handler),
        )
        // Walk-away mode: HQ carries on without asking for a stretch the owner chose. Owner-only.
        .route(
            "/api/walk-away",
            get(walk_away_api::status_handler).post(walk_away_api::start_handler),
        )
        .route("/api/walk-away/extend", post(walk_away_api::extend_handler))
        .route("/api/walk-away/stop", post(walk_away_api::stop_handler))
        // A live spoken talk: its record, look ups and the work handed over in it. Owner-only; Lite
        // does not serve it, and nothing here says yes to a request that waits for the owner.
        .route("/api/talk", post(talk_api::start_handler))
        // The same talk run here, for a phone that hears and speaks and has no model of its own.
        .route("/api/talk/live", get(talk_api::live_handler))
        // Whether a provider's model may answer in a talk: the owner's own tap, never the chat's.
        .route(
            "/api/talk/settings",
            get(talk_api::settings_handler).put(talk_api::change_settings_handler),
        )
        .route(
            "/api/talk/{id}",
            get(talk_api::read_handler).delete(talk_api::forget_handler),
        )
        .route("/api/talk/{id}/lines", post(talk_api::lines_handler))
        .route("/api/talk/{id}/look", post(talk_api::look_handler))
        .route("/api/talk/{id}/hand", post(talk_api::hand_handler))
        .route("/api/talk/{id}/change", post(talk_api::change_handler))
        .route("/api/talk/{id}/plan", post(talk_api::plan_handler))
        .route("/api/talk/{id}/earlier", post(talk_api::earlier_handler))
        .route("/api/talk/{id}/stop", post(talk_api::stop_handler))
        .route("/api/talk/{id}/news", post(talk_api::news_handler))
        .route("/api/talk/{id}/cards", post(talk_api::cards_handler))
        .route("/api/talk/{id}/answer", post(talk_api::answer_handler))
        .route("/api/talk/{id}/pick", post(talk_api::pick_handler))
        .route("/api/talk/{id}/decline", post(talk_api::decline_handler))
        .route("/api/talk/{id}/end", post(talk_api::end_handler))
        // HQ beside a desk: one read-only turn, never typed into the desk. Owner-only; Lite does not serve it.
        .route("/api/desks/ask", post(desks_ask::ask_handler))
        .route(
            "/api/workbench/hosts/{host}/dirs",
            get(workbench_api::list_dirs_handler).post(workbench_api::make_dir_handler),
        )
        .route(
            "/api/harness-sessions/{id}/pause",
            post(envelope_api::pause_handler),
        )
        .route(
            "/api/harness-sessions/{id}/stop",
            post(workbench_api::stop_handler),
        )
        .route(
            "/api/harness-sessions/{id}/revoke-unsandboxed",
            post(workbench_api::revoke_unsandboxed_handler),
        )
        .route(
            "/api/harness-sessions/{id}/resume",
            post(workbench_api::resume_handler),
        )
        .route(
            "/api/harness-sessions/{id}/rename",
            post(workbench_api::rename_handler),
        )
        .route(
            "/api/harness-sessions/{id}/archive",
            post(workbench_api::archive_handler),
        )
        .route(
            "/api/harness-sessions/{id}",
            get(sessions_api::get_session_handler),
        )
        .route(
            "/api/harness-sessions/{id}/screen",
            get(sessions_api::screen_handler),
        )
        .route(
            "/api/harness-sessions/{id}/screen/stream",
            get(sessions_api::screen_stream_handler),
        )
        .route(
            "/api/harness-sessions/{id}/send",
            post(sessions_api::send_handler),
        )
        .route(
            "/api/harness-sessions/{id}/answers",
            get(sessions_api::answers_handler),
        )
        .route(
            "/api/harness-sessions/{id}/answer",
            post(sessions_api::answer_handler),
        )
        .route(
            "/api/harness-sessions/{id}/adopt",
            post(sessions_api::adopt_handler),
        )
        .route(
            "/api/harness-sessions/{id}/goal",
            post(sessions_api::set_goal_handler),
        )
        .route(
            "/api/harness-sessions/{id}/unwatch",
            post(sessions_api::unwatch_handler),
        )
        .route(
            "/api/harness-sessions/{id}/diff",
            get(edge_api::diff_handler),
        )
        .route("/api/edge/network", post(edge_api::network_handler))
}

/// The Gmail hook, the JSON 404s and `/mcp`. Merged last: these wildcard routes must come after every specific route.
fn catch_all_routes(router: Router<Arc<WsState>>) -> Router<Arc<WsState>> {
    router
        .route(
            "/hooks/gmail",
            axum::routing::post(gmail_ingest::gmail_hook_handler),
        )
        // Unknown server paths 404 as JSON instead of falling through to the PWA shell.
        .route("/api/{*rest}", axum::routing::any(not_found_json))
        .route("/ws/{*rest}", axum::routing::any(not_found_json))
        .route("/hooks/{*rest}", axum::routing::any(not_found_json))
        .route("/mcp/{*rest}", axum::routing::any(not_found_json))
        // OAuth clients probe here after a 401; a disabled connector must not answer with the shell.
        .route("/.well-known/{*rest}", axum::routing::any(not_found_json))
        .route("/mcp", axum::routing::post(mcp_http::mcp_handler))
}

pub fn create_router(state: Arc<WsState>) -> Router {
    state.load_configured_state();
    let static_dir = state
        .static_dir
        .as_deref()
        .unwrap_or(std::path::Path::new("web/dist"))
        .to_path_buf();

    // An agent's `office_edit` write reaches open pages as a `note_changed` event.
    let announcer = state.clone();
    hq_tool_api::office::set_note_listener(Some(Box::new(move |note, revision| {
        announcer.announce_note(note, revision);
    })));
    edge_api::install_progress_listener(state.clone());
    notifications_watch::spawn_notifications_watcher(state.clone());
    web_push::spawn_dispatcher(state.clone());
    reply_notice::spawn(state.clone());
    hq_memory::tiny::needs_owner::spawn(state.db.clone());
    topic_idle::spawn(state.clone());
    tasks_watch::spawn_tasks_watcher(state.clone());
    routine_runner::spawn_routine_runner(state.clone());
    watcher_api::spawn_watcher_turns(state.clone());
    let route_times = Arc::new(self_watch_api::RouteTimes::default());
    self_watch_api::spawn_flush(route_times.clone(), state.db.clone());
    owner_resume::spawn_owner_resume(state.clone());
    parked_work_wake::spawn_parked_work_wake(state.clone());
    // Both act on coding-agent sessions and sub-agent runs, which Lite does not have.
    if !state.profile().is_lite() {
        session_driver::spawn_session_driver(state.clone());
        subagent_followup::spawn_subagent_followup(state.clone());
        pr_watch_wake::spawn_pr_watch_wake(state.clone());
    }

    let lockbox = google_connect_api::routes(lockbox_api::routes(Router::new()));
    let lockbox = lockbox_sign_in_api::routes(lockbox);
    let lockbox = sent_api::routes(lockbox);
    let lockbox = kibiina_api::routes(lockbox);
    let finance = finance_api::routes(tool_connect_api::routes(lockbox));
    let router = device_actions_api::routes(oauth::routes(finance, &state));
    let router = watcher_api::routes(router);
    let router = self_watch_api::routes(router);
    let router = core_routes(router);
    let router = note_routes(router);
    let router = settings_routes(router);
    let router = chat_routes(router);
    let router = notification_routes(router);
    let router = task_routes(router);
    let router = session_routes(router);
    let router = catch_all_routes(router);
    let router = match github_connect_api::flow_for(&state) {
        Some(flow) => router
            .merge(github_connect_api::browser_routes(flow.clone()))
            .merge(github_connect_api::lockbox_routes(flow.clone()))
            .merge(github_connect_api::owner_routes(flow).route_layer(
                axum::middleware::from_fn_with_state(
                    state.clone(),
                    github_connect_api::require_sign_in,
                ),
            )),
        None => router,
    };

    let app = router
        // Hashed build chunks: a missing one must 404, not come back as the HTML shell.
        // A `.br` file beside a chunk (the web build makes them for the first screen) is sent as is: nothing
        // is compressed per request, which on a phone is CPU and battery spent on every cold start.
        .nest_service(
            "/assets",
            ServeDir::new(static_dir.join("assets")).precompressed_br(),
        )
        // The PWA: static files, and index.html for every client-side route.
        // Added before the layers so they wrap it too.
        .fallback_service(
            ServeDir::new(&static_dir)
                .precompressed_br()
                .fallback(ServeFile::new(static_dir.join("index.html"))),
        )
        .layer(axum::middleware::from_fn(no_cache_shell))
        // How long HQ's own reads take, so a release that slows a screen is noticed. Innermost,
        // so it counts only what was let in.
        .layer(axum::middleware::from_fn_with_state(
            route_times,
            self_watch_api::time,
        ))
        // Slow mobile links: gzip/brotli the PWA's JS and CSS and every JSON response.
        .layer(tower_http::compression::CompressionLayer::new())
        // A Private chat's routes need a live unlock once a PIN is set, and are never cached.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            app_lock_gate::private_gate,
        ))
        // Inside auth: a request that is not allowed in at all is refused first, and one that is
        // reaches a route Lite serves only if the profile lists it.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            profile_gate::lite_gate,
        ))
        // While this device shows another HQ, that one answers. Inside auth, so the caller has
        // signed in here, and outside the profile gate, since the other HQ's own gates apply.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            follow_upstream::layer,
        ))
        // No yes is taken while HQ's own hands are on a screen, whichever HQ would answer it.
        .layer(axum::middleware::from_fn(
            screen_hands::refuse_while_driving,
        ))
        // Inside CORS, so preflight requests are answered before auth runs.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::web_auth_middleware,
        ))
        // Before auth, so a hostile page learns nothing from a 401.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            origin::origin_guard,
        ))
        .layer(cors_layer(state.allowed_origins.clone()))
        // Outermost, so CORS preflights and guard rejections carry the headers too.
        .layer(axum::middleware::from_fn_with_state(
            security_headers::content_security_policy(&static_dir),
            security_headers::set_security_headers,
        ))
        .with_state(state.clone());
    // The connector's TLS door serves this same router (a second one would start the watchers
    // above twice). It is a no-op unless `mcp_connector.tls` is on.
    tls::spawn_door(&state, app.clone());
    devices_door::spawn(&state, app.clone());
    phone_door::spawn(&state, app.clone());
    app
}

/// CORS grants read access only to origins the origin guard would let through.
pub(crate) fn cors_layer(allowed: Vec<String>) -> CorsLayer {
    let predicate = move |origin: &axum::http::HeaderValue, parts: &axum::http::request::Parts| {
        let host = parts
            .headers
            .get(axum::http::header::HOST)
            .and_then(|v| v.to_str().ok());
        origin
            .to_str()
            .is_ok_and(|o| origin::origin_allowed(o, host, &allowed))
    };
    CorsLayer::new()
        .allow_origin(tower_http::cors::AllowOrigin::predicate(predicate))
        .allow_methods([
            axum::http::Method::GET,
            axum::http::Method::POST,
            axum::http::Method::PATCH,
            axum::http::Method::PUT,
            axum::http::Method::DELETE,
            axum::http::Method::OPTIONS,
        ])
        .allow_headers([
            axum::http::header::CONTENT_TYPE,
            axum::http::header::AUTHORIZATION,
            axum::http::header::HeaderName::from_static("x-api-key"),
        ])
}

pub(crate) async fn not_found_json() -> axum::response::Response {
    axum::response::IntoResponse::into_response(error::ApiError::not_found())
}

/// A hashed build file never changes under its name: a browser or webview keeps it a year and asks
/// nothing on reload. Without this, the window revalidated every chunk on each open, one round trip
/// each, and through a phone's link those add up to seconds.
const IMMUTABLE_ASSET: &str = "public, max-age=31536000, immutable";

/// The fonts keep their names from release to release and never change under them, so a browser
/// holds one for a month without asking.
const KEPT_FONT: &str = "public, max-age=2592000";

/// The PWA shell and its service worker must revalidate on every load, or an
/// installed app keeps running an old build after a deploy. Hashed `/assets/` files are the
/// opposite: they are kept for good (a missing one is a 404 and is never kept).
pub(crate) async fn no_cache_shell(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let is_sw = req.uri().path() == "/sw.js";
    let is_asset = req.uri().path().starts_with("/assets/");
    let is_font = req.uri().path().starts_with("/fonts/");
    let mut res = next.run(req).await;
    if is_asset && res.status().is_success() {
        res.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static(IMMUTABLE_ASSET),
        );
        return res;
    }
    let kind = res
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    // A font that is not there comes back as the shell, which must not be kept as one.
    if is_font && kind.starts_with("font/") {
        res.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static(KEPT_FONT),
        );
        return res;
    }
    let is_html = kind.starts_with("text/html");
    if is_sw || is_html {
        res.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-cache"),
        );
    }
    res
}
