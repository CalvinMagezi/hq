//! Runs the helper starts that waited for a slot, longest waiting first, and says so in the chat
//! that asked for each.

use crate::WsState;
use hq_db::helper_waits::{self as waits, Wait};
use hq_tools::harness_session::{Waited, admit, start_waiting};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const STARTED: &str = "A slot freed, so I started the helper that was waiting.";
const FREE: &str = "A helper slot is free now. Tap below and I will start what was waiting.";
const GAVE_UP: &str = "I did not start the helper that was waiting: no slot came free in a day.";
/// The reason goes on the next line, so only this one is ever quoted elsewhere.
const FAILED: &str = "A helper that was waiting could not start.";
const REASON_CHARS: usize = 300;

/// A start can take a while, so the pass runs beside the driver's, one at a time.
pub(super) fn run_the_next(state: &Arc<WsState>) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let done = Done;
    let state = state.clone();
    tokio::spawn(async move {
        let _done = done;
        pass(&state).await;
    });
}

async fn pass(state: &WsState) {
    let now = chrono::Utc::now().timestamp();
    for thread_id in read(state, |c| waits::expire(c, now)) {
        say(state, &thread_id, GAVE_UP, None);
    }
    for wait in read(state, waits::list) {
        if admit::check(&state.db, None).is_err() {
            break;
        }
        // Claimed before it runs, so it cannot be run twice.
        if !read(state, |c| waits::claim(c, wait.id)) {
            continue;
        }
        if wait.args.is_none() {
            // Told once, and only one chat per pass: one free slot is not offered to everyone.
            write(state, |c| waits::finish(c, wait.id).map(drop));
            say(state, &wait.thread_id, FREE, Some("Start it"));
            break;
        }
        let waited = start_waiting(Arc::new(state.db.clone()), &wait).await;
        if !settle(state, &wait, waited) {
            break;
        }
    }
}

/// Records how a start went. False when no slot is left for the others.
fn settle(state: &WsState, wait: &Wait, waited: Waited) -> bool {
    match waited {
        Waited::Started(session) => {
            if read(state, |c| waits::finish(c, wait.id)) {
                say(state, &wait.thread_id, STARTED, None);
            } else if let Some(id) = session {
                // A stop removed it while it was starting.
                if let Err(e) = hq_tools::harness_session::stop(&Arc::new(state.db.clone()), &id) {
                    tracing::warn!(session = %id, "could not stop a helper started after a stop: {e:#}");
                }
            }
        }
        Waited::NoSlot => {
            write(state, |c| waits::release(c, wait.id));
            return false;
        }
        Waited::Later => write(state, |c| waits::release(c, wait.id)),
        // The charter keeps its own line and wakes the chat for it.
        Waited::Charter => write(state, |c| waits::finish(c, wait.id).map(drop)),
        Waited::Failed(why) => {
            if read(state, |c| waits::finish(c, wait.id)) {
                let why: String = why.chars().take(REASON_CHARS).collect();
                say(state, &wait.thread_id, &format!("{FAILED}\n{why}"), None);
            }
        }
    }
    true
}

fn read<T: Default>(
    state: &WsState,
    f: impl FnOnce(&rusqlite::Connection) -> anyhow::Result<T>,
) -> T {
    state.db.with_conn(f).unwrap_or_else(|e| {
        tracing::warn!("could not read the helper starts in line: {e:#}");
        T::default()
    })
}

fn write(state: &WsState, f: impl FnOnce(&rusqlite::Connection) -> anyhow::Result<()>) {
    if let Err(e) = state.db.with_conn(f) {
        tracing::warn!("could not update the helper starts in line: {e:#}");
    }
}

fn say(state: &WsState, thread_id: &str, line: &str, reply: Option<&str>) {
    let mut meta = json!({"for_owner": true, "taint": Value::Null});
    if let Some(reply) = reply {
        meta["quick_replies"] = json!([reply]);
    }
    crate::ws::post_assistant_message(state, thread_id, line, &meta);
}

#[cfg(test)]
#[path = "helper_waits_tests.rs"]
mod tests;
