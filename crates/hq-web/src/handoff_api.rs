//! The owner's side of handoffs (`docs/HANDOFFS.md`): what Approve and Reject on a staged
//! handoff's inbox item do, and the list the Decision Desk reads.
//!
//! Owner-only. The `handoff` tool stages and withdraws; applying lives in
//! `hq_tools::handoff::apply`, and only this module calls it. A test below fails if a tool, the
//! agent or the MCP gateway names it.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use hq_core::handoff::State as HandoffState;
use hq_db::handoffs::{self, Handoff};
use hq_tools::handoff::apply::{self, Refused};
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

/// Most staged handoffs the list returns.
const LIST_LIMIT: usize = 50;

/// What a staged handoff looks like to the apps.
pub(crate) fn view(h: &Handoff) -> Value {
    json!({
        "id": h.id,
        "kind": h.kind.as_str(),
        "title": h.title,
        "summary": h.summary,
        "assumptions": h.assumptions,
        "staged_path": h.staged_path,
        "target_path": h.target_path,
        "replace": h.replace_target,
        "project": h.project,
        "tainted": h.tainted,
        "staged_by": h.staged_by,
        "item_id": h.item_id.as_ref().map(|i| format!("val_{i}")),
        "created_at": h.created_at,
        "tap": if h.kind.is_email() {
            hq_core::handoff::EMAIL_TAP_LINE.to_string()
        } else {
            hq_core::handoff::tap_line(
                h.target_path.as_deref(), h.replace_target, h.staged_path.as_deref())
        },
    })
}

/// `GET /api/handoffs`: what waits for the owner's tap, oldest first.
pub(crate) async fn list_handler(State(state): State<Arc<WsState>>) -> Response {
    match state.db_blocking(|c| handoffs::staged(c, LIST_LIMIT)).await {
        Ok(rows) => {
            Json(json!({ "handoffs": rows.iter().map(view).collect::<Vec<_>>() })).into_response()
        }
        Err(e) => ApiError::from(e).into_response(),
    }
}

/// What `POST /api/handoffs/file-safe` did.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct FileSafe {
    /// Notes filed.
    pub(crate) filed: usize,
    /// Tried and refused (a note already sits at the target, a file went missing): still waiting.
    pub(crate) failed: usize,
    /// Left for the owner's own look: the work read outside text, or it replaces a note.
    pub(crate) left_for_you: usize,
}

/// Whether one tap for many may file this handoff: it adds a new note and read nothing from
/// outside. Anything that replaces a note, or came from a session that read outside text, needs
/// its own look. An email is never filed in bulk: its draft is the owner's own decision.
fn safe_to_file_in_bulk(h: &Handoff) -> bool {
    h.state == HandoffState::Staged
        && h.kind.is_note()
        && !h.tainted
        && !h.replace_target
        && h.item_id.is_some()
}

/// `POST /api/handoffs/file-safe`: the owner's one tap for everything that waits and is safe to
/// file together. Each handoff goes through the same path as its own Approve (the note is filed,
/// then the inbox item is answered), so nothing is decided that the owner could not have decided
/// one by one.
pub(crate) async fn file_safe_handler(State(state): State<Arc<WsState>>) -> Response {
    let rows = match state.db_blocking(|c| handoffs::staged(c, LIST_LIMIT)).await {
        Ok(rows) => rows,
        Err(e) => return ApiError::from(e).into_response(),
    };
    let mut done = FileSafe::default();
    for h in &rows {
        if !safe_to_file_in_bulk(h) {
            done.left_for_you += 1;
            continue;
        }
        let item = h.item_id.clone().unwrap_or_default();
        if before_answer(&state, &item, "approve").await.is_err() {
            done.failed += 1;
            continue;
        }
        match crate::notifications_api::record_action(
            &state.db,
            &item,
            crate::notifications_api::ENGAGEMENT_APPROVED,
        ) {
            Ok(_) => done.filed += 1,
            Err(e) => {
                tracing::warn!(handoff = %h.id, error = %e, "answering a filed handoff failed");
                done.failed += 1;
            }
        }
    }
    Json(done).into_response()
}

/// Runs before an answer on an inbox item is recorded. If the item belongs to a handoff, Approve
/// does what the handoff's tap does and Reject discards it; both happen first, so a tap that
/// fails leaves the item unanswered and the owner can try again. Dismiss is "not now": the handoff
/// stays staged. An item that belongs to no handoff, or a handoff already decided, passes through
/// to the ordinary answer.
pub(crate) async fn before_answer(
    state: &WsState,
    val_id: &str,
    action: &str,
) -> Result<(), ApiError> {
    let approve = matches!(action, "approve" | "engage");
    let reject = action == "reject";
    if !approve && !reject {
        return Ok(());
    }
    let item = val_id.to_string();
    let found = state
        .db_blocking(move |c| handoffs::by_item(c, &item))
        .await
        .map_err(ApiError::from)?;
    let Some(h) = found else { return Ok(()) };
    if h.state != HandoffState::Staged {
        return Ok(());
    }
    let db = Arc::new(state.db.clone());
    let result = if approve {
        let vault = Arc::new(
            hq_vault::VaultClient::new(state.vault_path.clone()).map_err(ApiError::internal)?,
        );
        apply::apply(vault, db, &h.id).await
    } else {
        let id = h.id.clone();
        tokio::task::spawn_blocking(move || apply::discard(&db, &id))
            .await
            .map_err(ApiError::internal)?
    };
    match result {
        Ok(outcome) => {
            tracing::info!(handoff = %h.id, state = outcome.state.as_str(), "handoff decided");
            state.announce_change("handoffs");
            if approve {
                state.announce_change("notes");
            }
            Ok(())
        }
        // Someone else decided it a moment ago; the ordinary answer reports that.
        Err(Refused::Settled(_) | Refused::Unknown) => Ok(()),
        Err(Refused::Failed(why)) => Err(ApiError::Conflict(why)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No model, helper or connector can apply or discard a handoff: the tools (apart from the
    /// `handoff` tool's own module, which only stages), the agent and the MCP gateway never name
    /// the apply code or this route.
    #[test]
    fn no_tool_or_mcp_path_can_decide_a_handoff() {
        const NAMES: [&str; 4] = [
            "handoff::apply",
            "handoff_api",
            "apply::apply(",
            "apply::discard(",
        ];
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for krate in ["hq-tools/src", "hq-mcp/src", "hq-agent/src"] {
            let mut stack = vec![crates.join(krate)];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()) {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if path.extension().is_some_and(|e| e == "rs") {
                        // The apply module itself, its tests and the tool's `pub mod apply`.
                        let rel = path.to_string_lossy();
                        if rel.contains("hq-tools/src/handoff/") {
                            continue;
                        }
                        let text = std::fs::read_to_string(&path).unwrap();
                        for name in NAMES {
                            assert!(!text.contains(name), "{} names {name}", path.display());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_view_names_what_the_tap_does() {
        let new = hq_db::handoffs::NewHandoff {
            kind: hq_core::handoff::Kind::Document,
            title: "t".into(),
            summary: "s".into(),
            assumptions: vec!["a".into()],
            staged_path: Some("Notebooks/s.md".into()),
            target_path: Some("Notebooks/t.md".into()),
            replace_target: false,
            payload: json!({}),
            project: None,
            stage_key: None,
            staged_by: "chat".into(),
            tainted: true,
        };
        let db = hq_db::Database::open_memory().unwrap();
        let h = db
            .with_conn(|c| Ok(handoffs::stage(c, &new, 1)?.0))
            .unwrap();
        let v = view(&h);
        assert_eq!(v["kind"], "document");
        assert_eq!(v["tainted"], true);
        assert!(
            v["tap"]
                .as_str()
                .unwrap()
                .contains("files this note at Notebooks/t.md")
        );
    }

    use crate::notifications_api::{NotificationActionRequest, notification_action_handler};
    use axum::extract::Path as AxumPath;
    use hq_tool_api::registry::HqTool;

    fn state() -> (tempfile::TempDir, Arc<WsState>) {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(WsState::new(dir.path().to_path_buf(), None));
        (dir, state)
    }

    fn write(dir: &tempfile::TempDir, rel: &str, text: &str) {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Stages through the real tool, as a chat would, and returns the handoff and its item id.
    async fn stage(dir: &tempfile::TempDir, state: &WsState, target: &str) -> (String, String) {
        stage_note(dir, state, "Notebooks/Staging/plan.md", target, false).await
    }

    async fn stage_note(
        dir: &tempfile::TempDir,
        state: &WsState,
        note: &str,
        target: &str,
        replace: bool,
    ) -> (String, String) {
        write(dir, note, "# Plan\n");
        let tool = hq_tools::handoff::HandoffTool::new(
            Arc::new(state.db.clone()),
            dir.path().to_path_buf(),
        );
        let out = tool
            .execute(json!({
                "action": "stage", "kind": "document", "title": "Plan",
                "summary": "Ready", "note": note,
                "assumptions": ["Used UGX"], "target": target, "replace": replace,
            }))
            .await
            .unwrap();
        let id = out["id"].as_str().unwrap().to_string();
        let item = state
            .db
            .with_conn(|c| Ok(handoffs::get(c, &id)?.unwrap().item_id.unwrap()))
            .unwrap();
        (id, format!("val_{item}"))
    }

    async fn act(state: &Arc<WsState>, id: &str, action: &str) -> u16 {
        let body = NotificationActionRequest {
            note: None,
            action: action.into(),
            starter: None,
            minutes: None,
            until: None,
            from: None,
        };
        notification_action_handler(State(state.clone()), AxumPath(id.into()), Json(body))
            .await
            .status()
            .as_u16()
    }

    fn handoff_state(state: &WsState, id: &str) -> HandoffState {
        state
            .db
            .with_conn(|c| Ok(handoffs::get(c, id)?.unwrap().state))
            .unwrap()
    }

    #[tokio::test]
    async fn approving_the_inbox_item_files_the_note_and_settles_both() {
        let (dir, state) = state();
        let (id, item) = stage(&dir, &state, "Notebooks/Plans/plan.md").await;
        assert_eq!(act(&state, &item, "approve").await, 200);
        assert_eq!(handoff_state(&state, &id), HandoffState::Applied);
        assert!(dir.path().join("Notebooks/Plans/plan.md").is_file());
        assert!(!dir.path().join("Notebooks/Staging/plan.md").exists());
        // The item is answered too, and a repeat tap does not file anything twice.
        assert_eq!(act(&state, &item, "approve").await, 200);
        assert_eq!(handoff_state(&state, &id), HandoffState::Applied);
    }

    #[tokio::test]
    async fn rejecting_discards_and_leaves_the_note() {
        let (dir, state) = state();
        let (id, item) = stage(&dir, &state, "Notebooks/Plans/plan.md").await;
        assert_eq!(act(&state, &item, "reject").await, 200);
        assert_eq!(handoff_state(&state, &id), HandoffState::Discarded);
        assert!(dir.path().join("Notebooks/Staging/plan.md").is_file());
    }

    #[tokio::test]
    async fn dismiss_means_not_now_and_the_handoff_stays_listed() {
        let (dir, state) = state();
        let (id, item) = stage(&dir, &state, "Notebooks/Plans/plan.md").await;
        assert_eq!(act(&state, &item, "dismiss").await, 200);
        assert_eq!(handoff_state(&state, &id), HandoffState::Staged);
        let listed = state
            .db_blocking(|c| handoffs::staged(c, 10))
            .await
            .unwrap();
        assert_eq!(listed.len(), 1);
    }

    #[tokio::test]
    async fn a_failed_tap_leaves_the_item_open_to_try_again() {
        let (dir, state) = state();
        let (id, item) = stage(&dir, &state, "Notebooks/Plans/plan.md").await;
        // Someone files a different note at the target before the owner taps.
        write(&dir, "Notebooks/Plans/plan.md", "# Someone else's\n");
        assert_eq!(act(&state, &item, "approve").await, 409);
        assert_eq!(handoff_state(&state, &id), HandoffState::Staged);
        let pending =
            hq_db::value_items::list_by_state(&state.db, hq_core::types::ValueState::Pending)
                .unwrap();
        assert!(
            pending.iter().any(|i| format!("val_{}", i.id) == item),
            "still open"
        );
        // Clearing the way and tapping again works.
        std::fs::remove_file(dir.path().join("Notebooks/Plans/plan.md")).unwrap();
        assert_eq!(act(&state, &item, "approve").await, 200);
        assert_eq!(handoff_state(&state, &id), HandoffState::Applied);
    }

    #[tokio::test]
    async fn one_tap_files_the_safe_ones_and_leaves_a_replacement_for_a_look() {
        let (dir, state) = state();
        let (a, item_a) = stage_note(
            &dir,
            &state,
            "Notebooks/Staging/a.md",
            "Notebooks/P/a.md",
            false,
        )
        .await;
        let (b, _) = stage_note(
            &dir,
            &state,
            "Notebooks/Staging/b.md",
            "Notebooks/P/b.md",
            false,
        )
        .await;
        write(&dir, "Notebooks/P/old.md", "# Old\n");
        let (c, _) = stage_note(
            &dir,
            &state,
            "Notebooks/Staging/c.md",
            "Notebooks/P/old.md",
            true,
        )
        .await;
        let res = file_safe_handler(State(state.clone())).await;
        assert_eq!(res.status().as_u16(), 200);
        assert_eq!(handoff_state(&state, &a), HandoffState::Applied);
        assert_eq!(handoff_state(&state, &b), HandoffState::Applied);
        assert_eq!(
            handoff_state(&state, &c),
            HandoffState::Staged,
            "a replacement waits"
        );
        assert!(dir.path().join("Notebooks/P/a.md").is_file());
        assert!(dir.path().join("Notebooks/Staging/c.md").is_file());
        // Their inbox items are answered; a second tap files nothing more.
        let pending =
            hq_db::value_items::list_by_state(&state.db, hq_core::types::ValueState::Pending)
                .unwrap();
        assert!(!pending.iter().any(|i| format!("val_{}", i.id) == item_a));
        let again = file_safe_handler(State(state.clone())).await;
        assert_eq!(again.status().as_u16(), 200);
    }

    #[test]
    fn a_tainted_or_replacing_handoff_is_never_filed_in_bulk() {
        let mk = |tainted, replace| Handoff {
            id: "h".into(),
            kind: hq_core::handoff::Kind::Document,
            title: "t".into(),
            summary: "s".into(),
            assumptions: vec![],
            staged_path: Some("Notebooks/s.md".into()),
            target_path: None,
            replace_target: replace,
            payload: json!({}),
            project: None,
            stage_key: None,
            staged_by: "chat".into(),
            tainted,
            state: HandoffState::Staged,
            item_id: Some("x".into()),
            created_at: 1,
            decided_at: None,
            result: None,
        };
        assert!(safe_to_file_in_bulk(&mk(false, false)));
        assert!(!safe_to_file_in_bulk(&mk(true, false)));
        assert!(!safe_to_file_in_bulk(&mk(false, true)));
    }

    #[test]
    fn a_handoff_card_never_alerts_and_has_the_ordinary_two_answers() {
        let (dir, state) = state();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (_, item) = rt.block_on(stage(&dir, &state, "Notebooks/Plans/plan.md"));
        let listed =
            crate::notifications_api::scan_value_items(&state.db, Some("pending")).unwrap();
        let n = listed.iter().find(|n| n.id == item).unwrap();
        assert_eq!(n.actions, ["approve", "reject"]);
        assert!(!n.alert, "staged work waits quietly");
        assert!(n.owner_only);
        assert_eq!(n.audience, "owner");
        assert_eq!(n.source_group, "you");
    }
}
