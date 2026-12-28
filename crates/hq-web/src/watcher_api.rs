//! Watches over the web: what the apps list and stop, what the phone needs to do its part, and the
//! turn a watch asks for when it fires.
//!
//! The phone fetches the rules it matches itself (`GET /api/watches`), turns a message watch on
//! with one tap (`arm`) and says only that a watch fired (`fired`). No message text ever arrives
//! here, and none is accepted: the routes take no body.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use hq_db::watches;
use serde_json::{Value, json};

use crate::WsState;
use crate::ws::DriverStart;

/// The chat that hears about the watch `id`: the topic's it was set up in, else main.
fn chat_of(state: &WsState, id: &str) -> anyhow::Result<String> {
    let owner = watches::get(&state.db, id)?.and_then(|w| w.owner_thread);
    state
        .db
        .with_conn(|c| hq_db::topics::chat::report_thread(c, owner.as_deref()))
}

/// Marks the turn a watch started.
pub(crate) const MODE: &str = "watcher";
/// A turn waiting for a busy chat is tried again this soon.
const BUSY_RETRY: Duration = Duration::from_secs(30);

pub(crate) fn routes(router: axum::Router<Arc<WsState>>) -> axum::Router<Arc<WsState>> {
    router
        .route("/api/watching", get(watching))
        .route("/api/watching/{source}/{id}/stop", post(stop_running))
        .route("/api/watches", get(list))
        .route("/api/watches/{id}/arm", post(arm))
        .route("/api/watches/{id}/fired", post(fired))
        .route("/api/watches/{id}/stop", post(stop))
}

fn failed(e: anyhow::Error) -> Response {
    tracing::warn!(error = %e, "watches: request failed");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"error": "could not read the watches"})),
    )
        .into_response()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

async fn list(State(state): State<Arc<WsState>>) -> Response {
    match hq_tools::watcher::listed(&state.db, now(), true) {
        Ok(watches) => Json(json!({ "watches": watches })).into_response(),
        Err(e) => failed(e),
    }
}

fn done(changed: anyhow::Result<bool>, id: &str, state: &Arc<WsState>) -> Response {
    match changed {
        Ok(ok) => {
            if ok && let Ok(chat) = chat_of(state, id) {
                crate::session_driver::broadcast_sync(state, &chat);
            }
            Json(json!({ "ok": ok })).into_response()
        }
        Err(e) => failed(e),
    }
}

/// Everything HQ is running in the background, for the Work screen.
async fn watching(State(state): State<Arc<WsState>>) -> Response {
    match hq_tools::watcher::running::running(&state.db, now()) {
        Ok(items) => Json(json!({ "items": items })).into_response(),
        Err(e) => failed(e),
    }
}

async fn stop_running(
    State(state): State<Arc<WsState>>,
    Path((source, id)): Path<(String, String)>,
) -> Response {
    match hq_tools::watcher::running::stop(&state.db, &source, &id, now()) {
        Ok(ok) => Json(json!({ "ok": ok })).into_response(),
        Err(e) => failed(e),
    }
}

async fn arm(State(state): State<Arc<WsState>>, Path(id): Path<String>) -> Response {
    done(watches::arm(&state.db, &id, now()), &id, &state)
}

async fn fired(State(state): State<Arc<WsState>>, Path(id): Path<String>) -> Response {
    let fired = hq_tools::watcher::phone_fired(&state.db, &id, now());
    done(fired, &id, &state)
}

async fn stop(State(state): State<Arc<WsState>>, Path(id): Path<String>) -> Response {
    done(watches::cancel(&state.db, &id, now()), &id, &state)
}

/// Starts the turn each fired watch asked for, one at a time, in the chat that set the watch up
/// (a topic's), else the main chat.
pub(crate) fn spawn_watcher_turns(state: Arc<WsState>) {
    tokio::spawn(async move {
        if let Err(e) = watches::requeue_claimed(&state.db) {
            tracing::warn!(error = %e, "watches: could not requeue turns");
        }
        let mut changes = state.db.changes();
        loop {
            let waiting = run_pass(&state).await;
            let ceiling = if waiting {
                BUSY_RETRY
            } else {
                hq_db::changes::IDLE_FALLBACK
            };
            changes
                .wait(hq_db::changes::sleep_until(None, ceiling))
                .await;
        }
    });
}

/// True when a turn is still waiting for a free chat.
async fn run_pass(state: &Arc<WsState>) -> bool {
    let start = {
        let state = state.clone();
        move |thread: String, prompt: String, meta: Value| {
            let state = state.clone();
            async move {
                let started = crate::ws::start_driver_turn(&state, &thread, prompt, meta).await;
                if matches!(started, DriverStart::Started) {
                    crate::session_driver::broadcast_sync(&state, &thread);
                }
                started
            }
        }
    };
    run_pass_with(state, start).await
}

async fn run_pass_with<F, Fut>(state: &Arc<WsState>, start: F) -> bool
where
    F: Fn(String, String, Value) -> Fut,
    Fut: std::future::Future<Output = DriverStart>,
{
    let then = match watches::claim_then(&state.db) {
        Ok(Some(then)) => then,
        Ok(None) => return false,
        Err(e) => {
            tracing::warn!(error = %e, "watches: claim failed");
            return false;
        }
    };
    let settle = |to: &str| {
        if let Err(e) = watches::settle_then(&state.db, then.event_id, to) {
            tracing::warn!(error = %e, "watches: could not settle a turn");
        }
    };
    let prompt = watches::get(&state.db, &then.watch_id)
        .ok()
        .flatten()
        .filter(|w| w.status != watches::CANCELLED)
        .and_then(|w| Some((hq_tools::watcher::then_prompt(&w)?, w.title)));
    let (Some((prompt, title)), Ok(chat)) = (prompt, chat_of(state, &then.watch_id)) else {
        settle(watches::THEN_DROPPED);
        return false;
    };
    let meta = json!({ "mode": MODE, "watch_id": then.watch_id, "title": title });
    match start(chat, prompt, meta).await {
        DriverStart::Started => {
            settle(watches::THEN_DONE);
            false
        }
        DriverStart::Busy | DriverStart::NoConfig => {
            settle(watches::THEN_PENDING);
            true
        }
        DriverStart::Refused => {
            settle(watches::THEN_DROPPED);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn state_with_fired_watch() -> Arc<WsState> {
        let state = Arc::new(WsState::new(
            std::env::temp_dir().join(format!("hq-watch-test-{}", uuid::Uuid::new_v4())),
            None,
        ));
        watches::create(
            &state.db,
            &watches::NewWatch {
                id: "watch-one",
                kind: "sms",
                title: "Salary",
                spec: r#"{"kind":"sms","from":"Bank"}"#,
                then_prompt: Some("Add it to the sheet"),
                repeats: false,
                every_secs: 0,
                created_at: 100,
                expires_at: 10_000,
                deadline_at: None,
                first_check_at: 100,
                status: watches::WATCHING,
                state: "{}",
                owner_thread: None,
            },
            5,
        )
        .unwrap();
        assert!(hq_tools::watcher::phone_fired(&state.db, "watch-one", 200).unwrap());
        state
    }

    #[tokio::test]
    async fn a_busy_chat_keeps_the_turn_and_a_free_one_runs_it_once() {
        let state = state_with_fired_watch();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let pass = |outcome: DriverStart| {
            let seen = seen.clone();
            let outcome = Arc::new(Mutex::new(Some(outcome)));
            run_pass_with(&state, move |_, prompt, meta| {
                seen.lock().unwrap().push((prompt, meta));
                let o = outcome
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap_or(DriverStart::Started);
                async move { o }
            })
        };
        assert!(pass(DriverStart::Busy).await);
        assert!(!pass(DriverStart::Started).await);
        assert!(!pass(DriverStart::Started).await);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[1].0.contains("Add it to the sheet"));
        assert_eq!(seen[1].1["mode"], MODE);
    }

    #[tokio::test]
    async fn a_watch_set_up_in_a_topic_chat_runs_its_turn_there() {
        let state = state_with_fired_watch();
        let topic = state
            .db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let by = hq_db::topics::store::NameSource::Owner;
                hq_db::topics::store::create(c, &main, "Cattle farm", by, None)?;
                Ok(hq_db::topics::chat::open(c, "cattle-farm")?
                    .unwrap()
                    .thread_id)
            })
            .unwrap();
        state
            .db
            .with_conn(|c| {
                c.execute("UPDATE watches SET owner_thread = ?1", [&topic])?;
                Ok(())
            })
            .unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let into = seen.clone();
        run_pass_with(&state, move |thread, _, _| {
            into.lock().unwrap().push(thread);
            async { DriverStart::Started }
        })
        .await;
        assert_eq!(*seen.lock().unwrap(), vec![topic]);
    }
}
