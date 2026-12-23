//! `/api/topics`: topics in the main chat, for the owner's apps (`docs/TOPICS_CONTRACT.md`).
//!
//! Everything but the config answers 409 `topics_off` until topics are switched on (config
//! `topics.enabled` or the owner's pref), and a client that gets a 404 here is talking to an old
//! server and shows the flat chat. Topics only ever cover the main chat, which cannot be Private,
//! so the app lock has nothing to guard here; `view=topics` on a chat's messages goes through the
//! same Private gate as the flat list.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use hq_db::topics::actions::{self, ActionError, Ctx, Outcome};
use hq_db::topics::view::{self, Dir, Mode, Pos};
use hq_db::topics::wire::{
    ActionResult, CONTRACT_VERSION, FoldRequest, KeepOpenRequest, MergeRequest, MessagesView,
    MoveRequest, RenameRequest, SYNC_FRAME_TYPE, SyncFrame, Topic, TopicState, TopicsConfig,
};
use hq_db::topics::{detail, initiative, store};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::json;

use crate::WsState;
use crate::error::ApiError;

const OFF: &str = "topics_off";
const DEFAULT_LIST: i64 = 50;
const MAX_LIST: i64 = 200;

/// Whether topics are on: the owner's pref, or the config key.
pub(crate) fn enabled(state: &WsState) -> bool {
    let config_on = state.hq_config.as_ref().is_some_and(|c| c.topics.enabled);
    hq_db::owner_prefs::topics_on(&state.db, config_on)
}

/// Minutes of quiet before a topic folds and days before it settles. Read from the config file as
/// it is now, so a change made from the settings card applies without a restart; the copy taken at
/// start is the fallback when the file cannot be read.
pub(crate) fn timings(state: &WsState) -> (u32, u32) {
    let from =
        |c: &hq_core::config::HqConfig| (c.topics.fold_after_minutes, c.topics.settle_after_days);
    hq_core::config::HqConfig::load_cached()
        .map(|c| from(&c))
        .ok()
        .or_else(|| state.hq_config.as_deref().map(from))
        .unwrap_or((60, 7))
}

fn settings(state: &WsState) -> TopicsConfig {
    let (fold, settle) = timings(state);
    TopicsConfig {
        contract: CONTRACT_VERSION,
        enabled: enabled(state),
        fold_after_minutes: fold,
        settle_after_days: settle,
    }
}

pub(crate) fn off() -> ApiError {
    ApiError::Conflict(OFF.into())
}

fn refuse(e: ActionError) -> ApiError {
    let code = e.code().to_string();
    match e {
        ActionError::UnknownTopic
        | ActionError::UnknownMessage
        | ActionError::UnknownEvent
        | ActionError::UnknownNote => ApiError::NotFound(code),
        ActionError::Changed
        | ActionError::AlreadyUndone
        | ActionError::NotSettled
        | ActionError::NotOpen
        | ActionError::NotFolded => ApiError::Conflict(code),
        ActionError::BadName
        | ActionError::BadMessages
        | ActionError::BadTarget
        | ActionError::BadPath
        | ActionError::SameTopic => ApiError::unprocessable(code),
        ActionError::Db(e) => ApiError::internal(e),
    }
}

/// Tells every device a topic changed so each refetches what it shows.
pub(crate) fn broadcast_sync(state: &WsState, thread_id: &str, rev: i64, topic_ids: Vec<String>) {
    if let Ok(text) = serde_json::to_string(&sync_frame(thread_id, rev, topic_ids)) {
        state.broadcast(&text);
    }
}

/// The `topics:sync` frame.
pub(crate) fn sync_frame(thread_id: &str, rev: i64, topic_ids: Vec<String>) -> SyncFrame {
    SyncFrame {
        kind: SYNC_FRAME_TYPE.into(),
        thread_id: thread_id.to_string(),
        rev,
        topic_ids,
    }
}

/// `GET /api/topics/config`.
pub(crate) async fn config_handler(State(state): State<Arc<WsState>>) -> Response {
    Json(settings(&state)).into_response()
}

#[derive(Deserialize)]
pub(crate) struct ConfigBody {
    enabled: bool,
}

/// The owner's Topics switch, as the Settings page and the settings card both make it: stored as
/// the owner's answer, history given its topics when it goes on, and every device told.
pub(crate) fn set_enabled(state: &WsState, on: bool) -> Result<(), ApiError> {
    let value = if on { "true" } else { "false" };
    hq_db::owner_prefs::set(&state.db, hq_db::owner_prefs::TOPICS_ENABLED, value)
        .map_err(ApiError::internal)?;
    if on && let Err(e) = state.db.with_conn(initiative::backfill) {
        tracing::warn!("topics: history could not be filed under its initiatives: {e:#}");
    }
    if let Ok(Some(main)) = state.db.with_conn(hq_db::chat::find_main_thread) {
        let rev = state.db.with_conn(store::rev).unwrap_or(0);
        broadcast_sync(state, &main.thread_id, rev, Vec::new());
    }
    Ok(())
}

/// `PUT /api/topics/config`: the owner's switch. Turning it on also gives history its topics.
pub(crate) async fn set_config_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<ConfigBody>,
) -> Response {
    if let Err(e) = set_enabled(&state, body.enabled) {
        return e.into_response();
    }
    Json(settings(&state)).into_response()
}

#[derive(Deserialize)]
pub(crate) struct ListQuery {
    state: Option<String>,
    q: Option<String>,
    limit: Option<i64>,
    /// `1`: only topics with a chat of their own, each with its `chat` state.
    has_chat: Option<u8>,
}

/// `GET /api/topics?state=&q=&limit=&has_chat=`: topics for a picker, or the topic chats.
pub(crate) async fn list_handler(
    State(state): State<Arc<WsState>>,
    Query(q): Query<ListQuery>,
) -> Response {
    if !enabled(&state) {
        return off().into_response();
    }
    let filter = match q.state.as_deref() {
        Some("open") => Some(TopicState::Open),
        Some("settled") => Some(TopicState::Settled),
        _ => None,
    };
    let limit = q.limit.unwrap_or(DEFAULT_LIST).clamp(1, MAX_LIST);
    if q.has_chat == Some(1) {
        return crate::topic_chat_api::list(&state, filter, q.q, limit).await;
    }
    let listed: anyhow::Result<Vec<Topic>> = state
        .db_blocking(move |c| {
            store::list(c, filter, q.q.as_deref(), limit)?
                .iter()
                .map(|t| store::to_wire(c, t))
                .collect()
        })
        .await;
    match listed {
        Ok(topics) => Json(json!({ "topics": topics })).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

/// `GET /api/topics/{id}`.
pub(crate) async fn detail_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
) -> Response {
    if !enabled(&state) {
        return off().into_response();
    }
    let lite = state.profile().is_lite();
    let found = state
        .db_blocking(move |c| match store::resolve(c, &id)? {
            Some(t) => {
                let mut d = detail::detail(c, &t)?;
                let allow = move |p: &str| !lite || !crate::vault_api::lite_hides(p);
                crate::topic_notes_api::attach(c, &t, &allow, &mut d)?;
                Ok(Some(d))
            }
            None => Ok(None),
        })
        .await;
    match found {
        Ok(Some(mut d)) => {
            d.chat = crate::topic_chat_api::chat_of(&state, &d.topic.topic.id).await;
            Json(d).into_response()
        }
        Ok(None) => ApiError::NotFound("unknown_topic".into()).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct PageQuery {
    pub(crate) limit: Option<usize>,
    pub(crate) before: Option<String>,
    pub(crate) after: Option<String>,
    pub(crate) around: Option<String>,
}

impl PageQuery {
    fn dir(&self) -> Result<Dir, ApiError> {
        let cursor =
            |raw: &str| Pos::decode(raw).ok_or_else(|| ApiError::bad_request("bad_cursor"));
        Ok(
            match (
                self.around.as_deref().filter(|s| !s.is_empty()),
                self.after.as_deref().filter(|s| !s.is_empty()),
                self.before.as_deref().filter(|s| !s.is_empty()),
            ) {
                (Some(m), _, _) => Dir::Around(m.to_string()),
                (None, Some(a), _) => Dir::After(cursor(a)?),
                (None, None, Some(b)) => Dir::Before(cursor(b)?),
                _ => Dir::Newest,
            },
        )
    }
}

/// `GET /api/topics/{id}/messages`: one topic's own messages, every stretch, folded or not.
pub(crate) async fn messages_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Query(q): Query<PageQuery>,
) -> Response {
    if !enabled(&state) {
        return off().into_response();
    }
    let dir = match q.dir() {
        Ok(d) => d,
        Err(e) => return e.into_response(),
    };
    let limit = q.limit.unwrap_or(view::DEFAULT_ITEMS);
    let page: anyhow::Result<Option<MessagesView>> = state
        .db_blocking(move |c| {
            let Some(t) = store::resolve(c, &id)? else {
                return Ok(None);
            };
            Ok(Some(view::page(
                c,
                &t.thread_id,
                &Mode::Topic(t.id),
                &dir,
                limit,
            )?))
        })
        .await;
    match page {
        Ok(Some(v)) => Json(v).into_response(),
        Ok(None) => ApiError::NotFound("unknown_topic".into()).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

/// The mixed list for `GET /api/threads/{id}/messages?view=topics`. The caller has already
/// passed the Private gate for the chat. A chat that is not the main chat, or topics being off,
/// gives the flat list in the same shape.
pub(crate) async fn thread_view(state: &WsState, thread_id: &str, q: &PageQuery) -> Response {
    let dir = match q.dir() {
        Ok(d) => d,
        Err(e) => return e.into_response(),
    };
    let on = enabled(state);
    let thread = thread_id.to_string();
    let limit = q.limit.unwrap_or(view::DEFAULT_ITEMS);
    let page = state
        .db_blocking(move |c| {
            let mode = if on && hq_db::chat::is_main_thread(c, &thread)? {
                Mode::Topics
            } else {
                Mode::Flat
            };
            view::page(c, &thread, &mode, &dir, limit)
        })
        .await;
    match page {
        Ok(v) => Json(v).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct LocateQuery {
    message_id: String,
}

/// `GET /api/topics/locate?message_id=`.
pub(crate) async fn locate_handler(
    State(state): State<Arc<WsState>>,
    Query(q): Query<LocateQuery>,
) -> Response {
    if !enabled(&state) {
        return off().into_response();
    }
    match state
        .db_blocking(move |c| view::locate(c, &q.message_id))
        .await
    {
        Ok(Some(p)) => Json(p).into_response(),
        Ok(None) => ApiError::NotFound("unknown_message".into()).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

/// Runs one action, and tells the devices.
pub(crate) async fn run(
    state: &Arc<WsState>,
    op: Option<String>,
    f: impl FnOnce(&Connection, Ctx<'_>) -> Result<Outcome, ActionError> + Send + 'static,
) -> Response {
    if !enabled(state) {
        return off().into_response();
    }
    let done = state
        .db_blocking(move |c| {
            let ctx = Ctx::owner(op.as_deref());
            let out = match f(c, ctx) {
                Ok(o) => o,
                Err(e) => return Ok(Err(e)),
            };
            let topics = out
                .topics
                .iter()
                .map(|t| store::to_wire(c, t))
                .collect::<anyhow::Result<Vec<_>>>()?;
            let thread = hq_db::chat::main_thread(c)?.thread_id;
            let rev = store::rev(c)?;
            let ids = topics.iter().map(|t| t.topic.id.clone()).collect();
            Ok(Ok((out, topics, rev, thread, ids)))
        })
        .await;
    match done {
        Ok(Ok((out, topics, rev, thread, ids))) => {
            if !out.replay && out.event_id.is_some() {
                broadcast_sync(state, &thread, rev, ids);
            }
            Json(ActionResult {
                ok: true,
                rev,
                undo_event: out.event_id,
                topics,
                fold_id: out.fold_id,
            })
            .into_response()
        }
        Ok(Err(e)) => refuse(e).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

pub(crate) async fn fold_handler(
    State(state): State<Arc<WsState>>,
    Json(req): Json<FoldRequest>,
) -> Response {
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        actions::fold(c, &req.message_ids, &req.into, ctx)
    })
    .await
}

pub(crate) async fn rename_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(req): Json<RenameRequest>,
) -> Response {
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        actions::rename(c, &id, &req.name, ctx)
    })
    .await
}

pub(crate) async fn merge_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(req): Json<MergeRequest>,
) -> Response {
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        actions::merge(c, &id, &req.into, ctx)
    })
    .await
}

pub(crate) async fn move_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(req): Json<MoveRequest>,
) -> Response {
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        actions::move_messages(c, &id, &req.message_ids, &req.to, ctx)
    })
    .await
}

pub(crate) async fn keep_open_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(req): Json<KeepOpenRequest>,
) -> Response {
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        actions::keep_open(c, &id, req.kept_open, ctx)
    })
    .await
}

#[derive(Deserialize, Default)]
pub(crate) struct OpBody {
    #[serde(default)]
    client_op_id: Option<String>,
}

pub(crate) async fn remove_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    body: Option<Json<OpBody>>,
) -> Response {
    let op = body.and_then(|b| b.0.client_op_id);
    run(&state, op, move |c, ctx| actions::remove(c, &id, ctx)).await
}

pub(crate) async fn bring_back_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    body: Option<Json<OpBody>>,
) -> Response {
    let op = body.and_then(|b| b.0.client_op_id);
    run(&state, op, move |c, ctx| actions::bring_back(c, &id, ctx)).await
}

pub(crate) async fn undo_handler(
    State(state): State<Arc<WsState>>,
    Path(event_id): Path<i64>,
    body: Option<Json<OpBody>>,
) -> Response {
    let op = body.and_then(|b| b.0.client_op_id);
    run(&state, op, move |c, ctx| actions::undo(c, event_id, ctx)).await
}

#[cfg(test)]
#[path = "topics_api_tests.rs"]
mod tests;
