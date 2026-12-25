//! Work the owner parked until a computer was back (`wait_for_host`) is carried on by HQ itself:
//! when the computer connects (`hq_db::wake_waits::fire_host_up`) this pass starts one turn in the
//! main chat that says what was waiting.
//!
//! The turn carries on an ask of the owner's, so it is the same kind as the one their answer to a
//! parked request starts (`owner_resume`): HQ wrote its prompt, it has no tool that changes HQ,
//! and a call that needs a yes raises a card. The parked words were written by the model, maybe
//! after it read outside text, so the turn also starts tainted. A wait made by an outside agent,
//! an old one, or one past the day's limit only reminds (`hq_db::wake_waits`).

use std::sync::Arc;

use hq_db::wake_waits::{self, Wait};
use serde_json::{Value, json};

use crate::WsState;
use crate::ws::DriverStart;

/// The driver mode of the turn.
pub(crate) const MODE: &str = "parked_work";
/// What the turn's taint names as its source.
const SOURCE: &str = "parked work";

pub(crate) fn spawn_parked_work_wake(state: Arc<WsState>) {
    tokio::spawn(async move {
        let mut changes = state.db.changes();
        loop {
            let st = state.clone();
            run_pass_with(
                &state,
                chrono::Utc::now().timestamp(),
                |thread, prompt, meta| {
                    let st = st.clone();
                    async move { crate::ws::start_driver_turn(&st, &thread, prompt, meta).await }
                },
            )
            .await;
            // A computer connecting writes the fired wait, which wakes this at once. The fallback
            // also retries a chat that was busy.
            changes.wait(hq_db::changes::IDLE_FALLBACK).await;
        }
    });
}

/// What the turn is told.
fn prompt(waits: &[Wait]) -> String {
    let mut out = String::from(
        "A computer is connected again. Earlier you parked this until it was back. Do it now with \
         your tools and say in a line or two what you did. If it no longer makes sense, say so \
         instead of doing it. If the computer does not answer, park it again.\n",
    );
    for w in waits {
        out.push_str(&format!("\n- On '{}': {}", w.subject, w.purpose));
        if w.payload != "{}" {
            out.push_str(&format!(" (kept for this: {})", w.payload));
        }
    }
    out
}

async fn run_pass_with<F, Fut>(state: &Arc<WsState>, now: i64, start: F)
where
    F: FnOnce(String, String, Value) -> Fut,
    Fut: std::future::Future<Output = DriverStart>,
{
    // Most passes find nothing: one cheap query.
    if !wake_waits::any_resume_due(&state.db, now) {
        return;
    }
    let Ok(thread) = state.db.with_conn(hq_db::chat::main_thread) else {
        return;
    };
    if !crate::session_driver::chat_is_open(state, &thread.thread_id) {
        return;
    }
    let waits = match wake_waits::claim_resumes(&state.db, now) {
        Ok(w) if !w.is_empty() => w,
        Ok(_) => return,
        Err(e) => {
            tracing::warn!(error = %e, "parked work: claim failed");
            return;
        }
    };
    let meta = json!({
        "mode": MODE,
        "waits": waits.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
        "untrusted_source": SOURCE,
    });
    let done = match start(thread.thread_id.clone(), prompt(&waits), meta).await {
        DriverStart::Started => {
            crate::session_driver::broadcast_sync(state, &thread.thread_id);
            wake_waits::finish_resumes(&state.db, &waits, now)
        }
        DriverStart::Busy | DriverStart::NoConfig => wake_waits::release_resumes(&state.db, &waits),
        // The chat cannot take it: the reminder already says what was waiting.
        DriverStart::Refused => wake_waits::finish_resumes(&state.db, &waits, now),
    };
    if let Err(e) = done {
        tracing::warn!(error = %e, "parked work: could not record the outcome");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    type Started = Arc<Mutex<Vec<(String, String, Value)>>>;

    fn state() -> Arc<WsState> {
        Arc::new(WsState::new(
            std::env::temp_dir().join(format!("hq-parked-test-{}", uuid::Uuid::new_v4())),
            None,
        ))
    }

    async fn pass(state: &Arc<WsState>, outcome: DriverStart, seen: &Started) {
        let seen = seen.clone();
        run_pass_with(
            state,
            chrono::Utc::now().timestamp(),
            move |thread, prompt, meta| {
                seen.lock().unwrap().push((thread, prompt, meta));
                async move { outcome }
            },
        )
        .await;
    }

    fn park(state: &WsState, purpose: &str) {
        wake_waits::add(
            &state.db,
            wake_waits::HOST_UP,
            "laptop",
            purpose,
            r#"{"task":"t1"}"#,
            true,
        )
        .unwrap();
    }

    #[tokio::test]
    async fn the_computer_coming_back_starts_one_tainted_turn_and_a_busy_chat_tries_again() {
        let state = state();
        park(&state, "run the tests");
        park(&state, "build the page");
        let seen: Started = Arc::default();
        pass(&state, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty(), "the computer is not back");

        wake_waits::fire_host_up(&state.db, "laptop").unwrap();
        pass(&state, DriverStart::Busy, &seen).await;
        pass(&state, DriverStart::Started, &seen).await;
        pass(&state, DriverStart::Started, &seen).await;

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "one busy try, one turn, then nothing");
        let (thread, prompt, meta) = &seen[1];
        let main = state.db.with_conn(hq_db::chat::main_thread).unwrap();
        assert_eq!(thread, &main.thread_id);
        assert!(prompt.contains("run the tests") && prompt.contains("build the page"));
        assert_eq!(meta["mode"], MODE);
        assert_eq!(meta["untrusted_source"], SOURCE);
    }

    #[tokio::test]
    async fn after_stop_everything_nothing_parked_starts() {
        let state = state();
        park(&state, "run the tests");
        wake_waits::fire_host_up(&state.db, "laptop").unwrap();
        let report = crate::stop_everything::run(&state.db);
        assert_eq!(report.runs_cancelled, 1);
        let seen: Started = Arc::default();
        pass(&state, DriverStart::Started, &seen).await;
        assert!(seen.lock().unwrap().is_empty());
    }
}
