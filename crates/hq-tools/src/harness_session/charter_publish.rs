//! A helper's push and pull request under the charter of the chat that started it
//! (`docs/security/CHARTERS.md`, row "publish a branch"). Like `job_card::allows_publish`, this
//! only ever turns the owner ask into a yes for a repository and an `hq/` branch the charter
//! names; every other check on the publish path still runs. Merging is never here: it is the
//! floor, and `pr_merge` has its own card.

use super::*;
use hq_core::charter::{Act, Class, Target};

const WEB_SCOPE: &str = "web:";

/// Whether the charter in force for the chat that drives `session` covers publishing `branch` of
/// `repo` (as the host observed the worktree's `origin`) from `host`. Any doubt is `false`.
pub(super) fn allows_publish(
    db: &Database,
    session: &str,
    (host, repo, branch): (&str, &str, &str),
    now: i64,
) -> bool {
    let Some(thread) = db
        .with_conn(|c| registry::get(c, session))
        .ok()
        .flatten()
        .filter(|r| r.drive)
        .and_then(|r| r.owner_thread)
    else {
        return false;
    };
    let scope = format!("{WEB_SCOPE}{thread}");
    let Ok(Some(row)) = hq_db::charters::active_for_scope(db, &scope, now) else {
        return false;
    };
    let Ok(charter) = row.charter() else {
        return false;
    };
    let act = Act::work(
        Class::Publish,
        Target {
            host: Some(host),
            repo: Some(repo),
            branch: Some(branch),
            ..Target::default()
        },
    );
    let verdict = charter.covers(&act, &row.state(now));
    let _ = hq_db::charters::append(
        db,
        &row.id,
        (
            "publish",
            "harness_session_publish",
            &format!("{repo} {branch}"),
            verdict.verdict(),
            verdict.why(),
        ),
        now,
    );
    verdict.is_covered()
}
