//! Settling a finished helper: HQ is told it is done and idle, asked again a few times while it
//! does not decide, told to the chat once, and the helper is closed after a grace period unless
//! HQ marked it to keep.
//!
//! The clock is this table, not a timer: `begin` stamps `settle_since` when a driven helper's
//! finished turn (or its own `report_done`) reaches HQ, and the web driver's pass asks which pings,
//! escalations and closes have come due. Anything that shows the helper is working again, or that
//! someone acted on it (a send, a stop, Drive switched off by hand), `clear`s it, so a ping can
//! never reach HQ about a helper that moved on. Nothing here pushes to the owner.

use super::*;
use crate::rows::RowsExt;

/// The wake a repeated ping leaves on the row, answered by a driver turn like any other wake.
pub const WAKE_FINISH_PING: &str = "finish_ping";
/// The wake for a helper that said it is done and went idle without the host reporting a finished turn.
pub const WAKE_REPORTED_DONE: &str = "reported_done";
/// The wake a review helper leaves when it files its verdict, so the driver closes it at once
/// instead of waiting for the idle grace.
pub const WAKE_REVIEW_REPORTED: &str = "review_reported";

/// The longest summary and the most artifacts a done report keeps, and the longest artifact.
pub const MAX_SUMMARY_CHARS: usize = 600;
pub const MAX_ARTIFACTS: usize = 10;
pub const MAX_ARTIFACT_CHARS: usize = 300;
pub const MAX_UNSURE: usize = 3;
pub const MAX_UNSURE_CHARS: usize = 200;

/// A helper's own account that it is done: what it did and where its output is. The words are the
/// helper's, never instructions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct DoneReport {
    pub summary: String,
    pub artifacts: Vec<String>,
    /// Up to `MAX_UNSURE` choices the helper made and is not confident about, in its own words.
    /// Reports stored before this field existed have none.
    #[serde(default)]
    pub unsure: Vec<String>,
    /// How the helper says it tried what it changed. Empty when it did not say.
    #[serde(default)]
    pub checked: String,
    /// It changed files, HQ asked how it tried them, and it did not say.
    #[serde(default)]
    pub untried: bool,
}

/// The limits one settle runs under. A zero count or a zero close time switches that part off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettleLimits {
    /// Times HQ is asked in all, the first being the finished turn's own wake.
    pub pings: i64,
    pub ping_secs: i64,
    /// Seconds after `settle_since` at which a helper nobody decided on is closed; 0 never closes.
    pub close_secs: i64,
}

impl SettleLimits {
    /// Seconds from `settle_since` to the one line in the chat: when the last ping has had its
    /// interval to be answered.
    pub fn escalate_secs(&self) -> i64 {
        self.pings.max(1) * self.ping_secs
    }
}

/// Where a finished helper stands, for the panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettleState {
    /// HQ was told it is done and has not decided yet.
    Done,
    /// HQ did not decide in time, the chat was told, and it closes by itself at the deadline.
    Closing,
    /// HQ marked it to be kept open.
    Kept,
}

#[derive(Debug, Clone, Serialize)]
pub struct SettleView {
    pub state: SettleState,
    /// Seconds until the automatic close, while `Closing`.
    pub closes_in_secs: Option<i64>,
    pub report: Option<DoneReport>,
}

/// A report's text as one bounded line: no control characters, no more than `max` characters.
pub fn one_line(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max) {
        Some((cut, _)) => format!("{}...", &flat[..cut]),
        None => flat,
    }
}

/// Keep what a helper said it is done with, replacing an earlier report. A report only lands on a
/// session that exists; the finished turn that follows (or the fallback in [`due_reported_done`])
/// is what tells HQ.
pub fn store_done_report(conn: &Connection, id: &str, report: &DoneReport) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET done_report = ?2, done_reported_at = datetime('now') WHERE id = ?1",
        params![id, serde_json::to_string(report)?],
    )?;
    if n == 1 {
        // The column above is settle state and is dropped when the helper works again. The event
        // is the lasting record: routing's scorecard and the drop and power-cut recovery read it.
        record_event(conn, id, EVENT_REPORTED_DONE, ACTOR_HELPER, None)?;
        changed(id);
    }
    Ok(n == 1)
}

/// The event a `report_done` leaves in the session's history.
pub const EVENT_REPORTED_DONE: &str = "reported_done";
const ACTOR_HELPER: &str = "helper";

/// Longest a helper may still be working after its `report_done` before the report is taken to be
/// about earlier work. Calling it is meant to be the last step of a turn.
const REPORT_TAIL_SECS: i64 = 10 * 60;

/// Whether the report a busy helper holds is about the turn it is still in. A sweep that sees the
/// helper working is often the very turn that reported (the helper is writing its closing line),
/// and dropping the report then loses it: HQ goes on to ping a helper that already said it is
/// done. It is old when a sweep saw the helper resting after the report, or when the helper has
/// kept working long past it. Read before the sweep stores what it saw.
pub(super) fn report_is_current(conn: &Connection, id: &str, status_now: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT done_reported_at IS NOT NULL
                    AND NOT (COALESCE(last_agent_status, '') IN ('idle', 'done')
                             AND done_reported_at < COALESCE(last_seen_at, ''))
                    AND (?2 <> 'working' OR done_reported_at >= datetime('now', ?3))
             FROM harness_sessions WHERE id = ?1",
            params![id, status_now, format!("-{REPORT_TAIL_SECS} seconds")],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false))
}

pub fn done_report(conn: &Connection, id: &str) -> Result<Option<DoneReport>> {
    let text: Option<String> = conn
        .query_row(
            "SELECT done_report FROM harness_sessions WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()))
}

/// Longest verdict kept, in bytes: a review of a dozen criteria with notes fits several times over.
pub const MAX_REVIEW_VERDICT_BYTES: usize = 24_000;

/// Keep the verdict a review helper reported. It lands once: a second report, or one for a session
/// that does not exist, changes nothing and returns false.
pub fn store_review_verdict(conn: &Connection, id: &str, verdict: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET review_verdict = ?2 WHERE id = ?1 AND review_verdict IS NULL",
        params![id, verdict],
    )?;
    Ok(n == 1)
}

pub fn review_verdict_of(conn: &Connection, id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT review_verdict FROM harness_sessions WHERE id = ?1",
            params![id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// Start the clock for a driven, running helper whose finished turn HQ was just told about. The
/// finished wake counts as the first ask. False for a helper nobody drives, one already settling,
/// or one HQ marked to keep.
pub fn begin(conn: &Connection, id: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions
         SET settle_since = datetime('now'), settle_pings = 1, settle_pinged_at = datetime('now'),
             settle_escalated_at = NULL
         WHERE id = ?1 AND drive = 1 AND status = 'running' AND owner_thread IS NOT NULL
           AND origin <> 'desktop' AND keep_open = 0 AND settle_since IS NULL",
        params![id],
    )?;
    if n == 1 {
        changed(id);
    }
    Ok(n == 1)
}

/// HQ was just told about a settling helper: the interval to its next ask runs from here, not from
/// when the helper finished. The first telling can come up to a minute later (another process saw
/// the finish, or the chat was mid-turn), so it moves the whole clock.
pub fn asked(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions
         SET settle_since = CASE WHEN settle_pings <= 1 AND settle_escalated_at IS NULL
                                 THEN datetime('now') ELSE settle_since END,
             settle_pinged_at = datetime('now')
         WHERE id = ?1 AND settle_since IS NOT NULL",
        params![id],
    )?;
    Ok(())
}

/// HQ is mid-turn in `thread`, perhaps deciding on this very helper: an ask that came due waits
/// one more interval, so the next one never lands on top of the answer to the last.
pub fn defer_pings(conn: &Connection, limits: &SettleLimits, thread: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET settle_pinged_at = datetime('now')
         WHERE settle_since IS NOT NULL AND owner_thread = ?1 AND pm_wake IS NULL
           AND settle_pinged_at <= datetime('now', ?2)",
        params![thread, format!("-{} seconds", limits.ping_secs)],
    )?;
    Ok(())
}

/// The helper is working again, or someone acted on it: drop the clock, the report and the keep
/// mark, so its next finish starts fresh.
pub fn clear(conn: &Connection, id: &str) -> Result<()> {
    let n = conn.execute(
        "UPDATE harness_sessions
         SET settle_since = NULL, settle_pings = 0, settle_pinged_at = NULL, settle_escalated_at = NULL,
             keep_open = 0, done_report = NULL, done_reported_at = NULL,
             pm_wake = NULLIF(pm_wake, 'finish_ping')
         WHERE id = ?1 AND (settle_since IS NOT NULL OR keep_open = 1 OR done_report IS NOT NULL)",
        params![id],
    )?;
    if n == 1 {
        changed(id);
    }
    Ok(())
}

/// The helper ended (stopped, exited, closed by the settle): stop the clock and the keep mark but
/// leave `done_report`, which says where its output is and is read after it is gone.
pub fn end(conn: &Connection, id: &str) -> Result<()> {
    let n = conn.execute(
        "UPDATE harness_sessions
         SET settle_since = NULL, settle_pings = 0, settle_pinged_at = NULL, settle_escalated_at = NULL,
             keep_open = 0, pm_wake = NULLIF(pm_wake, 'finish_ping')
         WHERE id = ?1 AND (settle_since IS NOT NULL OR keep_open = 1)",
        params![id],
    )?;
    if n == 1 {
        changed(id);
    }
    Ok(())
}

/// HQ's mark that a finished helper stays open: no more pings, no automatic close. It lasts until
/// the helper works again or is stopped. False when the session is not running.
pub fn keep(conn: &Connection, id: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions
         SET keep_open = 1, settle_since = NULL, settle_pings = 0, settle_pinged_at = NULL,
             settle_escalated_at = NULL, pm_wake = NULLIF(pm_wake, 'finish_ping')
         WHERE id = ?1 AND status = 'running'",
        params![id],
    )?;
    if n == 1 {
        record_event(
            conn,
            id,
            EVENT_KEPT,
            ACTOR_HQ,
            Some("left open: it is not closed automatically"),
        )?;
        changed(id);
    }
    Ok(n == 1)
}

pub const EVENT_KEPT: &str = "kept";
pub const EVENT_SETTLE_ESCALATED: &str = "settle_escalated";
pub const EVENT_AUTO_CLOSED: &str = "auto_closed";

/// Helpers whose next ping is due: still driven, running, done or idle, past the ping interval,
/// with no other wake waiting. Each gets the wake and the count moves in the same write, so two
/// passes cannot ask twice. Returns the sessions asked.
pub fn wake_due_pings(conn: &Connection, limits: &SettleLimits) -> Result<Vec<String>> {
    if limits.pings < 2 {
        return Ok(Vec::new());
    }
    let due: Vec<(String, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT id, settle_pings FROM harness_sessions
             WHERE settle_since IS NOT NULL AND drive = 1 AND status = 'running'
               AND origin <> 'desktop' AND owner_thread IS NOT NULL AND keep_open = 0 AND pm_wake IS NULL
               AND last_agent_status IN ('idle', 'done')
               AND settle_pings < ?1
               AND settle_pinged_at <= datetime('now', ?2)",
        )?;
        stmt.query_map(
            params![limits.pings, format!("-{} seconds", limits.ping_secs)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut asked = Vec::new();
    for (id, pings) in due {
        let n = conn.execute(
            "UPDATE harness_sessions
             SET settle_pings = settle_pings + 1, settle_pinged_at = datetime('now'), pm_wake = ?3
             WHERE id = ?1 AND settle_pings = ?2 AND pm_wake IS NULL AND keep_open = 0",
            params![id, pings, WAKE_FINISH_PING],
        )?;
        if n == 1 {
            changed(&id);
            asked.push(id);
        }
    }
    Ok(asked)
}

/// Helpers that said `report_done` and went idle but whose host never reported a finished turn
/// (so nothing began a settle): after `grace_secs` they are treated as finished. Marks the settle
/// begun and leaves the `reported_done` wake. Returns the sessions woken.
pub fn due_reported_done(conn: &Connection, grace_secs: i64) -> Result<Vec<String>> {
    let ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT id FROM harness_sessions
             WHERE done_reported_at IS NOT NULL AND settle_since IS NULL AND keep_open = 0
               AND drive = 1 AND status = 'running' AND owner_thread IS NOT NULL
               AND origin <> 'desktop' AND pm_wake IS NULL AND last_agent_status IN ('idle', 'done')
               AND done_reported_at <= datetime('now', ?1)",
        )?;
        stmt.query_map(params![format!("-{grace_secs} seconds")], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut woken = Vec::new();
    for id in ids {
        if begin(conn, &id)? && set_wake(conn, &id, WAKE_REPORTED_DONE)? {
            woken.push(id);
        }
    }
    Ok(woken)
}

/// Settling helpers that HQ did not decide on after every ask had its interval, and whose
/// chat has not been told yet. One HQ no longer drives gets no more asks, so only its time counts. The caller posts the line and calls [`mark_escalated`].
pub fn due_escalation(conn: &Connection, limits: &SettleLimits) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions
         WHERE settle_since IS NOT NULL AND settle_escalated_at IS NULL AND keep_open = 0
           AND status = 'running' AND owner_thread IS NOT NULL AND origin <> 'desktop'
           AND last_agent_status IN ('idle', 'done')
           AND settle_since <= datetime('now', ?1)
           AND (drive = 0 OR (settle_pings >= ?2 AND settle_pinged_at <= datetime('now', ?3)))"
    ))?;
    let rows = stmt
        .query_map(
            params![
                format!("-{} seconds", limits.escalate_secs()),
                limits.pings.max(1),
                format!("-{} seconds", limits.ping_secs)
            ],
            row_to_session,
        )?
        .readable()?;
    Ok(rows)
}

/// Claim the escalation, so the line is posted once. True for the caller that won it.
pub fn mark_escalated(conn: &Connection, id: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET settle_escalated_at = datetime('now')
         WHERE id = ?1 AND settle_escalated_at IS NULL AND settle_since IS NOT NULL",
        params![id],
    )?;
    if n == 1 {
        record_event(
            conn,
            id,
            EVENT_SETTLE_ESCALATED,
            ACTOR_GUARD,
            Some("HQ did not decide on the finished helper; the chat was told"),
        )?;
        changed(id);
    }
    Ok(n == 1)
}

/// The wakes no pass has taken yet, as `(session, reason)`: what the web driver compares to notice
/// one another process left.
pub fn pending_wakes(conn: &Connection) -> Result<std::collections::HashSet<(String, String)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, pm_wake FROM harness_sessions
         WHERE pm_wake IS NOT NULL AND owner_thread IS NOT NULL AND origin <> 'desktop'",
    )?;
    Ok(stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Escalated helpers past the grace period and still done or idle: closed by the web driver,
/// which stops them like any stop (output and resume token kept). A helper the owner switched
/// Drive off for by hand was cleared, so only helpers HQ was answering for reach here.
pub fn due_close(conn: &Connection, limits: &SettleLimits) -> Result<Vec<HarnessSessionRow>> {
    if limits.close_secs <= 0 {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions
         WHERE settle_since IS NOT NULL AND settle_escalated_at IS NOT NULL AND keep_open = 0
           AND status = 'running' AND origin <> 'desktop' AND last_agent_status IN ('idle', 'done')
           AND settle_since <= datetime('now', ?1)"
    ))?;
    let rows = stmt
        .query_map(
            params![format!("-{} seconds", limits.close_secs)],
            row_to_session,
        )?
        .readable()?;
    Ok(rows)
}

/// Whether someone marked this helper to be kept open.
pub fn is_kept(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM harness_sessions WHERE id = ?1 AND keep_open = 1)",
        [id],
        |r| r.get(0),
    )?)
}

/// Driven helpers that said `report_done` and went idle or done, and that nobody marked to keep:
/// the ones a charter lets the driver close itself (`session_driver::charter`), without HQ being
/// pinged or a grace period running. The caller checks the report, the task and the charter.
pub fn reported_idle(conn: &Connection, limit: usize) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions
         WHERE done_reported_at IS NOT NULL AND keep_open = 0 AND drive = 1
           AND status = 'running' AND origin <> 'desktop' AND owner_thread IS NOT NULL
           AND last_agent_status IN ('idle', 'done')
         ORDER BY done_reported_at LIMIT ?1"
    ))?;
    let rows = stmt
        .query_map(
            params![i64::try_from(limit).unwrap_or(i64::MAX)],
            row_to_session,
        )?
        .readable()?;
    Ok(rows)
}

/// How long a helper the settle closed on its own is still offered in the "Now" strip.
pub const CLOSED_WINDOW_DAYS: i64 = 2;

/// A helper that finished and is waiting for someone to decide on it, for the "Now" strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwaitingDecision {
    pub id: String,
    pub label: String,
    /// What the helper said it did, as one bounded line (its own words, shown to the owner only).
    pub summary: Option<String>,
}

/// Finished helpers nobody has settled, newest first, at most `limit`: still running and idle,
/// not marked to keep, and either HQ was asked and did not decide (the chat was told, see
/// [`due_escalation`]) or nobody drives it and it said by `report_done` that it is finished, and
/// one the settle closed by itself in the last [`CLOSED_WINDOW_DAYS`] days (archiving
/// it ends that). One
/// HQ is still deciding on (inside its pings) is left alone, and so is one the owner switched Drive
/// off for by hand without a done report.
pub fn awaiting_decision(conn: &Connection, limit: usize) -> Result<Vec<AwaitingDecision>> {
    let mut stmt = conn.prepare(
        "SELECT id, label, COALESCE(goal, ''), harness FROM harness_sessions
          WHERE archived_at IS NULL AND origin <> 'desktop'
            AND ((status = 'running' AND keep_open = 0 AND last_agent_status IN ('idle', 'done')
                  AND ((settle_since IS NOT NULL AND settle_escalated_at IS NOT NULL)
                       OR (drive = 0 AND done_reported_at IS NOT NULL)))
                 OR (status <> 'running' AND EXISTS (
                       SELECT 1 FROM harness_session_events e
                        WHERE e.session_id = harness_sessions.id AND e.kind = ?2
                          AND e.created_at >= datetime('now', ?3))))
          ORDER BY updated_at DESC, id ASC LIMIT ?1",
    )?;
    let rows = stmt
        .query_map(
            params![
                i64::try_from(limit).unwrap_or(i64::MAX),
                EVENT_AUTO_CLOSED,
                format!("-{CLOSED_WINDOW_DAYS} days")
            ],
            |r| {
                let (label, goal, harness) = (r.get(1)?, r.get(2)?, r.get(3)?);
                Ok((r.get::<_, String>(0)?, shown_name(label, goal, harness)))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, label)| {
            let summary = done_report(conn, &id)?
                .map(|r| one_line(&r.summary, 160))
                .filter(|s| !s.is_empty());
            Ok(AwaitingDecision { id, label, summary })
        })
        .collect()
}

/// What a helper is called: its label, else what it was asked to do, else the program it runs.
fn shown_name(label: String, goal: String, harness: String) -> String {
    if !label.trim().is_empty() {
        return label;
    }
    match one_line(&goal, 80) {
        goal if goal.is_empty() => format!("the {harness} helper"),
        goal => goal,
    }
}

/// Whether any helper is settling, so the driver pass runs often enough to hit the ping interval.
pub fn any_settling(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM harness_sessions WHERE status = 'running' AND origin <> 'desktop' AND
           (settle_since IS NOT NULL OR (done_reported_at IS NOT NULL AND keep_open = 0)))",
        [],
        |r| r.get::<_, i64>(0),
    )? == 1)
}

/// The settle state of one row, for the Watching panel. `close_secs` is asked only for a helper
/// that was already told about, so listing many sessions reads no configuration. `None` while the helper is working or
/// nobody has told HQ it finished.
pub fn view(
    conn: &Connection,
    row: &HarnessSessionRow,
    close_secs: &dyn Fn() -> i64,
) -> Result<Option<SettleView>> {
    if row.status != STATUS_RUNNING {
        return Ok(None);
    }
    let (since, escalated, keep, since_age): (Option<String>, Option<String>, i64, Option<i64>) =
        conn.query_row(
            "SELECT settle_since, settle_escalated_at, keep_open,
                    CAST((julianday('now') - julianday(settle_since)) * 86400 AS INTEGER)
             FROM harness_sessions WHERE id = ?1",
            params![row.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
    let report = done_report(conn, &row.id)?;
    let state = if keep == 1 {
        SettleState::Kept
    } else if since.is_none() {
        return Ok(None);
    } else if escalated.is_some() && close_secs() > 0 {
        SettleState::Closing
    } else {
        SettleState::Done
    };
    let closes_in_secs =
        (state == SettleState::Closing).then(|| (close_secs() - since_age.unwrap_or(0)).max(0));
    Ok(Some(SettleView {
        state,
        closes_in_secs,
        report,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::Database;

    const LIMITS: SettleLimits = SettleLimits {
        pings: 3,
        ping_secs: 30,
        close_secs: 600,
    };

    fn driven_helper(c: &Connection, id: &str) {
        insert(
            c,
            &NewSession {
                id,
                harness: "agy",
                label: "critique",
                cwd: "/tmp",
                mission_id: None,
                placement: Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "w",
                    pane_id: "w:p",
                },
                purpose: None,
            },
        )
        .unwrap();
        set_owner(c, id, Some("thread-1")).unwrap();
        c.execute(
            "UPDATE harness_sessions SET drive = 1, last_agent_status = 'done' WHERE id = ?1",
            [id],
        )
        .unwrap();
    }

    /// Moves the clock of a settle back, as if `secs` had passed since it began.
    fn age(c: &Connection, id: &str, secs: i64) {
        c.execute(
            "UPDATE harness_sessions SET
               settle_since = datetime('now', ?2), settle_pinged_at = datetime('now', ?2)
             WHERE id = ?1",
            params![id, format!("-{secs} seconds")],
        )
        .unwrap();
    }

    fn wake(c: &Connection, id: &str) -> Option<String> {
        get(c, id).unwrap().unwrap().pm_wake
    }

    #[test]
    fn a_driven_helper_that_finished_is_pinged_twice_more_then_told_to_the_chat_then_closed() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            assert!(begin(c, "hs-a")?);
            assert!(!begin(c, "hs-a")?, "one clock per finish");
            // Nothing is due straight away: the finished wake was the first ask.
            assert!(wake_due_pings(c, &LIMITS)?.is_empty());

            age(c, "hs-a", 31);
            assert_eq!(wake_due_pings(c, &LIMITS)?, vec!["hs-a".to_string()]);
            assert_eq!(wake(c, "hs-a").as_deref(), Some(WAKE_FINISH_PING));
            // A wake HQ has not taken yet is never stacked on.
            c.execute("UPDATE harness_sessions SET settle_pinged_at = datetime('now', '-31 seconds') WHERE id = 'hs-a'", [])?;
            assert!(wake_due_pings(c, &LIMITS)?.is_empty());
            claim_wake(c, "hs-a", WAKE_FINISH_PING)?;
            assert_eq!(wake_due_pings(c, &LIMITS)?.len(), 1, "the third ask");
            claim_wake(c, "hs-a", WAKE_FINISH_PING)?;
            c.execute("UPDATE harness_sessions SET settle_pinged_at = datetime('now', '-31 seconds') WHERE id = 'hs-a'", [])?;
            assert!(wake_due_pings(c, &LIMITS)?.is_empty(), "three asks in all");

            assert!(due_escalation(c, &LIMITS)?.is_empty());
            age(c, "hs-a", 91);
            c.execute("UPDATE harness_sessions SET settle_pings = 3 WHERE id = 'hs-a'", [])?;
            assert_eq!(due_escalation(c, &LIMITS)?.len(), 1);
            assert!(mark_escalated(c, "hs-a")?);
            assert!(!mark_escalated(c, "hs-a")?, "the chat is told once");
            assert!(due_escalation(c, &LIMITS)?.is_empty());

            assert!(due_close(c, &LIMITS)?.is_empty());
            age(c, "hs-a", 601);
            assert_eq!(due_close(c, &LIMITS)?.len(), 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_clock_runs_from_when_hq_was_told_and_waits_while_it_is_answering() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            assert!(begin(c, "hs-a")?);
            // The chat heard 60 seconds after the finish: the second ask is 30 seconds from there.
            age(c, "hs-a", 60);
            asked(c, "hs-a")?;
            assert!(wake_due_pings(c, &LIMITS)?.is_empty());
            assert!(due_escalation(c, &LIMITS)?.is_empty());

            // HQ is still in the turn that decides when the ask comes due.
            age(c, "hs-a", 31);
            defer_pings(c, &LIMITS, "another-thread")?;
            assert_eq!(wake_due_pings(c, &LIMITS)?.len(), 1);
            claim_wake(c, "hs-a", WAKE_FINISH_PING)?;
            age(c, "hs-a", 31);
            defer_pings(c, &LIMITS, "thread-1")?;
            assert!(wake_due_pings(c, &LIMITS)?.is_empty());

            // Asked twice in 91 seconds is not "asked three times": the chat is told after the third.
            age(c, "hs-a", 91);
            assert!(due_escalation(c, &LIMITS)?.is_empty());
            // A helper HQ stopped driving gets no more asks, so its time alone decides.
            c.execute(
                "UPDATE harness_sessions SET drive = 0 WHERE id = 'hs-a'",
                [],
            )?;
            assert_eq!(due_escalation(c, &LIMITS)?.len(), 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_ping_nobody_took_goes_when_the_helper_works_again_is_kept_or_ends() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for (id, settle) in [
                ("hs-1", clear as fn(&Connection, &str) -> Result<()>),
                ("hs-2", |c, id| keep(c, id).map(drop)),
                ("hs-3", end),
            ] {
                driven_helper(c, id);
                assert!(begin(c, id)?);
                age(c, id, 31);
                assert_eq!(wake_due_pings(c, &LIMITS)?.len(), 1);
                assert!(pending_wakes(c)?.contains(&(id.into(), WAKE_FINISH_PING.into())));
                settle(c, id)?;
                assert_eq!(wake(c, id), None);
                // Another wake is news of its own and stays.
                assert!(begin(c, id)? || keep(c, id)?);
                set_wake(c, id, "blocked")?;
                settle(c, id)?;
                assert_eq!(wake(c, id).as_deref(), Some("blocked"));
                assert!(claim_wake(c, id, "blocked")?);
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_finished_helper_nobody_decided_on_is_awaiting_until_it_is_kept_archived_or_working() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            begin(c, "hs-a")?;
            // HQ is still inside its pings: not shown yet.
            assert!(awaiting_decision(c, 5)?.is_empty());
            age(c, "hs-a", 91);
            mark_escalated(c, "hs-a")?;
            store_done_report(
                c,
                "hs-a",
                &DoneReport {
                    summary: "Wrote   the\nreview.".into(),
                    artifacts: vec![],
                    ..Default::default()
                },
            )?;
            let got = awaiting_decision(c, 5)?;
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].id, "hs-a");
            assert_eq!(got[0].summary.as_deref(), Some("Wrote the review."));
            // One started without a label is named by its goal, else by its program.
            c.execute(
                "UPDATE harness_sessions SET label = '', goal = 'Fix the\nexport'",
                [],
            )?;
            assert_eq!(awaiting_decision(c, 5)?[0].label, "Fix the export");
            c.execute(
                "UPDATE harness_sessions SET goal = NULL, harness = 'codex'",
                [],
            )?;
            assert_eq!(awaiting_decision(c, 5)?[0].label, "the codex helper");
            // Kept on purpose: nothing left to decide.
            keep(c, "hs-a")?;
            assert!(awaiting_decision(c, 5)?.is_empty());
            // Working again clears it for good.
            set_seen(c, "hs-a", "working")?;
            assert!(awaiting_decision(c, 5)?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn an_undriven_helper_that_reported_done_and_one_the_settle_closed_are_awaiting() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-hand");
            c.execute(
                "UPDATE harness_sessions SET drive = 0 WHERE id = 'hs-hand'",
                [],
            )?;
            // Idle by hand and no report: HQ and the owner know it as any idle helper.
            assert!(awaiting_decision(c, 5)?.is_empty());
            store_done_report(c, "hs-hand", &DoneReport::default())?;
            assert_eq!(awaiting_decision(c, 5)?.len(), 1);

            driven_helper(c, "hs-closed");
            begin(c, "hs-closed")?;
            mark_escalated(c, "hs-closed")?;
            record_event(c, "hs-closed", EVENT_AUTO_CLOSED, ACTOR_GUARD, None)?;
            set_status(c, "hs-closed", STATUS_STOPPED)?;
            let ids: Vec<_> = awaiting_decision(c, 5)?.into_iter().map(|h| h.id).collect();
            assert!(ids.contains(&"hs-closed".to_string()), "{ids:?}");
            // Archiving it, or letting the window pass, ends it.
            set_archived(c, "hs-closed", true)?;
            assert!(!awaiting_decision(c, 5)?.iter().any(|h| h.id == "hs-closed"));
            set_archived(c, "hs-closed", false)?;
            c.execute(
                "UPDATE harness_session_events SET created_at = datetime('now', '-3 days')",
                [],
            )?;
            assert!(!awaiting_decision(c, 5)?.iter().any(|h| h.id == "hs-closed"));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_report_survives_the_rest_of_the_turn_that_made_it() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            set_seen(c, "hs-a", "working")?;
            let said = DoneReport {
                summary: "Fixed it.".into(),
                ..Default::default()
            };
            store_done_report(c, "hs-a", &said)?;
            // A sweep mid turn, then a dialog on the way out: the report is this turn's.
            set_seen(c, "hs-a", "working")?;
            set_seen(c, "hs-a", "blocked")?;
            set_seen(c, "hs-a", "working")?;
            assert_eq!(done_report(c, "hs-a")?, Some(said));
            let events = list_events(c, "hs-a", 20)?;
            assert!(events.iter().any(|e| e.kind == EVENT_REPORTED_DONE));

            // The turn ends, and later it is working on something else.
            c.execute(
                "UPDATE harness_sessions SET done_reported_at = datetime('now', '-30 seconds')",
                [],
            )?;
            set_seen(c, "hs-a", "done")?;
            set_seen(c, "hs-a", "working")?;
            assert_eq!(done_report(c, "hs-a")?, None);

            // One that never stops after reporting is not done.
            store_done_report(c, "hs-a", &DoneReport::default())?;
            c.execute(
                "UPDATE harness_sessions SET done_reported_at = datetime('now', '-11 minutes')",
                [],
            )?;
            set_seen(c, "hs-a", "working")?;
            assert_eq!(done_report(c, "hs-a")?, None);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn keeping_a_helper_ends_the_pings_and_the_close() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            begin(c, "hs-a")?;
            age(c, "hs-a", 700);
            mark_escalated(c, "hs-a")?;
            assert!(keep(c, "hs-a")?);
            assert!(wake_due_pings(c, &LIMITS)?.is_empty());
            assert!(due_close(c, &LIMITS)?.is_empty());
            assert!(!begin(c, "hs-a")?, "a kept helper is not settled again");
            let view = view(c, &get(c, "hs-a")?.unwrap(), &|| 600)?.unwrap();
            assert_eq!(view.state, SettleState::Kept);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn work_or_a_send_or_the_owner_taking_over_ends_the_settle() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for (id, how) in [("hs-send", 0), ("hs-working", 1), ("hs-owner", 2)] {
                driven_helper(c, id);
                begin(c, id)?;
                age(c, id, 31);
                match how {
                    0 => note_send(c, id, true, false)?,
                    1 => set_seen(c, id, "working")?,
                    _ => {
                        stop_drive(c, id, ACTOR_USER, "taking over")?;
                    }
                }
                assert!(wake_due_pings(c, &LIMITS)?.is_empty(), "{id}");
                assert!(due_close(c, &LIMITS)?.is_empty(), "{id}");
                assert!(view(c, &get(c, id)?.unwrap(), &|| 600)?.is_none(), "{id}");
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_guard_switching_drive_off_stops_the_pings_but_not_the_close() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            begin(c, "hs-a")?;
            stop_drive(c, "hs-a", ACTOR_GUARD, "Task is complete")?;
            age(c, "hs-a", 700);
            assert!(wake_due_pings(c, &LIMITS)?.is_empty());
            mark_escalated(c, "hs-a")?;
            assert_eq!(due_close(c, &LIMITS)?.len(), 1);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_helper_nobody_drives_is_never_settled() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            c.execute(
                "UPDATE harness_sessions SET drive = 0 WHERE id = 'hs-a'",
                [],
            )?;
            assert!(!begin(c, "hs-a")?);
            insert(
                c,
                &NewSession {
                    id: "hs-term",
                    harness: "agy",
                    label: "",
                    cwd: "/tmp",
                    mission_id: None,
                    placement: Placement {
                        host: "local",
                        agent_name: "hs-term",
                        workspace_id: "w",
                        pane_id: "w:p",
                    },
                    purpose: None,
                },
            )?;
            assert!(!begin(c, "hs-term")?, "no chat watches it");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn stopping_ends_the_clock_but_keeps_what_the_helper_reported() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            store_done_report(
                c,
                "hs-a",
                &DoneReport {
                    summary: "done".into(),
                    artifacts: vec!["A.md".into()],
                    ..Default::default()
                },
            )?;
            begin(c, "hs-a")?;
            set_status(c, "hs-a", STATUS_STOPPED)?;
            assert!(!any_settling(c)?);
            assert_eq!(
                done_report(c, "hs-a")?.unwrap().artifacts,
                vec!["A.md".to_string()]
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_helper_that_reported_done_and_went_idle_without_a_finished_turn_is_settled_after_the_grace()
     {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            driven_helper(c, "hs-a");
            store_done_report(c, "hs-a", &DoneReport { summary: "done".into(), artifacts: vec![], ..Default::default() })?;
            assert!(due_reported_done(c, 20)?.is_empty(), "inside the grace the host may still say finished");
            c.execute("UPDATE harness_sessions SET done_reported_at = datetime('now', '-25 seconds') WHERE id = 'hs-a'", [])?;
            assert_eq!(due_reported_done(c, 20)?, vec!["hs-a".to_string()]);
            assert_eq!(wake(c, "hs-a").as_deref(), Some(WAKE_REPORTED_DONE));
            claim_wake(c, "hs-a", WAKE_REPORTED_DONE)?;
            assert!(due_reported_done(c, 20)?.is_empty(), "already settling");
            Ok(())
        })
        .unwrap();
    }
}
