//! `POST /api/tasks/{id}/free`: the owner frees a held task with one tap. Only the web routes
//! reach this; no tool does, so an agent cannot free another's claim.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hq_db::tasks as t;
use serde_json::json;

use crate::WsState;

pub(crate) async fn free_task_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let freed = state
        .db_blocking(move |c| {
            let Some(task) = t::get_task(c, &id)? else {
                return Ok(None);
            };
            Ok(Some(t::free_task(c, &task.id, "web")?))
        })
        .await;
    match freed {
        Ok(Some(freed)) => Json(json!({ "freed": freed })).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no such task" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn freeing_ends_the_claim_and_an_unknown_task_is_not_found() {
        let vault = tempfile::tempdir().unwrap();
        let state = Arc::new(WsState::new(vault.path().to_path_buf(), None));
        state
            .db
            .with_conn(|c| {
                t::create_initiative(c, "in-a", "personal", None, "Work", "work", "WRK")?;
                let task = t::NewTask {
                    title: "Task",
                    created_by: "test",
                    ..Default::default()
                };
                t::create_task(c, "tk-a", "in-a", &task)?;
                let who = t::LeaseIdentity {
                    actor: "pr_builder",
                    ..Default::default()
                };
                t::claim(c, "tk-a", &who, 900, false).map(|_| ())
            })
            .unwrap();

        let ok = free_task_handler(State(state.clone()), AxumPath("WRK-001".into())).await;
        assert_eq!(ok.status(), StatusCode::OK);
        let held = state
            .db
            .with_conn(|c| t::live_lease(c, "tk-a", 900))
            .unwrap();
        assert!(held.is_none());

        let missing = free_task_handler(State(state), AxumPath("WRK-999".into())).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }
}
