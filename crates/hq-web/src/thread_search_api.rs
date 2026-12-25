//! Search that lands on the message (`docs/plans`, Phase 1): `GET /api/threads/search` finds
//! messages and fold summaries ("matters") across the owner's web chats, and
//! `GET /api/threads/{id}/window` returns the stretch of a chat around one message so a result
//! can be opened at its place. Keyword only, no model involved.
//! Results carry a short marked snippet, never the whole message.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
    /// Restrict to one topic (id or tag), while topics are on. A `#tag` in `q` does the same.
    topic: Option<String>,
    /// `1`: only messages filed in some topic, wherever they were written (the Topics screen).
    in_topics: Option<u8>,
    limit: Option<i64>,
}

/// What a result row needs and no more: a short marked snippet instead of the whole message, so
/// thirty rows of long replies never cross the network to a phone.
#[derive(Serialize)]
struct MessageResult {
    message_id: String,
    message_ref: String,
    thread_id: String,
    thread_title: String,
    /// The main thread: a result there opens in the one chat. Any other is an earlier chat, which
    /// opens read-only.
    in_main: bool,
    role: String,
    #[serde(serialize_with = "hq_db::wire_time::utc")]
    created_at: String,
    /// Where it was written: `web`, `android`, `telegram`, ...
    recorded_via: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    folded_into: Option<String>,
    /// The topic the message is filed in, while topics are on.
    #[serde(skip_serializing_if = "Option::is_none")]
    topic: Option<hq_db::topics::wire::TopicRef>,
    snippet: Vec<hq_db::chat_snippet::Part>,
}

#[derive(Serialize)]
struct MatterResult {
    fold_ref: String,
    thread_id: String,
    thread_title: String,
    in_main: bool,
    tier: i64,
    message_count: i64,
    snippet: Vec<hq_db::chat_snippet::Part>,
}

#[derive(Serialize)]
struct SearchResponse {
    matters: Vec<MatterResult>,
    /// Topics that hold matches or whose name matches, while topics are on.
    #[serde(skip_serializing_if = "Option::is_none")]
    topics: Option<Vec<hq_db::topics::wire::TopicHit>>,
    messages: Vec<MessageResult>,
    /// True when no message held every word typed, so the messages hold some of them.
    partial: bool,
    /// True when Private chats were left out because the app is locked (or no PIN is set), so the
    /// app can say "Private chats are not searched" instead of showing a silent gap.
    private_hidden: bool,
}

/// Characters of a message or summary shown in a result row.
const MESSAGE_SNIPPET: usize = 160;
const MATTER_SNIPPET: usize = 200;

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
    let raw: String =
        q.q.as_deref()
            .unwrap_or("")
            .trim()
            .chars()
            .take(MAX_QUERY_CHARS)
            .collect();
    let topic_param = q.topic.clone().filter(|t| !t.trim().is_empty());
    let topics_on = crate::topics_api::enabled(&state);
    if raw.is_empty() && !(topics_on && topic_param.is_some()) {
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
        // The owner's own chats: the main thread whichever app wrote into it, and the earlier web
        // chats. Not a filter on where each message was written, which would drop everything
        // sent from the phone or Telegram. Guest and group chats have other platforms.
        platform: None,
        thread_platform: Some("web".into()),
        as_you_type: true,
        include_private,
        topic_id: None,
        in_topics: topics_on && q.in_topics == Some(1),
        limit: q.limit.unwrap_or(DEFAULT_LIMIT),
    };
    let found = state.db.with_conn(|conn| {
        let mut filters = filters;
        let mut text = raw.clone();
        let mut only_topic = None;
        let mut unknown_topic = false;
        if topics_on {
            let parsed = hq_db::topics::search::parse(conn, &raw, topic_param.as_deref())?;
            text = parsed.text;
            unknown_topic = parsed.unknown_topic;
            if let Some(t) = parsed.topic {
                filters.topic_id = Some(t.id.clone());
                only_topic = text.is_empty().then_some(t.id);
            }
        }
        if text.is_empty() && only_topic.is_none() {
            return Ok(None);
        }
        let topic_hits = if topics_on && !unknown_topic && only_topic.is_none() {
            // The counts and the topic group look across topics, whatever the filter says.
            let unfiltered = hq_db::chat_search::Filters {
                topic_id: None,
                ..filters.clone()
            };
            let counts = hq_db::chat_search::topic_match_counts(conn, &text, &unfiltered)?;
            Some(hq_db::topics::search::find(conn, &text, &counts)?)
        } else if topics_on {
            Some(Vec::new())
        } else {
            None
        };
        let found = if unknown_topic {
            hq_db::chat_search::MessageSearch::default()
        } else if let Some(topic) = &only_topic {
            hq_db::chat_search::MessageSearch {
                hits: hq_db::topics::search::recent(conn, topic, filters.limit)?,
                partial: false,
            }
        } else {
            hq_db::chat_search::search_messages_with_kind(conn, &text, &filters)?
        };
        // A summary is not "from" anyone, has no date of its own and holds no file, so those
        // filters leave the Matters out.
        let narrowed = filters.role.is_some()
            || filters.after.is_some()
            || filters.before.is_some()
            || filters.has.is_some()
            || filters.in_topics;
        let matters =
            if narrowed || unknown_topic || only_topic.is_some() || filters.topic_id.is_some() {
                Vec::new()
            } else {
                hq_db::chat_search::search_folds(conn, &text, &filters)?
            };
        // One lookup per chat, not per hit: in one long chat nearly every hit shares it.
        let mut chats: HashMap<String, (String, bool)> = HashMap::new();
        let mut chat = |thread_id: &str| -> (String, bool) {
            chats
                .entry(thread_id.to_string())
                .or_insert_with(|| {
                    hq_db::chat::get_thread(conn, thread_id)
                        .ok()
                        .flatten()
                        .map(|t| (t.title, t.thread_type == hq_db::chat::MAIN_THREAD_TYPE))
                        .unwrap_or_default()
                })
                .clone()
        };
        Ok(Some(SearchResponse {
            topics: topic_hits,
            private_hidden: !include_private,
            partial: found.partial,
            matters: matters
                .into_iter()
                .map(|hit| {
                    let (thread_title, in_main) = chat(&hit.thread_id);
                    MatterResult {
                        snippet: hq_db::chat_snippet::snippet(
                            &hq_db::chat_snippet::readable(&hit.summary),
                            &text,
                            MATTER_SNIPPET,
                        ),
                        fold_ref: hit.fold_ref,
                        thread_id: hit.thread_id,
                        thread_title,
                        in_main,
                        tier: hit.tier,
                        message_count: hit.message_count,
                    }
                })
                .collect(),
            messages: found
                .hits
                .into_iter()
                .map(|hit| {
                    let (thread_title, in_main) = chat(&hit.message.thread_id);
                    let message_id = hit.message.message_id.clone();
                    MessageResult {
                        snippet: hq_db::chat_snippet::snippet(
                            &hq_db::chat_snippet::readable(&hit.message.content),
                            &text,
                            MESSAGE_SNIPPET,
                        ),
                        message_id: hit.message.message_id,
                        message_ref: hit.message_ref,
                        thread_id: hit.message.thread_id,
                        thread_title,
                        in_main,
                        role: hit.message.role,
                        created_at: hit.message.created_at,
                        recorded_via: hit.recorded_via,
                        folded_into: hit.folded_into,
                        topic: if topics_on {
                            hq_db::topics::store::topic_of_message(conn, &message_id)
                                .ok()
                                .flatten()
                        } else {
                            None
                        },
                    }
                })
                .collect(),
        }))
    });
    match found {
        Ok(Some(body)) => Json(body).into_response(),
        Ok(None) => ApiError::bad_request("q is required").into_response(),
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
            topic: None,
            in_topics: None,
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
    async fn the_main_chat_is_searched_whichever_app_wrote_each_message() {
        let (state, _, _) = state_with_chat();
        let (main, phone) = state
            .db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let phone = hq_db::chat::add_message_via(
                    c,
                    &main,
                    "user",
                    "Pay the school bursar on Monday",
                    None,
                    Some("android"),
                )?
                .message_id;
                hq_db::chat::add_message_via(
                    c,
                    &main,
                    "user",
                    "school lunch money from Telegram",
                    None,
                    Some("telegram"),
                )?;
                // A guest's own Telegram chat is not the owner's history.
                let guest =
                    hq_db::chat::find_or_create_platform_thread(c, "telegram", "9", "Guest")?;
                hq_db::chat::add_message(c, &guest.thread_id, "user", "school gossip")?;
                Ok((main, phone))
            })
            .unwrap();
        let json = body(
            search_threads_handler(State(state), HeaderMap::new(), Query(query("school"))).await,
        )
        .await;
        let hits = json["messages"].as_array().unwrap();
        assert!(hits.iter().any(|h| h["message_id"] == phone.as_str()
            && h["recorded_via"] == "android"
            && h["in_main"] == true));
        assert!(hits.iter().any(|h| h["recorded_via"] == "telegram"));
        assert!(hits.iter().all(|h| h["thread_title"] != "Guest"));
        assert!(hits.iter().any(|h| h["thread_id"] == main.as_str()));
    }

    #[tokio::test]
    async fn a_row_carries_a_marked_snippet_and_never_the_whole_message() {
        let (state, thread, _) = state_with_chat();
        let long = format!(
            "{} fees are due {}",
            "pad ".repeat(200),
            "tail ".repeat(200)
        );
        state
            .db
            .with_conn(|c| hq_db::chat::add_message(c, &thread, "assistant", &long))
            .unwrap();
        let json =
            body(search_threads_handler(State(state), HeaderMap::new(), Query(query("fee"))).await)
                .await;
        for hit in json["messages"].as_array().unwrap() {
            assert!(hit.get("content").is_none());
            let parts = hit["snippet"].as_array().unwrap();
            let shown: String = parts.iter().map(|p| p["text"].as_str().unwrap()).collect();
            assert!(shown.chars().count() <= 162, "{shown}");
            assert!(parts.iter().any(|p| p["match"] == true));
        }
        assert_eq!(json["partial"], false);
    }

    #[tokio::test]
    async fn an_unfinished_last_word_finds_the_message_and_some_words_are_flagged() {
        let (state, _, ids) = state_with_chat();
        let json = body(
            search_threads_handler(
                State(state.clone()),
                HeaderMap::new(),
                Query(query("bus fri")),
            )
            .await,
        )
        .await;
        let hits = json["messages"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["message_id"], ids[2].as_str());
        let json = body(
            search_threads_handler(
                State(state),
                HeaderMap::new(),
                Query(query("bus helicopter")),
            )
            .await,
        )
        .await;
        assert_eq!(json["partial"], true);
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

    /// The main chat with four messages about pricing, two of them filed in a topic "Website".
    fn main_with_topic(state: &WsState) -> String {
        state
            .db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let mut ids = Vec::new();
                for i in 0..4 {
                    ids.push(
                        hq_db::chat::add_message(c, &main, "user", &format!("pricing note {i}"))?
                            .message_id,
                    );
                }
                let out = hq_db::topics::actions::fold(
                    c,
                    &ids[..2],
                    &hq_db::topics::wire::Target::New {
                        name: "Website".into(),
                    },
                    hq_db::topics::actions::Ctx::owner(None),
                )
                .unwrap();
                Ok(out.topics[0].id.clone())
            })
            .unwrap()
    }

    async fn find(state: &Arc<WsState>, q: SearchQuery) -> serde_json::Value {
        body(search_threads_handler(State(state.clone()), HeaderMap::new(), Query(q)).await).await
    }

    #[tokio::test]
    async fn search_is_unchanged_while_topics_are_off() {
        let (state, _, _) = state_with_chat();
        main_with_topic(&state);
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
        let json = find(&state, query("pricing")).await;
        assert!(json.get("topics").is_none());
        assert!(json["messages"][0].get("topic").is_none());
        // A hash word is just a word.
        let json = find(&state, query("pricing #website")).await;
        assert!(json.get("topics").is_none());
    }

    #[tokio::test]
    async fn topics_get_their_own_group_with_match_counts_and_hits_name_their_topic() {
        let (state, _, _) = state_with_chat();
        let topic = main_with_topic(&state);
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();

        let json = find(&state, query("pricing")).await;
        assert_eq!(json["topics"].as_array().unwrap().len(), 1);
        assert_eq!(json["topics"][0]["topic"]["id"], topic.as_str());
        assert_eq!(json["topics"][0]["match_count"], 2);
        assert_eq!(json["topics"][0]["message_count"], 2);
        let filed = json["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["topic"]["id"] == topic.as_str())
            .count();
        assert_eq!(filed, 2);

        // A name match alone finds the topic, with nothing matched inside it.
        let json = find(&state, query("website")).await;
        assert_eq!(json["topics"][0]["match_count"], 0);
    }

    #[tokio::test]
    async fn a_hash_tag_or_the_topic_parameter_narrows_to_the_topic() {
        let (state, _, _) = state_with_chat();
        let topic = main_with_topic(&state);
        hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();

        let tagged = find(&state, query("pricing #website")).await;
        assert_eq!(tagged["messages"].as_array().unwrap().len(), 2);
        let mut by_param = query("pricing");
        by_param.topic = Some(topic.clone());
        assert_eq!(
            find(&state, by_param).await["messages"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        // Only a tag: the topic's newest messages.
        let only = find(&state, query("#website")).await;
        assert_eq!(only["messages"].as_array().unwrap().len(), 2);

        // A topic that does not exist finds nothing instead of everything.
        let mut unknown = query("pricing");
        unknown.topic = Some("nope".into());
        let none = find(&state, unknown).await;
        assert!(none["messages"].as_array().unwrap().is_empty());
    }
}
