//! Who a task in review is waiting on (docs/plans/task-verification.md, "Weekend bursts").
//!
//! Every task that is not done carries a `waiting_for`, and only `owner` counts against the
//! owner. A verdict that is not a pass names it on the verdict. A task that could not be decided
//! yet (checks still running, no reviewer reachable, the ceiling spent) has no verdict, so a
//! wait row says what it is waiting on and when to look again.

use super::verification::{review_marker, task_tier, verification_policy};
use super::*;
use hq_core::config::{VerificationConfig, VerificationMode};

/// Everyone a waiting task can be waiting on, in the order the plan lists them.
pub const WAITING_FOR: [&str; 5] = ["worker", "ci", "verifier", "budget", "owner"];
pub const WAIT_WORKER: &str = "worker";
pub const WAIT_CI: &str = "ci";
pub const WAIT_VERIFIER: &str = "verifier";
pub const WAIT_BUDGET: &str = "budget";
pub const WAIT_OWNER: &str = "owner";

/// Tasks whose tags, people and dependencies are read in one query.
const HYDRATED_AT_ONCE: usize = 500;

/// Longest reason kept.
const MAX_REASON_CHARS: usize = 500;

/// A task that was looked at and could not be decided yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Wait {
    pub task_id: String,
    pub submission: Option<i64>,
    pub waiting_for: String,
    pub reason: String,
    /// Looks at this submission that ended in a wait.
    pub tries: i64,
    /// Unix seconds before which it is not looked at again.
    pub retry_at: i64,
}

fn row_to_wait(r: &rusqlite::Row) -> rusqlite::Result<Wait> {
    Ok(Wait {
        task_id: r.get(0)?,
        submission: r.get(1)?,
        waiting_for: r.get(2)?,
        reason: r.get(3)?,
        tries: r.get(4)?,
        retry_at: r.get(5)?,
    })
}

const WAIT_COLS: &str = "task_id, submission, waiting_for, reason, tries, retry_at";

/// Records that the task's current submission could not be decided and should be looked at again
/// `retry_after_secs` after `now`. Looks at the same submission count up; a new submission starts
/// over.
pub fn record_wait(
    conn: &Connection,
    task_id: &str,
    waiting_for: &str,
    reason: &str,
    retry_after_secs: u64,
    now: i64,
) -> Result<Wait> {
    if !WAITING_FOR.contains(&waiting_for) {
        anyhow::bail!("waiting_for must be one of {}", WAITING_FOR.join(", "));
    }
    in_write_tx(conn, |conn| {
        let marker = review_marker(conn, task_id)?;
        let reason: String = reason.chars().take(MAX_REASON_CHARS).collect();
        let retry_at = now.saturating_add(i64::try_from(retry_after_secs).unwrap_or(i64::MAX));
        conn.execute(
            "INSERT INTO task_verification_waits \
             (task_id, submission, waiting_for, reason, tries, retry_at) \
             VALUES (?1, ?2, ?3, ?4, 1, ?5) \
             ON CONFLICT(task_id) DO UPDATE SET \
               tries = CASE WHEN task_verification_waits.submission IS excluded.submission \
                            THEN task_verification_waits.tries + 1 ELSE 1 END, \
               submission = excluded.submission, waiting_for = excluded.waiting_for, \
               reason = excluded.reason, retry_at = excluded.retry_at, \
               updated_at = datetime('now')",
            params![task_id, marker, waiting_for, reason, retry_at],
        )?;
        Ok(conn.query_row(
            &format!("SELECT {WAIT_COLS} FROM task_verification_waits WHERE task_id = ?1"),
            params![task_id],
            row_to_wait,
        )?)
    })
}

/// Forgets the wait on a task, once it has a verdict or has moved on.
pub fn clear_wait(conn: &Connection, task_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM task_verification_waits WHERE task_id = ?1",
        params![task_id],
    )?;
    Ok(())
}

/// The wait on a task's current submission, if it has one. A wait recorded for an earlier
/// submission is not a wait for this one.
pub fn current_wait(conn: &Connection, task_id: &str) -> Result<Option<Wait>> {
    let marker = review_marker(conn, task_id)?;
    Ok(conn
        .query_row(
            &format!(
                "SELECT {WAIT_COLS} FROM task_verification_waits \
                 WHERE task_id = ?1 AND submission IS ?2"
            ),
            params![task_id, marker],
            row_to_wait,
        )
        .optional()?)
}

/// Who a task is waiting on and why, when the answer is not simply "its worker, working".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WaitingState {
    pub who: String,
    pub reason: String,
    /// What kind of wait it is: `review` (not verified, so yours), `legacy` (older than
    /// enforcement, a sweep handles it), `veto_window`, `held` (a pass the autonomy gate kept for
    /// you), `returns_exhausted`, `returned` (back with its worker), `queued`, `wait` (checks
    /// running, no reviewer reachable, budget), `findings`, `skipped` (kept out of automatic verification) or
    /// `unapplied` (a sweep's verdict that has not been applied).
    pub kind: &'static str,
}

impl WaitingState {
    fn new(who: &str, kind: &'static str, reason: impl Into<String>) -> Option<Self> {
        Some(Self {
            who: who.to_string(),
            reason: reason.into(),
            kind,
        })
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect()
}

/// Who `task` waits on under the policy in force. A task in review waits on HQ's verifier when
/// its tier is verified, and on the owner when it is not; a task a verification sent back waits
/// on its worker; a task blocked by verification waits on the owner. `None` for any other task.
pub fn waiting_state(conn: &Connection, task: &Task) -> Result<Option<WaitingState>> {
    waiting_state_under(conn, task, &verification_policy(conn)?)
}

/// [`waiting_state`] for a caller that asks about many tasks and read the policy once.
fn waiting_state_under(
    conn: &Connection,
    task: &Task,
    cfg: &VerificationConfig,
) -> Result<Option<WaitingState>> {
    match task.status.as_str() {
        STATUS_READY_FOR_REVIEW => {
            let tier = task_tier(conn, task, cfg)?;
            if !(cfg.mode == VerificationMode::Enforce && cfg.enforces(tier)) {
                return Ok(WaitingState::new(
                    WAIT_OWNER,
                    "review",
                    "waiting for you to review it",
                ));
            }
            if is_legacy(conn, task)? && !has_verdict_now(conn, task)? {
                return Ok(WaitingState::new(
                    WAIT_OWNER,
                    "legacy",
                    "it was submitted before verification was enforced: a sweep handles older work",
                ));
            }
            if let Some(hold) = get_hold(conn, &task.id)? {
                return Ok(WaitingState::new(
                    WAIT_OWNER,
                    "veto_window",
                    format!(
                        "tier 2: it completes at {} UTC unless you veto it",
                        chrono::DateTime::from_timestamp(hold.release_at, 0)
                            .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
                            .unwrap_or_default()
                    ),
                ));
            }
            if let Some(wait) = current_wait(conn, &task.id)? {
                return Ok(WaitingState::new(&wait.waiting_for, "wait", wait.reason));
            }
            if is_skipped(conn, &task.id)? {
                // Kept out of automatic verification (a sweep was undone, or the owner wants to
                // decide it): nothing else will look at it.
                return Ok(WaitingState::new(
                    WAIT_OWNER,
                    "skipped",
                    "kept out of automatic verification for this submission: decide it yourself",
                ));
            }
            let marker = review_marker(conn, &task.id)?;
            let latest: Option<(Option<String>, String, String)> = conn
                .query_row(
                    "SELECT waiting_for, reasons, verdict FROM task_verdicts \
                     WHERE task_id = ?1 AND canary = 0 AND submission IS ?2 \
                     ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    params![task.id, marker],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            Ok(match latest {
                // Only the owner and the budget, checks and verifier waits can hold a task that
                // is still in review. A verdict that says "the worker" or says nothing was
                // recorded for a sweep and never applied, so the task did not move: it waits on
                // whoever applies or decides it.
                Some((Some(who), reasons, verdict)) if who != WAIT_WORKER => WaitingState::new(
                    &who,
                    if verdict == VERDICT_PASS {
                        "held"
                    } else {
                        "findings"
                    },
                    first_line(&reasons),
                ),
                Some((_, reasons, verdict)) => WaitingState::new(
                    WAIT_OWNER,
                    "unapplied",
                    format!(
                        "verified ({verdict}) but not applied: apply the sweep that recorded it, or decide it yourself. {}",
                        first_line(&reasons)
                    ),
                ),
                None => WaitingState::new(WAIT_VERIFIER, "queued", "queued for verification"),
            })
        }
        STATUS_TO_DO | STATUS_BLOCKED => {
            let marker = review_marker(conn, &task.id)?;
            let latest: Option<(Option<String>, String)> = conn
                .query_row(
                    "SELECT waiting_for, reasons FROM task_verdicts \
                     WHERE task_id = ?1 AND canary = 0 AND submission IS ?2 AND verdict <> 'pass' \
                     ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    params![task.id, marker],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let owner_blocked = task.status == STATUS_BLOCKED
                && current_wait(conn, &task.id)?.is_some_and(|w| w.waiting_for == WAIT_OWNER);
            Ok(match latest {
                _ if owner_blocked => WaitingState::new(
                    WAIT_OWNER,
                    "returns_exhausted",
                    task.blocked_reason.clone().unwrap_or_default(),
                ),
                Some((Some(who), reasons)) if task.status == STATUS_TO_DO => {
                    WaitingState::new(&who, "returned", first_line(&reasons))
                }
                _ => None,
            })
        }
        _ => Ok(None),
    }
}

/// A task that is waiting, with whom and since when.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WaitingItem {
    pub task_id: String,
    pub display_id: String,
    pub title: String,
    pub initiative_id: String,
    pub tier: u8,
    pub who: String,
    pub kind: &'static str,
    pub reason: String,
    /// When the wait began: the task's entry into review (UTC `YYYY-MM-DD HH:MM:SS`), or empty.
    pub since: String,
}

/// Every task that is waiting on someone because of verification: each task in review, and each
/// open task a verification sent back or escalated.
pub fn waiting_items(conn: &Connection) -> Result<Vec<WaitingItem>> {
    let cfg = verification_policy(conn)?;
    let mut tasks = conn
        .prepare(&format!(
            "SELECT {TASK_COLS} FROM tasks t WHERE t.archived_at IS NULL AND ( \
                 t.status = 'ready_for_review' \
              OR (t.status IN ('to_do', 'blocked') \
                  AND EXISTS (SELECT 1 FROM task_verdicts v WHERE v.task_id = t.id AND v.canary = 0)))"
        ))?
        .query_map([], row_to_task)?
        .collect::<rusqlite::Result<Vec<Task>>>()?;
    for some in tasks.chunks_mut(HYDRATED_AT_ONCE) {
        hydrate(conn, some)?;
    }
    let mut out = Vec::new();
    for task in tasks {
        let Some(state) = waiting_state_under(conn, &task, &cfg)? else {
            continue;
        };
        let since: String = conn
            .prepare_cached(
                "SELECT COALESCE(MAX(occurred_at), '') FROM task_events \
                 WHERE task_id = ?1 AND event_type = 'entered_ready_for_review'",
            )?
            .query_row(params![task.id], |r| r.get(0))?;
        out.push(WaitingItem {
            tier: task_tier(conn, &task, &cfg)?,
            task_id: task.id,
            display_id: task.display_id,
            title: task.title,
            initiative_id: task.initiative_id,
            who: state.who,
            kind: state.kind,
            reason: state.reason,
            since,
        });
    }
    out.sort_by(|a, b| a.since.cmp(&b.since).then(a.display_id.cmp(&b.display_id)));
    Ok(out)
}

/// How many tasks wait on each party right now. Only `owner` counts against the owner.
pub fn waiting_summary(conn: &Connection) -> Result<std::collections::BTreeMap<String, i64>> {
    let mut out = std::collections::BTreeMap::new();
    for item in waiting_items(conn)? {
        *out.entry(item.who).or_insert(0) += 1;
    }
    Ok(out)
}

/// Whether the task has a verdict for the submission it is in now.
fn has_verdict_now(conn: &Connection, task: &Task) -> Result<bool> {
    let marker = review_marker(conn, &task.id)?;
    Ok(conn
        .query_row(
            "SELECT 1 FROM task_verdicts WHERE task_id = ?1 AND canary = 0 AND submission IS ?2 LIMIT 1",
            params![task.id, marker],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}
