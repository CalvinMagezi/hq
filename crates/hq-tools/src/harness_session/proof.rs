//! Did a helper try what it changed? A helper that says it is done after editing files, with no
//! word on how it tried them, is asked once, and told which check fits which kind of change. The
//! words it gives are kept as its own account, never as HQ's proof.
//!
//! The list of checks lives in this one answer, so it costs nothing until a helper needs it.

use crate::agent_host::HostBackend;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use serde_json::{Value, json};
use std::sync::Arc;

/// One per session: HQ asked how the change was tried.
pub(super) const EVENT_ASKED: &str = "check_asked";

/// Events read to see whether this session was asked already.
const EVENTS_SCANNED: usize = 200;

/// Longest account of a check that is kept.
pub(super) const MAX_CHECKED_CHARS: usize = 500;

/// Which check proves which change. Read only by a helper that did not say what it ran.
const HOW_TO_CHECK: &str = "Try what you changed, then call report_done again with `checked`: what you ran or opened, and what you saw. Pick by what changed:\n\
- A screen (a web page, or an app's web view): the repository's own browser tests if it has them. Otherwise serve it and use `test_browser`: press what you changed, then `problems`, `audit` and `layout`, and `speed` if people use it on a poor connection. If the owner has not approved the card yet, say so in `checked`.\n\
- Code behind a screen, a library, a service or a script: the tests that cover it, and the command or call itself once.\n\
- A phone or desktop app: its build and tests, and say what still needs the real device. A page that must work on iPhone or Windows: say so, HQ can run `device_run`.\n\
- Only docs or comments: say that.\n\
If it cannot be tried here, write why in `checked`. That is accepted.";

/// Whether the session's folder holds work it did: an uncommitted change, or a commit since it
/// started. `false` when HQ cannot tell, so an unreachable computer never holds a report back.
fn changed_something(db: &Arc<Database>, host: &dyn HostBackend, row: &HarnessSessionRow) -> bool {
    let id = row.id.clone();
    let Some(checkout) = db
        .with_conn(move |c| hq_db::session_checkouts::get(c, &id))
        .ok()
        .flatten()
        .filter(|c| c.removed_at.is_none())
    else {
        return false;
    };
    match &checkout.worktree {
        Some(path) => host
            .worktree_status(path, checkout.start_head.as_deref())
            .is_ok_and(|s| s.changed > 0 || s.ahead.is_some_and(|n| n > 0)),
        // No folder of its own: a moved head is the one change HQ can lay at its door.
        None => checkout.start_head.is_some_and(|start| {
            host.head(&row.agent_name)
                .ok()
                .flatten()
                .is_some_and(|h| h.sha != start)
        }),
    }
}

fn asked_before(db: &Arc<Database>, id: &str) -> bool {
    db.with_conn(|c| registry::list_events(c, id, EVENTS_SCANNED))
        .is_ok_and(|events| events.iter().any(|e| e.kind == EVENT_ASKED))
}

/// What a report with no account of a check comes to.
#[derive(Debug, PartialEq)]
pub(super) enum Proof {
    /// Nothing to ask: it gave an account, or changed nothing HQ can see.
    Fine,
    /// Not reported yet: the answer says what to do first.
    Ask(Value),
    /// Asked once already and still no account: reported, and marked as not tried.
    Untried,
}

/// Looks at a `report_done` that gave `checked` (empty when it did not).
pub(super) fn look(
    db: &Arc<Database>,
    host: &dyn HostBackend,
    row: &HarnessSessionRow,
    checked: &str,
) -> Proof {
    if !checked.is_empty()
        || !super::mission::does_the_tasks_work(row)
        || !changed_something(db, host, row)
    {
        return Proof::Fine;
    }
    if asked_before(db, &row.id) {
        return Proof::Untried;
    }
    let recorded =
        db.with_conn(|c| registry::record_event(c, &row.id, EVENT_ASKED, registry::ACTOR_HQ, None));
    if recorded.is_err() {
        // Unrecorded, the same question would come back for ever.
        return Proof::Untried;
    }
    Proof::Ask(json!({
        "recorded": "not_done",
        "why": "you changed files and did not say how you tried them",
        "next": HOW_TO_CHECK,
    }))
}

#[cfg(test)]
mod tests;
