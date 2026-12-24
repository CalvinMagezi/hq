//! A helper that is done and idle is not left running. The finished turn (or the helper's own
//! `report_done`) is the first ask to HQ, a few more asks follow at a short interval while HQ has
//! not decided, the chat hears once as a plain line, and a helper nobody decided on is closed
//! after a grace period. Stopping it, keeping it or sending it more work are the decisions; any of
//! them ends the pings (`registry::settle`). Nothing here pushes to the owner: every line is a
//! driver notice in the chat, which the quiet push policy (`reply_notice`) never announces.
//!
//! Only helpers HQ drives are settled. A helper the owner started in a terminal, or switched
//! Drive off for by hand, is the owner's to close.

use super::slots::notify;
use super::*;
use registry::settle::{self as settle, SettleLimits};

/// How often the pass runs while any helper is settling, so a 30 second interval is kept to
/// within a few seconds. Otherwise the pass runs every [`PASS_EVERY`].
pub(super) const SETTLE_PASS_EVERY: Duration = Duration::from_secs(10);

/// Seconds a helper that said `report_done` and went idle gets for the host to report its
/// finished turn before HQ is told anyway.
const REPORTED_DONE_GRACE_SECS: i64 = 20;

pub(super) fn limits(cfg: &hq_core::config::AgentHostConfig) -> SettleLimits {
    let (pings, ping_secs, close_secs) = cfg.settle();
    SettleLimits {
        pings,
        ping_secs,
        close_secs,
    }
}

/// Whether the next pass should come soon.
pub(super) fn settling(state: &WsState) -> bool {
    state.db.with_conn(settle::any_settling).unwrap_or(false)
}

/// Minutes, rounded up and at least one, for a line in the chat.
fn minutes(secs: i64) -> i64 {
    ((secs + 59) / 60).max(1)
}

/// The three steps of one pass, in the order a helper moves through them: wake HQ for a helper
/// that reported done and went quiet, ping the ones still undecided, tell the chat once about the
/// ones HQ left, and close the ones nobody decided on. The pings land as wakes, which
/// `list_due_for_driver` picks up in the same pass.
pub(super) async fn pass(state: &Arc<WsState>, cfg: &hq_core::config::AgentHostConfig) {
    let limits = limits(cfg);
    if let Err(e) = state
        .db
        .with_conn(|c| settle::due_reported_done(c, REPORTED_DONE_GRACE_SECS).map(drop))
    {
        tracing::warn!(error = %e, "session-driver: reported-done check failed");
    }
    let answering: Vec<String> = state
        .active_chat_turns
        .read()
        .await
        .keys()
        .cloned()
        .collect();
    if let Err(e) = state.db.with_conn(|c| {
        for thread in &answering {
            settle::defer_pings(c, &limits, thread)?;
        }
        settle::wake_due_pings(c, &limits).map(drop)
    }) {
        tracing::warn!(error = %e, "session-driver: finish pings failed");
    }
    escalate(state, &limits).await;
    close(state, &limits).await;
}

async fn escalate(state: &Arc<WsState>, limits: &SettleLimits) {
    let rows = state
        .db
        .with_conn(|c| settle::due_escalation(c, limits))
        .unwrap_or_default();
    for row in rows {
        let Some(thread) = row.owner_thread.clone() else {
            continue;
        };
        // A chat mid-turn hears it on the next pass.
        if state.active_chat_turns.read().await.contains_key(&thread) {
            continue;
        }
        if !matches!(
            state.db.with_conn(|c| settle::mark_escalated(c, &row.id)),
            Ok(true)
        ) {
            continue;
        }
        let task = linked_task(state, &row);
        let ending = if limits.close_secs > 0 {
            format!(
                "It closes by itself in about {} minutes unless HQ keeps it; its output and resume point stay, and resuming brings it back.",
                minutes(limits.close_secs - limits.escalate_secs())
            )
        } else {
            "It stays open until it is stopped.".to_string()
        };
        let text = format!(
            "**Session {} is done and still open.** HQ was asked {} times to decide on it and has not.{} {ending}",
            session_name(&row),
            limits.pings.max(1),
            task_sentence(task.as_ref()),
        );
        notify(state, &row.id, "settle_escalated", &text);
    }
}

async fn close(state: &Arc<WsState>, limits: &SettleLimits) {
    let rows = state
        .db
        .with_conn(|c| settle::due_close(c, limits))
        .unwrap_or_default();
    for row in rows {
        let (db, id) = (Arc::new(state.db.clone()), row.id.clone());
        let stopped = tokio::task::spawn_blocking(move || {
            hq_tools::harness_session::stop_with_reason(&db, &id, registry::STOP_SETTLE_AUTO_CLOSE)
        })
        .await;
        match stopped {
            Ok(Ok(_)) => {
                let _ = state.db.with_conn(|c| {
                    registry::record_event(
                        c,
                        &row.id,
                        settle::EVENT_AUTO_CLOSED,
                        registry::ACTOR_GUARD,
                        Some("done and idle with no decision from HQ"),
                    )
                });
                let task = linked_task(state, &row);
                let text = format!(
                    "**Closed session {}.** It was done and idle and HQ had not decided on it for {} minutes. Its output is kept (the task, `harness_session_logs`), and `harness_session_resume` brings it back.{}",
                    session_name(&row),
                    minutes(limits.close_secs),
                    task_sentence(task.as_ref()),
                );
                notify(state, &row.id, "auto_closed", &text);
            }
            // The host cannot be reached: try again next pass, without a line each time.
            Ok(Err(e)) => {
                tracing::debug!(session = %row.id, error = %e, "session-driver: could not close a finished helper yet");
            }
            Err(e) => {
                tracing::warn!(session = %row.id, error = %e, "session-driver: close task failed");
            }
        }
    }
}
