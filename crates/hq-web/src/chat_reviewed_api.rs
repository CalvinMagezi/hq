//! The owner's "I checked this, it is safe" action for one web chat:
//! `POST /api/chat/threads/{thread_id}/reviewed`.
//!
//! A reply written by a turn that read outside text is stamped with that turn's taint, and the next
//! turn starts tainted while such a reply is in the model's view (`hq_agent::fold::view_taint`).
//! This route marks those replies reviewed so the next turn starts clean. It sits behind the web
//! token like every owner route. No tool, MCP path or agent code calls it or the writer under it
//! (`hq_db::chat::mark_reviewed`); `tests/reviewed_stays_with_the_owner.rs` fails if one names it.
//!
//! What it clears: the tainted (and, under the old thread-wide mark, unstamped) assistant replies in
//! the raw tail of the thread's view. The original `taint` stamp stays; a `taint_reviewed` marker is
//! added beside it. Text arriving later is stamped by its own turn and taints again.
//!
//! What it does not clear, on purpose: a question from someone other than the owner (an MCP caller)
//! still in the tail, and a tainted fold block, since the outside words are in view there and the
//! owner has no reply to check. Both keep tainting the next turn. The count in the answer is only
//! the replies marked. Topic summaries and the topic classifier ignore the marker.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;

/// Marks the tainted replies in this thread's current view as reviewed. `{"reviewed": <count>}`.
pub(crate) async fn reviewed_handler(
    State(state): State<Arc<WsState>>,
    Path(thread_id): Path<String>,
) -> Response {
    if thread_id.is_empty() || thread_id.contains(':') {
        return ApiError::bad_request("not a chat id").into_response();
    }
    match mark_view_reviewed(&state, &thread_id) {
        Ok(count) => Json(json!({ "reviewed": count })).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

fn mark_view_reviewed(state: &WsState, thread_id: &str) -> anyhow::Result<usize> {
    let fold = crate::ws::fold_config(state);
    let view = hq_agent::fold::load_view(&state.db, thread_id, &fold)?;
    // A thread-wide mark that cannot be read counts as set, so an unreadable one never hides a reply.
    let legacy_marked = state
        .db
        .with_conn(|c| hq_db::thread_taint::source(c, thread_id))
        .map(|s| s.is_some())
        .unwrap_or(true);
    let ids = hq_agent::fold::replies_to_review(&view, legacy_marked);
    if ids.is_empty() {
        return Ok(0);
    }
    let at = chrono::Utc::now().to_rfc3339();
    state
        .db
        .with_conn(|c| hq_db::chat::mark_reviewed(c, thread_id, &ids, &at))
}

#[cfg(test)]
mod tests {
    use hq_agent::fold::{self, ReplyTaint};
    use serde_json::json;

    /// The thread named `thread` is made on first use; its real id is kept in a side table.
    fn save(db: &hq_db::Database, thread: &str, role: &str, text: &str, meta: serde_json::Value) {
        let id = real_id(db, thread);
        db.with_conn(|c| {
            hq_db::chat::add_message_with_meta(c, &id, role, text, Some(&meta)).map(|_| ())
        })
        .unwrap();
    }

    thread_local! {
        static IDS: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default();
    }

    fn real_id(db: &hq_db::Database, name: &str) -> String {
        let key = format!("{:p}:{name}", db);
        IDS.with(|m| {
            m.borrow_mut()
                .entry(key)
                .or_insert_with(|| {
                    db.with_conn(|c| hq_db::chat::create_thread(c, name, "owner", "web"))
                        .unwrap()
                        .thread_id
                })
                .clone()
        })
    }

    fn view_of(db: &hq_db::Database, thread: &str) -> fold::ThreadView {
        fold::load_view(db, &real_id(db, thread), &Default::default()).unwrap()
    }

    #[test]
    fn a_reviewed_reply_starts_the_next_turn_clean_and_a_later_one_taints_again() {
        let db = hq_db::Database::open_memory().unwrap();
        let tid_t1 = real_id(&db, "t1");
        save(&db, "t1", "user", "look it up", json!({}));
        save(
            &db,
            "t1",
            "assistant",
            "it says...",
            json!({ "taint": "web_fetch" }),
        );
        assert_eq!(
            fold::view_taint(&view_of(&db, "t1"), Ok(None)).as_deref(),
            Some("web_fetch")
        );
        let ids = fold::replies_to_review(&view_of(&db, "t1"), false);
        assert_eq!(ids.len(), 1);
        let n = db
            .with_conn(|c| hq_db::chat::mark_reviewed(c, &tid_t1, &ids, "2026-12-13T00:00:00Z"))
            .unwrap();
        assert_eq!(n, 1);
        let v = view_of(&db, "t1");
        assert_eq!(fold::view_taint(&v, Ok(None)), None);
        // The original stamp is kept: summaries and the classifier still see a tainted reply.
        let reply = v
            .tail
            .iter()
            .find(|m| m.message.role == "assistant")
            .unwrap();
        assert_eq!(
            fold::reply_taint(reply),
            ReplyTaint::Tainted("web_fetch".into())
        );
        // Text that arrives later taints again; nothing left to review before it is stamped.
        save(
            &db,
            "t1",
            "assistant",
            "and again",
            json!({ "taint": "web_search" }),
        );
        assert_eq!(
            fold::view_taint(&view_of(&db, "t1"), Ok(None)).as_deref(),
            Some("web_search")
        );
        assert_eq!(fold::replies_to_review(&view_of(&db, "t1"), false).len(), 1);
    }

    #[test]
    fn a_question_from_someone_else_still_taints_after_review() {
        let db = hq_db::Database::open_memory().unwrap();
        let tid_t2 = real_id(&db, "t2");
        save(
            &db,
            "t2",
            "user",
            "do the thing",
            json!({ "source": { "kind": "mcp" } }),
        );
        save(
            &db,
            "t2",
            "assistant",
            "ok",
            json!({ "taint": "web_fetch" }),
        );
        let ids = fold::replies_to_review(&view_of(&db, "t2"), false);
        db.with_conn(|c| hq_db::chat::mark_reviewed(c, &tid_t2, &ids, "now"))
            .unwrap();
        assert!(fold::view_taint(&view_of(&db, "t2"), Ok(None)).is_some());
    }

    #[test]
    fn an_unstamped_reply_is_reviewed_only_while_the_old_thread_mark_holds_it() {
        let db = hq_db::Database::open_memory().unwrap();
        let tid_t3 = real_id(&db, "t3");
        save(&db, "t3", "assistant", "old reply", json!({}));
        assert!(fold::replies_to_review(&view_of(&db, "t3"), false).is_empty());
        let ids = fold::replies_to_review(&view_of(&db, "t3"), true);
        assert_eq!(ids.len(), 1);
        db.with_conn(|c| hq_db::chat::mark_reviewed(c, &tid_t3, &ids, "now"))
            .unwrap();
        assert_eq!(
            fold::view_taint(&view_of(&db, "t3"), Ok(Some("web_fetch".into()))),
            None
        );
    }

    #[test]
    fn a_clean_reply_and_a_user_message_are_never_marked() {
        let db = hq_db::Database::open_memory().unwrap();
        let tid_t4 = real_id(&db, "t4");
        save(&db, "t4", "user", "hi", json!({ "taint": "web_fetch" }));
        save(&db, "t4", "assistant", "hello", json!({ "taint": null }));
        assert!(fold::replies_to_review(&view_of(&db, "t4"), true).is_empty());
        let n = db
            .with_conn(|c| hq_db::chat::mark_reviewed(c, &tid_t4, &["nope".to_string()], "now"))
            .unwrap();
        assert_eq!(n, 0);
    }
}
