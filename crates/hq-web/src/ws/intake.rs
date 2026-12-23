//! What every tab hears about a message that does not become a new one: a send that is refused,
//! and a resend HQ already has.

use super::request::ChatRequest;
use crate::WsState;
use hq_core::frames::{ChatDuplicate, ChatRejected};

/// Tells every tab a send was refused; only the sender has the local copy to drop.
pub(super) fn reject(
    state: &WsState,
    thread_id: &str,
    client_id: Option<&str>,
    reason: &str,
    running: bool,
) {
    state.broadcast(
        &ChatRejected {
            thread_id: Some(thread_id.into()),
            client_id: client_id.map(str::to_string),
            reason: reason.into(),
            running,
            locked: None,
            affected: Default::default(),
        }
        .wire(),
    );
}

/// A resend from a browser's outbox: HQ already has this message (same client id), so no second
/// copy and no second reply. Tells the tabs which message it was and returns `None`; otherwise the
/// client id this send claimed, if it had one.
pub(super) fn claim_message(state: &WsState, req: &ChatRequest) -> Option<Option<String>> {
    use hq_db::client_ids::{Claim, KIND_MESSAGE, claim, usable};
    let Some(id) = usable(req.client_id.as_deref()) else {
        return Some(None);
    };
    let claimed = state.db.with_conn(|c| claim(c, KIND_MESSAGE, id));
    match claimed {
        Ok(Claim::New) => Some(Some(id.to_string())),
        Ok(Claim::Seen { item_id }) => {
            state.broadcast(
                &ChatDuplicate {
                    thread_id: req.thread_id.clone(),
                    client_id: id.into(),
                    message_id: (!item_id.is_empty()).then_some(item_id),
                }
                .wire(),
            );
            None
        }
        // The dedup table is a safety net; a send it cannot check still goes through.
        Err(e) => {
            tracing::warn!("chat: could not check the client id: {e:#}");
            Some(None)
        }
    }
}
