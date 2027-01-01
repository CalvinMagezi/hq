//! A builder that exits without calling `report_done`. Its work is reviewed only when the
//! worktree proves it finished: the exit was clean, nothing is left uncommitted, and the branch
//! holds a commit it did not start with. Anything less is not reviewed: it is parked with what
//! was found, so half-done work never reaches a reviewer or a pull request.

use super::*;

pub(super) enum Exit {
    /// The commit to review.
    Committed(String),
    /// The exit left work that cannot be reviewed: say why and park.
    Unfinished(String),
    /// Nothing can be said (a failed exit, a worktree HQ cannot read now): the ordinary flow
    /// tells the chat.
    Leave,
}

/// Whether the session's last exit reported a failing status.
pub(super) fn exit_failed(db: &hq_db::Database, session: &str) -> bool {
    event_detail(db, session, WAKE_EXITED)
        .and_then(|d| serde_json::from_str::<Value>(&d).ok())
        .and_then(|d| d["exit_code"].as_i64())
        .is_some_and(|code| code != 0)
}

pub(super) async fn check(
    ctx: &Ctx<'_>,
    row: &HarnessSessionRow,
    checkout: Option<&session_checkouts::Checkout>,
) -> Exit {
    if exit_failed(ctx.db, &row.id) {
        return Exit::Leave;
    }
    let Some(checkout) = checkout.filter(|c| c.removed_at.is_none()) else {
        return Exit::Leave;
    };
    let Some(path) = checkout.worktree.as_deref() else {
        return Exit::Leave;
    };
    let start = checkout.start_head.as_deref();
    let status = match ctx.ops.worktree(&row.host, path, start).await {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!(session = %row.id, error = %e, "pipeline: could not read an exited builder's worktree");
            return Exit::Leave;
        }
    };
    if status.changed > 0 {
        return Exit::Unfinished(format!(
            "The builder exited without saying it was done, with {} uncommitted change(s) in its worktree.",
            status.changed
        ));
    }
    let advanced = match (status.ahead, start) {
        (Some(ahead), _) => ahead > 0,
        (None, Some(start)) => status.head != start,
        (None, None) => return Exit::Leave,
    };
    if !advanced {
        return Exit::Unfinished(
            "The builder exited without saying it was done and without a new commit.".to_string(),
        );
    }
    Exit::Committed(status.head)
}
