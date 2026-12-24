//! Walk-away mode, the owner's half (`docs/security/WALK_AWAY.md`). The owner turns it on for a
//! stretch from the chat header; while it is on, HQ carries on without asking inside the work the
//! owner gave it, under the floor, and ends by itself (`hq_core::walk_away`).
//!
//! Start, extend and stop sit behind the owner's web token and nowhere else. No tool, helper or
//! connector can make this charter: the `charter` tool makes only a chat's own, under the chat's
//! scope, and `crates/hq-tools/tests/walk_away_stays_with_the_owner.rs` fails when anything outside
//! this module creates a charter under [`hq_core::walk_away::SCOPE`].

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use hq_core::charter::{Charter, EndWhy, Fields, Scope};
use hq_core::walk_away as wa;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

#[derive(Debug, Deserialize)]
pub(crate) struct StartBody {
    /// How long, in minutes: 5 to 1,440. There is no "until I turn it off".
    pub minutes: i64,
    /// One line on what the work is, shown to helpers and in the summary.
    #[serde(default)]
    pub note: Option<String>,
}

/// The repositories and extra work roots a walk-away reaches: the ones the owner already allowed
/// HQ to publish to, and the roots they listed for builds. Bad entries are left out, not refused.
fn reach(cfg: &hq_core::config::HqConfig) -> (Vec<String>, Vec<String>) {
    let mut repos: Vec<String> = cfg
        .github_write
        .repos
        .iter()
        .chain(cfg.agent_host.publish.repos.iter())
        .filter(|r| hq_core::publish_check::DestinationBinding::new(r, r, "hq/*").is_some())
        .cloned()
        .collect();
    repos.sort();
    repos.dedup();
    repos.truncate(hq_core::charter::MAX_LIST);
    let folders: Vec<String> = cfg
        .agent_host
        .host_run_work_roots
        .iter()
        .filter(|f| f.starts_with('/') && !f.contains("..") && f.matches('/').count() >= 2)
        .take(hq_core::charter::MAX_LIST)
        .cloned()
        .collect();
    (repos, folders)
}

/// Makes the walk-away charter, replacing one in force (a second start is a new stretch).
pub(crate) fn begin(
    db: &hq_db::Database,
    cfg: &hq_core::config::HqConfig,
    body: &StartBody,
    now: i64,
) -> Result<hq_db::charters::Row, ApiError> {
    let secs = wa::duration_secs(body.minutes).map_err(ApiError::bad_request)?;
    let note = body.note.as_deref().and_then(wa::clean_note);
    let (repos, folders) = reach(cfg);
    let charter = Charter::from_fields(Fields {
        goal: note.as_deref().unwrap_or("Walking away"),
        scope: Scope {
            repos,
            folders,
            ..Scope::default()
        },
        time_limit_secs: Some(secs),
        walk_away: true,
        ..Fields::default()
    })
    .map_err(ApiError::bad_request)?;
    hq_db::charters::create(db, wa::SCOPE, &charter, now)
        .map_err(|e| ApiError::Internal(e.to_string()))
}

/// What the header, the sheet and the banner read.
pub(crate) fn status_json(db: &hq_db::Database, now: i64) -> Value {
    let floor: Vec<&str> = wa::FLOOR_LINES.to_vec();
    let Some(row) = hq_db::charters::walk_away_now(db, now).ok().flatten() else {
        return json!({
            "active": false,
            "max_minutes": wa::MAX_HOURS * 60,
            "extend_minutes": wa::EXTEND_SECS / 60,
            "floor": floor,
        });
    };
    let note = (row.goal != "Walking away").then(|| row.goal.clone());
    json!({
        "active": true,
        "id": row.id,
        "started_at": row.created_at,
        "ends_at": row.ends_at,
        "minutes_left": ((row.ends_at - now).max(0) + 59) / 60,
        "note": note,
        "set_aside": hq_tools::charter::set_aside(db, &row).len(),
        "summary": hq_tools::charter::walk_away_summary(db, &row, now),
        "max_minutes": wa::MAX_HOURS * 60,
        "extend_minutes": wa::EXTEND_SECS / 60,
        "floor": floor,
    })
}

fn announce(state: &WsState) {
    state.announce_change("walk_away");
    crate::notifications_api::announce_inbox(state);
}

/// `GET /api/walk-away`
pub(crate) async fn status_handler(State(state): State<Arc<WsState>>) -> Response {
    Json(status_json(&state.db, chrono::Utc::now().timestamp())).into_response()
}

/// `POST /api/walk-away` `{minutes, note?}`
pub(crate) async fn start_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<StartBody>,
) -> Response {
    let cfg = state.hq_config.clone().unwrap_or_default();
    let now = chrono::Utc::now().timestamp();
    match begin(&state.db, &cfg, &body, now) {
        Ok(row) => {
            tracing::warn!(id = %row.id, minutes = body.minutes, "walk-away: the owner began");
            announce(&state);
            Json(status_json(&state.db, now)).into_response()
        }
        Err(e) => e.into_response(),
    }
}

/// `POST /api/walk-away/extend`: one more hour, never past a day from now.
pub(crate) async fn extend_handler(State(state): State<Arc<WsState>>) -> Response {
    let now = chrono::Utc::now().timestamp();
    let Some(row) = hq_db::charters::walk_away_now(&state.db, now)
        .ok()
        .flatten()
    else {
        return ApiError::Conflict("you are not walking away".into()).into_response();
    };
    let latest = now + wa::MAX_HOURS * 3600;
    match hq_db::charters::extend(&state.db, &row.id, wa::EXTEND_SECS, latest, now) {
        Ok(_) => {
            announce(&state);
            Json(status_json(&state.db, now)).into_response()
        }
        Err(e) => ApiError::Internal(e.to_string()).into_response(),
    }
}

/// `POST /api/walk-away/stop`: ends it now and raises the summary at once.
pub(crate) async fn stop_handler(State(state): State<Arc<WsState>>) -> Response {
    let now = chrono::Utc::now().timestamp();
    match hq_db::charters::end_scope(&state.db, wa::SCOPE, EndWhy::Stopped, now) {
        Ok(Some(row)) => {
            hq_tools::charter::tell_owner(&state.db, &row, now);
            tracing::warn!(id = %row.id, "walk-away: the owner stopped it");
            announce(&state);
            Json(status_json(&state.db, now)).into_response()
        }
        Ok(None) => Json(status_json(&state.db, now)).into_response(),
        Err(e) => ApiError::Internal(e.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests;
