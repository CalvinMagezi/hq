//! Goals (`sql/299_goals.sql`). The rules of a goal live in `hq_core::goal`; this module stores
//! and reads rows, and holds the two refusals every write path asks: may this task be started
//! ([`claim_refusal`], [`OFFERABLE`]) and may work on it be saved ([`write_refusal`]).

use anyhow::{Result, bail};
use hq_core::goal::{CAP_BEFORE_FIRST_THREE, POSTS_SHOWN, Post, PostKind, Spec, State};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Goal {
    pub id: String,
    pub number: i64,
    pub state: State,
    pub spec: Spec,
    pub thread_id: Option<String>,
    pub initiative_id: Option<String>,
    pub note_path: Option<String>,
    pub version: i64,
    pub review_on: Option<i64>,
    pub ends_on: Option<i64>,
    pub first_three: String,
    pub cap_items: bool,
    pub hold_new: Option<String>,
    pub stalled_passes: i64,
    pub last_score: i64,
    #[serde(skip_serializing)]
    pub fingerprint: String,
    #[serde(skip_serializing)]
    pub plan_due: bool,
    #[serde(skip_serializing)]
    pub post_cursor: i64,
    pub starts_used: i64,
    pub pause_reason: Option<String>,
    #[serde(skip_serializing)]
    pub pending: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub started_at: Option<i64>,
    pub closed_at: Option<i64>,
}

/// How far back the board is searched for an answer or a repeat.
const POSTS_KEPT: usize = 200;

const COLS: &str = "id, number, state, spec, thread_id, initiative_id, note_path, version, \
    review_on, ends_on, first_three, cap_items, hold_new, stalled_passes, last_score, \
    fingerprint, plan_due, post_cursor, starts_used, pause_reason, created_at, updated_at, \
    started_at, closed_at, pending";

fn bad(column: usize, what: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, what.into())
}

fn read(r: &Row<'_>) -> rusqlite::Result<Goal> {
    let state: String = r.get(2)?;
    let spec: String = r.get(3)?;
    Ok(Goal {
        id: r.get(0)?,
        number: r.get(1)?,
        state: State::parse(&state).ok_or_else(|| bad(2, format!("unknown state {state}")))?,
        spec: serde_json::from_str(&spec).map_err(|e| bad(3, e.to_string()))?,
        thread_id: r.get(4)?,
        initiative_id: r.get(5)?,
        note_path: r.get(6)?,
        version: r.get(7)?,
        review_on: r.get(8)?,
        ends_on: r.get(9)?,
        first_three: r.get(10)?,
        cap_items: r.get(11)?,
        hold_new: r.get(12)?,
        stalled_passes: r.get(13)?,
        last_score: r.get(14)?,
        fingerprint: r.get(15)?,
        plan_due: r.get(16)?,
        post_cursor: r.get(17)?,
        starts_used: r.get(18)?,
        pause_reason: r.get(19)?,
        created_at: r.get(20)?,
        updated_at: r.get(21)?,
        started_at: r.get(22)?,
        closed_at: r.get(23)?,
        pending: r.get(24)?,
    })
}

/// A new goal, `draft`, `clarifying` or `ready`.
pub fn insert(
    conn: &Connection,
    spec: &Spec,
    state: State,
    thread_id: Option<&str>,
    now: i64,
) -> Result<Goal> {
    crate::tasks::in_write_tx(conn, |c| {
        let number: i64 =
            c.query_row("SELECT COALESCE(MAX(number), 0) + 1 FROM goals", [], |r| {
                r.get(0)
            })?;
        let id = format!("goal-{number}");
        c.execute(
            "INSERT INTO goals (id, number, state, spec, thread_id, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![
                id,
                number,
                state.as_str(),
                serde_json::to_string(spec)?,
                thread_id,
                now
            ],
        )?;
        require(c, &id)
    })
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Goal>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM goals WHERE id = ?1"),
            [id],
            read,
        )
        .optional()?)
}

pub fn require(conn: &Connection, id: &str) -> Result<Goal> {
    get(conn, id)?.ok_or_else(|| anyhow::anyhow!("no goal '{id}'; goal_list shows them"))
}

/// The scope of the charter the owner's one yes opens for a goal.
pub fn charter_scope(goal_id: &str) -> String {
    format!("goal:{goal_id}")
}

/// Newest first. `open_only` leaves out met and dropped goals.
pub fn list(conn: &Connection, open_only: bool) -> Result<Vec<Goal>> {
    let sql = format!(
        "SELECT {COLS} FROM goals WHERE ?1 = 0 OR state NOT IN ('met', 'dropped') \
         ORDER BY number DESC LIMIT 200"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([open_only], read)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Started and unfinished goals: what the goal loop walks.
pub fn running(conn: &Connection) -> Result<Vec<Goal>> {
    Ok(list(conn, true)?
        .into_iter()
        .filter(|g| g.state.is_running())
        .rev()
        .collect())
}

/// The goal whose plan lives in this initiative, while it is open.
pub fn by_initiative(conn: &Connection, initiative_id: &str) -> Result<Option<Goal>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLS} FROM goals WHERE initiative_id = ?1 \
                 AND state NOT IN ('met', 'dropped') ORDER BY number DESC LIMIT 1"
            ),
            [initiative_id],
            read,
        )
        .optional()?)
}

/// Replaces the approved fields and raises the version: work claimed before this is refused.
pub fn set_spec(conn: &Connection, id: &str, spec: &Spec, state: State, now: i64) -> Result<()> {
    conn.execute(
        "UPDATE goals SET spec = ?2, state = ?3, version = version + 1, updated_at = ?4 \
         WHERE id = ?1",
        params![id, serde_json::to_string(spec)?, state.as_str(), now],
    )?;
    Ok(())
}

/// Moves a goal from one of `from` to `to`, in one step. False when it was not in `from`, so two
/// callers never both close a goal. The version goes up unless the goal took work before and
/// takes it after.
pub fn transition(
    conn: &Connection,
    id: &str,
    from: &[State],
    to: State,
    reason: Option<&str>,
    now: i64,
) -> Result<bool> {
    crate::tasks::in_write_tx(conn, |c| {
        let Some(goal) = get(c, id)? else {
            return Ok(false);
        };
        if !from.contains(&goal.state) {
            return Ok(false);
        }
        let bump = !(goal.state.takes_work() && to.takes_work());
        let closed = matches!(to, State::Met | State::Dropped).then_some(now);
        let started = (to == State::Active).then_some(now);
        c.execute(
            "UPDATE goals SET state = ?2, version = version + ?3, updated_at = ?4, \
             pause_reason = ?5, closed_at = ?6, started_at = COALESCE(started_at, ?7) \
             WHERE id = ?1",
            params![
                id,
                to.as_str(),
                i64::from(bump),
                now,
                reason,
                closed,
                started
            ],
        )?;
        Ok(true)
    })
}

pub fn set_initiative(conn: &Connection, id: &str, initiative_id: &str, note: &str) -> Result<()> {
    conn.execute(
        "UPDATE goals SET initiative_id = ?2, note_path = ?3 WHERE id = ?1",
        params![id, initiative_id, note],
    )?;
    Ok(())
}

pub fn set_thread(conn: &Connection, id: &str, thread_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE goals SET thread_id = ?2 WHERE id = ?1",
        params![id, thread_id],
    )?;
    Ok(())
}

pub fn set_dates(conn: &Connection, id: &str, review_on: i64, ends_on: i64) -> Result<()> {
    conn.execute(
        "UPDATE goals SET review_on = ?2, ends_on = ?3 WHERE id = ?1",
        params![id, review_on, ends_on],
    )?;
    Ok(())
}

pub fn set_cap_items(conn: &Connection, id: &str, cap: bool) -> Result<()> {
    conn.execute(
        "UPDATE goals SET cap_items = ?2 WHERE id = ?1",
        params![id, cap],
    )?;
    Ok(())
}

pub fn set_first_three(conn: &Connection, id: &str, value: &str) -> Result<()> {
    conn.execute(
        "UPDATE goals SET first_three = ?2 WHERE id = ?1",
        params![id, value],
    )?;
    Ok(())
}

pub fn set_hold_new(conn: &Connection, id: &str, why: Option<&str>) -> Result<()> {
    conn.execute(
        "UPDATE goals SET hold_new = ?2 WHERE id = ?1",
        params![id, why],
    )?;
    Ok(())
}

pub fn set_progress(
    conn: &Connection,
    id: &str,
    stalled_passes: i64,
    last_score: i64,
    fingerprint: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE goals SET stalled_passes = ?2, last_score = ?3, fingerprint = ?4 WHERE id = ?1",
        params![id, stalled_passes, last_score, fingerprint],
    )?;
    Ok(())
}

pub fn set_plan_due(conn: &Connection, id: &str, due: bool) -> Result<()> {
    conn.execute(
        "UPDATE goals SET plan_due = ?2 WHERE id = ?1",
        params![id, due],
    )?;
    Ok(())
}

pub fn set_post_cursor(conn: &Connection, id: &str, post: i64) -> Result<()> {
    conn.execute(
        "UPDATE goals SET post_cursor = ?2 WHERE id = ?1",
        params![id, post],
    )?;
    Ok(())
}

/// Whether a goal that is running reports into the chat `thread_id`.
pub fn running_in(conn: &Connection, thread_id: &str) -> Result<bool> {
    let mut stmt = conn.prepare("SELECT state FROM goals WHERE thread_id = ?1")?;
    let states = stmt.query_map([thread_id], |r| r.get::<_, String>(0))?;
    for state in states {
        if State::parse(&state?).is_some_and(State::is_running) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// An interview asks at most six questions on at most two cards. `scope` is the chat, `asked` the
/// number of questions on the card about to be made. `None` when no goal draft of this chat is
/// being clarified, or the card fits.
pub fn interview_refusal(conn: &Connection, scope: &str, asked: usize) -> Result<Option<String>> {
    let draft: Option<(String, i64)> = conn
        .query_row(
            "SELECT id, COALESCE((SELECT MAX(at) FROM goal_events e \
                 WHERE e.goal_id = goals.id AND e.kind = 'interview'), created_at) \
             FROM goals WHERE thread_id = ?1 AND state = 'clarifying' \
             ORDER BY updated_at DESC, number DESC LIMIT 1",
            [scope],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((goal, since)) = draft else {
        return Ok(None);
    };
    let mut stmt = conn
        .prepare("SELECT questions_json FROM owner_asks WHERE scope = ?1 AND created_at >= ?2")?;
    let cards = stmt
        .query_map(params![scope, since], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let questions: usize = cards
        .iter()
        .filter_map(|q| serde_json::from_str::<Vec<serde_json::Value>>(q).ok())
        .map(|q| q.len())
        .sum();
    if cards.len() >= 2 || questions + asked > 6 {
        return Ok(Some(format!(
            "the interview for {goal} has had its questions (at most 6 on 2 cards). Take your best assumption for the rest, list it under assumptions and call goal_propose"
        )));
    }
    Ok(None)
}

/// Stores, or clears, a change that waits for the owner's yes.
pub fn set_pending(conn: &Connection, id: &str, spec: Option<&Spec>) -> Result<()> {
    let text = spec.map(serde_json::to_string).transpose()?;
    conn.execute(
        "UPDATE goals SET pending = ?2 WHERE id = ?1",
        params![id, text],
    )?;
    Ok(())
}

pub fn count_start(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE goals SET starts_used = starts_used + 1 WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

/// Gives one start back: the helper it was spent on never got going.
pub fn uncount_start(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE goals SET starts_used = MAX(starts_used - 1, 0) WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

/// When the owner last gave the goal a fresh allowance of helper starts (0 if never), and how
/// many starts were given back since.
pub fn free_starts(conn: &Connection, id: &str) -> Result<(i64, i64)> {
    let row = conn.query_row(
        "WITH reset AS (SELECT id, at FROM goal_events WHERE goal_id = ?1 \
             AND kind IN ('resumed', 'more_starts') ORDER BY id DESC LIMIT 1) \
         SELECT COALESCE((SELECT at FROM reset), 0), \
             (SELECT COUNT(*) FROM goal_events WHERE goal_id = ?1 AND kind = 'free_start' \
              AND id > COALESCE((SELECT id FROM reset), 0))",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(row)
}

pub fn set_starts_used(conn: &Connection, id: &str, n: i64) -> Result<()> {
    conn.execute(
        "UPDATE goals SET starts_used = ?2 WHERE id = ?1",
        params![id, n],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LineState {
    pub line: i64,
    pub value: i64,
    pub passed: bool,
    pub failures: i64,
    pub paused: bool,
    pub detail: String,
    #[serde(skip_serializing)]
    pub frozen: String,
    pub checked_at: Option<i64>,
}

pub fn lines(conn: &Connection, goal_id: &str) -> Result<Vec<LineState>> {
    let mut stmt = conn.prepare(
        "SELECT line, value, passed, failures, paused, detail, frozen, checked_at \
         FROM goal_lines WHERE goal_id = ?1 ORDER BY line",
    )?;
    let rows = stmt
        .query_map([goal_id], |r| {
            Ok(LineState {
                line: r.get(0)?,
                value: r.get(1)?,
                passed: r.get(2)?,
                failures: r.get(3)?,
                paused: r.get(4)?,
                detail: r.get(5)?,
                frozen: r.get(6)?,
                checked_at: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn put_line(conn: &Connection, goal_id: &str, l: &LineState) -> Result<()> {
    conn.execute(
        "INSERT INTO goal_lines (goal_id, line, value, passed, failures, paused, detail, frozen, checked_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
         ON CONFLICT(goal_id, line) DO UPDATE SET value = ?3, passed = ?4, failures = ?5, \
         paused = ?6, detail = ?7, frozen = ?8, checked_at = ?9",
        params![
            goal_id,
            l.line,
            l.value,
            l.passed,
            l.failures,
            l.paused,
            l.detail,
            l.frozen,
            l.checked_at
        ],
    )?;
    Ok(())
}

pub fn clear_lines(conn: &Connection, goal_id: &str) -> Result<()> {
    conn.execute("DELETE FROM goal_lines WHERE goal_id = ?1", [goal_id])?;
    Ok(())
}

/// One task of a goal, with what the task list says about it now.
#[derive(Debug, Clone, Serialize)]
pub struct GoalTask {
    pub task_id: String,
    pub goal_id: String,
    pub display_id: String,
    pub title: String,
    pub status: String,
    pub line: i64,
    pub skill: String,
    pub item: bool,
    pub why: String,
    pub claim_version: i64,
    pub evidence: serde_json::Value,
    pub verified_at: Option<i64>,
    pub send_backs: i64,
    pub dropped: bool,
}

impl GoalTask {
    pub fn is_open(&self) -> bool {
        !self.dropped && self.status != "complete"
    }

    pub fn is_done(&self) -> bool {
        !self.dropped && self.status == "complete"
    }
}

const TASK_SQL: &str = "SELECT gt.task_id, gt.goal_id, t.display_id, t.title, t.status, gt.line, \
    gt.skill, gt.item, gt.why, gt.claim_version, gt.evidence, gt.verified_at, gt.send_backs, \
    gt.dropped OR t.archived_at IS NOT NULL \
    FROM goal_tasks gt JOIN tasks t ON t.id = gt.task_id";

fn read_task(r: &Row<'_>) -> rusqlite::Result<GoalTask> {
    let evidence: String = r.get(10)?;
    Ok(GoalTask {
        task_id: r.get(0)?,
        goal_id: r.get(1)?,
        display_id: r.get(2)?,
        title: r.get(3)?,
        status: r.get(4)?,
        line: r.get(5)?,
        skill: r.get(6)?,
        item: r.get(7)?,
        why: r.get(8)?,
        claim_version: r.get(9)?,
        evidence: serde_json::from_str(&evidence).unwrap_or_default(),
        verified_at: r.get(11)?,
        send_backs: r.get(12)?,
        dropped: r.get(13)?,
    })
}

/// Every task of a goal, oldest first.
pub fn tasks(conn: &Connection, goal_id: &str) -> Result<Vec<GoalTask>> {
    let mut stmt = conn.prepare(&format!(
        "{TASK_SQL} WHERE gt.goal_id = ?1 ORDER BY gt.created_at, t.display_id"
    ))?;
    let rows = stmt
        .query_map([goal_id], read_task)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The goal task behind a task id or display id.
pub fn task(conn: &Connection, task_ref: &str) -> Result<Option<GoalTask>> {
    Ok(conn
        .query_row(
            &format!("{TASK_SQL} WHERE gt.task_id = ?1 OR t.display_id = ?1"),
            [task_ref],
            read_task,
        )
        .optional()?)
}

#[allow(clippy::too_many_arguments)]
pub fn add_task(
    conn: &Connection,
    goal_id: &str,
    task_id: &str,
    line: i64,
    skill: &str,
    item: bool,
    why: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO goal_tasks (task_id, goal_id, line, skill, item, why, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![task_id, goal_id, line, skill, item, why, now],
    )?;
    Ok(())
}

pub fn set_evidence(conn: &Connection, task_id: &str, evidence: &serde_json::Value) -> Result<()> {
    conn.execute(
        "UPDATE goal_tasks SET evidence = ?2 WHERE task_id = ?1",
        params![task_id, serde_json::to_string(evidence)?],
    )?;
    Ok(())
}

pub fn set_verified(conn: &Connection, task_id: &str, at: Option<i64>) -> Result<()> {
    conn.execute(
        "UPDATE goal_tasks SET verified_at = ?2 WHERE task_id = ?1",
        params![task_id, at],
    )?;
    Ok(())
}

pub fn count_send_back(conn: &Connection, task_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE goal_tasks SET send_backs = send_backs + 1, verified_at = NULL WHERE task_id = ?1",
        [task_id],
    )?;
    Ok(())
}

/// The owner said to try the step again, so what was sent back before no longer counts.
pub fn reset_send_backs(conn: &Connection, task_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE goal_tasks SET send_backs = 0 WHERE task_id = ?1",
        [task_id],
    )?;
    Ok(())
}

pub fn drop_task(conn: &Connection, task_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE goal_tasks SET dropped = 1 WHERE task_id = ?1",
        [task_id],
    )?;
    Ok(())
}

/// Items that are under way, waiting for their check or passed: what a target and the five-item
/// cap count.
pub fn items_started(conn: &Connection, goal_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM goal_tasks x JOIN tasks y ON y.id = x.task_id \
         WHERE x.goal_id = ?1 AND x.item = 1 AND x.dropped = 0 AND y.archived_at IS NULL \
         AND y.status IN ('in_progress', 'ready_for_review', 'complete')",
        [goal_id],
        |r| r.get(0),
    )?)
}

thread_local! {
    static PLANNING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` as HQ's goal planner, the only writer that may file a task in a goal. A thread
/// local, so nothing a model sends can claim to be the planner.
pub fn as_planner<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            PLANNING.set(self.0);
        }
    }
    let _reset = Reset(PLANNING.replace(true));
    f()
}

/// Refuses a new task in an open goal's plan from anyone but the planner.
pub(crate) fn refuse_filing(conn: &Connection, initiative_id: &str) -> Result<()> {
    if PLANNING.get() {
        return Ok(());
    }
    if let Some(goal) = by_initiative(conn, initiative_id)? {
        bail!(
            "that list is the plan of {} (\"{}\"): only HQ files tasks in a goal. Post what you found or need with goal_post, naming a task or done line",
            goal.id,
            goal.spec.title
        );
    }
    Ok(())
}

/// SQL that is true when the task row aliased `t` may be offered by the queue: it belongs to no
/// goal, or its goal takes it now. The same rules as [`claim_refusal`].
pub(crate) const OFFERABLE: &str = "NOT EXISTS (\
    SELECT 1 FROM goal_tasks gt JOIN goals g ON g.id = gt.goal_id WHERE gt.task_id = t.id AND (\
        gt.dropped = 1 \
        OR g.state NOT IN ('active', 'waiting_on_owner', 'waiting_outside') \
        OR (t.status = 'to_do' AND g.hold_new IS NOT NULL) \
        OR (t.status = 'to_do' AND gt.item = 1 AND g.cap_items = 1 AND g.first_three <> 'answered' \
            AND (SELECT COUNT(*) FROM goal_tasks x JOIN tasks y ON y.id = x.task_id \
                 WHERE x.goal_id = g.id AND x.item = 1 AND x.dropped = 0 AND y.archived_at IS NULL \
                 AND y.status IN ('in_progress', 'ready_for_review', 'complete')) >= 5)))";

/// Why this task may not be started now, or `None`: a goal's rules, or a job that is waiting
/// (`crate::tasks::job_refusal`).
pub fn claim_refusal(conn: &Connection, task_id: &str) -> Result<Option<String>> {
    if let Some(why) = crate::tasks::job_refusal(conn, task_id)? {
        return Ok(Some(why));
    }
    let Some(gt) = task(conn, task_id)? else {
        return Ok(None);
    };
    let goal = require(conn, &gt.goal_id)?;
    if !goal.state.takes_work() {
        return Ok(Some(goal.state.refusal().to_string()));
    }
    if gt.dropped {
        return Ok(Some(format!(
            "{} was withdrawn from {}; it is no longer needed",
            gt.display_id, goal.id
        )));
    }
    let waits: Option<String> = conn
        .query_row(
            "SELECT b.display_id FROM task_dependencies d JOIN tasks b ON b.id = d.depends_on_task_id \
             WHERE d.task_id = ?1 AND b.status <> 'complete' AND b.archived_at IS NULL LIMIT 1",
            [&gt.task_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(blocker) = waits {
        return Ok(Some(format!(
            "{} waits on {blocker}, which has not passed its check",
            gt.display_id
        )));
    }
    if gt.status == "to_do" {
        if let Some(why) = &goal.hold_new {
            return Ok(Some(format!("{} takes no new work: {why}", goal.id)));
        }
        if gt.item
            && goal.cap_items
            && goal.first_three != "answered"
            && items_started(conn, &goal.id)? >= CAP_BEFORE_FIRST_THREE
        {
            return Ok(Some(
                "the owner has not answered the First three card; nothing beyond the fifth item starts"
                    .into(),
            ));
        }
    }
    Ok(None)
}

/// Records which version of its goal a claim was made under.
pub(crate) fn on_claim(conn: &Connection, task_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE goal_tasks SET claim_version = \
         (SELECT version FROM goals WHERE goals.id = goal_tasks.goal_id) WHERE task_id = ?1",
        [task_id],
    )?;
    Ok(())
}

/// Refuses to save work on a goal that has stopped or changed since the claim. This is how HQ
/// stops an agent it cannot switch off.
pub fn write_refusal(conn: &Connection, task_id: &str) -> Result<()> {
    let row: Option<(String, i64, i64, bool)> = conn
        .query_row(
            "SELECT g.state, g.version, gt.claim_version, gt.dropped \
             FROM goal_tasks gt JOIN goals g ON g.id = gt.goal_id WHERE gt.task_id = ?1",
            [task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((state, version, claimed, dropped)) = row else {
        return Ok(());
    };
    let Some(state) = State::parse(&state) else {
        return Ok(());
    };
    if !state.takes_work() {
        hq_core::refuse!("{}", state.refusal());
    }
    if dropped {
        hq_core::refuse!("this step is no longer needed, stop");
    }
    // 0 is a task nobody has claimed: there is no older version to be holding.
    if claimed != 0 && claimed != version {
        hq_core::refuse!(
            "goal changed, read it again: call goal_get, then task_claim this task again"
        );
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct PostRow {
    pub id: i64,
    pub author: String,
    pub created_at: i64,
    #[serde(flatten)]
    pub post: Post,
}

pub fn add_post(
    conn: &Connection,
    goal_id: &str,
    post: &Post,
    author: &str,
    now: i64,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO goal_posts (goal_id, kind, body, post, author, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            goal_id,
            post.kind.as_str(),
            post.body,
            serde_json::to_string(post)?,
            author,
            now
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Why a post may not go on the board: only an open question is answered, once.
pub fn post_refusal(conn: &Connection, goal_id: &str, post: &Post) -> Result<Option<String>> {
    let Some(question) = post.answers else {
        return Ok(None);
    };
    let posts = posts(conn, goal_id, POSTS_KEPT)?;
    let Some(asked) = posts.iter().find(|p| p.id == question) else {
        return Ok(Some(format!("there is no post {question} on this board")));
    };
    if asked.post.kind != PostKind::Question {
        return Ok(Some(format!("post {question} is not a question")));
    }
    Ok(posts
        .iter()
        .find(|p| p.post.answers == Some(question))
        .map(|p| format!("question {question} was answered in post {}", p.id)))
}

/// A post already on the board that says the same thing: the same source for a finding, else the
/// same words. Two agents repeating one source count as one. Posts before the step's last
/// send-back do not count, so a worker can show the same evidence again.
pub fn same_post(conn: &Connection, goal_id: &str, post: &Post) -> Result<Option<i64>> {
    let since = match &post.task {
        Some(t) => task(conn, t)?
            .and_then(|t| t.evidence.get("since").and_then(serde_json::Value::as_i64))
            .unwrap_or(0),
        None => 0,
    };
    let plain = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_end_matches('/')
            .to_lowercase()
    };
    let key = |p: &Post| p.item.as_ref().map(|i| i.key.clone());
    Ok(posts(conn, goal_id, POSTS_KEPT)?
        .into_iter()
        .filter(|p| p.id > since)
        .find(|p| {
            let old = &p.post;
            old.kind == post.kind
                && old.task == post.task
                && old.line == post.line
                && key(old) == key(post)
                && match (post.kind, &post.source, &old.source) {
                    (PostKind::Finding, Some(a), Some(b)) => plain(a) == plain(b),
                    _ => plain(&old.body) == plain(&post.body),
                }
        })
        .map(|p| p.id))
}

/// What an agent reads before it starts a goal step, or `None` for a task that is in no goal.
pub fn claim_context(conn: &Connection, task_id: &str) -> Result<Option<serde_json::Value>> {
    let Some(step) = task(conn, task_id)? else {
        return Ok(None);
    };
    let goal = require(conn, &step.goal_id)?;
    let spec = &goal.spec;
    let lines: Vec<&str> = spec.done.iter().map(|d| d.text.as_str()).collect();
    Ok(Some(serde_json::json!({
        "goal_id": goal.id,
        "title": spec.title,
        "why": spec.why,
        "done_lines": lines,
        "your_done_line": step.line,
        "in_scope": spec.in_scope,
        "out_of_scope": spec.out_of_scope,
        "steering": spec.steering,
        "board": posts(conn, &goal.id, POSTS_SHOWN)?,
        "how": "This step is part of a goal. Read this first. Report with goal_post, release it ready_for_review, never complete. Never send, publish or contact anyone.",
    })))
}

/// Attaches a post to the task HQ made from it.
pub fn set_post_task(conn: &Connection, id: i64, post: &Post) -> Result<()> {
    conn.execute(
        "UPDATE goal_posts SET post = ?2 WHERE id = ?1",
        params![id, serde_json::to_string(post)?],
    )?;
    Ok(())
}

fn read_post(r: &Row<'_>) -> rusqlite::Result<PostRow> {
    let post: String = r.get(3)?;
    Ok(PostRow {
        id: r.get(0)?,
        author: r.get(1)?,
        created_at: r.get(2)?,
        post: serde_json::from_str(&post).map_err(|e| bad(3, e.to_string()))?,
    })
}

/// The newest `limit` posts, oldest first.
pub fn posts(conn: &Connection, goal_id: &str, limit: usize) -> Result<Vec<PostRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, author, created_at, post FROM goal_posts WHERE goal_id = ?1 \
         ORDER BY id DESC LIMIT ?2",
    )?;
    let mut rows = stmt
        .query_map(params![goal_id, limit as i64], read_post)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.reverse();
    Ok(rows)
}

/// Posts after `cursor`, oldest first.
pub fn posts_after(conn: &Connection, goal_id: &str, cursor: i64) -> Result<Vec<PostRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, author, created_at, post FROM goal_posts WHERE goal_id = ?1 AND id > ?2 \
         ORDER BY id LIMIT 50",
    )?;
    let rows = stmt
        .query_map(params![goal_id, cursor], read_post)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Whether a helper session has posted anything to the goal.
pub fn has_posted(conn: &Connection, id: &str, session: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM goal_posts WHERE goal_id = ?1 \
             AND author IN (?2, 'helper:' || ?2))",
        [id, session],
        |r| r.get(0),
    )?)
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub kind: String,
    pub text: String,
    pub at: i64,
}

pub fn log(conn: &Connection, goal_id: &str, kind: &str, text: &str, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO goal_events (goal_id, kind, text, at) VALUES (?1, ?2, ?3, ?4)",
        params![goal_id, kind, text, now],
    )?;
    Ok(())
}

/// When an event of this kind was last logged, on any goal.
pub fn last_event_at(conn: &Connection, kind: &str) -> Result<Option<i64>> {
    Ok(conn.query_row(
        "SELECT MAX(at) FROM goal_events WHERE kind = ?1",
        [kind],
        |r| r.get(0),
    )?)
}

/// Whether any goal has logged exactly this.
pub fn noted(conn: &Connection, kind: &str, text: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM goal_events WHERE kind = ?1 AND text = ?2)",
        [kind, text],
        |r| r.get(0),
    )?)
}

/// Whether a goal, in any state, has its plan in this initiative.
pub fn has_initiative(conn: &Connection, initiative_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM goals WHERE initiative_id = ?1)",
        [initiative_id],
        |r| r.get(0),
    )?)
}

/// The newest `limit` events, newest first.
pub fn events(conn: &Connection, goal_id: &str, limit: usize) -> Result<Vec<Event>> {
    let mut stmt = conn.prepare(
        "SELECT kind, text, at FROM goal_events WHERE goal_id = ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![goal_id, limit as i64], |r| {
            Ok(Event {
                kind: r.get(0)?,
                text: r.get(1)?,
                at: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// An event with its place in the record, for telling the owner what is new.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub id: i64,
    pub event: Event,
}

/// What was logged under one kind, oldest first: the newest `limit` of them.
pub fn latest_of_kind(
    conn: &Connection,
    goal_id: &str,
    kind: &str,
    limit: usize,
) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT text FROM goal_events WHERE goal_id = ?1 AND kind = ?2 ORDER BY id DESC LIMIT ?3",
    )?;
    let mut rows = stmt
        .query_map(params![goal_id, kind, limit as i64], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    rows.reverse();
    Ok(rows)
}

/// Events of a goal after `after_id` that are no older than `since`, oldest first.
pub fn events_after(
    conn: &Connection,
    goal_id: &str,
    after_id: i64,
    since: i64,
) -> Result<Vec<Recorded>> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, text, at FROM goal_events \
         WHERE goal_id = ?1 AND id > ?2 AND at >= ?3 ORDER BY id",
    )?;
    let rows = stmt
        .query_map(params![goal_id, after_id, since], |r| {
            Ok(Recorded {
                id: r.get(0)?,
                event: Event {
                    kind: r.get(1)?,
                    text: r.get(2)?,
                    at: r.get(3)?,
                },
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Whether the goal logged exactly this at or before `upto_id`, no longer ago than `since`.
pub fn logged_before(
    conn: &Connection,
    goal_id: &str,
    event: &Event,
    upto_id: i64,
    since: i64,
) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM goal_events WHERE goal_id = ?1 AND kind = ?2 \
         AND text = ?3 AND id <= ?4 AND at >= ?5)",
        params![goal_id, event.kind, event.text, upto_id, since],
        |r| r.get(0),
    )?)
}

/// `(last event said, when)` for a goal the owner has been told about.
pub fn reported(conn: &Connection, goal_id: &str) -> Result<Option<(i64, i64)>> {
    Ok(conn
        .query_row(
            "SELECT event_id, said_at FROM goal_reports WHERE goal_id = ?1",
            [goal_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

pub fn set_reported(conn: &Connection, goal_id: &str, event_id: i64, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO goal_reports (goal_id, event_id, said_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(goal_id) DO UPDATE SET event_id = ?2, said_at = ?3",
        params![goal_id, event_id, now],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct Helper {
    pub session_id: String,
    pub goal_id: String,
    pub task_id: String,
    pub purpose: String,
    pub started_at: i64,
}

pub fn add_helper(
    conn: &Connection,
    goal_id: &str,
    task_id: &str,
    session_id: &str,
    purpose: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO goal_helpers (session_id, goal_id, task_id, purpose, started_at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![session_id, goal_id, task_id, purpose, now],
    )?;
    Ok(())
}

/// Hands a helper's place in its goal to the session that took its work over, so the goal goes on
/// watching it. The move is not another start. Does nothing for a session no goal started.
pub fn move_helper(conn: &Connection, from: &str, to: &str, now: i64) -> Result<()> {
    let Some(old) = helper(conn, from)? else {
        return Ok(());
    };
    end_helper(conn, from, now)?;
    add_helper(conn, &old.goal_id, &old.task_id, to, &old.purpose, now)
}

/// The tasks a goal's helper may read because the goal's scope names them, as task ids. Empty for
/// a session that is not an open helper of a goal still taking work.
pub fn named_for_helper(conn: &Connection, session_id: &str) -> Result<Vec<String>> {
    let open: Option<String> = conn
        .query_row(
            "SELECT goal_id FROM goal_helpers WHERE session_id = ?1 AND ended_at IS NULL",
            [session_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(goal) = open.map(|id| require(conn, &id)).transpose()? else {
        return Ok(Vec::new());
    };
    if !goal.state.takes_work() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for named in goal.spec.in_scope.named_tasks() {
        if let Some(task) = crate::tasks::get_task(conn, &named)? {
            out.push(task.id);
        }
    }
    Ok(out)
}

/// Helpers of a goal that HQ has not closed.
pub fn helpers(conn: &Connection, goal_id: &str) -> Result<Vec<Helper>> {
    let mut stmt = conn.prepare(
        "SELECT session_id, goal_id, task_id, purpose, started_at FROM goal_helpers \
         WHERE goal_id = ?1 AND ended_at IS NULL ORDER BY started_at",
    )?;
    let rows = stmt
        .query_map([goal_id], |r| {
            Ok(Helper {
                session_id: r.get(0)?,
                goal_id: r.get(1)?,
                task_id: r.get(2)?,
                purpose: r.get(3)?,
                started_at: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The goal and task a helper HQ started works for.
pub fn helper(conn: &Connection, session_id: &str) -> Result<Option<Helper>> {
    Ok(conn
        .query_row(
            "SELECT session_id, goal_id, task_id, purpose, started_at FROM goal_helpers \
             WHERE session_id = ?1",
            [session_id],
            |r| {
                Ok(Helper {
                    session_id: r.get(0)?,
                    goal_id: r.get(1)?,
                    task_id: r.get(2)?,
                    purpose: r.get(3)?,
                    started_at: r.get(4)?,
                })
            },
        )
        .optional()?)
}

/// The agents HQ has started on a step, whether or not they still run.
pub fn helper_harnesses(conn: &Connection, task_id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT COALESCE(s.harness, '') FROM goal_helpers h \
         LEFT JOIN harness_sessions s ON s.id = h.session_id \
         WHERE h.task_id = ?1 AND h.purpose = 'work' ORDER BY 1",
    )?;
    let rows = stmt
        .query_map([task_id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The display ids of the goal's code steps that a task waits on.
pub fn built_on(conn: &Connection, task_id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT t.display_id FROM task_dependencies d \
         JOIN goal_tasks g ON g.task_id = d.depends_on_task_id \
         JOIN tasks t ON t.id = d.depends_on_task_id \
         WHERE d.task_id = ?1 AND g.skill = 'code' AND g.dropped = 0 ORDER BY t.display_id",
    )?;
    let rows = stmt
        .query_map([task_id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The folders the helpers on a task worked in, newest last.
pub fn helper_folders(conn: &Connection, task_id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT s.cwd FROM goal_helpers h JOIN harness_sessions s ON s.id = h.session_id \
         WHERE h.task_id = ?1 AND h.purpose = 'work' AND s.cwd IS NOT NULL \
         ORDER BY h.started_at",
    )?;
    let rows = stmt
        .query_map([task_id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Where a goal's helpers have worked, newest first: the computer, and the project folder there
/// (a worktree's repository rather than the worktree). `running` asks only for those still at it.
pub fn helper_places(
    conn: &Connection,
    goal_id: &str,
    running: bool,
) -> Result<Vec<(String, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT s.host, COALESCE(k.repo, s.cwd) FROM goal_helpers h \
         JOIN harness_sessions s ON s.id = h.session_id \
         LEFT JOIN session_checkouts k ON k.session_id = h.session_id \
         WHERE h.goal_id = ?1 AND h.purpose = 'work' AND (?2 = 0 OR h.ended_at IS NULL) \
         ORDER BY h.started_at DESC",
    )?;
    let rows = stmt
        .query_map(params![goal_id, running], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn end_helper(conn: &Connection, session_id: &str, now: i64) -> Result<()> {
    conn.execute(
        "UPDATE goal_helpers SET ended_at = ?2 WHERE session_id = ?1 AND ended_at IS NULL",
        params![session_id, now],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
