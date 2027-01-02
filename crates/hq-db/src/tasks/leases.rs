//! Work leases: one agent session holding a task for a stretch of time. The
//! lease is the session lock, the source of time-on-task and the record of which
//! session did the work, for any MCP client that claims a task and for sessions
//! HQ spawns. Only the hash of an external lease's token is stored.
//!
//! An external lease ends at its last heartbeat once it has been silent for the
//! TTL, so a crashed agent costs no phantom time. A spawned session's lease has
//! no TTL: the session registry is authoritative, and the events that move its
//! task open and close the lease.

use super::*;
use sha2::{Digest, Sha256};

/// Recognizable prefix, so a leaked lease token is easy to spot and scan for.
pub const LEASE_TOKEN_PREFIX: &str = "hql_";

pub const END_RELEASED: &str = "released";
pub const END_EXPIRED: &str = "expired";
pub const END_SUPERSEDED: &str = "superseded";
/// The harness recorded on a lease taken and closed in one call, for work already done.
pub const AFTER_THE_WORK_HARNESS: &str = "claimed-after";
pub const END_SESSION_ENDED: &str = "session_ended";

/// The `harness` of a row an agent filled in after the fact with its own figure. It is not
/// measured, so it never counts as leased time.
pub const REPORTED_HARNESS: &str = "self-reported";

/// Longest label (actor, harness, host, cwd, branch, session ref) kept.
const MAX_LABEL_CHARS: usize = 120;
/// Longest release summary kept on the task thread.
const MAX_SUMMARY_CHARS: usize = 2000;
/// An actor may start this many leases in `CLAIM_WINDOW_MINUTES`.
pub const CLAIMS_PER_WINDOW: i64 = 30;
const CLAIM_WINDOW_MINUTES: i64 = 10;

/// An outside agent's lease (an agent key, a claude.ai grant or connector, the tasks-scoped key)
/// stays alive through at least this much silence before another agent may take the task. They
/// run on other people's clocks, so they get longer than the owner's own agents do.
pub const OUTSIDE_LEASE_TTL_SECS: i64 = 30 * 60;

/// The SQL test for a lease held by an outside agent; [`is_outside_lease_actor`] is the same test.
macro_rules! outside_actor_sql {
    () => {
        "(actor LIKE 'pr\\_%' ESCAPE '\\' OR actor LIKE 'grant:%' OR actor LIKE 'mcp:connector/%' \
          OR actor = 'mcp:tasks' OR actor LIKE 'mcp:tasks/%')"
    };
}

/// The cut-off a lease's last heartbeat is compared with: `?1` for an outside agent, `?2` for
/// everyone else, or earlier for a lease that asked for a longer quiet time.
macro_rules! silent_since_sql {
    () => {
        concat!(
            "MIN(datetime('now', CASE WHEN ",
            outside_actor_sql!(),
            " THEN ?1 ELSE ?2 END), datetime('now', '-' || COALESCE(quiet_secs, 0) || ' seconds'))"
        )
    };
}

/// Whether a lease actor name is an outside agent's.
pub fn is_outside_lease_actor(actor: &str) -> bool {
    let lower = actor.to_ascii_lowercase();
    lower.starts_with("pr_")
        || lower.starts_with("grant:")
        || lower.starts_with("mcp:connector/")
        || lower == "mcp:tasks"
        || lower.starts_with("mcp:tasks/")
}

/// How long `actor`'s lease lives without a heartbeat, given the configured lease time.
pub fn lease_ttl_for(actor: &str, ttl_secs: i64) -> i64 {
    if is_outside_lease_actor(actor) {
        ttl_secs.max(OUTSIDE_LEASE_TTL_SECS)
    } else {
        ttl_secs
    }
}

/// Statuses a claim may start work from. `complete` is never reopened by a claim.
const CLAIMABLE: &[&str] = &[STATUS_TO_DO, STATUS_BLOCKED, STATUS_READY_FOR_REVIEW];

#[derive(Debug, Clone, Serialize)]
pub struct WorkSession {
    pub id: String,
    pub task_id: String,
    pub actor: String,
    pub harness: String,
    pub external_session_ref: String,
    pub host: String,
    pub cwd: String,
    pub branch: String,
    /// Set for a lease that follows a spawned session.
    pub harness_session_id: Option<String>,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub started_at: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub last_heartbeat_at: String,
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub ended_at: Option<String>,
    pub end_reason: Option<String>,
    /// Seconds from start to the end, or to the last sign of life while live.
    pub active_seconds: i64,
    /// The quiet time this claim asked for, if it asked for one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_secs: Option<i64>,
    /// When a live lease with a quiet time becomes free if nothing more is heard.
    #[serde(
        serialize_with = "crate::wire_time::utc_opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub quiet_until: Option<String>,
}

impl WorkSession {
    /// How long this lease lives without a heartbeat, given the configured lease time.
    pub fn ttl(&self, ttl_secs: i64) -> i64 {
        lease_ttl_for(&self.actor, ttl_secs).max(self.quiet_secs.unwrap_or(0))
    }
}

/// What a claimer says about itself. Self-declared: the lease is attribution
/// for agents that behave, not authentication.
#[derive(Debug, Clone, Copy, Default)]
pub struct LeaseIdentity<'a> {
    pub actor: &'a str,
    pub harness: &'a str,
    pub external_session_ref: &'a str,
    pub host: &'a str,
    pub cwd: &'a str,
    pub branch: &'a str,
}

/// A fresh lease. `token` is shown once and never stored in the clear.
#[derive(Debug, Clone, Serialize)]
pub struct Claimed {
    pub session: WorkSession,
    pub token: String,
    pub task: Task,
    /// Whether the claim moved the task into in_progress.
    pub moved: bool,
}

const LEASE_COLS: &str = "id, task_id, actor, harness, external_session_ref, host, cwd, branch, \
     harness_session_id, started_at, last_heartbeat_at, ended_at, end_reason, \
     CAST(strftime('%s', COALESCE(ended_at, CASE WHEN harness_session_id IS NULL \
         THEN last_heartbeat_at ELSE datetime('now') END)) AS INTEGER) \
       - CAST(strftime('%s', started_at) AS INTEGER), quiet_secs, \
     CASE WHEN ended_at IS NULL THEN datetime(last_heartbeat_at, '+' || quiet_secs || ' seconds') END";

fn row_to_lease(r: &rusqlite::Row) -> rusqlite::Result<WorkSession> {
    Ok(WorkSession {
        id: r.get(0)?,
        task_id: r.get(1)?,
        actor: r.get(2)?,
        harness: r.get(3)?,
        external_session_ref: r.get(4)?,
        host: r.get(5)?,
        cwd: r.get(6)?,
        branch: r.get(7)?,
        harness_session_id: r.get(8)?,
        started_at: r.get(9)?,
        last_heartbeat_at: r.get(10)?,
        ended_at: r.get(11)?,
        end_reason: r.get(12)?,
        active_seconds: r.get::<_, Option<i64>>(13)?.unwrap_or(0).max(0),
        quiet_secs: r.get(14)?,
        quiet_until: r.get(15)?,
    })
}

/// A label with control characters dropped and its length capped. Lease text is
/// shown to other agents and written to the task thread, which is read back as
/// trusted input, so it is kept short and single-line.
pub fn clean_label(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| !c.is_control() && !is_invisible(*c))
        .take(MAX_LABEL_CHARS)
        .collect();
    kept.trim().to_string()
}

/// Whether `text` has a control or invisible character, which could make shown text read as
/// something else.
pub fn has_hidden_chars(text: &str) -> bool {
    text.chars().any(|c| c.is_control() || is_invisible(c))
}

/// Zero-width, bidirectional-override and byte-order characters: they print as
/// nothing or reorder what is around them, so a label could look like another.
pub(super) fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{115F}'..='\u{1160}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// A claimer's harness label, never the one that marks a row as not measured.
fn measured_harness(harness: &str) -> String {
    let harness = clean_label(harness);
    match harness == REPORTED_HARNESS {
        true => String::new(),
        false => harness,
    }
}

/// Names a claimer may not take, because HQ writes under them: spawned sessions
/// are `hs-...` and the supervisor comments as `harness-session`.
fn is_reserved_actor(actor: &str) -> bool {
    let lower = actor.to_ascii_lowercase();
    lower.starts_with("hs-")
        || lower == "harness-session"
        || lower == "unknown"
        || lower == WEB_ACTOR
        || lower == super::rollup::ROLLUP_ACTOR
}

pub(super) fn hash_token(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn new_token() -> String {
    format!(
        "{LEASE_TOKEN_PREFIX}{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn ttl_expr(ttl_secs: i64) -> String {
    format!("-{ttl_secs} seconds")
}

/// Closes every external lease silent for longer than `ttl_secs`, at its last
/// heartbeat. Returns how many it closed.
pub fn expire_stale_leases(conn: &Connection, ttl_secs: i64) -> Result<usize> {
    // Almost every call finds nothing to close. An UPDATE that matches no row still takes
    // SQLite's write lock, so a read such as task_get waited behind every writer. Look first
    // and write only when a lease is really stale.
    if !any_stale_lease(conn, ttl_secs)? {
        return Ok(0);
    }
    let mut closed = conn.execute(
        concat!(
            "UPDATE task_work_sessions SET ended_at = last_heartbeat_at, end_reason = ?3 \
             WHERE ended_at IS NULL AND harness_session_id IS NULL AND last_heartbeat_at < ",
            silent_since_sql!()
        ),
        params![
            ttl_expr(ttl_secs.max(OUTSIDE_LEASE_TTL_SECS)),
            ttl_expr(ttl_secs),
            END_EXPIRED
        ],
    )?;
    // A spawned session's lease has no ttl, but a session that is gone from the
    // registry or no longer running cannot still hold a task, whatever event was
    // missed on the way out.
    closed += conn.execute(
        "UPDATE task_work_sessions SET ended_at = datetime('now'), end_reason = ?1 \
         WHERE ended_at IS NULL AND harness_session_id IS NOT NULL \
           AND NOT EXISTS (SELECT 1 FROM harness_sessions s \
                           WHERE s.id = task_work_sessions.harness_session_id AND s.status = 'running')",
        params![END_SESSION_ENDED],
    )?;
    if closed > 0 {
        changed_outside_tx(conn);
    }
    Ok(closed)
}

/// True when `expire_stale_leases` would close at least one lease: a silent external lease,
/// or a spawned session's lease whose session is gone or no longer running.
fn any_stale_lease(conn: &Connection, ttl_secs: i64) -> Result<bool> {
    Ok(conn.query_row(
        concat!(
            "SELECT EXISTS (SELECT 1 FROM task_work_sessions \
                            WHERE ended_at IS NULL AND harness_session_id IS NULL \
                              AND last_heartbeat_at < ",
            silent_since_sql!(),
            ") \
             OR EXISTS (SELECT 1 FROM task_work_sessions \
                        WHERE ended_at IS NULL AND harness_session_id IS NOT NULL \
                          AND NOT EXISTS (SELECT 1 FROM harness_sessions s \
                                          WHERE s.id = task_work_sessions.harness_session_id \
                                            AND s.status = 'running'))"
        ),
        params![
            ttl_expr(ttl_secs.max(OUTSIDE_LEASE_TTL_SECS)),
            ttl_expr(ttl_secs)
        ],
        |r| r.get(0),
    )?)
}

fn live_on_task(conn: &Connection, task_id: &str) -> Result<Vec<WorkSession>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {LEASE_COLS} FROM task_work_sessions \
         WHERE task_id = ?1 AND ended_at IS NULL ORDER BY started_at"
    ))?;
    let rows = stmt
        .query_map(params![task_id], row_to_lease)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The lease holding a task right now, after closing any that went silent.
pub fn live_lease(conn: &Connection, task_id: &str, ttl_secs: i64) -> Result<Option<WorkSession>> {
    expire_stale_leases(conn, ttl_secs)?;
    Ok(live_on_task(conn, task_id)?.into_iter().next())
}

/// A lease by its id (`ws-...`, which is not secret, unlike the token), whether or not it has
/// ended. `None` for an unknown id.
pub fn lease_by_id(conn: &Connection, id: &str) -> Result<Option<WorkSession>> {
    Ok(conn
        .query_row(
            &format!("SELECT {LEASE_COLS} FROM task_work_sessions WHERE id = ?1"),
            params![id],
            row_to_lease,
        )
        .optional()?)
}

/// A lease by its token, whether or not it has ended. `None` for an unknown token.
pub fn lease_for_token(conn: &Connection, token: &str) -> Result<Option<WorkSession>> {
    if !token.starts_with(LEASE_TOKEN_PREFIX) {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            &format!("SELECT {LEASE_COLS} FROM task_work_sessions WHERE token_hash = ?1"),
            params![hash_token(token)],
            row_to_lease,
        )
        .optional()?)
}

/// A lease seen more recently than this is not written again by the call that uses it.
const TOUCH_AFTER_SECS: i64 = 10;

/// The live lease a token names, for a call that works under it. Using a lease keeps it alive,
/// so an agent that makes writes but never heartbeats (it has no clock) does not lose its lease
/// to a long tool call. A lease that only expired resumes as a new interval under the same token
/// when nobody holds the task and nothing has changed it since, which is exactly the case in
/// which `release` would still let it hand the task back. The silent gap is never counted as
/// work: the expired interval keeps its end at the last sign of life. Any other ended lease, and
/// an expired one whose task moved on, is an error that says what to do next.
pub fn use_lease(conn: &Connection, token: &str, ttl_secs: i64) -> Result<WorkSession> {
    // Closed in its own commit: a refusal below must not roll the expiry back.
    expire_stale_leases(conn, ttl_secs)?;
    in_write_tx(conn, |conn| {
        let lease = lease_for_token(conn, token)?.ok_or_else(|| {
            hq_core::refusal::Refused::error("unknown lease token; claim the task with task_claim")
        })?;
        crate::goals::write_refusal(conn, &lease.task_id)?;
        match (&lease.ended_at, lease.end_reason.as_deref()) {
            (None, _) => refresh_lease(conn, lease),
            (Some(_), Some(END_EXPIRED)) if lease.harness_session_id.is_none() => {
                resume_lease(conn, &lease, token)
            }
            (Some(_), reason) => hq_core::refuse!(
                "lease {} ended ({}); claim the task again with task_claim",
                lease.id,
                reason.unwrap_or("ended")
            ),
        }
    })
}

/// Marks a live lease as seen now, unless it was seen a moment ago.
fn refresh_lease(conn: &Connection, lease: WorkSession) -> Result<WorkSession> {
    let touched = conn.execute(
        "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now') \
         WHERE id = ?1 AND ended_at IS NULL AND last_heartbeat_at <= datetime('now', ?2)",
        params![lease.id, format!("-{TOUCH_AFTER_SECS} seconds")],
    )?;
    if touched == 0 {
        return Ok(lease);
    }
    lease_by_id(conn, &lease.id)?.ok_or_else(|| anyhow::anyhow!("lease vanished while refreshing"))
}

/// Opens a new interval for an expired lease and hands the same token to it. The old row keeps
/// its end at the last heartbeat, so its time is not stretched across the gap.
fn resume_lease(conn: &Connection, old: &WorkSession, token: &str) -> Result<WorkSession> {
    let task = get_task(conn, &old.task_id)?
        .ok_or_else(|| anyhow::anyhow!("task vanished while resuming a lease"))?;
    if task.archived_at.is_some() {
        hq_core::refuse!(
            "lease {} expired and {} is archived; restore it before claiming it",
            old.id,
            task.display_id
        );
    }
    if let Some(holder) = live_on_task(conn, &task.id)?.into_iter().next() {
        hq_core::refuse!(
            "lease {} expired, and {} is now held by {} since {} UTC; claim it with task_claim once that session is gone",
            old.id,
            task.display_id,
            holder.actor,
            holder.started_at
        );
    }
    let ended_at = old.ended_at.as_deref().unwrap_or_default();
    let moved: i64 = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM task_events WHERE task_id = ?1 AND occurred_at > ?2 \
                 AND COALESCE(work_session_id, '') != ?3) \
              + (SELECT COUNT(*) FROM task_work_sessions WHERE task_id = ?1 AND id != ?3 \
                 AND started_at > ?2)",
        params![task.id, ended_at, old.id],
        |r| r.get(0),
    )?;
    if moved > 0 {
        hq_core::refuse!(
            "lease {} expired, and {} has been changed since; read it with task_get, then claim it again with task_claim",
            old.id,
            task.display_id
        );
    }
    let id = format!("ws-{}", uuid::Uuid::new_v4().simple());
    // The token hash is unique, so the old row gives it up before the new one takes it. The
    // tombstone is not a hex digest, so no token can ever match it.
    conn.execute(
        "UPDATE task_work_sessions SET token_hash = ?1 WHERE id = ?2",
        params![format!("resumed:{}", old.id), old.id],
    )?;
    conn.execute(
        "INSERT INTO task_work_sessions \
         (id, task_id, actor, harness, external_session_ref, host, cwd, branch, token_hash, quiet_secs) \
         SELECT ?1, task_id, actor, harness, external_session_ref, host, cwd, branch, ?2, quiet_secs \
         FROM task_work_sessions WHERE id = ?3",
        params![id, hash_token(token), old.id],
    )?;
    add_comment(
        conn,
        &task.id,
        &old.actor,
        "Work lease resumed after a silent gap.",
        None,
    )?;
    lease_by_id(conn, &id)?.ok_or_else(|| anyhow::anyhow!("lease vanished while resuming"))
}

/// Recent leases on a task, newest first, live ones included.
pub fn list_work_sessions(
    conn: &Connection,
    task_id: &str,
    limit: usize,
) -> Result<Vec<WorkSession>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {LEASE_COLS} FROM task_work_sessions WHERE task_id = ?1 \
         ORDER BY started_at DESC, rowid DESC LIMIT {limit}"
    ))?;
    let rows = stmt
        .query_map(params![task_id], row_to_lease)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub(super) fn end_lease(
    conn: &Connection,
    id: &str,
    ended_at_sql: &str,
    reason: &str,
) -> Result<()> {
    conn.execute(
        &format!(
            "UPDATE task_work_sessions SET ended_at = {ended_at_sql}, end_reason = ?1 WHERE id = ?2"
        ),
        params![reason, id],
    )?;
    Ok(())
}

/// Holding again means the same actor and the same, named, session. Without a
/// session ref two agents using one name cannot tell themselves apart, so
/// neither may replace the other without `takeover`.
fn same_holder(lease: &WorkSession, who: &LeaseIdentity, actor: &str) -> bool {
    !lease.external_session_ref.is_empty()
        && lease.harness_session_id.is_none()
        && lease.actor == actor
        && lease.external_session_ref == clean_label(who.external_session_ref)
}

fn held_message(task: &Task, lease: &WorkSession) -> String {
    format!(
        "{} is held by {} ({}) since {} UTC, last seen {} UTC. Message that session, wait, or \
         pass takeover=true if it is gone.",
        task.display_id,
        lease.actor,
        if lease.harness.is_empty() {
            "unknown harness"
        } else {
            &lease.harness
        },
        lease.started_at,
        lease.last_heartbeat_at
    )
}

/// The agent whose silent or displaced lease this claim follows, and when it was last seen:
/// what a take-over line on the task thread names.
fn taken_over_from(
    conn: &Connection,
    task_id: &str,
    actor: &str,
) -> Result<Option<(String, String)>> {
    let last = conn
        .query_row(
            "SELECT actor, last_heartbeat_at, end_reason FROM task_work_sessions \
             WHERE task_id = ?1 ORDER BY started_at DESC, rowid DESC LIMIT 1",
            params![task_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?;
    Ok(last.and_then(|(holder, seen, reason)| {
        let dropped = matches!(reason.as_deref(), Some(END_EXPIRED | END_SUPERSEDED));
        (dropped && holder != actor).then_some((holder, seen))
    }))
}

/// The thread says who started work and with which harness, never where: every reader of
/// the thread, the tasks-scoped key included, sees it, while the host, folder and branch stay
/// on the lease for the owner.
fn claimed_comment(who: &LeaseIdentity, actor: &str) -> String {
    let mut text = format!("Work lease started by {actor}");
    let harness = clean_label(who.harness);
    if !harness.is_empty() {
        text.push_str(&format!(", harness {harness}"));
    }
    text.push('.');
    text
}

/// The first time work starts, the task gets a start date so the timeline can place
/// it. An existing date is never replaced, and a start after the due date would be
/// invalid, so a task already past due is left unscheduled.
fn stamp_start_date(conn: &Connection, task: &Task) -> Result<()> {
    if task.start_date.is_some() {
        return Ok(());
    }
    conn.execute(
        "UPDATE tasks SET start_date = date('now'), updated_at = datetime('now') \
         WHERE id = ?1 AND start_date IS NULL AND (due_date IS NULL OR due_date >= date('now'))",
        params![task.id],
    )?;
    Ok(())
}

/// Starts a lease on `task_ref` for `who` and moves the task into in_progress
/// when it is waiting. A task another session holds is refused unless
/// `takeover`, which ends that lease as superseded. Claiming again as the same
/// holder replaces its lease, so an agent that lost its token can resume.
pub fn claim(
    conn: &Connection,
    task_ref: &str,
    who: &LeaseIdentity,
    ttl_secs: i64,
    takeover: bool,
) -> Result<Claimed> {
    let actor = clean_label(who.actor);
    if actor.is_empty() {
        anyhow::bail!("actor is required: name yourself, for example your agent name");
    }
    if is_reserved_actor(&actor) {
        anyhow::bail!("'{actor}' is a name HQ uses for itself; pick your own agent name");
    }
    let out = in_write_tx(conn, |conn| {
        let task =
            get_task(conn, task_ref)?.ok_or_else(|| anyhow::anyhow!("no task '{task_ref}'"))?;
        hold::refuse_if_held(&task)?;
        if let Some(why) = crate::goals::claim_refusal(conn, &task.id)? {
            hq_core::refuse!("{why}");
        }
        if task.archived_at.is_some() {
            hq_core::refuse!(
                "task {} is archived; restore it before claiming it",
                task.display_id
            );
        }
        if task.status == STATUS_COMPLETE {
            hq_core::refuse!(
                "task {} is complete; reopen it before claiming it",
                task.display_id
            );
        }
        let recent: i64 = conn.query_row(
            "SELECT COUNT(*) FROM task_work_sessions WHERE actor = ?1 \
             AND started_at >= datetime('now', ?2)",
            params![actor, format!("-{CLAIM_WINDOW_MINUTES} minutes")],
            |r| r.get(0),
        )?;
        if recent >= CLAIMS_PER_WINDOW {
            hq_core::refuse!(
                "{actor} started {recent} leases in {CLAIM_WINDOW_MINUTES} minutes; slow down"
            );
        }
        expire_stale_leases(conn, ttl_secs)?;
        let holders = live_on_task(conn, &task.id)?;
        if holders.is_empty()
            && let Some(why) = super::rollup::parent_claim_refusal(conn, &task)?
        {
            hq_core::refuse!("{why}");
        }
        for held in holders {
            if !same_holder(&held, who, &actor) {
                if !takeover {
                    hq_core::refuse!("{}", held_message(&task, &held));
                }
                super::jobs::refuse_takeover(conn, &task)?;
            }
            end_lease(conn, &held.id, "datetime('now')", END_SUPERSEDED)?;
        }
        let taken_from = taken_over_from(conn, &task.id, &actor)?;

        let id = format!("ws-{}", uuid::Uuid::new_v4().simple());
        let token = new_token();
        conn.execute(
            "INSERT INTO task_work_sessions \
             (id, task_id, actor, harness, external_session_ref, host, cwd, branch, token_hash) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                task.id,
                actor,
                measured_harness(who.harness),
                clean_label(who.external_session_ref),
                clean_label(who.host),
                clean_label(who.cwd),
                clean_label(who.branch),
                hash_token(&token)
            ],
        )?;
        // Again, now that silent leases are closed: a lost attempt only shows once its lease is.
        if let Some(why) = super::jobs::job_refusal(conn, &task.id)? {
            hq_core::refuse!("{why}");
        }
        super::jobs::fence_claim(conn, &task.id, &hash_token(&token))?;
        let ctx = WriteCtx {
            actor: Some(&actor),
            work_session_id: Some(&id),
            ..Default::default()
        };
        let moved = CLAIMABLE.contains(&task.status.as_str());
        if moved {
            let patch = TaskPatch {
                status: Some(STATUS_IN_PROGRESS.to_string()),
                ..Default::default()
            };
            update_task_as(conn, &task.id, &patch, Some(&task.status), &ctx)?;
        }
        stamp_start_date(conn, &task)?;
        surface(conn, &task.id)?;
        crate::goals::on_claim(conn, &task.id)?;
        let mut started = claimed_comment(who, &actor);
        if let Some((holder, seen)) = taken_from {
            started.push_str(&format!(" Takes over from {holder}, last seen {seen} UTC."));
        }
        add_comment(conn, &task.id, &actor, &started, None)?;
        let session = conn.query_row(
            &format!("SELECT {LEASE_COLS} FROM task_work_sessions WHERE id = ?1"),
            params![id],
            row_to_lease,
        )?;
        let task = get_task(conn, &task.id)?
            .ok_or_else(|| anyhow::anyhow!("task vanished while claiming"))?;
        Ok(Claimed {
            session,
            token,
            task,
            moved,
        })
    })?;
    Ok(out)
}

/// Marks a live lease as seen now. A lease that already went silent past the
/// TTL is closed at its last sign of life, so time is never counted across a gap;
/// it resumes as a new interval when nobody took the task meanwhile (`use_lease`),
/// and is refused when somebody did.
pub fn heartbeat(conn: &Connection, token: &str, ttl_secs: i64) -> Result<WorkSession> {
    // Closed in its own commit: a refusal below must not roll the expiry back.
    expire_stale_leases(conn, ttl_secs)?;
    in_write_tx(conn, |conn| {
        let lease = use_lease(conn, token, ttl_secs)?;
        conn.execute(
            "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now') WHERE id = ?1",
            params![lease.id],
        )?;
        conn.query_row(
            &format!("SELECT {LEASE_COLS} FROM task_work_sessions WHERE id = ?1"),
            params![lease.id],
            row_to_lease,
        )
        .map_err(Into::into)
    })
}

/// What a release did.
#[derive(Debug, Clone, Serialize)]
pub struct Released {
    pub session: WorkSession,
    pub task: Task,
    /// False when a requested status was not applied because the task had moved
    /// on since an expired lease ended. The summary is still left on the thread.
    pub status_applied: bool,
    /// Whether the lease still held the task as of this release. A late release from an
    /// expired lease on a task that has moved on is not current, and writes no checkpoint.
    pub current: bool,
    /// The release asked for `complete` and completion is verified, so the task went to
    /// `ready_for_review` and HQ completes it once it passes.
    pub verification_queued: bool,
}

/// Ends the lease a token names. With `status` the task moves there too, under
/// the lease's actor, and a non-empty `summary` is left on the task thread as a
/// quoted block, so what an agent typed never reads as a line HQ wrote. A lease
/// that went silent is ended at its last heartbeat, not now. One that already
/// expired can still report where the work stands, but may change the status
/// only while nobody else holds the task and nothing has moved it since the
/// lease ended: a stale token must not undo or finish another session's work.
pub fn release(
    conn: &Connection,
    token: &str,
    status: Option<&str>,
    summary: &str,
    ttl_secs: i64,
) -> Result<Released> {
    in_write_tx(conn, |conn| {
        let lease =
            lease_for_token(conn, token)?.ok_or_else(|| anyhow::anyhow!("unknown lease token"))?;
        crate::goals::write_refusal(conn, &lease.task_id)?;
        release_lease(conn, lease, status, summary, ttl_secs)
    })
}

/// Marks a spawned session's own open lease alive. A launched session never holds a token (HQ
/// opened its lease, `open_for_session`), so it is found by the session id HQ proved, and only
/// ever its own. Errors when the session holds no open lease.
pub fn heartbeat_session(conn: &Connection, harness_session_id: &str) -> Result<WorkSession> {
    in_write_tx(conn, |conn| {
        let lease = lease_for_session(conn, harness_session_id)?.ok_or_else(|| {
            anyhow::anyhow!("this session holds no work lease (it may have released it already)")
        })?;
        crate::goals::write_refusal(conn, &lease.task_id)?;
        conn.execute(
            "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now') WHERE id = ?1",
            params![lease.id],
        )?;
        conn.query_row(
            &format!("SELECT {LEASE_COLS} FROM task_work_sessions WHERE id = ?1"),
            params![lease.id],
            row_to_lease,
        )
        .map_err(Into::into)
    })
}

/// Claims a free task and hands it over in one transaction, for a small job done before anyone
/// claimed it. A held, complete or archived task is refused as `claim` refuses it. The lease
/// counts no time: `worked_minutes` is the caller's own figure.
pub fn claim_after_work(
    conn: &Connection,
    task_ref: &str,
    who: &LeaseIdentity,
    ttl_secs: i64,
    status: &str,
    summary: &str,
    worked_minutes: Option<i64>,
) -> Result<Released> {
    expire_stale_leases(conn, ttl_secs)?;
    in_write_tx(conn, |conn| {
        let claimed = claim(conn, task_ref, who, ttl_secs, false)?;
        let mut done = release(conn, &claimed.token, Some(status), summary, ttl_secs)?;
        conn.execute(
            "UPDATE task_work_sessions SET harness = ?1, ended_at = started_at, \
             last_heartbeat_at = started_at WHERE id = ?2",
            params![AFTER_THE_WORK_HARNESS, done.session.id],
        )?;
        if let Some(minutes) = worked_minutes {
            record_reported(conn, &done.task.id, &done.session.actor, minutes)?;
        }
        add_comment(
            conn,
            &done.task.id,
            &done.session.actor,
            "Claimed after the work.",
            None,
        )?;
        done.session = lease_by_id(conn, &done.session.id)?
            .ok_or_else(|| anyhow::anyhow!("lease vanished while releasing"))?;
        Ok(done)
    })
}

/// [`release`] for a spawned session's own open lease, found by the session id HQ proved.
pub fn release_session(
    conn: &Connection,
    harness_session_id: &str,
    status: Option<&str>,
    summary: &str,
    ttl_secs: i64,
) -> Result<Released> {
    in_write_tx(conn, |conn| {
        let lease = lease_for_session(conn, harness_session_id)?.ok_or_else(|| {
            anyhow::anyhow!("this session holds no work lease (it may have released it already)")
        })?;
        crate::goals::write_refusal(conn, &lease.task_id)?;
        release_lease(conn, lease, status, summary, ttl_secs)
    })
}

pub(super) fn release_lease(
    conn: &Connection,
    lease: WorkSession,
    status: Option<&str>,
    summary: &str,
    ttl_secs: i64,
) -> Result<Released> {
    if let Some(status) = status {
        validate_status(status)?;
    }
    {
        let may_change_status = match (&lease.ended_at, lease.end_reason.as_deref()) {
            (None, _) => {
                let silent: bool = conn.query_row(
                    "SELECT harness_session_id IS NULL AND last_heartbeat_at < datetime('now', ?2) \
                     FROM task_work_sessions WHERE id = ?1",
                    params![lease.id, ttl_expr(lease.ttl(ttl_secs))],
                    |r| r.get(0),
                )?;
                let ended_at = if silent {
                    "last_heartbeat_at"
                } else {
                    "datetime('now')"
                };
                end_lease(conn, &lease.id, ended_at, END_RELEASED)?;
                true
            }
            (Some(ended_at), Some(END_EXPIRED)) => {
                let moved_since: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM task_events WHERE task_id = ?1 AND occurred_at > ?2 \
                     AND COALESCE(work_session_id, '') != ?3",
                    params![lease.task_id, ended_at, lease.id],
                    |r| r.get(0),
                )?;
                moved_since == 0 && live_on_task(conn, &lease.task_id)?.is_empty()
            }
            (Some(_), reason) => hq_core::refuse!(
                "lease {} already ended ({})",
                lease.id,
                reason.unwrap_or("ended")
            ),
        };
        // A claim is refused on a complete task, so one that is complete now was finished by
        // someone else while this lease held it: a release must not reopen it.
        let finished_elsewhere = status.is_some_and(|s| s != STATUS_COMPLETE)
            && get_task(conn, &lease.task_id)?.is_some_and(|t| t.status == STATUS_COMPLETE);
        let may_change_status = may_change_status && !finished_elsewhere;
        let ctx = WriteCtx {
            actor: Some(&lease.actor),
            work_session_id: Some(&lease.id),
            ..Default::default()
        };
        // Asking for complete while completion is verified is asking for review: the work is
        // handed over, and HQ completes it once it passes.
        let mut verification_queued = false;
        let status = match status {
            Some(STATUS_COMPLETE) if may_change_status => {
                let task = get_task(conn, &lease.task_id)?
                    .ok_or_else(|| anyhow::anyhow!("task vanished while releasing"))?;
                if task.status != STATUS_COMPLETE && completion_requires_verification(conn, &task)?
                {
                    verification_queued = true;
                    Some(STATUS_READY_FOR_REVIEW)
                } else {
                    status
                }
            }
            other => other,
        };
        let status_applied = match status {
            Some(status) if may_change_status => {
                let reason = (status == STATUS_BLOCKED).then(|| first_line(summary));
                if status == STATUS_BLOCKED && reason.as_deref().is_none_or(str::is_empty) {
                    hq_core::refuse!(
                        "say why you are blocked: give a summary, which becomes the blocked reason"
                    );
                }
                let patch = TaskPatch {
                    status: Some(status.to_string()),
                    blocked_reason: reason.map(Some),
                    ..Default::default()
                };
                update_task_as(conn, &lease.task_id, &patch, None, &ctx)?;
                true
            }
            _ => false,
        };
        add_comment(
            conn,
            &lease.task_id,
            &lease.actor,
            &release_note(
                status,
                status_applied,
                verification_queued,
                finished_elsewhere,
                summary,
            ),
            None,
        )?;
        let session = conn.query_row(
            &format!("SELECT {LEASE_COLS} FROM task_work_sessions WHERE id = ?1"),
            params![lease.id],
            row_to_lease,
        )?;
        let task = get_task(conn, &lease.task_id)?
            .ok_or_else(|| anyhow::anyhow!("task vanished while releasing"))?;
        Ok(Released {
            session,
            task,
            status_applied,
            current: may_change_status,
            verification_queued,
        })
    }
}

/// The first non-empty line of a summary, for the short reason a task is blocked.
fn first_line(summary: &str) -> String {
    summary
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .chars()
        .take(MAX_BLOCK_TEXT_CHARS)
        .collect()
}

/// The thread comment for a release: what HQ did, then the agent's own words
/// quoted line by line so they cannot pass for HQ's.
fn release_note(
    status: Option<&str>,
    applied: bool,
    queued: bool,
    finished: bool,
    summary: &str,
) -> String {
    let head = match (status, applied) {
        (Some(s), true) if queued => format!(
            "Work lease released ({s}). Completion was requested; HQ completes it once it passes verification."
        ),
        (Some(s), true) => format!("Work lease released ({s})."),
        (Some(s), false) if finished => format!(
            "Work lease released. Status {s} was not applied: the task was already completed."
        ),
        (Some(s), false) => format!(
            "Work lease released. Status {s} was not applied: the task moved on since this lease expired."
        ),
        (None, _) => "Work lease released.".to_string(),
    };
    let quoted: Vec<String> = summary
        .chars()
        .filter(|c| *c == '\n' || (!c.is_control() && !is_invisible(*c)))
        .take(MAX_SUMMARY_CHARS)
        .collect::<String>()
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .map(|l| format!("> {l}"))
        .collect();
    if quoted.is_empty() {
        head
    } else {
        format!("{head}\n{}", quoted.join("\n"))
    }
}

/// Opens the lease of a spawned session on its task, replacing any earlier lease
/// the same session held. Never refused: the owner launching a session is not
/// subject to another holder's lock.
pub fn open_for_session(
    conn: &Connection,
    task_id: &str,
    harness_session_id: &str,
    actor: &str,
    harness: &str,
    host: &str,
    cwd: &str,
) -> Result<String> {
    close_for_session(conn, harness_session_id, END_SUPERSEDED)?;
    let id = format!("ws-{}", uuid::Uuid::new_v4().simple());
    let token_hash = hash_token(&new_token());
    conn.execute(
        "INSERT INTO task_work_sessions \
         (id, task_id, actor, harness, host, cwd, harness_session_id, token_hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            task_id,
            clean_label(actor),
            clean_label(harness),
            clean_label(host),
            clean_label(cwd),
            harness_session_id,
            token_hash
        ],
    )?;
    super::jobs::fence_claim(conn, task_id, &token_hash)?;
    surface(conn, task_id)?;
    changed_outside_tx(conn);
    Ok(id)
}

/// Whether someone other than the session `harness_session_id` holds an open lease on the task.
pub fn held_by_other(conn: &Connection, task_id: &str, harness_session_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM task_work_sessions WHERE task_id = ?1 AND ended_at IS NULL \
           AND harness_session_id IS NOT ?2)",
        params![task_id, harness_session_id],
        |r| r.get(0),
    )?)
}

/// Records `actor`'s own figure for work it did on a task without holding a lease, replacing any
/// figure it gave before. `false` when a lease already measured time on the task, which wins.
pub fn record_reported(
    conn: &Connection,
    task_id: &str,
    actor: &str,
    minutes: i64,
) -> Result<bool> {
    let actor = clean_label(actor);
    let measured: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM task_work_sessions WHERE task_id = ?1 AND harness <> ?2 \
           AND COALESCE(ended_at, datetime('now')) > started_at)",
        params![task_id, REPORTED_HARNESS],
        |r| r.get(0),
    )?;
    if measured {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM task_work_sessions WHERE task_id = ?1 AND actor = ?2 AND harness = ?3",
        params![task_id, actor, REPORTED_HARNESS],
    )?;
    conn.execute(
        "INSERT INTO task_work_sessions \
         (id, task_id, actor, harness, token_hash, started_at, last_heartbeat_at, ended_at, end_reason) \
         VALUES (?1, ?2, ?3, ?4, ?5, datetime('now', ?6), datetime('now'), datetime('now'), ?7)",
        params![
            format!("ws-{}", uuid::Uuid::new_v4().simple()),
            task_id,
            actor,
            REPORTED_HARNESS,
            hash_token(&new_token()),
            format!("-{minutes} minutes"),
            END_RELEASED
        ],
    )?;
    changed_outside_tx(conn);
    Ok(true)
}

/// Ends every open lease of a spawned session. Returns how many it ended.
pub fn close_for_session(
    conn: &Connection,
    harness_session_id: &str,
    reason: &str,
) -> Result<usize> {
    let closed = conn.execute(
        "UPDATE task_work_sessions SET ended_at = datetime('now'), end_reason = ?1 \
         WHERE harness_session_id = ?2 AND ended_at IS NULL",
        params![reason, harness_session_id],
    )?;
    if closed > 0 {
        changed_outside_tx(conn);
    }
    Ok(closed)
}

/// Leases that overlap the last `days` days or are still open, newest first,
/// for drawing actual work on the timeline. Capped at `limit`.
pub fn list_recent_work_sessions(
    conn: &Connection,
    days: i64,
    limit: usize,
) -> Result<Vec<WorkSession>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {LEASE_COLS} FROM task_work_sessions \
         WHERE ended_at IS NULL OR ended_at >= datetime('now', ?1) \
         ORDER BY started_at DESC, rowid DESC LIMIT {limit}"
    ))?;
    let rows = stmt
        .query_map(params![format!("-{days} days")], row_to_lease)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The open lease a spawned session holds, if any.
pub fn lease_for_session(
    conn: &Connection,
    harness_session_id: &str,
) -> Result<Option<WorkSession>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {LEASE_COLS} FROM task_work_sessions \
                 WHERE harness_session_id = ?1 AND ended_at IS NULL"
            ),
            params![harness_session_id],
            row_to_lease,
        )
        .optional()?)
}
