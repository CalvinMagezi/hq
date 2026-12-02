//! `POST /api/threads/{thread_id}/messages/{message_id}/star`: the owner saves a message, or takes
//! the star off. Starred messages are the Shelf's "Saved" list (`GET /api/shelf?kind=saved`). The
//! star is the owner's tap only: no tool and no model can set it. A Private chat's route is behind
//! the app lock like every other route of that chat (`app_lock_gate::private_gate`).

use axum::{
    Json,
    extract::{Path, State},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::sync::Arc;

use crate::WsState;
use crate::error::ApiError;

#[derive(Deserialize)]
pub(crate) struct StarBody {
    starred: bool,
}

pub(crate) async fn star_handler(
    State(state): State<Arc<WsState>>,
    Path((thread_id, message_id)): Path<(String, String)>,
    Json(body): Json<StarBody>,
) -> Response {
    let done = state.db.with_conn(|c| {
        hq_db::chat::set_starred(c, &thread_id, &message_id, body.starred)?;
        hq_db::chat::get_stored(c, &thread_id, &message_id)
    });
    match done {
        Ok(Some(m)) => {
            let starred_at = m.marks.starred_at;
            // Every tab and the phone update the message in place.
            state.broadcast(
                &serde_json::json!({
                    "type": "message_starred",
                    "thread_id": thread_id,
                    "message_id": message_id,
                    "starred_at": starred_at,
                })
                .to_string(),
            );
            Json(serde_json::json!({ "message_id": message_id, "starred_at": starred_at }))
                .into_response()
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    fn state() -> Arc<WsState> {
        let dir = tempfile::tempdir().unwrap();
        Arc::new(WsState::new(dir.keep(), None))
    }

    async fn body(res: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn a_star_is_set_told_to_every_tab_and_taken_off() {
        let state = state();
        let (t, m) = state
            .db
            .with_conn(|c| {
                let t = hq_db::chat::create_thread(c, "t", "user", "user")?.thread_id;
                let m = hq_db::chat::add_message(c, &t, "assistant", "the gate code is in m:1")?;
                Ok((t, m.message_id))
            })
            .unwrap();
        let mut rx = state.tx.subscribe();
        let res = star_handler(
            State(state.clone()),
            Path((t.clone(), m.clone())),
            Json(StarBody { starred: true }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(body(res).await["starred_at"].is_string());
        let frame: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(frame["type"], "message_starred");
        assert_eq!(frame["message_id"], m.as_str());

        let res = star_handler(
            State(state.clone()),
            Path((t.clone(), m.clone())),
            Json(StarBody { starred: false }),
        )
        .await;
        assert!(body(res).await["starred_at"].is_null());

        let res = star_handler(
            State(state),
            Path(("another".into(), m)),
            Json(StarBody { starred: true }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
