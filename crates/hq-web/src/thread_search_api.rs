//! Search that lands on the message (`docs/plans`, Phase 1): `GET /api/threads/search` finds
//! messages and fold summaries ("matters") across the owner's web chats, and
//! `GET /api/threads/{id}/window` returns the stretch of a chat around one message so a result
//! can be opened at its place. Keyword only, no model involved.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::WsState;
use crate::error::ApiError;

const DEFAULT_LIMIT: i64 = 30;
/// Neighbours returned on each side of the target unless the client asks for fewer or more.
const DEFAULT_SPAN: i64 = 20;
const MAX_SPAN: i64 = 100;
const MAX_QUERY_CHARS: usize = 200;

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: Option<String>,
    /// `user` or `assistant`: who said it ("from me", "from HQ").
    from: Option<String>,
    /// Only messages after this instant (RFC 3339 or a date).
    after: Option<String>,
    before: Option<String>,
    /// Keep only messages with `files` or `links`.
    has: Option<String>,
    /// Restrict to one chat.
    thread_id: Option<String>,
    limit: Option<i64>,
}

#[derive(Serialize)]
struct MessageResult {
    #[serde(flatten)]
    hit: hq_db::chat_search::MessageHit,
    thread_title: String,
}

#[derive(Serialize)]
struct MatterResult {
    #[serde(flatten)]
    hit: hq_db::chat_search::FoldHit,
    thread_title: String,
}

#[derive(Serialize)]
struct SearchResponse {
    matters: Vec<MatterResult>,
    messages: Vec<MessageResult>,
    /// True when Private chats were left out because the app is locked (or no PIN is set), so the
    /// app can say "Private chats are not searched" instead of showing a silent gap.
    private_hidden: bool,
}

/// A date typed as `2026-11-19` becomes the start of that day, so the filter can compare
/// against stored RFC 3339 timestamps as text.
fn bound(raw: Option<String>) -> Option<String> {
    let raw = raw?.trim().to_string();
    if raw.is_empty() {
        return None;
    }
    Some(if raw.len() == 10 {
        format!("{raw}T00:00:00")
    } else {
        raw
    })
}

pub(crate) async fn search_threads_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> Response {
    let include_private = crate::app_lock_api::unlocked(&state, &headers);
    let text: String =
        q.q.as_deref()
            .unwrap_or("")
            .trim()
            .chars()
            .take(MAX_QUERY_CHARS)
            .collect();
    if text.is_empty() {
        return ApiError::bad_request("q is required").into_response();
    }
    let role = match q.from.as_deref() {
        None | Some("") => None,
        Some(r @ ("user" | "assistant")) => Some(r.to_string()),
        Some(_) => return ApiError::bad_request("from must be user or assistant").into_response(),
    };
    let has = match q.has.as_deref() {
        None | Some("") => None,
        Some(word) => match hq_db::chat_search::Has::parse(word) {
            Some(h) => Some(h),
            None => return ApiError::bad_request("has must be files or links").into_response(),
        },
    };
    let filters = hq_db::chat_search::Filters {
        has,
        thread_id: q.thread_id.filter(|t| !t.is_empty()),
        role,
        after: bound(q.after),
        before: bound(q.before),
        platform: Some("web".into()),
        include_private,
        limit: q.limit.unwrap_or(DEFAULT_LIMIT),
    };
    let found = state.db.with_conn(|conn| {
        let messages = hq_db::chat_search::search_messages(conn, &text, &filters)?;
        // A summary is not "from" anyone, has no date of its own and holds no file, so those
        // filters leave the Matters out.
        let narrowed = filters.role.is_some()
            || filters.after.is_some()
            || filters.before.is_some()
            || filters.has.is_some();
        let matters = if narrowed {
            Vec::new()
        } else {
            hq_db::chat_search::search_folds(conn, &text, &filters)?
        };
        let title = |thread_id: &str| -> String {
            hq_db::chat::get_thread(conn, thread_id)
                .ok()
                .flatten()
                .map(|t| t.title)
                .unwrap_or_default()
        };
        Ok(SearchResponse {
            private_hidden: !include_private,
            matters: matters
                .into_iter()
                .map(|hit| MatterResult {
                    thread_title: title(&hit.thread_id),
                    hit,
                })
                .collect(),
            messages: messages
                .into_iter()
                .map(|hit| MessageResult {
                    thread_title: title(&hit.message.thread_id),
                    hit,
                })
                .collect(),
        })
    });
    match found {
        Ok(body) => Json(body).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct WindowQuery {
    /// The message to centre on.
    message: String,
    /// Older neighbours to include.
    before: Option<i64>,
    /// Newer neighbours to include.
    after: Option<i64>,
}

/// A Private chat opened from a result while the app is locked: 423, so the app asks for the PIN.
fn locked() -> Response {
    (
        StatusCode::LOCKED,
        Json(serde_json::json!({ "error": "this chat is private: unlock HQ to open it" })),
    )
        .into_response()
}

pub(crate) async fn thread_window_handler(
    State(state): State<Arc<WsState>>,
    headers: HeaderMap,
    Path(thread_id): Path<String>,
    Query(q): Query<WindowQuery>,
) -> Response {
    if !crate::app_lock_api::unlocked(&state, &headers)
        && state
            .db
            .with_conn(|conn| Ok(hq_db::chat::thread_is_private(conn, &thread_id)))
            .unwrap_or(true)
    {
        return locked();
    }
    let before = q.before.unwrap_or(DEFAULT_SPAN).clamp(0, MAX_SPAN);
    let after = q.after.unwrap_or(DEFAULT_SPAN).clamp(0, MAX_SPAN);
    match state
        .db
        .with_conn(|conn| hq_db::chat::messages_around(conn, &thread_id, &q.message, before, after))
    {
        Ok(Some(window)) => Json(window).into_response(),
        // The chat or the message is gone, for example after a rewind: a result that went stale.
        Ok(None) => ApiError::not_found().into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    async fn body(res: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn query(q: &str) -> SearchQuery {
        SearchQuery {
            q: Some(q.into()),
            from: None,
            has: None,
            after: None,
            before: None,
            thread_id: None,
            limit: None,
        }
    }

    fn state_with_chat() -> (Arc<WsState>, String, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(WsState::new(dir.keep(), None));
        let (thread, ids) = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "School fees", "user", "web")?.thread_id;
                let mut ids = Vec::new();
                for (role, text) in [
                    ("user", "What are the fees this term?"),
                    ("assistant", "The fees are UGX 1,350,000"),
                    ("user", "Book the bus for Friday"),
                    ("assistant", "Booked the morning bus"),
                ] {
                    ids.push(hq_db::chat::add_message(c, &t, role, text)?.message_id);
                }
                Ok((t, ids))
            })
            .unwrap();
        (state, thread, ids)
    }

    #[tokio::test]
    async fn search_returns_messages_with_their_chat_title_and_honours_who_said_it() {
        let (state, thread, ids) = state_with_chat();
        let res =
            search_threads_handler(State(state.clone()), HeaderMap::new(), Query(query("fees")))
                .await;
        assert_eq!(res.status(), StatusCode::OK);
        let json = body(res).await;
        let hits = json["messages"].as_array().unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0]["thread_title"], "School fees");
        assert!(hits.iter().any(|h| h["message_id"] == ids[1].as_str()));
        assert!(hits.iter().all(|h| h["thread_id"] == thread.as_str()));

        let mut mine = query("fees");
        mine.from = Some("user".into());
        let json =
            body(search_threads_handler(State(state), HeaderMap::new(), Query(mine)).await).await;
        let hits = json["messages"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["role"], "user");
    }

    #[tokio::test]
    async fn has_keeps_messages_with_links_and_an_unknown_word_is_a_400() {
        let (state, thread, _) = state_with_chat();
        state
            .db
            .with_conn(|c| {
                hq_db::chat::add_message(
                    c,
                    &thread,
                    "assistant",
                    "Bus times: https://example.com/b",
                )
            })
            .unwrap();
        let mut links = query("bus");
        links.has = Some("links".into());
        let json = body(
            search_threads_handler(State(state.clone()), HeaderMap::new(), Query(links)).await,
        )
        .await;
        assert_eq!(json["messages"].as_array().unwrap().len(), 1);
        assert_eq!(json["matters"].as_array().unwrap().len(), 0);
        let mut bad = query("bus");
        bad.has = Some("photos".into());
        let res = search_threads_handler(State(state), HeaderMap::new(), Query(bad)).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn an_empty_query_or_a_bad_from_is_a_400() {
        let (state, _, _) = state_with_chat();
        let res =
            search_threads_handler(State(state.clone()), HeaderMap::new(), Query(query("   ")))
                .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let mut bad = query("fees");
        bad.from = Some("system".into());
        let res = search_threads_handler(State(state), HeaderMap::new(), Query(bad)).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn the_window_opens_a_result_at_its_place_and_a_stale_one_is_a_404() {
        let (state, thread, ids) = state_with_chat();
        let q = |message: &str| WindowQuery {
            message: message.into(),
            before: Some(1),
            after: Some(1),
        };
        let res = thread_window_handler(
            State(state.clone()),
            HeaderMap::new(),
            Path(thread.clone()),
            Query(q(&ids[2])),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let json = body(res).await;
        assert_eq!(json["messages"].as_array().unwrap().len(), 3);
        assert_eq!(json["has_older"], true);
        assert_eq!(json["has_newer"], false);

        let res = thread_window_handler(
            State(state),
            HeaderMap::new(),
            Path(thread),
            Query(q("gone")),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn private_chats_stay_out_of_search_and_the_window_until_unlocked() {
        let (state, _, _) = state_with_chat();
        let (secret, msg) = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "Clinic", "user", "web")?.thread_id;
                let m = hq_db::chat::add_message(c, &t, "user", "clinic fees are due")?.message_id;
                hq_db::chat::set_thread_private(c, &t, true)?;
                Ok((t, m))
            })
            .unwrap();
        let json = body(
            search_threads_handler(State(state.clone()), HeaderMap::new(), Query(query("fees")))
                .await,
        )
        .await;
        assert!(
            json["messages"]
                .as_array()
                .unwrap()
                .iter()
                .all(|h| h["thread_id"] != secret.as_str())
        );
        assert_eq!(json["private_hidden"], true);

        let window = |headers: HeaderMap| {
            let q = WindowQuery {
                message: msg.clone(),
                before: None,
                after: None,
            };
            thread_window_handler(
                State(state.clone()),
                headers,
                Path(secret.clone()),
                Query(q),
            )
        };
        assert_eq!(window(HeaderMap::new()).await.status(), StatusCode::LOCKED);

        let token = state.unlocks.issue(std::time::Instant::now());
        let mut open = HeaderMap::new();
        open.insert(crate::app_lock_api::UNLOCK_HEADER, token.parse().unwrap());
        let json = body(
            search_threads_handler(State(state.clone()), open.clone(), Query(query("fees"))).await,
        )
        .await;
        assert!(
            json["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|h| h["thread_id"] == secret.as_str())
        );
        assert_eq!(json["private_hidden"], false);
        assert_eq!(window(open).await.status(), StatusCode::OK);
    }
}
