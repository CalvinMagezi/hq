//! Native `hq-edge` live progress stream, network connectivity hook, and structured diff endpoint.

use axum::{
    Json,
    extract::{Path as AxumPath, State},
    response::{IntoResponse, Response},
};
use hq_tools::harness_session::edge::{self, progress::EdgeProgressEvent};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::WsState;
use crate::error::ApiError;

/// Serializes an [`EdgeProgressEvent`] into the `/ws` JSON frame sent to clients.
pub(crate) fn progress_frame(ev: &EdgeProgressEvent) -> String {
    json!({
        "type": "edge:progress",
        "session_id": ev.session_id,
        "phase": ev.phase,
        "repo": ev.repo,
        "branch": ev.branch,
        "files_touched": ev.files_touched,
        "files_touched_count": ev.files_touched_count,
        "started_at": ev.started_at,
        "pr_url": ev.pr_url,
        "blocked_reason": ev.blocked_reason,
        "owner_thread": ev.owner_thread,
        "network_paused": ev.network_paused,
        "diff": ev.diff,
    })
    .to_string()
}

/// Installs the in-process listener so every `hq-edge` phase transition, diff update, and
/// network pause/resume is pushed immediately over `/ws` (zero client polling).
pub(crate) fn install_progress_listener(state: Arc<WsState>) {
    edge::progress::set_progress_listener(Some(Arc::new(move |ev| {
        state.broadcast(&progress_frame(ev));
    })));
}

/// Current `edge:progress` frames for active sessions, sent once when a `/ws` client connects.
pub(crate) fn active_progress_frames(state: &WsState) -> Vec<String> {
    let db = Arc::new(state.db.clone());
    edge::active_progress_snapshots(&db)
        .iter()
        .map(progress_frame)
        .collect()
}

#[derive(Deserialize)]
pub(crate) struct NetworkBody {
    online: bool,
}

/// `POST /api/edge/network`: notifies the local daemon of host/Android connectivity loss or
/// recovery so running `hq-edge` sessions pause cleanly without retry storms and resume when back.
pub(crate) async fn network_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<NetworkBody>,
) -> Response {
    let db = Arc::new(state.db.clone());
    let affected = edge::notify_network(&db, body.online);
    if body.online {
        let sweep_db = db.clone();
        tokio::spawn(async move {
            let _ = edge::sweep(&sweep_db).await;
        });
    }
    Json(json!({
        "ok": true,
        "online": body.online,
        "affected_sessions": affected,
    }))
    .into_response()
}

/// `GET /api/harness-sessions/{id}/diff`: returns the structured compact diff summary for an
/// `hq-edge` session: the same compact payload as the session view and the `edge:progress` frame.
pub(crate) async fn diff_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let key = id.clone();
    let row = state
        .db_blocking(move |c| hq_db::edge_sessions::get(c, &key))
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("no hq-edge session '{id}'")))?;
    let files_touched = edge::logs::files_touched(&id);
    Ok(Json(json!({
        "session_id": row.session_id,
        "repo": row.repo,
        "branch": row.branch,
        "phase": row.phase,
        "pr_url": row.pr_url,
        "files_touched": files_touched,
        "scope": edge::scope::Scope::from_json(&row.scope).paths(),
        "diff": edge::diff_payload(&row),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Puts the process-global listener and network flag back, even if the test panics.
    struct RestoreGlobals;
    impl Drop for RestoreGlobals {
        fn drop(&mut self) {
            edge::progress::set_progress_listener(None);
            edge::progress::set_network_online(true);
        }
    }

    fn state() -> Arc<WsState> {
        let vault = std::env::temp_dir().join(format!("hq-edge-api-test-{}", uuid::Uuid::new_v4()));
        Arc::new(WsState::new(vault, None))
    }

    #[tokio::test]
    async fn network_handler_flips_online_state() {
        let _restore = RestoreGlobals;
        let s = state();
        let resp = network_handler(State(s.clone()), Json(NetworkBody { online: false })).await;
        assert_eq!(resp.status(), axum::http::StatusCode::OK);
        assert!(!edge::progress::is_network_online());

        let resp = network_handler(State(s), Json(NetworkBody { online: true })).await;
        assert_eq!(resp.status(), axum::http::StatusCode::OK);
        assert!(edge::progress::is_network_online());
    }

    #[tokio::test]
    async fn diff_handler_returns_structured_summary_and_out_of_scope_flags() {
        let s = state();
        let id = format!("hs-edge-diff-{}", uuid::Uuid::new_v4());
        let id_c = id.clone();
        s.db.with_conn(move |c| {
            hq_db::edge_sessions::insert(
                c,
                &id_c,
                "owner/repo",
                "hq/test-diff",
                None,
                "ready_for_review",
                3,
            )
        })
        .unwrap();
        let stats = r#"{"files":[{"path":"src/main.rs","kind":"modified","added":4,"removed":1},{"path":"docs/a.md","kind":"added","added":2,"removed":0}]}"#;
        s.db.with_conn({
            let id = id.clone();
            move |c| {
                hq_db::edge_sessions::set_scope(c, &id, r#"["docs"]"#)?;
                hq_db::edge_sessions::set_diff_stats(c, &id, stats)
            }
        })
        .unwrap();

        let Json(body) = diff_handler(State(s), AxumPath(id.clone())).await.unwrap();
        assert_eq!(body["session_id"], id);
        assert_eq!(body["diff"]["added"], 6);
        assert_eq!(body["diff"]["removed"], 1);
        assert_eq!(body["diff"]["out_of_scope"], json!(["src/main.rs"]));
        assert_eq!(body["scope"], json!(["docs"]));
    }

    #[tokio::test]
    async fn progress_listener_broadcasts_edge_progress_frame() {
        let _restore = RestoreGlobals;
        let s = state();
        let mut rx = s.tx.subscribe();
        install_progress_listener(s);

        edge::progress::emit(&EdgeProgressEvent {
            session_id: "hs-edge-1".into(),
            phase: "editing".into(),
            repo: "owner/repo".into(),
            branch: "hq/fix".into(),
            files_touched: vec!["src/lib.rs".into()],
            files_touched_count: 1,
            started_at: 1_700_000_000,
            pr_url: None,
            blocked_reason: None,
            owner_thread: Some("th-1".into()),
            network_paused: false,
            diff: None,
        });

        let raw = rx.recv().await.unwrap();
        let frame: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(frame["type"], "edge:progress");
        assert_eq!(frame["session_id"], "hs-edge-1");
        assert_eq!(frame["phase"], "editing");
        assert_eq!(frame["files_touched_count"], 1);
    }
}
