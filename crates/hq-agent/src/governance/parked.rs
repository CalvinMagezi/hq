//! Parking: a call that asked the owner and got no answer within the turn's wait does not stop the
//! job. The row (`hq_db::parked_calls`) lets the web server start a turn in the chat when the
//! owner answers (`crates/hq-web/src/owner_resume.rs`), and the model is told to carry on with
//! work that does not depend on the call.
//!
//! Nothing here approves or runs anything. The call still has to be made again, and the approval
//! the owner signed is spent by the same gate as ever: one call, exactly these arguments.

use serde_json::Value;

use super::owner_approval::OwnerApproval;

/// The `mode` of the driver meta on a turn started by the owner's answer. It is a third kind of
/// turn: the owner has someone to ask (so a new asking call parks like any other) and the chat's
/// own rules apply, but HQ wrote the prompt and nothing is widened (`docs/security/OWNER_APPROVAL.md`,
/// "A question never stops the job").
pub const RESUME_MODE: &str = "owner_answer_resume";

/// Approval scopes of web chats; only those can be resumed (a relay chat keeps the older words).
const WEB_SCOPE_PREFIX: &str = "web:";

/// What the model is told when its call is parked.
pub fn parked_text(tool: &str) -> String {
    format!(
        "Waiting for the owner to approve this {tool} call (sent to their HQ inbox). It is parked: \
         do not make it again and do not look for another way around it. Carry on with every part \
         of the job that does not depend on it. When the owner answers, HQ starts a new turn in \
         this chat and tells you whether it was approved or declined. If nothing else is left to \
         do, tell the owner in a short message what is waiting and why, and stop."
    )
}

/// Parks the call and returns what the model is told, or `None` when this chat cannot be resumed
/// or no parked row exists for this request (the caller then keeps the older "ask again" words).
pub(super) fn park(
    approval: &OwnerApproval,
    tool: &str,
    args: &Value,
    key: &str,
    tainted: bool,
) -> Option<String> {
    // `web:new` is a turn with no chat behind it yet: nothing could resume it.
    if !approval.scope.starts_with(WEB_SCOPE_PREFIX) || approval.scope == "web:new" {
        return None;
    }
    let held = super::owner_approval::without_runtime_keys(args);
    let expires = chrono::Utc::now().timestamp() + super::owner_approval::APPROVAL_TTL_HOURS * 3600;
    hq_db::parked_calls::park(
        &approval.db,
        &approval.scope,
        key,
        tool,
        &serde_json::to_string(&held).ok()?,
        tainted,
        expires,
    )
    .inspect_err(|e| tracing::warn!(%e, "owner approval: parking a call failed"))
    .ok()?;
    Some(parked_text(tool))
}

/// Why a new request is refused before its card exists: this chat already has the most parked
/// calls it may (`MAX_PARKED_PER_CHAT`), so a looping model cannot pile up cards. Asking again for
/// a call that is already parked is not a new request and never reaches this.
pub(super) fn bound_refusal(approval: &OwnerApproval) -> Option<String> {
    if !approval.scope.starts_with(WEB_SCOPE_PREFIX) || approval.scope == "web:new" {
        return None;
    }
    let parked = hq_db::parked_calls::count_parked(&approval.db, &approval.scope).ok()?;
    (parked >= hq_db::parked_calls::MAX_PARKED_PER_CHAT).then(|| {
        format!(
            "{} requests from this chat are already parked for the owner. Carry on with work that \
             needs none of them, and ask for more once they have answered some.",
            hq_db::parked_calls::MAX_PARKED_PER_CHAT
        )
    })
}

/// Run-time check for a call that was parked: an approval given while the chat was clean does not
/// carry a call out once the chat has read outside text since. Nothing runs and the call asks again
/// on a card that says so. (Stored text is re-read by `OwnerApproval::unchanged`, as for any call.)
pub(super) fn recheck(approval: &OwnerApproval, key: &str, tainted_now: bool) -> Option<String> {
    let row = hq_db::parked_calls::open_for_recheck(&approval.db, key)
        .ok()
        .flatten()
        .filter(|row| row.scope == approval.scope)?;
    // Judged once: the approval is spent either way, so a later ask of the same call starts clean.
    let _ = hq_db::parked_calls::mark_used(&approval.db, key);
    (tainted_now && !row.tainted).then(|| {
        format!(
            "This chat read outside text after the {} call was parked, so the owner's approval no \
             longer covers it and nothing ran. Make the call again to ask the owner with that in \
             view.",
            row.tool
        )
    })
}

#[cfg(test)]
#[path = "parked_tests.rs"]
mod tests;
