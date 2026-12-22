//! Tells a chat that waited for a helper slot that one is free. HQ does not start the helper
//! itself: a turn HQ starts may not start one, so the owner's tap does.

use crate::WsState;
use serde_json::json;

const LINE: &str = "A helper slot is free now. Tap below and I will start what was waiting.";

/// One chat per pass, the longest waiting first, so one free slot is not offered to everyone.
pub(super) fn tell_the_next(state: &WsState) {
    if hq_tools::harness_session::admit::check(&state.db, None).is_err() {
        return;
    }
    let now = chrono::Utc::now().timestamp();
    let next = state
        .db
        .with_conn(|c| hq_db::helper_waits::next(c, now))
        .unwrap_or_else(|e| {
            tracing::warn!("could not read who waits for a helper slot: {e:#}");
            None
        });
    let Some(thread_id) = next else { return };
    let meta = json!({"quick_replies": ["Start it"], "for_owner": true, "taint": null});
    if crate::ws::post_assistant_message(state, &thread_id, LINE, &meta).is_some()
        && let Err(e) = state
            .db
            .with_conn(|c| hq_db::helper_waits::clear(c, &thread_id))
    {
        tracing::warn!("could not clear a wait for a helper slot: {e:#}");
    }
}
