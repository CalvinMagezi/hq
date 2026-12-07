//! One Undo for a reply: take back the notes HQ changed or made while answering one message.
//!
//! Each note is put back on its own terms, the same as the note's own Undo: HQ's version has to
//! still be exactly what is on disk (a note the owner or a later turn touched since is left alone),
//! and the text it replaced is the one HQ kept before its first change. A note HQ made in this turn
//! goes to the Trash, where Restore brings it back. Nothing here reads the reply or asks the
//! model: the notes come from `note_provenance` through the turn link (`hq_db::turn_sessions`).
//!
//! The topic moves and Needs-you clears HQ made in the turn (`hq_db::turn_actions`) go through the
//! same press. Each is taken back by the undo it already has (a topic's Undo refuses when a later
//! move touched the same topics; a cleared item comes back only inside its 30 days), newest first.

use crate::WsState;
use crate::error::ApiError;
use crate::note_undo::{checked_note, restore_locked};
use crate::vault_api::file_hash;
use axum::Json;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use hq_db::provenance::{Provenance, SourceKind};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// The only folder a made note is taken back from: the one the owner's own delete reaches.
const NOTES_PREFIX: &str = "Notebooks/";

#[derive(Deserialize)]
pub(crate) struct TurnQuery {
    message_id: String,
}

/// What Undo would do to one note.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// Write back the text HQ replaced.
    PutBack,
    /// HQ made the note in this turn: to the Trash.
    Remove,
}

impl Step {
    fn as_str(self) -> &'static str {
        match self {
            Step::PutBack => "put_back",
            Step::Remove => "remove",
        }
    }
}

struct Planned {
    version: Provenance,
    step: Option<Step>,
}

/// What can be done to `version`'s note now, or `None` when it is no longer HQ's version, was
/// kept by the owner, or has no earlier text and was not made in this turn.
fn step_for(state: &WsState, version: &Provenance, sessions: &[String]) -> Option<Step> {
    if version.source_kind != SourceKind::Agent {
        return None;
    }
    checked_note(state, &version.path).ok()?;
    let on_disk = file_hash(&state.vault_path, &version.path)?;
    if on_disk != version.content_hash {
        return None;
    }
    let (kept, born) = state
        .db
        .with_conn(|c| {
            Ok((
                hq_db::note_keep::get(c, &version.path)?,
                hq_db::note_keep::born_in(c, &version.path)?,
            ))
        })
        .ok()?;
    if kept.is_some_and(|p| p.for_hash.as_deref() == Some(version.content_hash.as_str())) {
        // The kept text is the owner's from before HQ's first unsettled change. When an earlier
        // reply's change is in between, putting it back would undo that reply too: not this Undo.
        return starts_with_this_turn(state, version, sessions).then_some(Step::PutBack);
    }
    let made_here = born.is_some_and(|s| sessions.contains(&s));
    (made_here && version.path.starts_with(NOTES_PREFIX)).then_some(Step::Remove)
}

/// Whether the version before this turn's first change of the note was the owner's, or one the
/// owner kept, so the text HQ kept is exactly what this turn replaced.
fn starts_with_this_turn(state: &WsState, version: &Provenance, sessions: &[String]) -> bool {
    const WINDOW: usize = 200;
    let Ok(history) = state
        .db
        .with_conn(|c| hq_db::provenance::history(c, &version.path, WINDOW))
    else {
        return false;
    };
    let in_turn = |p: &Provenance| p.session_id.as_ref().is_some_and(|s| sessions.contains(s));
    // Newest first: the oldest record of this turn, then the one just before it.
    let Some(first) = history.iter().rposition(in_turn) else {
        return false;
    };
    match history.get(first + 1) {
        None if history.len() < WINDOW => true,
        None => false,
        Some(before) => {
            before.source_kind != SourceKind::Agent
                || before.review_state == hq_db::provenance::ReviewState::Accepted
        }
    }
}

/// A topic move or a clear HQ made in the turn, and whether its own undo would go through now.
struct PlannedAction {
    action: hq_db::turn_actions::Action,
    can: bool,
}

fn action_can(state: &WsState, action: &hq_db::turn_actions::Action) -> bool {
    if action.undone {
        return false;
    }
    match action.kind.as_str() {
        hq_db::turn_actions::KIND_TOPIC => {
            crate::topics_api::enabled(state)
                && action.reference.parse::<i64>().is_ok_and(|event| {
                    state
                        .db
                        .with_conn(|c| hq_db::topics::actions::can_undo(c, event))
                        .unwrap_or(false)
                })
        }
        hq_db::turn_actions::KIND_CLEAR => {
            hq_db::inbox_tidy::can_restore_item(&state.db, &action.reference).unwrap_or(false)
        }
        _ => false,
    }
}

struct Plan {
    sessions: Vec<String>,
    notes: Vec<Planned>,
    actions: Vec<PlannedAction>,
}

impl Plan {
    fn total(&self) -> usize {
        self.notes.len() + self.actions.len()
    }

    fn undoable(&self) -> usize {
        self.notes.iter().filter(|i| i.step.is_some()).count()
            + self.actions.iter().filter(|a| a.can).count()
    }
}

fn plan(state: &WsState, message_id: &str) -> Result<Plan, ApiError> {
    let (sessions, versions, actions) = state
        .db
        .with_conn(|c| {
            Ok((
                hq_db::turn_sessions::sessions_for_message(c, message_id)?,
                hq_db::turn_sessions::turn_versions(c, message_id)?,
                hq_db::turn_actions::for_message(c, message_id)?,
            ))
        })
        .map_err(ApiError::internal)?;
    if sessions.is_empty() {
        return Err(ApiError::not_found());
    }
    let notes = versions
        .into_iter()
        .map(|version| {
            let step = step_for(state, &version, &sessions);
            Planned { version, step }
        })
        .collect();
    let actions = actions
        .into_iter()
        .map(|action| {
            let can = action_can(state, &action);
            PlannedAction { action, can }
        })
        .collect();
    Ok(Plan {
        sessions,
        notes,
        actions,
    })
}

/// `GET /api/turn/undo?message_id=`: what Undo on that reply would do right now. Owner-only,
/// not a tool. `undoable` is how many notes it would put back or remove.
pub(crate) async fn turn_undo_status_handler(
    State(state): State<Arc<WsState>>,
    Query(query): Query<TurnQuery>,
) -> Response {
    let worker = state.clone();
    let planned = tokio::task::spawn_blocking(move || plan(&worker, query.message_id.trim())).await;
    match planned {
        Ok(Ok(plan)) => {
            let notes: Vec<Value> = plan
                .notes
                .iter()
                .map(|i| json!({"path": i.version.path, "action": i.step.map(Step::as_str)}))
                .collect();
            let others: Vec<Value> = plan
                .actions
                .iter()
                .map(|a| json!({"kind": a.action.kind, "can_undo": a.can}))
                .collect();
            Json(json!({
                "total": plan.total(),
                "undoable": plan.undoable(),
                "notes": notes,
                "others": others,
            }))
            .into_response()
        }
        Ok(Err(e)) => e.into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// Does one note's step under the note's lock, checking again first. `true` when it was undone.
fn apply(state: &WsState, item: &Planned, sessions: &[String]) -> Option<Step> {
    let rel = item.version.path.clone();
    let _held = hq_vault::note_lock::lock_note(&rel);
    // The note may have changed since the plan was made, so decide again with the lock held.
    let step = step_for(state, &item.version, sessions)?;
    let (abs, rel) = checked_note(state, &rel).ok()?;
    match step {
        Step::PutBack => restore_locked(state, &abs, &rel, item.version.id)
            .ok()
            .map(|_| step),
        Step::Remove => {
            let client = hq_vault::VaultClient::new(state.vault_path.clone()).ok()?;
            let trashed_to = client.trash_note(&rel, false).ok()?;
            hq_tools::vault_reorg::forget_trashed(
                &state.vault_path,
                Some(&Arc::new(state.db.clone())),
                &rel,
                &trashed_to,
                true,
            );
            Some(step)
        }
    }
}

/// Takes back one topic move or clear with the undo it already has. `true` when it went through.
fn apply_action(state: &Arc<WsState>, item: &PlannedAction) -> bool {
    if !item.can {
        return false;
    }
    let done = match item.action.kind.as_str() {
        hq_db::turn_actions::KIND_TOPIC => {
            let Ok(event) = item.action.reference.parse::<i64>() else {
                return false;
            };
            let undone = state.db.with_conn(|c| {
                let ctx = hq_db::topics::actions::Ctx::owner(None);
                match hq_db::topics::actions::undo(c, event, ctx) {
                    Ok(out) => {
                        let topics: Vec<String> = out.topics.iter().map(|t| t.id.clone()).collect();
                        let thread = hq_db::chat::main_thread(c)?.thread_id;
                        let rev = hq_db::topics::store::rev(c)?;
                        Ok(Some((thread, rev, topics)))
                    }
                    Err(_) => Ok(None),
                }
            });
            match undone {
                Ok(Some((thread, rev, topics))) => {
                    crate::topics_api::broadcast_sync(state, &thread, rev, topics);
                    true
                }
                _ => false,
            }
        }
        hq_db::turn_actions::KIND_CLEAR => {
            let back = hq_db::inbox_tidy::restore_expired_item(&state.db, &item.action.reference)
                .unwrap_or(false);
            if back {
                state.broadcast(
                    &json!({
                        "type": "notification:restored",
                        "id": format!("val_{}", item.action.reference),
                    })
                    .to_string(),
                );
            }
            back
        }
        _ => false,
    };
    if done {
        let id = item.action.id;
        let _ = state
            .db
            .with_conn(|c| hq_db::turn_actions::mark_undone(c, id));
    }
    done
}

/// `POST /api/turn/undo {message_id}`: take back what that reply did, note by note and then move
/// by move. Answers `put_back` (notes written back), `removed` (notes HQ made that went to the
/// Trash), `topics` (topic moves undone), `restored` (cleared items brought back) and `left`
/// (everything it did that was not taken back: edited since, kept, moved on, or out of time).
/// Owner-only, not a tool.
pub(crate) async fn turn_undo_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<Value>,
) -> Response {
    let Some(message_id) = body.get("message_id").and_then(Value::as_str) else {
        return ApiError::bad_request("message_id must be text").into_response();
    };
    let message_id = message_id.trim().to_string();
    let worker = state.clone();
    let done = tokio::task::spawn_blocking(move || -> Result<[usize; 5], ApiError> {
        let plan = plan(&worker, &message_id)?;
        let (mut put_back, mut removed, mut topics, mut restored) = (0, 0, 0, 0);
        for item in plan.notes.iter().filter(|i| i.step.is_some()) {
            match apply(&worker, item, &plan.sessions) {
                Some(Step::PutBack) => put_back += 1,
                Some(Step::Remove) => removed += 1,
                None => {}
            }
        }
        // Newest first, so a later move is out of the way of the one before it.
        for item in &plan.actions {
            if apply_action(&worker, item) {
                match item.action.kind.as_str() {
                    hq_db::turn_actions::KIND_TOPIC => topics += 1,
                    _ => restored += 1,
                }
            }
        }
        let left = plan.total() - put_back - removed - topics - restored;
        Ok([put_back, removed, topics, restored, left])
    })
    .await;
    match done {
        Ok(Ok([put_back, removed, topics, restored, left])) => Json(json!({
            "success": true,
            "put_back": put_back,
            "removed": removed,
            "topics": topics,
            "restored": restored,
            "left": left,
        }))
        .into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use crate::{WsState, create_router};
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use hq_tools::provenance::Recorder;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use tower::ServiceExt;

    const EXISTING: &str = "Notebooks/Inbox/a.md";
    const MADE: &str = "Notebooks/Inbox/new.md";
    const OWNER_TEXT: &str = "---\ntitle: A\n---\nthe owner wrote this";

    struct Turn {
        _vault: tempfile::TempDir,
        state: Arc<WsState>,
        app: axum::Router,
        message: String,
    }

    fn args(session: &str) -> Value {
        json!({ "_hq_native_session": session, "_hq_native_agent": "hq" })
    }

    fn turn() -> Turn {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("Notebooks/Inbox")).unwrap();
        std::fs::write(vault.path().join(EXISTING), OWNER_TEXT).unwrap();
        let state = Arc::new(WsState::new(vault.path().to_path_buf(), None));
        let app = create_router(state.clone());
        crate::vault_api::record_owner_write(&state, &vault.path().join(EXISTING));
        let message = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::main_thread(c)?;
                let m = hq_db::chat::add_message(c, &t.thread_id, "user", "tidy this up")?;
                hq_db::turn_sessions::record(c, "s-1", &m.message_id)?;
                Ok(m.message_id)
            })
            .unwrap();
        Turn {
            _vault: vault,
            state,
            app,
            message,
        }
    }

    impl Turn {
        /// What a write tool does for HQ in session `session`.
        fn hq_writes(&self, rel: &str, text: &str, session: &str) {
            let recorder = Recorder::new(
                Arc::new(self.state.db.clone()),
                self.state.vault_path.clone(),
            );
            recorder.before_write(rel, &args(session));
            let abs = self.state.vault_path.join(rel);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(abs, text).unwrap();
            recorder.after_write(rel, &args(session));
        }

        fn read(&self, rel: &str) -> String {
            std::fs::read_to_string(self.state.vault_path.join(rel)).unwrap()
        }

        async fn call(&self, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let response = self.app.clone().oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
            (
                status,
                serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            )
        }

        async fn status(&self) -> Value {
            let uri = format!("/api/turn/undo?message_id={}", self.message);
            self.call("GET", &uri, Value::Null).await.1
        }

        async fn undo(&self) -> Value {
            self.call(
                "POST",
                "/api/turn/undo",
                json!({ "message_id": self.message }),
            )
            .await
            .1
        }
    }

    #[tokio::test]
    async fn one_undo_puts_back_what_a_reply_changed_and_removes_what_it_made() {
        let t = turn();
        t.hq_writes(EXISTING, "HQ rewrote it", "s-1");
        t.hq_writes(EXISTING, "HQ rewrote it again", "s-1");
        t.hq_writes(MADE, "a brand new note", "s-1");

        let before = t.status().await;
        assert_eq!(
            (before["total"].as_u64(), before["undoable"].as_u64()),
            (Some(2), Some(2))
        );

        let done = t.undo().await;
        assert_eq!(done["put_back"], 1);
        assert_eq!(done["removed"], 1);
        assert_eq!(done["left"], 0);
        assert_eq!(
            t.read(EXISTING),
            OWNER_TEXT,
            "back to before HQ's first change"
        );
        assert!(
            !t.state.vault_path.join(MADE).exists(),
            "the made note is in the Trash"
        );
        let trash = t.state.vault_path.join("_trash");
        assert!(
            trash.exists(),
            "a removed note is recoverable, never deleted outright"
        );

        // A second press has nothing to do and says so.
        let again = t.undo().await;
        assert_eq!(
            (again["put_back"].as_u64(), again["removed"].as_u64()),
            (Some(0), Some(0))
        );
        assert_eq!(t.status().await["undoable"], 0);
    }

    #[tokio::test]
    async fn a_note_edited_since_is_left_alone() {
        let t = turn();
        t.hq_writes(EXISTING, "HQ rewrote it", "s-1");
        t.hq_writes(MADE, "a brand new note", "s-1");
        // The owner changes the new note afterwards, as the owner.
        let abs = t.state.vault_path.join(MADE);
        std::fs::write(&abs, "the owner took it over").unwrap();
        crate::vault_api::record_owner_write(&t.state, &abs);

        let done = t.undo().await;
        assert_eq!(
            (done["put_back"].as_u64(), done["removed"].as_u64()),
            (Some(1), Some(0))
        );
        assert_eq!(done["left"], 1);
        assert_eq!(t.read(MADE), "the owner took it over");
        assert_eq!(t.read(EXISTING), OWNER_TEXT);
    }

    #[tokio::test]
    async fn a_note_a_later_turn_changed_again_is_not_rolled_back_from_under_it() {
        let t = turn();
        t.hq_writes(EXISTING, "turn one", "s-1");
        let (second, _) = t
            .state
            .db
            .with_conn(|c| {
                let th = hq_db::chat::main_thread(c)?;
                let m = hq_db::chat::add_message(c, &th.thread_id, "user", "more")?;
                hq_db::turn_sessions::record(c, "s-2", &m.message_id)?;
                Ok((m.message_id, ()))
            })
            .unwrap();
        t.hq_writes(EXISTING, "turn two", "s-2");

        let done = t.undo().await;
        assert_eq!(
            done["put_back"], 0,
            "turn one's version is no longer the note"
        );
        assert_eq!(t.read(EXISTING), "turn two");

        // Turn two can still be undone, back to what the owner had.
        let (_, undone) = t
            .call("POST", "/api/turn/undo", json!({ "message_id": second }))
            .await;
        assert_eq!(
            undone["put_back"], 0,
            "its earlier text is turn one's, which HQ made"
        );
        assert_eq!(t.read(EXISTING), "turn two");
    }

    #[tokio::test]
    async fn keeping_a_made_note_takes_it_out_of_undo() {
        let t = turn();
        t.hq_writes(MADE, "a brand new note", "s-1");
        let version = t
            .state
            .db
            .with_conn(|c| {
                let hash = hq_db::search::content_hash("a brand new note");
                hq_db::provenance::current(c, MADE, &hash)
            })
            .unwrap()
            .unwrap();
        t.state
            .db
            .with_conn(|c| {
                hq_db::provenance::set_review_state(
                    c,
                    version.id,
                    hq_db::provenance::ReviewState::Accepted,
                    "owner",
                    None,
                )?;
                hq_db::note_keep::forget_born(c, MADE)
            })
            .unwrap();
        assert_eq!(t.status().await["undoable"], 0);
        assert_eq!(t.undo().await["removed"], 0);
        assert!(t.state.vault_path.join(MADE).exists());
    }

    /// What the topic tool does: fold two of the owner's messages and remember the move.
    fn hq_folds(t: &Turn) -> i64 {
        hq_db::owner_prefs::set(&t.state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
        t.state
            .db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let ids: Vec<String> = (0..2)
                    .map(|i| {
                        hq_db::chat::add_message(c, &main, "user", &format!("line {i}"))
                            .map(|m| m.message_id)
                    })
                    .collect::<anyhow::Result<_>>()?;
                let into = hq_db::topics::wire::Target::New {
                    name: "Laptop".into(),
                };
                let ctx = hq_db::topics::actions::Ctx {
                    actor: hq_db::topics::actions::Actor::Hq,
                    op: None,
                };
                let out = hq_db::topics::actions::fold(c, &ids, &into, ctx)
                    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                let event = out.event_id.unwrap();
                hq_db::turn_actions::record(
                    c,
                    "s-1",
                    hq_db::turn_actions::KIND_TOPIC,
                    &event.to_string(),
                )?;
                Ok(event)
            })
            .unwrap()
    }

    /// What the inbox tool does: clear a waiting item and remember it.
    fn hq_clears(t: &Turn) -> String {
        let mut item = hq_core::types::ValueItem::new(
            "email_triage",
            hq_core::types::ValueKind::ActionNeeded,
            "Check this",
            "b",
        )
        .with_dedup_key("mail-1");
        item.created_at = chrono::Utc::now() - chrono::Duration::days(1);
        hq_db::value_items::insert(&t.state.db, &item).unwrap();
        let out = hq_db::inbox_clear::clear_items(
            &t.state.db,
            std::slice::from_ref(&item.id),
            "old",
            chrono::Utc::now(),
            false,
        )
        .unwrap();
        assert_eq!(out.cleared.len(), 1);
        t.state
            .db
            .with_conn(|c| {
                hq_db::turn_actions::record(c, "s-1", hq_db::turn_actions::KIND_CLEAR, &item.id)
            })
            .unwrap();
        item.id
    }

    fn waiting(t: &Turn, id: &str) -> bool {
        t.state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT state IN ('pending','routed','delivered') FROM value_items WHERE id = ?1",
                    [id],
                    |r| r.get::<_, bool>(0),
                )?)
            })
            .unwrap()
    }

    #[tokio::test]
    async fn the_same_press_unfolds_a_topic_and_brings_back_a_cleared_item() {
        let t = turn();
        let event = hq_folds(&t);
        let item = hq_clears(&t);
        t.hq_writes(EXISTING, "HQ rewrote it", "s-1");
        assert!(!waiting(&t, &item));

        let before = t.status().await;
        assert_eq!(
            (before["total"].as_u64(), before["undoable"].as_u64()),
            (Some(3), Some(3))
        );

        let done = t.undo().await;
        assert_eq!(done["put_back"], 1);
        assert_eq!(done["topics"], 1);
        assert_eq!(done["restored"], 1);
        assert_eq!(done["left"], 0);
        assert!(waiting(&t, &item), "the cleared item is back in Needs you");
        let undone: Option<String> = t
            .state
            .db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT undone_at FROM topic_events WHERE id = ?1",
                    [event],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(undone.is_some(), "the fold is undone");

        let again = t.undo().await;
        assert_eq!(
            (
                again["topics"].as_u64(),
                again["restored"].as_u64(),
                again["put_back"].as_u64()
            ),
            (Some(0), Some(0), Some(0))
        );
        assert_eq!(t.status().await["undoable"], 0);
    }

    #[tokio::test]
    async fn a_move_the_owner_built_on_is_left_and_counted() {
        let t = turn();
        let event = hq_folds(&t);
        // A later action touches the same topic, so undoing the fold would undo more than asked.
        t.state
            .db
            .with_conn(|c| {
                let topic: String =
                    c.query_row("SELECT id FROM topics LIMIT 1", [], |r| r.get(0))?;
                hq_db::topics::actions::settle(c, &topic, hq_db::topics::actions::Ctx::owner(None))
                    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                Ok(())
            })
            .unwrap();
        let done = t.undo().await;
        assert_eq!(
            (done["topics"].as_u64(), done["left"].as_u64()),
            (Some(0), Some(1)),
            "event {event}"
        );
    }

    #[tokio::test]
    async fn an_unknown_message_is_not_found_and_a_bad_body_is_refused() {
        let t = turn();
        let (status, _) = t
            .call("GET", "/api/turn/undo?message_id=nope", Value::Null)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = t
            .call("POST", "/api/turn/undo", json!({ "message_id": "nope" }))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = t.call("POST", "/api/turn/undo", json!({})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_big_note_with_no_kept_text_is_not_mistaken_for_one_hq_made() {
        let t = turn();
        let big = format!(
            "---\ntitle: Big\n---\n{}",
            "x".repeat(hq_db::note_keep::MAX_PREV_BYTES)
        );
        let rel = "Notebooks/Inbox/big.md";
        std::fs::write(t.state.vault_path.join(rel), &big).unwrap();
        crate::vault_api::record_owner_write(&t.state, &t.state.vault_path.join(rel));
        t.hq_writes(rel, &format!("{big} and more"), "s-1");
        assert_eq!(t.status().await["undoable"], 0);
        let done = t.undo().await;
        assert_eq!(
            (done["put_back"].as_u64(), done["removed"].as_u64()),
            (Some(0), Some(0))
        );
        assert_eq!(done["left"], 1);
        assert!(t.state.vault_path.join(rel).exists());
    }
}
