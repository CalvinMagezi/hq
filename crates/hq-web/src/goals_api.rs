//! The owner's goals: what each is doing and what waits (`GET /api/goals`, `GET /api/goals/{id}`),
//! and the four things the owner does to one from its page. Pause and Drop only take work away;
//! Resume and Steer put it to work, so they count as a yes while HQ drives a screen.
//! Lite serves none of it.

use std::sync::Arc;

use anyhow::Result;
use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::response::{IntoResponse, Response};
use hq_core::goal::State as GoalState;
use hq_db::goals;
use hq_tools::goals::answers::{self, Cx};
use hq_tools::goals::checks::HqProbe;
use hq_tools::goals::view;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

async fn run<T: Send + 'static>(
    state: Arc<WsState>,
    f: impl FnOnce(&WsState) -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || f(&state))
        .await
        .map_err(anyhow::Error::from)?
}

fn reply(out: Result<Value>) -> Response {
    match out {
        Ok(v) => Json(v).into_response(),
        Err(e) => ApiError::bad_request(e.to_string()).into_response(),
    }
}

pub(crate) async fn list_handler(State(state): State<Arc<WsState>>) -> Response {
    reply(
        run(state, |s| {
            let now = chrono::Utc::now().timestamp();
            let mut rows = Vec::new();
            for goal in s.db.with_conn(|c| goals::list(c, false))? {
                rows.push(view::summary(&s.db, &goal, now)?);
            }
            Ok(json!({ "goals": rows }))
        })
        .await,
    )
}

pub(crate) async fn get_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    reply(
        run(state, move |s| {
            view::full(&s.db, &id, chrono::Utc::now().timestamp())
        })
        .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SteerBody {
    text: String,
}

enum Act {
    Stop(GoalState),
    Resume,
    Steer(String),
}

async fn act(state: Arc<WsState>, id: String, what: Act) -> Response {
    reply(
        run(state, move |s| {
            let now = chrono::Utc::now().timestamp();
            let goal = s.db.with_conn(|c| goals::require(c, &id))?;
            let cx = Cx {
                db: &s.db,
                vault: &s.vault_path,
                probe: &HqProbe,
            };
            match what {
                Act::Stop(to) => {
                    answers::stop(&cx, &goal, to, "the owner, on the Goals page", now)?;
                }
                Act::Resume => {
                    answers::resume(&cx, &goal, now)?;
                }
                Act::Steer(text) => answers::steer(&cx, &goal, &text, now)?,
            }
            view::full(&s.db, &id, now)
        })
        .await,
    )
}

pub(crate) async fn pause_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    act(state, id, Act::Stop(GoalState::Paused)).await
}

pub(crate) async fn drop_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    act(state, id, Act::Stop(GoalState::Dropped)).await
}

pub(crate) async fn resume_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    act(state, id, Act::Resume).await
}

pub(crate) async fn steer_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<SteerBody>,
) -> Response {
    act(state, id, Act::Steer(body.text)).await
}
