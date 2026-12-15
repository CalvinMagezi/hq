//! The owner's Pause and Resume for a helper or a team, and the two buttons of the question HQ
//! raises when it pauses a helper (`docs/security/JOB_ENVELOPES.md`).
//!
//! Owner-only. Pausing narrows and resuming widens, and nothing in `hq-tools`, `hq-mcp` or
//! `hq-agent` can reach the resume side: a test below fails if one names it.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::response::{IntoResponse, Response};
use hq_tools::harness_session::envelope::{self, owner};

use crate::WsState;
use crate::error::ApiError;

/// The buttons on a paused-helper question: bring the helper back, or leave it stopped.
pub(crate) const RESUME_ACTION: &str = "resume_helper";
pub(crate) const STOP_ACTION: &str = "stop_helper";

/// The session id inside a `job-envelope:<session>` dedup key.
fn session_of_key(key: &str) -> Option<&str> {
    key.strip_prefix(envelope::KEY_PREFIX)
        .filter(|s| !s.is_empty())
}

/// `POST /api/harness-sessions/{id}/pause`: pauses the helper and the helpers started for it.
pub(crate) async fn pause_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let db = Arc::new(state.db.clone());
    let now = chrono::Utc::now().timestamp();
    match tokio::task::spawn_blocking(move || owner::pause(&db, &id, now)).await {
        Ok(Ok(p)) => Json(serde_json::json!({
            "paused": p.paused,
            "not_stopped_yet": p.not_stopped,
        }))
        .into_response(),
        Ok(Err(e)) => ApiError::NotFound(e.to_string()).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// Lifts a pause and brings the helper and its team back. `Ok(None)` when it was not paused.
pub(crate) async fn resume_if_paused(
    state: &WsState,
    id: &str,
) -> Result<Option<serde_json::Value>, ApiError> {
    let paused = state
        .db
        .with_conn(|c| hq_db::helper_pauses::is_paused_conn(c, id))
        .map_err(ApiError::from)?;
    if !paused {
        return Ok(None);
    }
    let db = Arc::new(state.db.clone());
    let now = chrono::Utc::now().timestamp();
    match owner::resume(&db, id, now).await {
        Ok((back, failed)) => Ok(Some(serde_json::json!({
            "resumed": back,
            "could_not_resume": failed,
        }))),
        Err(e) => Err(ApiError::internal(e.to_string())),
    }
}

/// Refuses a paused-helper button on an item that is not one, and any other button on one.
pub(crate) fn guard(db: &hq_db::Database, val_id: &str, action: &str) -> Result<(), ApiError> {
    let source = hq_db::value_items::source_and_key(db, val_id)
        .ok()
        .flatten()
        .map(|(s, _)| s);
    let ours = action == RESUME_ACTION || action == STOP_ACTION;
    match source.as_deref() {
        Some(envelope::SOURCE) if !ours && action != "dismiss" => Err(ApiError::bad_request(
            "a paused helper is answered with Resume or Stop",
        )),
        _ if ours && source.as_deref() != Some(envelope::SOURCE) => Err(ApiError::bad_request(
            format!("{action} is only for a paused helper"),
        )),
        _ => Ok(()),
    }
}

/// Applies the owner's answer: Resume brings the helper back, Stop leaves it stopped for good
/// (the pause is lifted so the helper is an ordinary stopped one, which can still be resumed by hand).
pub(crate) async fn apply(state: &WsState, val_id: &str, action: &str) -> Result<(), ApiError> {
    if action != RESUME_ACTION && action != STOP_ACTION {
        return Ok(());
    }
    let Some((_, key)) = hq_db::value_items::source_and_key(&state.db, val_id)
        .map_err(|e| ApiError::internal(e.to_string()))?
    else {
        return Ok(());
    };
    let Some(session) = session_of_key(&key).map(str::to_string) else {
        return Ok(());
    };
    if action == RESUME_ACTION {
        resume_if_paused(state, &session).await.map(|_| ())
    } else {
        let now = chrono::Utc::now().timestamp();
        state
            .db_blocking(move |c| {
                hq_db::helper_pauses::resume_team_conn(c, &session, now).map(|_| ())
            })
            .await
            .map_err(ApiError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No model, helper or connector can lift a pause: the tools, the agent and the MCP gateway
    /// never name the owner's side. (The module that holds it and the tests of the envelope are the
    /// only files in `hq-tools` that do.)
    #[test]
    fn no_tool_or_mcp_path_can_resume_a_paused_helper() {
        const NAMES: [&str; 5] = [
            "envelope::owner",
            "owner::resume",
            "owner::pause",
            "resume_team",
            "helper_pauses::resume",
        ];
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for krate in ["hq-tools/src", "hq-mcp/src", "hq-agent/src"] {
            let mut stack = vec![crates.join(krate)];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()) {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                        continue;
                    }
                    let p = path.to_string_lossy().replace('\\', "/");
                    let allowed = p.ends_with("harness_session/envelope/owner.rs")
                        || p.ends_with("harness_session/envelope/tests.rs");
                    if allowed || path.extension().is_none_or(|e| e != "rs") {
                        continue;
                    }
                    let text = std::fs::read_to_string(&path).unwrap();
                    for name in NAMES {
                        assert!(
                            !text.contains(name),
                            "{p} names {name}: only the owner's routes may resume a paused helper"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_buttons_belong_to_a_paused_helper_question_only() {
        let db = hq_db::Database::open_memory().unwrap();
        let item = |source: &str, key: &str| {
            let it = hq_core::types::ValueItem::new(
                source,
                hq_core::types::ValueKind::ActionNeeded,
                "t",
                "b",
            )
            .with_dedup_key(key);
            hq_db::value_items::emit(&db, &it).unwrap();
            it.id
        };
        let ours = item(envelope::SOURCE, "job-envelope:h1");
        let other = item("something-else", "k");
        assert!(guard(&db, &ours, RESUME_ACTION).is_ok());
        assert!(guard(&db, &ours, STOP_ACTION).is_ok());
        assert!(guard(&db, &ours, "dismiss").is_ok());
        assert!(guard(&db, &ours, "approve").is_err());
        assert!(guard(&db, &other, RESUME_ACTION).is_err());
        assert!(guard(&db, &other, "approve").is_ok());
        assert_eq!(session_of_key("job-envelope:h1"), Some("h1"));
        assert_eq!(session_of_key("desk-cap:h1:100"), None);
    }
}
