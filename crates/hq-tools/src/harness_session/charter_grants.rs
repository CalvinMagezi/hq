//! A helper's sandbox request for a folder the charter of the chat that drives it names
//! (`docs/security/CHARTERS.md`, class "grants"). Like [`super::charter_publish`], this only turns
//! the owner's card into a yes for a request that is already an ask, and it never reaches past what
//! `classify` already refused: a credential, a path under the denied list, a login folder and every
//! non-file capability (a port, a host name) are decided before this is asked and stay as they are.
//! Only reading or writing a path inside one of the charter's folders is covered.

use super::*;
use hq_core::charter::{Act, Class, Target};
use hq_core::grants::{Capability, GrantRequest};

const WEB_SCOPE: &str = "web:";

/// The audit note on a grant a charter covered.
pub(super) const NOTE: &str =
    "approved by the chat's charter: a path inside the folders the owner named for this work";

/// Which charter speaks for `session`: its goal's when HQ started it for a goal, else the chat's
/// that drives it.
pub(super) fn scope_of(db: &Database, session: &str) -> Option<String> {
    if let Some(helper) = db
        .with_conn(|c| hq_db::goals::helper(c, session))
        .ok()
        .flatten()
    {
        return Some(hq_db::goals::charter_scope(&helper.goal_id));
    }
    let thread = db
        .with_conn(|c| registry::get(c, session))
        .ok()
        .flatten()
        .filter(|r| r.drive)
        .and_then(|r| r.owner_thread)?;
    Some(format!("{WEB_SCOPE}{thread}"))
}

/// Whether the charter in force for the chat that drives `session` covers `req`, a path request the
/// classifier left for the owner. Any doubt is `false`, and the owner is asked as before.
pub(super) fn covers(db: &Database, session: &str, req: &GrantRequest, now: i64) -> bool {
    if !matches!(req.capability, Capability::FsRead | Capability::FsWrite) {
        return false;
    }
    let Some(scope) = scope_of(db, session) else {
        return false;
    };
    let Ok(Some(row)) = hq_db::charters::active_for_scope(db, &scope, now) else {
        return false;
    };
    let Ok(charter) = row.charter() else {
        return false;
    };
    let act = Act::work(
        Class::Grants,
        Target {
            folder: Some(&req.resource),
            ..Target::default()
        },
    );
    let verdict = charter.covers(&act, &row.state(now));
    let _ = hq_db::charters::append(
        db,
        &row.id,
        (
            "grants",
            "harness_session_request_access",
            &req.resource,
            verdict.verdict(),
            verdict.why(),
        ),
        now,
    );
    verdict.is_covered()
}

#[cfg(test)]
mod tests;
