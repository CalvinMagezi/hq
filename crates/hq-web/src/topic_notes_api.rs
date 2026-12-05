//! The notes and folders of a topic (`docs/TOPICS_CONTRACT.md` section 10), for the Vault's topic
//! chips and topic page. Same switch as the rest of `/api/topics`: 409 `topics_off` until Topics is
//! on. A path the Vault would not show the caller (Lite hides HQ's own folders) never appears here.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use hq_db::topics::note_actions;
use hq_db::topics::notes;
use hq_db::topics::store::{self, TopicRow};
use hq_db::topics::wire::{CreateTopicRequest, PathRequest, TopicDetail, TopicNotes, TopicRef};
use rusqlite::Connection;
use serde::Deserialize;

use crate::WsState;
use crate::error::ApiError;
use crate::topics_api::{enabled, off, run};

/// Notes on the topic page itself; the rest are fetched a page at a time.
const PAGE_NOTES: usize = 20;
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;

/// The Vault's own gate for a vault path, as a closure that outlives the request.
fn gate(state: &WsState) -> impl Fn(&str) -> bool + Send + 'static {
    let lite = state.profile().is_lite();
    move |path: &str| !lite || !crate::vault_api::lite_hides(path)
}

/// The notes and bound folders on a topic's page, filtered for the caller.
pub(crate) fn attach(
    conn: &Connection,
    topic: &TopicRow,
    allow: &dyn Fn(&str) -> bool,
    d: &mut TopicDetail,
) -> anyhow::Result<()> {
    d.notes = Some(notes::list(conn, topic, allow, 0, PAGE_NOTES)?.into());
    d.folders = notes::folders(conn, &topic.id)?
        .into_iter()
        .filter(|f| allow(f))
        .collect();
    Ok(())
}

/// The topics a note or a folder is in, as the contract's `TopicRef`s. Empty on any failure: a
/// missing chip is better than a failed read of the note.
pub(crate) fn topics_of(conn: &Connection, rel: &str, is_folder: bool) -> Vec<TopicRef> {
    let found = if is_folder {
        notes::topics_of_folder(conn, rel)
    } else {
        notes::topics_of_note(conn, rel)
    };
    found
        .unwrap_or_default()
        .iter()
        .map(TopicRow::as_ref)
        .collect()
}

#[derive(Deserialize)]
pub(crate) struct NotesQuery {
    limit: Option<usize>,
    offset: Option<usize>,
}

/// `GET /api/topics/{id}/notes?limit=&offset=`.
pub(crate) async fn notes_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Query(q): Query<NotesQuery>,
) -> Response {
    if !enabled(&state) {
        return off().into_response();
    }
    let allow = gate(&state);
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let offset = q.offset.unwrap_or(0);
    let found = state
        .db_blocking(move |c| match store::resolve(c, &id)? {
            Some(t) => Ok(Some(TopicNotes::from(notes::list(
                c, &t, &allow, offset, limit,
            )?))),
            None => Ok(None),
        })
        .await;
    match found {
        Ok(Some(page)) => Json(page).into_response(),
        Ok(None) => ApiError::NotFound("unknown_topic".into()).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

/// A request the caller may make: Topics is on, and the path is not one the Vault hides from
/// them.
fn permitted(state: &WsState, req: &PathRequest) -> Result<(), Box<Response>> {
    if !enabled(state) {
        return Err(Box::new(off().into_response()));
    }
    if state.path_allowed(req.path.trim()) {
        Ok(())
    } else {
        Err(Box::new(
            ApiError::unprocessable("bad_path").into_response(),
        ))
    }
}

pub(crate) async fn add_note_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(req): Json<PathRequest>,
) -> Response {
    if let Err(r) = permitted(&state, &req) {
        return *r;
    }
    // The index may still be filling, so the file itself says whether the note is there.
    let path = req.path.trim();
    let missing = hq_db::search::indexable_rel_path(path).is_some()
        && !crate::vault_api::resolve_in_vault(&state.vault_path, path)
            .is_some_and(|p| p.is_file());
    if missing {
        return ApiError::NotFound("unknown_note".into()).into_response();
    }
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        note_actions::add_note(c, &id, &req.path, ctx)
    })
    .await
}

pub(crate) async fn remove_note_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(req): Json<PathRequest>,
) -> Response {
    if let Err(r) = permitted(&state, &req) {
        return *r;
    }
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        note_actions::remove_note(c, &id, &req.path, ctx)
    })
    .await
}

pub(crate) async fn bind_folder_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(req): Json<PathRequest>,
) -> Response {
    if let Err(r) = permitted(&state, &req) {
        return *r;
    }
    let is_dir = crate::vault_api::resolve_in_vault(&state.vault_path, req.path.trim())
        .is_some_and(|p| p.is_dir());
    if !is_dir {
        return ApiError::unprocessable("bad_path").into_response();
    }
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        note_actions::bind_folder(c, &id, &req.path, ctx)
    })
    .await
}

pub(crate) async fn unbind_folder_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
    Json(req): Json<PathRequest>,
) -> Response {
    if let Err(r) = permitted(&state, &req) {
        return *r;
    }
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        note_actions::unbind_folder(c, &id, &req.path, ctx)
    })
    .await
}

/// `POST /api/topics {name}`: an empty topic, to give a folder a subject.
pub(crate) async fn create_handler(
    State(state): State<Arc<WsState>>,
    Json(req): Json<CreateTopicRequest>,
) -> Response {
    run(&state, req.client_op_id.clone(), move |c, ctx| {
        note_actions::create_topic(c, &req.name, ctx)
    })
    .await
}

#[cfg(test)]
#[path = "topic_notes_api_tests.rs"]
mod tests;
