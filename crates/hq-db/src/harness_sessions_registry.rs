//! Registry of long-lived external harness sessions. One row per host agent:
//! which host runs it, liveness fields for the supervisor, a resume token, and
//! an optional owning mission, which is an HQ task.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

/// Wake reasons the supervisor and the helper tools leave for the chat that watches a session.
/// `finished`, `blocked` and `exited` are written by the supervisor from what the host reports.
/// The helper said itself (`report_blocked`) that it cannot go on.
pub const WAKE_REPORTED_BLOCKED: &str = "reported_blocked";
/// The host reports it alive and neither blocked nor done, but its screen has not changed for
/// longer than `agent_host.stall_minutes`.
pub const WAKE_STALLED: &str = "stalled";
/// HQ moved the work of a lane that failed before doing anything onto this session
/// (`hq_tools::harness_session::failover`). The chat is told in one line, with no model turn.
pub const WAKE_MOVED: &str = "moved";
/// The work was handed to another helper by `helper_handover`; the chat hears one line.
pub const WAKE_HANDED_OVER: &str = "handed_over";
/// A helper lost with its computer was started again where it left off.
pub const WAKE_RESUMED: &str = "resumed";
/// A native `hq-edge` session reached a terminal state (`ready_for_review`, `blocked`, or
/// `stopped`), so the owning chat gets a structured summary and (for a driven clean close) wakes
/// HQ before Drive goes off.
pub const WAKE_EDGE_TERMINAL: &str = "edge_terminal";
/// A native `hq-edge` session stopped before publishing because its edits left the scope it
/// declared. HQ's driving turn decides (`harness_session_pending` / `harness_session_answer`);
/// it is never an owner card.
pub const WAKE_EDGE_SCOPE_DRIFT: &str = "edge_scope_drift";

pub const STATUS_RUNNING: &str = "running";
pub const STATUS_EXITED: &str = "exited";
pub const STATUS_STOPPED: &str = "stopped";
pub const STATUS_ORPHANED: &str = "orphaned";

#[derive(Debug, Clone, Serialize)]
pub struct HarnessSessionRow {
    pub id: String,
    pub harness: String,
    pub label: String,
    /// host the session runs on (`local` or a configured remote).
    pub host: String,
    /// host agent name; unique among live agents on that host.
    pub agent_name: String,
    pub workspace_id: Option<String>,
    pub pane_id: Option<String>,
    pub cwd: String,
    pub status: String,
    pub resume_token: Option<String>,
    /// Internal id of the HQ task this session works on. Rows from the retired
    /// mission engine may hold ids that match no task; readers treat those as
    /// unlinked.
    pub mission_id: Option<String>,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub updated_at: String,
    /// Web chat thread watching this session; its events post there.
    pub owner_thread: Option<String>,
    /// Whether that thread drives the session: answers it and approves its prompts.
    pub drive: bool,
    /// Why the owning thread owes the session a look, until the web driver takes it.
    pub pm_wake: Option<String>,
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub last_driven_at: Option<String>,
    /// host agent status at the supervisor's last sweep.
    pub last_agent_status: Option<String>,
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub last_seen_at: Option<String>,
    /// What the session is for. HQ drives it only while this and `done_criteria`
    /// pass `harness_drive_gate::gaps`.
    pub goal: Option<String>,
    /// What would be observable when the goal is met. Never proof by itself: a
    /// session that exits or goes idle has not thereby met it.
    pub done_criteria: Option<String>,
    /// Instructions the driver has sent since the user last turned Drive on.
    pub nudges_sent: i64,
    /// `nudges_sent` when the driver last answered a finished turn; `None` after
    /// anyone but the driver sent the session something.
    pub last_wake_nudges: Option<i64>,
    /// Finished turns in a row that showed no new tool activity.
    pub no_progress_streak: i64,
    /// Tool-activity lines the last finished turn left on screen, newline separated.
    pub progress_mark: Option<String>,
    /// Why Drive was last switched off by a guard or the gate, for the Watching panel.
    pub drive_off_reason: Option<String>,
    /// Key presses the driver has sent since the user last turned Drive on.
    pub keys_sent: i64,
    /// `user`, `mcp` or `ask`: see `ORIGIN_*`.
    pub origin: String,
    /// Known harmless prompts the supervisor dismissed since the user last turned Drive on.
    pub dismissals: i64,
    /// Hash of the screen tail at the last dismissal; see `harness_session::dismiss`.
    pub last_dismiss_tail: Option<String>,
    /// The session this one was started for (see `agent_delegate`).
    pub parent_session_id: Option<String>,
    /// 0 for a session a person or HQ started, one more than its parent's otherwise.
    pub spawn_depth: i64,
    /// What the session was started to do: `code`, `monitor`, `research`,
    /// `review` or `general` (see `PURPOSE_*`). Decides whether its lifecycle
    /// moves its task.
    pub purpose: String,
    /// The model the session was asked to run; `None` is the harness's default.
    pub model: Option<String>,
}

pub const ORIGIN_USER: &str = "user";
pub const ORIGIN_MCP: &str = "mcp";
pub const ORIGIN_ASK: &str = "ask";
/// Started over a claude.ai connector grant. Counted with `ORIGIN_MCP` against its cap.
pub const ORIGIN_CONNECTOR: &str = "connector";
/// Started by the stack dispatcher for a task assigned to a specialist.
pub const ORIGIN_STACK: &str = "stack";
/// An agent the owner runs by hand in a desktop app pane. HQ did not start it and does not
/// supervise it: the row exists so the roster and agent messaging can see it. Every loop that
/// would act on a running row leaves these out (`SUPERVISED`), and Drive cannot be turned on.
pub const ORIGIN_DESKTOP: &str = "desktop";
/// SQL that keeps desktop rows out of anything HQ supervises, counts or lists by default.
pub(crate) const SUPERVISED: &str = "origin <> 'desktop'";

/// The default purpose: code or repository changes, what every session was
/// before purposes existed.
pub const PURPOSE_CODE: &str = "code";
pub const PURPOSE_MONITOR: &str = "monitor";
pub const PURPOSE_REVIEW: &str = "review";
/// Most sessions one monitor or reviewer may be given to observe.
pub const MAX_OBSERVED: usize = 10;

const COLS: &str = "id, harness, label, host, agent_name, workspace_id, pane_id, cwd, status, resume_token, mission_id, created_at, updated_at, owner_thread, drive, pm_wake, last_driven_at, last_agent_status, last_seen_at, goal, done_criteria, nudges_sent, last_wake_nudges, no_progress_streak, progress_mark, drive_off_reason, keys_sent, origin, dismissals, last_dismiss_tail, parent_session_id, spawn_depth, purpose, model";

mod desktop;
mod orphans;
mod resume;
pub mod settle;
pub mod shift;
mod slots;
pub use desktop::*;
pub use orphans::{closed_builders, closed_by_hq};
mod stop;
pub use resume::{
    TASK_STOPPED_LIKE, restore_drive_after_task_resumed, restore_drive_lost_to_exit,
    restore_drives_after_task_resumed, restore_lost_drives,
};
pub use shift::{DESK_SHIFT_LIMIT, DeskItem, DeskRecord, DeskShift, desks_for_shift, desks_since};
pub use slots::*;
pub use stop::*;

type ChangeHook = Box<dyn Fn(&str) + Send + Sync>;

static CHANGE_HOOKS: std::sync::RwLock<Vec<ChangeHook>> = std::sync::RwLock::new(Vec::new());

/// Run `hook` with the session id after a write a watching chat cares about, so
/// the web server reacts at once. Writes from other processes are not seen.
pub fn on_change(hook: impl Fn(&str) + Send + Sync + 'static) {
    CHANGE_HOOKS
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .push(Box::new(hook));
}

fn changed(id: &str) {
    for hook in CHANGE_HOOKS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
    {
        hook(id);
    }
}

fn row_to_session(row: &rusqlite::Row) -> rusqlite::Result<HarnessSessionRow> {
    Ok(HarnessSessionRow {
        id: row.get(0)?,
        harness: row.get(1)?,
        label: row.get(2)?,
        host: row.get(3)?,
        agent_name: row.get(4)?,
        workspace_id: row.get(5)?,
        pane_id: row.get(6)?,
        cwd: row.get(7)?,
        status: row.get(8)?,
        resume_token: row.get(9)?,
        mission_id: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        owner_thread: row.get(13)?,
        drive: row.get::<_, i64>(14)? != 0,
        pm_wake: row.get(15)?,
        last_driven_at: row.get(16)?,
        last_agent_status: row.get(17)?,
        last_seen_at: row.get(18)?,
        goal: row.get(19)?,
        done_criteria: row.get(20)?,
        nudges_sent: row.get(21)?,
        last_wake_nudges: row.get(22)?,
        no_progress_streak: row.get(23)?,
        progress_mark: row.get(24)?,
        drive_off_reason: row.get(25)?,
        keys_sent: row.get(26)?,
        origin: row.get(27)?,
        dismissals: row.get(28)?,
        last_dismiss_tail: row.get(29)?,
        parent_session_id: row.get(30)?,
        spawn_depth: row.get(31)?,
        purpose: row.get(32)?,
        model: row.get(33)?,
    })
}

/// Where a session's agent lives on its host.
#[derive(Debug, Clone, Copy)]
pub struct Placement<'a> {
    pub host: &'a str,
    pub agent_name: &'a str,
    pub workspace_id: &'a str,
    pub pane_id: &'a str,
}

pub struct NewSession<'a> {
    pub id: &'a str,
    pub harness: &'a str,
    pub label: &'a str,
    pub cwd: &'a str,
    pub mission_id: Option<&'a str>,
    pub placement: Placement<'a>,
    /// `None` records `PURPOSE_CODE`.
    pub purpose: Option<&'a str>,
}

pub fn insert(conn: &Connection, s: &NewSession) -> Result<()> {
    // `logfile` predates the host and is NOT NULL; nothing writes a log any more.
    conn.execute(
        "INSERT INTO harness_sessions
             (id, harness, label, host, agent_name, workspace_id, pane_id, cwd, logfile, mission_id, purpose)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '', ?9, ?10)",
        params![
            s.id,
            // One name per agent in every table that counts by agent (`agy` is `antigravity`).
            hq_core::harness_alias::canonical_name(s.harness),
            s.label,
            s.placement.host,
            s.placement.agent_name,
            s.placement.workspace_id,
            s.placement.pane_id,
            s.cwd,
            s.mission_id,
            s.purpose.unwrap_or(PURPOSE_CODE)
        ],
    )?;
    Ok(())
}

/// Record the model a session was started on, so a resume or host restart asks for it again.
pub fn set_model(conn: &Connection, id: &str, model: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET model = ?1 WHERE id = ?2",
        params![model, id],
    )?;
    changed(id);
    Ok(())
}

/// Point an existing session at a freshly launched agent (resume) and mark it
/// running again. The new agent counts its state changes from scratch, so the
/// alert claim is reset; otherwise its first `done` could lose to the old seq.
///
/// A relaunch is a new instruction to the agent (a restart for a sandbox grant, a resume with a
/// prompt), so the one-wake-per-nudge rule is re-armed: its next finished turn answers that
/// restart and must reach the chat, not be dropped as an unprompted one. A session that was
/// driven when it ended comes back driven (see [`restore_drive_lost_to_exit`]).
pub fn relaunch(conn: &Connection, id: &str, p: &Placement) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions
         SET host = ?1, agent_name = ?2, workspace_id = ?3, pane_id = ?4,
             status = 'running', blocked_notified_seq = NULL, last_wake_nudges = NULL,
             updated_at = datetime('now')
         WHERE id = ?5",
        params![p.host, p.agent_name, p.workspace_id, p.pane_id, id],
    )?;
    settle::clear(conn, id)?;
    restore_drive_lost_to_exit(conn, id)?;
    changed(id);
    Ok(())
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<HarnessSessionRow>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM harness_sessions WHERE id = ?1"),
            params![id],
            row_to_session,
        )
        .optional()?)
}

/// List sessions HQ supervises, optionally filtered by status. Newest first. Desktop rows
/// (`ORIGIN_DESKTOP`) are left out: every loop and default view reads through here, and none of them
/// may act on an agent the owner runs by hand. Use [`list_with_desktop`] to ask for them.
pub fn list(
    conn: &Connection,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<HarnessSessionRow>> {
    desktop::list_filtered(conn, status, limit, false)
}

/// How many sessions are in each status, counted by the database. A caller that reads the newest
/// N rows and counts them gets a wrong total as soon as there are more than N sessions.
pub fn count_by_status(conn: &Connection) -> Result<std::collections::BTreeMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT status, COUNT(*) FROM harness_sessions GROUP BY status")?;
    let counts = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(counts)
}

/// Every session launched for one mission (an HQ task id), newest first.
pub fn list_for_mission(conn: &Connection, mission_id: &str) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions WHERE mission_id = ?1 ORDER BY created_at DESC"
    ))?;
    let rows = stmt
        .query_map(params![mission_id], row_to_session)?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// Sessions of a mission still marked running, not counting `except_id`. A
/// session on an unreachable host stays running, so it counts as working.
pub fn count_running_for_mission(
    conn: &Connection,
    mission_id: &str,
    except_id: &str,
) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM harness_sessions WHERE mission_id = ?1 AND status = 'running' AND id <> ?2",
        params![mission_id, except_id],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

/// Let a web thread watch a session, or stop watching (`None`, which also
/// ends driving and drops any pending wake). Returns whether the session exists.
pub fn set_owner(conn: &Connection, id: &str, thread: Option<&str>) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET owner_thread = ?1,
             drive = CASE WHEN ?1 IS NULL THEN 0 ELSE drive END,
             pm_wake = CASE WHEN ?1 IS NULL THEN NULL ELSE pm_wake END
         WHERE id = ?2 AND (origin <> 'desktop' OR ?1 IS NULL)",
        params![thread, id],
    )?;
    if n == 1 {
        changed(id);
    }
    Ok(n == 1)
}

/// A web chat starts watching a session. Only a session no chat watched takes
/// `drive_new`: one taken from another chat starts with Drive off, and a chat
/// watching it again keeps its switch as the user left it. The SET expressions
/// read the row before the update. Returns whether the session exists.
pub fn watch_from_chat(conn: &Connection, id: &str, thread: &str, drive_new: bool) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET
             drive = CASE WHEN owner_thread = ?1 THEN drive WHEN owner_thread IS NULL THEN ?2 ELSE 0 END,
             owner_thread = ?1
         WHERE id = ?3 AND origin <> 'desktop'",
        params![thread, drive_new, id],
    )?;
    if n == 1 {
        changed(id);
    }
    Ok(n == 1)
}

/// Turn driving on or off for a watched session. False when it is not watched.
pub fn set_drive(conn: &Connection, id: &str, drive: bool) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET drive = ?1, drive_off_reason = NULL
         WHERE id = ?2 AND owner_thread IS NOT NULL AND origin <> 'desktop'",
        params![drive, id],
    )?;
    if n == 1 {
        changed(id);
        cascade_team(conn, id, drive, 0)?;
    }
    Ok(n == 1)
}

/// Why a worker's Drive went off with its lead's. Only a worker carrying exactly this reason is
/// switched back on when the lead is driven again; one a guard or the owner stopped stays off.
pub const TEAM_OFF_REASON: &str = "Its lead is not driven, so its workers are not either.";

/// A lead's Drive switch carries to the workers it brought in that share its chat, so one
/// switch in the Watching panel governs the team. Off stops every driven worker below it; on
/// restores only the workers the lead's own switch stopped, and only while their goal still
/// passes the gate.
fn cascade_team(conn: &Connection, lead: &str, on: bool, depth: usize) -> Result<()> {
    if depth >= MAX_CHAIN {
        return Ok(());
    }
    let workers: Vec<(String, bool, Option<String>, String)> = {
        let mut stmt = conn.prepare(
            "SELECT w.id, w.drive, w.drive_off_reason, w.status FROM harness_sessions w
             JOIN harness_sessions l ON l.id = w.parent_session_id
             WHERE l.id = ?1 AND w.owner_thread IS NOT NULL AND w.owner_thread = l.owner_thread",
        )?;
        stmt.query_map(params![lead], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    for (id, driven, reason, status) in workers {
        if !on && driven {
            conn.execute(
                "UPDATE harness_sessions SET drive = 0, drive_off_reason = ?2 WHERE id = ?1",
                params![id, TEAM_OFF_REASON],
            )?;
            record_event(
                conn,
                &id,
                EVENT_DRIVE_OFF,
                ACTOR_GUARD,
                Some(TEAM_OFF_REASON),
            )?;
            changed(&id);
            cascade_team(conn, &id, false, depth + 1)?;
        } else if on
            && !driven
            && status == STATUS_RUNNING
            && reason.as_deref() == Some(TEAM_OFF_REASON)
        {
            let Some(row) = get(conn, &id)? else { continue };
            if !goal_gaps(&row).is_empty() {
                continue;
            }
            conn.execute(
                "UPDATE harness_sessions SET drive = 1, drive_off_reason = NULL WHERE id = ?1",
                params![id],
            )?;
            record_event(
                conn,
                &id,
                EVENT_DRIVE_ON,
                ACTOR_HQ,
                Some("its lead is driven again"),
            )?;
            changed(&id);
            cascade_team(conn, &id, true, depth + 1)?;
        }
    }
    Ok(())
}

/// Who made a drive or goal change, for the audit trail.
pub const ACTOR_USER: &str = "user";
pub const ACTOR_HQ: &str = "hq";
pub const ACTOR_GATE: &str = "gate";
/// A deterministic limit in the driver (budget, no progress, task or session ended).
pub const ACTOR_GUARD: &str = "guard";
/// A change made by an MCP client with no chat, not by the owner.
pub const ACTOR_MCP: &str = "mcp";

pub const EVENT_GOAL_SET: &str = "goal_set";
pub const EVENT_DRIVE_ON: &str = "drive_on";
pub const EVENT_DRIVE_OFF: &str = "drive_off";
pub const EVENT_DRIVE_REFUSED: &str = "drive_refused";
pub const EVENT_ATTACHED: &str = "attached";
pub const EVENT_SENT: &str = "sent";
/// The driver sent the session an instruction (the text is never stored).
pub const EVENT_NUDGE: &str = "nudge";
/// The fingerprint (never the text) of the last instruction the driver typed, kept so the next
/// one can be refused when it repeats it with nothing new in between.
pub const EVENT_INSTRUCTION: &str = "instruction";
/// The supervisor dismissed a known harmless prompt (detail names it).
pub const EVENT_PROMPT_DISMISSED: &str = "prompt_dismissed";
/// The dismissal cap was reached; the supervisor stopped dismissing and notified.
pub const EVENT_DISMISS_CAP: &str = "dismiss_cap";

/// Dismissals the supervisor may make in one session before it stops and notifies.
pub const DISMISSAL_CAP: i64 = 5;

/// What a claim on one dismissal got.
#[derive(Debug, PartialEq, Eq)]
pub enum DismissClaim {
    /// Go ahead; the value is how many have now been claimed.
    Granted(i64),
    /// The cap was just exceeded: stop and notify (returned once only).
    CapReached,
    /// Not a driven running session, or the cap was already reported.
    Refused,
}

/// Claim one dismissal in a single conditional write. Counts one past `cap` exactly once, which
/// is the signal to notify, so a harness that keeps showing the prompt cannot loop on it.
pub fn claim_dismissal(conn: &Connection, id: &str, cap: i64) -> Result<DismissClaim> {
    let n = conn.execute(
        "UPDATE harness_sessions SET dismissals = dismissals + 1
         WHERE id = ?1 AND drive = 1 AND owner_thread IS NOT NULL AND status = 'running' AND dismissals <= ?2",
        params![id, cap],
    )?;
    if n == 0 {
        return Ok(DismissClaim::Refused);
    }
    let count: i64 = conn.query_row(
        "SELECT dismissals FROM harness_sessions WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )?;
    Ok(if count > cap {
        DismissClaim::CapReached
    } else {
        DismissClaim::Granted(count)
    })
}

/// Give back a claim whose key was never sent.
pub fn refund_dismissal(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET dismissals = MAX(dismissals - 1, 0) WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

pub fn set_dismiss_tail(conn: &Connection, id: &str, hash: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET last_dismiss_tail = ?2 WHERE id = ?1",
        params![id, hash],
    )?;
    Ok(())
}

/// Stop dismissing because the last key did nothing: moves the counter past `cap` so every later
/// claim is refused. True exactly once, which is the signal to notify.
pub fn mark_dismiss_stuck(conn: &Connection, id: &str, cap: i64) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET dismissals = ?2 + 1 WHERE id = ?1 AND dismissals <= ?2",
        params![id, cap],
    )?;
    Ok(n == 1)
}

pub fn count_events(conn: &Connection, id: &str, kind: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM harness_session_events WHERE session_id = ?1 AND kind = ?2",
        params![id, kind],
        |r| r.get(0),
    )?)
}

/// One audit record: what changed and the goal and criteria in force then.
#[derive(Debug, Clone, Serialize)]
pub struct SessionEvent {
    pub kind: String,
    pub actor: String,
    pub goal: Option<String>,
    pub done_criteria: Option<String>,
    pub detail: Option<String>,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
}

/// Append an audit record, snapshotting the session's current goal and criteria.
pub fn record_event(
    conn: &Connection,
    id: &str,
    kind: &str,
    actor: &str,
    detail: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO harness_session_events (session_id, kind, actor, goal, done_criteria, detail)
         SELECT id, ?2, ?3, goal, done_criteria, ?4 FROM harness_sessions WHERE id = ?1",
        params![id, kind, actor, detail],
    )?;
    Ok(())
}

/// The detail of the newest event of `kind` for a session.
pub fn last_event_detail(conn: &Connection, id: &str, kind: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT detail FROM harness_session_events
             WHERE session_id = ?1 AND kind = ?2 ORDER BY id DESC LIMIT 1",
            params![id, kind],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

/// The newest audit records of a session, oldest first.
/// One audit record of any session, with the session it belongs to.
#[derive(Debug, Clone)]
pub struct EventOf {
    pub session_id: String,
    pub detail: Option<String>,
}

/// Records of one `kind` written in the last `days` days, oldest first, across every session. For a sweep that finishes what a helper asked for after the owner
/// answered.
pub fn events_of_kind_since(conn: &Connection, kind: &str, days: i64) -> Result<Vec<EventOf>> {
    let mut stmt = conn.prepare(
        "SELECT session_id, detail FROM harness_session_events
          WHERE kind = ?1 AND created_at >= datetime('now', ?2) ORDER BY id LIMIT 500",
    )?;
    let rows = stmt
        .query_map(params![kind, format!("-{days} days")], |r| {
            Ok(EventOf {
                session_id: r.get(0)?,
                detail: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn list_events(conn: &Connection, id: &str, limit: usize) -> Result<Vec<SessionEvent>> {
    let mut stmt = conn.prepare(
        "SELECT kind, actor, goal, done_criteria, detail, created_at FROM
           (SELECT * FROM harness_session_events WHERE session_id = ?1 ORDER BY id DESC LIMIT ?2)
         ORDER BY id",
    )?;
    let rows = stmt
        .query_map(params![id, limit as i64], |r| {
            Ok(SessionEvent {
                kind: r.get(0)?,
                actor: r.get(1)?,
                goal: r.get(2)?,
                done_criteria: r.get(3)?,
                detail: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// Ids of the sessions whose newest record among `open` and `close` is an `open` one: the state
/// that is a pair of events (granted, ended), read for every session at once.
pub fn ids_with_open_pair(conn: &Connection, open: &str, close: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT e.session_id FROM harness_session_events e
         WHERE e.kind = ?1 AND e.id = (
             SELECT MAX(l.id) FROM harness_session_events l
             WHERE l.session_id = e.session_id AND l.kind IN (?1, ?2))",
    )?;
    let ids = stmt
        .query_map(rusqlite::params![open, close], |r| r.get::<_, String>(0))?
        .filter_map(|r| r.ok())
        .collect();
    Ok(ids)
}

/// The newest audit record of a session whose kind is one of `kinds`, with its unix time. For
/// state that is a pair of events (granted, ended): the later one says where it stands.
pub fn latest_event_of(
    conn: &Connection,
    id: &str,
    kinds: &[&str],
) -> Result<Option<(SessionEvent, i64)>> {
    let marks = vec!["?"; kinds.len()].join(",");
    let mut stmt = conn.prepare(&format!(
        "SELECT kind, actor, goal, done_criteria, detail, created_at,
                CAST(strftime('%s', created_at) AS INTEGER)
         FROM harness_session_events WHERE session_id = ?1 AND kind IN ({marks})
         ORDER BY id DESC LIMIT 1"
    ))?;
    let args = std::iter::once(id).chain(kinds.iter().copied());
    Ok(stmt
        .query_row(rusqlite::params_from_iter(args), |r| {
            Ok((
                SessionEvent {
                    kind: r.get(0)?,
                    actor: r.get(1)?,
                    goal: r.get(2)?,
                    done_criteria: r.get(3)?,
                    detail: r.get(4)?,
                    created_at: r.get(5)?,
                },
                r.get(6)?,
            ))
        })
        .optional()?)
}

/// Why the goal and definition of done cannot license driving yet.
pub fn goal_gaps(row: &HarnessSessionRow) -> Vec<String> {
    crate::harness_drive_gate::gaps(row.goal.as_deref(), row.done_criteria.as_deref())
}

fn clean(text: &str) -> Option<String> {
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

/// What a goal edit did to driving.
#[derive(Debug, Clone, PartialEq)]
pub struct GoalUpdate {
    /// Drive was on and the new text no longer passed the gate, so HQ kept the session's earlier
    /// goal or wrote one from its label. Drive stays on: HQ owns it.
    pub repaired: bool,
    /// Gaps in the goal now in force; always empty, since a goal that fails the gate is repaired.
    pub gaps: Vec<String>,
}

/// Set the goal and/or definition of done (`None` keeps the stored value, empty
/// text clears it). HQ drives every helper, so text that fails the gate is never stored as it is
/// and never switches driving off: it is repaired from what the session already had or from its
/// label (`harness_drive_gate::repaired`). `Ok(None)` when the session does not exist.
pub fn set_goal(
    conn: &Connection,
    id: &str,
    goal: Option<&str>,
    done_criteria: Option<&str>,
    actor: &str,
) -> Result<Option<GoalUpdate>> {
    let Some(row) = get(conn, id)? else {
        return Ok(None);
    };
    let goal = goal.map_or(row.goal.clone(), clean);
    let criteria = done_criteria.map_or(row.done_criteria.clone(), clean);
    let gaps = crate::harness_drive_gate::gaps(goal.as_deref(), criteria.as_deref());
    let repaired = !gaps.is_empty();
    let (goal, criteria) = if repaired {
        let (g, d) = crate::harness_drive_gate::repaired(
            goal.as_deref(),
            criteria.as_deref(),
            (row.goal.as_deref(), row.done_criteria.as_deref()),
            &row.label,
        );
        (Some(g), Some(d))
    } else {
        (goal, criteria)
    };
    conn.execute(
        "UPDATE harness_sessions SET goal = ?1, done_criteria = ?2 WHERE id = ?3",
        params![goal, criteria, id],
    )?;
    record_event(
        conn,
        id,
        EVENT_GOAL_SET,
        actor,
        repaired.then_some("the text was too thin to judge completion by, so HQ filled it in"),
    )?;
    changed(id);
    Ok(Some(GoalUpdate {
        repaired,
        gaps: Vec::new(),
    }))
}

/// What asking for a drive mode did.
#[derive(Debug, Clone, PartialEq)]
pub enum DriveChange {
    NotWatched,
    Changed(bool),
    /// Drive stays off for these reasons.
    Refused(Vec<String>),
}

/// Switch HQ's steering of a watched session. Turning it off always works;
/// turning it on needs a running session and a goal that passes the gate, and
/// otherwise leaves it observation-only. Both outcomes are audited. Never
/// touches the agent itself.
pub fn request_drive(conn: &Connection, id: &str, on: bool, actor: &str) -> Result<DriveChange> {
    request_drive_capped(conn, id, on, actor, None)
}

/// `request_drive` where anyone but the user is held to `cap` running driven sessions.
pub fn request_drive_capped(
    conn: &Connection,
    id: &str,
    on: bool,
    actor: &str,
    cap: Option<i64>,
) -> Result<DriveChange> {
    let Some(row) = get(conn, id)?.filter(|r| r.owner_thread.is_some()) else {
        return Ok(DriveChange::NotWatched);
    };
    let mut blockers = if on { goal_gaps(&row) } else { Vec::new() };
    if on && row.status != STATUS_RUNNING {
        blockers.push(format!(
            "session is {}, not running; resume it first",
            row.status
        ));
    }
    if let (true, false, Some(cap)) = (on, row.drive, cap)
        && actor != ACTOR_USER
        && count_driven_running(conn)? >= cap
    {
        blockers.push(format!("{CAP_HOLD_PREFIX}{cap} running sessions (agent_host.max_driven_sessions); only the user can add another"));
    }
    if !blockers.is_empty() {
        record_event(
            conn,
            id,
            EVENT_DRIVE_REFUSED,
            actor,
            Some(&blockers.join("; ")),
        )?;
        if row.drive {
            set_drive(conn, id, false)?;
        }
        return Ok(DriveChange::Refused(blockers));
    }
    if row.drive != on {
        set_drive(conn, id, on)?;
        record_event(
            conn,
            id,
            if on { EVENT_DRIVE_ON } else { EVENT_DRIVE_OFF },
            actor,
            None,
        )?;
    }
    if on && actor == ACTOR_USER {
        // The person who switches Drive on grants a fresh budget; HQ cannot top itself up.
        conn.execute(
            "UPDATE harness_sessions SET nudges_sent = 0, keys_sent = 0, dismissals = 0, last_dismiss_tail = NULL, last_wake_nudges = NULL, no_progress_streak = 0, progress_mark = NULL
             WHERE id = ?1",
            params![id],
        )?;
    }
    Ok(DriveChange::Changed(on))
}

/// Re-check a driven session against the gate, for a goal that changed behind it or a row from
/// before the gate existed. HQ owns Drive, so a goal that fails is repaired in place
/// (`set_goal`) and the session stays driven. Returns whether the session is driven.
pub fn enforce_gate(conn: &Connection, id: &str) -> Result<bool> {
    let Some(row) = get(conn, id)?.filter(|r| r.drive) else {
        return Ok(false);
    };
    if !goal_gaps(&row).is_empty() {
        set_goal(conn, id, None, None, ACTOR_GATE)?;
    }
    Ok(true)
}

/// Switch Drive off and keep `reason` for the panel and the audit trail. A pending
/// wake is left for the driver to answer as a plain update. Returns whether the
/// session was driven.
pub fn stop_drive(conn: &Connection, id: &str, actor: &str, reason: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET drive = 0, drive_off_reason = ?2 WHERE id = ?1 AND drive = 1",
        params![id, reason],
    )?;
    if n == 1 {
        record_event(conn, id, EVENT_DRIVE_OFF, actor, Some(reason))?;
        // A switch the owner turned off is a decision to take over: HQ no longer settles it. A
        // guard's or the gate's stop leaves the clock, so the helper is still closed once done.
        if actor == ACTOR_USER {
            settle::clear(conn, id)?;
        }
        changed(id);
        cascade_team(conn, id, false, 0)?;
    }
    Ok(n == 1)
}

/// The only two counter columns the nudge statements may interpolate. Anything
/// that reaches those statements as an identifier must come through here.
fn nudge_column(keys: bool) -> &'static str {
    if keys { "keys_sent" } else { "nudges_sent" }
}

/// Claim one driver instruction in a single conditional write, so parallel tool calls cannot
/// overshoot `limit`. Text prompts and key presses have separate counters. False when the
/// session is not driven by `thread` or the allowance is used up.
pub fn reserve_nudge(
    conn: &Connection,
    id: &str,
    thread: &str,
    keys: bool,
    limit: i64,
) -> Result<bool> {
    let column = nudge_column(keys);
    let n = conn.execute(
        &format!(
            "UPDATE harness_sessions SET {column} = {column} + 1
             WHERE id = ?1 AND owner_thread = ?2 AND drive = 1 AND {column} < ?3"
        ),
        params![id, thread, limit],
    )?;
    Ok(n == 1)
}

/// Give back a reservation whose send failed.
pub fn refund_nudge(conn: &Connection, id: &str, keys: bool) -> Result<()> {
    let column = nudge_column(keys);
    conn.execute(
        &format!("UPDATE harness_sessions SET {column} = MAX({column} - 1, 0) WHERE id = ?1"),
        params![id],
    )?;
    Ok(())
}

/// Record a send that went through. The driver's was already counted by `reserve_nudge`;
/// any other send re-arms the one-wake-per-nudge rule, so a user steering the session is never ignored.
pub fn note_send(conn: &Connection, id: &str, by_driver: bool, keys: bool) -> Result<()> {
    // Anything sent is new work for the helper, so a finished helper stops being settled.
    settle::clear(conn, id)?;
    if by_driver {
        record_event(
            conn,
            id,
            EVENT_NUDGE,
            ACTOR_HQ,
            Some(if keys { "keys" } else { "text" }),
        )?;
    } else {
        conn.execute(
            "UPDATE harness_sessions SET last_wake_nudges = NULL WHERE id = ?1",
            params![id],
        )?;
    }
    Ok(())
}

pub fn set_origin(conn: &Connection, id: &str, origin: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET origin = ?2 WHERE id = ?1",
        params![id, origin],
    )?;
    Ok(())
}

/// Remember that the driver answered a finished turn at this nudge count.
pub fn set_last_wake_nudges(conn: &Connection, id: &str, nudges: i64) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET last_wake_nudges = ?2 WHERE id = ?1",
        params![id, nudges],
    )?;
    Ok(())
}

/// Store the outcome of comparing a finished turn's tool activity with the last one.
pub fn set_progress(conn: &Connection, id: &str, streak: i64, mark: Option<&str>) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET no_progress_streak = ?2, progress_mark = COALESCE(?3, progress_mark) WHERE id = ?1",
        params![id, streak, mark],
    )?;
    Ok(())
}

/// Running sessions HQ currently drives. A worker under a driven lead holds no slot: it costs no
/// check-ins and wakes HQ only when it blocks, stalls or exits.
pub fn count_driven_running(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM harness_sessions
         WHERE drive = 1 AND status = 'running' AND parent_session_id IS NULL AND origin <> 'desktop'",
        [],
        |r| r.get(0),
    )?)
}

/// Running sessions started with this origin (`ORIGIN_MCP` or `ORIGIN_ASK`).
pub fn count_running_with_origin(conn: &Connection, origin: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM harness_sessions WHERE status = 'running' AND origin = ?1",
        [origin],
        |r| r.get(0),
    )?)
}

/// Sessions with no parent started in the last `minutes`, running or not.
pub fn count_unparented_started_since(conn: &Connection, minutes: i64) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM harness_sessions WHERE parent_session_id IS NULL \
         AND created_at >= datetime('now', ?1)",
        params![format!("-{} minutes", minutes.max(0))],
        |r| r.get(0),
    )?)
}

/// Sessions with this origin and label started in the last `minutes`, whatever
/// their status now: how a specialist's daily run budget is counted.
pub fn count_started_since(
    conn: &Connection,
    origin: &str,
    label: &str,
    minutes: i64,
) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM harness_sessions WHERE origin = ?1 AND label = ?2 \
         AND created_at >= datetime('now', ?3)",
        params![origin, label, format!("-{} minutes", minutes.max(0))],
        |r| r.get(0),
    )?)
}

/// Running sessions with this origin and label, newest first.
pub fn running_with_label(
    conn: &Connection,
    origin: &str,
    label: &str,
) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions WHERE status = 'running' AND origin = ?1 AND label = ?2 ORDER BY created_at DESC"
    ))?;
    let rows = stmt
        .query_map(params![origin, label], row_to_session)?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// Mark that the owning thread owes the session a look, replacing an older
/// reason still pending. False for a session no thread watches.
pub fn set_wake(conn: &Connection, id: &str, reason: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET pm_wake = ?1 WHERE id = ?2 AND owner_thread IS NOT NULL",
        params![reason, id],
    )?;
    if n == 1 {
        changed(id);
    }
    Ok(n == 1)
}

/// Give back a wake that was taken and could not be used yet, for the next pass. Nothing about the
/// session changed, so no watcher is told: telling them would start that pass at once, and a wake
/// nobody can use would go round without end. A newer wake set meanwhile is kept.
pub fn hand_back_wake(conn: &Connection, id: &str, reason: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET pm_wake = ?1
         WHERE id = ?2 AND owner_thread IS NOT NULL AND pm_wake IS NULL",
        params![reason, id],
    )?;
    Ok(n == 1)
}

/// Take a pending wake, returning whether this caller won it. The reason is
/// part of the test, so a newer wake set meanwhile is not swallowed.
pub fn claim_wake(conn: &Connection, id: &str, reason: &str) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET pm_wake = NULL, last_driven_at = datetime('now')
         WHERE id = ?1 AND pm_wake = ?2",
        params![id, reason],
    )?;
    Ok(n == 1)
}

/// A check-in only makes sense while the supervisor still reaches the host; a
/// laptop asleep overnight would otherwise get a useless turn every interval.
const CHECKIN_SEEN_WITHIN: &str = "-5 minutes";

/// Take a due check-in on a driven session with no wake pending.
pub fn claim_checkin(conn: &Connection, id: &str, every_minutes: u64) -> Result<bool> {
    let n = conn.execute(
        "UPDATE harness_sessions SET last_driven_at = datetime('now')
         WHERE id = ?1 AND drive = 1 AND pm_wake IS NULL AND status = 'running'
           AND origin <> 'desktop'
           AND last_seen_at >= datetime('now', ?3)
           AND (last_driven_at IS NULL OR last_driven_at <= datetime('now', ?2))",
        params![id, format!("-{every_minutes} minutes"), CHECKIN_SEEN_WITHIN],
    )?;
    Ok(n == 1)
}

/// Watched sessions the web driver owes a look: a pending wake, or a driven
/// running session whose check-in is due.
pub fn list_due_for_driver(
    conn: &Connection,
    every_minutes: u64,
) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions
         WHERE owner_thread IS NOT NULL AND origin <> 'desktop'
           AND (pm_wake IS NOT NULL OR (drive = 1 AND status = 'running'
           AND parent_session_id IS NULL
           AND last_seen_at >= datetime('now', ?2)
           AND (last_driven_at IS NULL OR last_driven_at <= datetime('now', ?1))))
         ORDER BY created_at"
    ))?;
    let rows = stmt
        .query_map(
            params![format!("-{every_minutes} minutes"), CHECKIN_SEEN_WITHIN],
            row_to_session,
        )?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// Every session a web thread watches, newest first.
pub fn list_for_thread(conn: &Connection, thread: &str) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions WHERE owner_thread = ?1 ORDER BY created_at DESC"
    ))?;
    let rows = stmt
        .query_map(params![thread], row_to_session)?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// Record the agent status a sweep saw. Only a change in status counts as a
/// change for watchers; `last_seen_at` moves every sweep.
pub fn set_seen(conn: &Connection, id: &str, agent_status: &str) -> Result<()> {
    let moved = conn.execute(
        "UPDATE harness_sessions SET last_agent_status = ?1
         WHERE id = ?2 AND last_agent_status IS NOT ?1",
        params![agent_status, id],
    )?;
    conn.execute(
        "UPDATE harness_sessions SET last_seen_at = datetime('now') WHERE id = ?1",
        params![id],
    )?;
    if matches!(agent_status, "working" | "blocked") {
        // Working again (or waiting at a prompt): whatever was waiting on HQ's decision is moot.
        settle::clear(conn, id)?;
    }
    if moved == 1 {
        changed(id);
    }
    Ok(())
}

/// Point a session at a mission (an HQ task id). Returns whether the session exists.
pub fn set_mission(conn: &Connection, id: &str, mission_id: &str) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE harness_sessions SET mission_id = ?1, updated_at = datetime('now') WHERE id = ?2",
        params![mission_id, id],
    )?;
    Ok(changed == 1)
}

/// Hides a stopped or exited session from the default list, or brings it back. A running
/// session is refused, so the list never loses something that is still working.
pub fn set_archived(conn: &Connection, id: &str, archived: bool) -> Result<bool> {
    let sql = if archived {
        "UPDATE harness_sessions SET archived_at = datetime('now') WHERE id = ?1 AND status != 'running'"
    } else {
        "UPDATE harness_sessions SET archived_at = NULL WHERE id = ?1"
    };
    Ok(conn.execute(sql, [id])? == 1)
}

/// Ids of the sessions the user archived that are not running again, so a resumed one is listed.
pub fn archived_ids(conn: &Connection) -> Result<std::collections::HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM harness_sessions WHERE archived_at IS NOT NULL AND status != 'running'",
    )?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// Renames a session; the label is what lists show.
pub fn set_label(conn: &Connection, id: &str, label: &str) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE harness_sessions SET label = ?1, updated_at = datetime('now') WHERE id = ?2",
        params![label, id],
    )?;
    Ok(changed == 1)
}

pub fn set_status(conn: &Connection, id: &str, status: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET status = ?1, updated_at = datetime('now') WHERE id = ?2",
        params![status, id],
    )?;
    if status != STATUS_RUNNING {
        stop_drive(conn, id, ACTOR_GUARD, SESSION_ENDED)?;
        settle::end(conn, id)?;
    }
    changed(id);
    Ok(())
}

/// Why Drive goes off when the agent stops or exits: HQ cannot steer what is not running.
pub const SESSION_ENDED: &str = "The session ended, so there is nothing left to drive.";

/// Claim the running -> exited transition, returning whether this caller won it.
///
/// The supervisor sends one completion message per exit. With a plain
/// `set_status` two overlapping sweeps both see `running`, both write `exited`,
/// and the operator gets the message twice. The status test lives inside the
/// UPDATE so the winner is whoever SQLite serializes first.
pub fn set_status_exited_if_running(conn: &Connection, id: &str) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE harness_sessions SET status = 'exited', updated_at = datetime('now')
         WHERE id = ?1 AND status = 'running'",
        params![id],
    )?;
    if changed == 1 {
        stop_drive(conn, id, ACTOR_GUARD, SESSION_ENDED)?;
        settle::end(conn, id)?;
        self::changed(id);
    }
    Ok(changed == 1)
}

/// Records that `id` was started for `parent`, `depth` levels down.
pub fn set_parent(conn: &Connection, id: &str, parent: &str, depth: i64) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET parent_session_id = ?2, spawn_depth = ?3 WHERE id = ?1",
        params![id, parent, depth],
    )?;
    Ok(())
}

/// The sessions started for `parent` that are still running.
pub fn running_children(conn: &Connection, parent: &str) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions \
         WHERE parent_session_id = ?1 AND status = 'running' ORDER BY created_at"
    ))?;
    let rows = stmt
        .query_map(params![parent], row_to_session)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Longest parent chain walked, a backstop against a corrupt cycle; far above any team depth.
const MAX_CHAIN: usize = 64;

/// The session at the top of `id`'s delegation chain: `id` itself when it has no parent.
pub fn tree_root(conn: &Connection, id: &str) -> Result<String> {
    let mut current = id.to_string();
    for _ in 0..MAX_CHAIN {
        let parent: Option<String> = conn
            .query_row(
                "SELECT parent_session_id FROM harness_sessions WHERE id = ?1",
                params![current],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        match parent {
            Some(p) if p != current => current = p,
            _ => return Ok(current),
        }
    }
    Ok(current)
}

/// The ids in the team under `?1`, the root included. `UNION` drops repeats, so a cycle ends.
const TEAM_CTE: &str = "WITH RECURSIVE team(id) AS ( \
       SELECT ?1 \
       UNION SELECT h.id FROM harness_sessions h JOIN team ON h.parent_session_id = team.id \
     )";

/// How many sessions the team under `root` started in the last `minutes`, running or not.
pub fn tree_started_since(conn: &Connection, root: &str, minutes: i64) -> Result<i64> {
    Ok(conn.query_row(
        &format!(
            "{TEAM_CTE} SELECT COUNT(*) FROM harness_sessions \
             WHERE id IN (SELECT id FROM team) AND id != ?1 AND created_at >= datetime('now', ?2)"
        ),
        params![root, format!("-{minutes} minutes")],
        |r| r.get(0),
    )?)
}

/// The tasks of the running sessions in the team under `root`.
pub fn tree_running_tasks(conn: &Connection, root: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!(
        "{TEAM_CTE} SELECT DISTINCT mission_id FROM harness_sessions \
         WHERE id IN (SELECT id FROM team) AND status = 'running' AND mission_id IS NOT NULL"
    ))?;
    let ids = stmt
        .query_map(params![root], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}

/// Whether two sessions belong to one team: the same root at the top of their chains.
pub fn same_team(conn: &Connection, a: &str, b: &str) -> Result<bool> {
    Ok(tree_root(conn, a)? == tree_root(conn, b)?)
}

/// Every session in the team under `root`, the root included, running or not: by depth, then oldest first.
pub fn tree_members(conn: &Connection, root: &str) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "{TEAM_CTE} SELECT {COLS} FROM harness_sessions WHERE id IN (SELECT id FROM team) ORDER BY spawn_depth, created_at, id"
    ))?;
    let rows = stmt
        .query_map(params![root], row_to_session)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The event kind a spawn by one of HQ's own sessions leaves, whatever its origin.
pub const EVENT_STARTED_BY_HQ: &str = "started_by_hq";

/// A session of [`list_started_by_hq`] with the newest event in the window that ended a turn
/// or the session: its time, kind and detail.
#[derive(Debug, Clone)]
pub struct StartedByHq {
    pub row: HarnessSessionRow,
    pub ended: Option<(String, String, Option<String>)>,
}

/// A session HQ started or one started under such a session, running, or ended or finishing a
/// turn in the window.
pub fn list_started_by_hq(conn: &Connection, window_secs: i64) -> Result<Vec<StartedByHq>> {
    let window = format!("-{window_secs} seconds");
    let mut stmt = conn.prepare(&format!(
        "WITH RECURSIVE ours(id) AS (
           SELECT id FROM harness_sessions WHERE origin IN (?2, ?3, ?4)
           UNION SELECT session_id FROM harness_session_events WHERE kind = ?5
           UNION SELECT h.id FROM harness_sessions h JOIN ours ON h.parent_session_id = ours.id
         ),
         ends AS (
           SELECT session_id, created_at, kind, detail, MAX(id) FROM harness_session_events
           WHERE kind IN ('finished', 'exited', 'stopped') AND created_at >= datetime('now', ?1)
           GROUP BY session_id
         )
         SELECT {COLS}, ends.at, ends.kind, ends.detail
         FROM harness_sessions
         LEFT JOIN (SELECT session_id AS sid, created_at AS at, kind, detail FROM ends) AS ends
           ON ends.sid = harness_sessions.id
         WHERE id IN (SELECT id FROM ours) AND (status = 'running' OR ends.at IS NOT NULL)
         ORDER BY created_at DESC LIMIT 200"
    ))?;
    let first = COLS.split(',').count();
    let rows = stmt
        .query_map(
            params![
                window,
                ORIGIN_USER,
                ORIGIN_ASK,
                ORIGIN_STACK,
                EVENT_STARTED_BY_HQ
            ],
            |r| {
                let at: Option<String> = r.get(first)?;
                let kind: Option<String> = r.get(first + 1)?;
                let detail = r.get(first + 2)?;
                Ok(StartedByHq {
                    row: row_to_session(r)?,
                    ended: at.zip(kind).map(|(at, kind)| (at, kind, detail)),
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Event kinds an observer can be told about.
pub const OBSERVABLE_KINDS: &[&str] = &["finished", "blocked", "exited"];

/// Give `observer` the sessions `observed` to watch, for `kinds` (None: every observable
/// kind). Each must exist; a session never observes itself. Observing a session again
/// replaces its kinds.
pub fn add_observed(
    conn: &Connection,
    observer: &str,
    observed: &[String],
    kinds: Option<&[String]>,
) -> Result<()> {
    if let Some(bad) = kinds
        .unwrap_or_default()
        .iter()
        .find(|k| !OBSERVABLE_KINDS.contains(&k.as_str()))
    {
        anyhow::bail!(
            "'{bad}' is not an event kind to observe (one of {})",
            OBSERVABLE_KINDS.join(", ")
        );
    }
    let kinds = kinds.map(|k| k.join(","));
    for id in observed {
        if id == observer {
            anyhow::bail!("a session cannot observe itself");
        }
        if get(conn, id)?.is_none() {
            anyhow::bail!("no harness session '{id}' to observe");
        }
        conn.execute(
            "INSERT INTO harness_session_observers (observer_id, observed_id, kinds) VALUES (?1, ?2, ?3) \
             ON CONFLICT (observer_id, observed_id) DO UPDATE SET kinds = excluded.kinds",
            params![observer, id, kinds],
        )?;
    }
    Ok(())
}

/// Stop `observer` watching `observed`. Returns how many it was watching.
pub fn remove_observed(conn: &Connection, observer: &str, observed: &[String]) -> Result<usize> {
    let mut removed = 0;
    for id in observed {
        removed += conn.execute(
            "DELETE FROM harness_session_observers WHERE observer_id = ?1 AND observed_id = ?2",
            params![observer, id],
        )?;
    }
    Ok(removed)
}

/// How many relays deep `session`'s current turn is (0 when no relay started it).
pub fn relay_depth(conn: &Connection, session: &str) -> Result<i64> {
    Ok(conn
        .query_row(
            "SELECT relay_depth FROM harness_sessions WHERE id = ?1",
            params![session],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// The depth of `session`'s next turn: that of the message just typed into it, or 0 for
/// input from anyone else (`message` None).
pub fn set_relay_depth(conn: &Connection, session: &str, message: Option<i64>) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET relay_depth = \
           COALESCE((SELECT relay_depth FROM task_comments WHERE id = ?2), 0) WHERE id = ?1",
        params![session, message],
    )?;
    Ok(())
}

/// The ids `observer` was given to watch.
pub fn observed_by(conn: &Connection, observer: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT observed_id FROM harness_session_observers WHERE observer_id = ?1 ORDER BY created_at, observed_id",
    )?;
    let ids = stmt
        .query_map(params![observer], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

/// The running sessions watching `observed` for `kind`.
pub fn running_observers(
    conn: &Connection,
    observed: &str,
    kind: &str,
) -> Result<Vec<HarnessSessionRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM harness_sessions \
         WHERE status = 'running' AND origin <> 'desktop' AND id IN \
           (SELECT observer_id FROM harness_session_observers WHERE observed_id = ?1 \
              AND (kinds IS NULL OR instr(',' || kinds || ',', ',' || ?2 || ',') > 0)) \
         ORDER BY created_at"
    ))?;
    let rows = stmt
        .query_map(params![observed, kind], row_to_session)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// How many sessions `parent` started in the last `minutes`, running or not.
#[cfg(test)]
pub fn children_started_since(conn: &Connection, parent: &str, minutes: i64) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM harness_sessions \
         WHERE parent_session_id = ?1 AND created_at >= datetime('now', ?2)",
        params![parent, format!("-{minutes} minutes")],
        |r| r.get(0),
    )?)
}

/// Claim the alert for an agent's `state_change_seq`, returning whether this
/// caller won it. The supervisor sweeps every minute while an agent sits blocked
/// or done; the seq only advances when its state changes, so one alert goes out
/// per state, not one per sweep. The column keeps its original `blocked` name.
pub fn claim_state_alert(conn: &Connection, id: &str, seq: u64) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE harness_sessions SET blocked_notified_seq = ?2
         WHERE id = ?1 AND (blocked_notified_seq IS NULL OR blocked_notified_seq < ?2)",
        params![id, seq as i64],
    )?;
    Ok(changed == 1)
}

/// Store the newest screen snapshot for a session.
///
/// `updated_at` deliberately stays put: it means "last state change", and a snapshot written every sweep would make every live
/// session look permanently fresh.
pub fn set_last_snapshot(conn: &Connection, id: &str, snapshot: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET last_snapshot = ?1 WHERE id = ?2",
        params![snapshot, id],
    )?;
    Ok(())
}

/// Newest stored screen snapshot, if the supervisor ever caught the session alive.
///
/// Kept off `HarnessSessionRow` on purpose: the row is serialized into
/// `harness_session_list` output 50 at a time, and a 200-line snapshot per row
/// would swamp it.
pub fn last_snapshot(conn: &Connection, id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT last_snapshot FROM harness_sessions WHERE id = ?1",
            params![id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

pub fn set_resume_token(conn: &Connection, id: &str, token: &str) -> Result<()> {
    conn.execute(
        "UPDATE harness_sessions SET resume_token = ?1, updated_at = datetime('now') WHERE id = ?2",
        params![token, id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
