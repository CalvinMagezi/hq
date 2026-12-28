//! Storage and facts for the pulse (`sql/229_pulse.sql`, `hq_core::pulse`).
//!
//! `gather` is the whole of what a pass reads: counts and a hash over ids and statuses, in a few
//! indexed queries. It never reads chat text and never runs a model. Everything the pulse does is
//! one row in the ledger, and a stretch of silence is one row per change of reason.

use crate::rows::RowsExt;
use anyhow::Result;
use hq_core::pulse::{Asks, Episode, FRESH_SECS, Live, Open, State};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

/// Ledger rows older than this are dropped when a row is written.
const LEDGER_KEEP_SECS: i64 = 30 * 24 * 60 * 60;
/// A helper whose computer has not reported it for this long is not known to be working.
const SEEN_FRESH_SECS: i64 = 30 * 60;

/// The helpers of thread ?1 that finished after ?2 (a unix time), looking no further back than ?3.
/// One that ended counts, and so does one that reported done and now rests, still open. A helper
/// is dated by its done report when it gave one, so closing it later is not a second finish.
const FINISHED_HELPERS: &str = "owner_thread = ?1
    AND (status IN ('exited', 'stopped')
         OR (status = 'running' AND done_reported_at IS NOT NULL AND pm_wake IS NULL
             AND last_agent_status IN ('idle', 'done')))
    AND CAST(strftime('%s', COALESCE(done_reported_at, updated_at)) AS INTEGER) > ?2
    AND COALESCE(done_reported_at, updated_at) >= datetime('now', ?3)";

pub const KIND_WRAP: &str = "wrap";
/// A turn that carried a charter's work on, not only wrapped it up.
pub const KIND_CONTINUE: &str = "continue";
/// Today's summary message was started; `detail` is the brief's id.
pub const KIND_DAILY: &str = "daily";
/// The summary was said in fixed words, because its turn left nothing or no lane had room.
pub const KIND_DAILY_PLAIN: &str = "daily_plain";
pub const KIND_ASKED: &str = "asked";
pub const KIND_QUIET_TURN: &str = "quiet_turn";
pub const KIND_OUTREACH: &str = "outreach";
pub const KIND_DORMANT: &str = "dormant";
pub const KIND_RETURN: &str = "return";
pub const KIND_SILENT: &str = "silent";
pub const KIND_WRAP_LOST: &str = "wrap_lost";
pub const KIND_DEFAULT_TAKEN: &str = "default_taken";

pub fn load(conn: &Connection, thread: &str) -> Result<Option<Episode>> {
    Ok(conn
        .query_row(
            "SELECT state, hash, progress_hash, owner_seen_at, wraps, tries, next_try_at, try_due,
                    waking_since, dormant_since, ask_ref, urgent, next_wake_at, silent_rule
             FROM pulse_episodes WHERE thread = ?1",
            params![thread],
            |r| {
                Ok(Episode {
                    state: State::parse(&r.get::<_, String>(0)?),
                    hash: r.get(1)?,
                    progress_hash: r.get(2)?,
                    owner_seen_at: r.get(3)?,
                    wraps: r.get::<_, i64>(4)? as u32,
                    tries: r.get::<_, i64>(5)? as u32,
                    next_try_at: r.get(6)?,
                    try_due: r.get(7)?,
                    waking_since: r.get(8)?,
                    dormant_since: r.get(9)?,
                    ask_ref: r.get(10)?,
                    urgent: r.get::<_, i64>(11)? != 0,
                    next_wake_at: r.get(12)?,
                    silent_rule: r.get(13)?,
                })
            },
        )
        .optional()?)
}

/// Writes the episode, and only when it differs from what is stored (a pass that changes nothing
/// writes nothing).
pub fn save(conn: &Connection, thread: &str, ep: &Episode, now: i64) -> Result<bool> {
    if load(conn, thread)?.as_ref() == Some(ep) {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO pulse_episodes (thread, state, hash, progress_hash, owner_seen_at, wraps, tries,
            next_try_at, try_due, waking_since, dormant_since, ask_ref, urgent, next_wake_at,
            silent_rule, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT(thread) DO UPDATE SET
            state = excluded.state, hash = excluded.hash, progress_hash = excluded.progress_hash,
            owner_seen_at = excluded.owner_seen_at, wraps = excluded.wraps, tries = excluded.tries,
            next_try_at = excluded.next_try_at, try_due = excluded.try_due,
            waking_since = excluded.waking_since, dormant_since = excluded.dormant_since,
            ask_ref = excluded.ask_ref, urgent = excluded.urgent,
            next_wake_at = excluded.next_wake_at, silent_rule = excluded.silent_rule,
            updated_at = excluded.updated_at",
        params![
            thread,
            ep.state.as_str(),
            ep.hash,
            ep.progress_hash,
            ep.owner_seen_at,
            ep.wraps,
            ep.tries,
            ep.next_try_at,
            ep.try_due,
            ep.waking_since,
            ep.dormant_since,
            ep.ask_ref,
            i64::from(ep.urgent),
            ep.next_wake_at,
            ep.silent_rule,
            now
        ],
    )?;
    Ok(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerRow {
    pub at: i64,
    pub kind: String,
    pub detail: String,
}

/// One row of what the pulse did or why it kept quiet. `detail` is a fixed word or an id.
pub fn log(conn: &Connection, thread: &str, now: i64, kind: &str, detail: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO pulse_ledger (thread, at, kind, detail) VALUES (?1, ?2, ?3, ?4)",
        params![thread, now, kind, detail],
    )?;
    conn.execute(
        "DELETE FROM pulse_ledger WHERE at < ?1",
        params![now - LEDGER_KEEP_SECS],
    )?;
    Ok(())
}

/// Ledger rows for a thread since `since`, oldest first.
pub fn ledger_since(conn: &Connection, thread: &str, since: i64) -> Result<Vec<LedgerRow>> {
    let mut stmt = conn.prepare(
        "SELECT at, kind, detail FROM pulse_ledger WHERE thread = ?1 AND at >= ?2 ORDER BY id",
    )?;
    let rows = stmt
        .query_map(params![thread, since], |r| {
            Ok(LedgerRow {
                at: r.get(0)?,
                kind: r.get(1)?,
                detail: r.get(2)?,
            })
        })?
        .readable()?;
    Ok(rows)
}

/// The pulse in a few plain lines for `_system/HEARTBEAT.md`: the state, and what it did in the
/// last day. Reads one row and a handful of ledger rows, no chat text.
pub fn summary(conn: &Connection, thread: &str, now: i64) -> Result<String> {
    let Some(ep) = load(conn, thread)? else {
        return Ok("- State: not started (no pass has run yet)\n".to_string());
    };
    let mut out = format!("- State: {}\n", ep.state.as_str());
    if ep.tries > 0 {
        out.push_str(&format!("- Notices tried this episode: {}\n", ep.tries));
    }
    let rows = ledger_since(conn, thread, now - 24 * 60 * 60)?;
    for row in rows.iter().rev().take(5).rev() {
        let at = chrono::DateTime::from_timestamp(row.at, 0)
            .map(|d| d.format("%Y-%m-%d %H:%MZ").to_string())
            .unwrap_or_default();
        out.push_str(&format!("- {at} {}: {}\n", row.kind, row.detail));
    }
    Ok(out)
}

/// When HQ last said what had finished: a wrap turn or the day's summary. A turn under a charter
/// does not count, because it is silent.
pub fn told_at(conn: &Connection, thread: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(at), 0) FROM pulse_ledger WHERE thread = ?1 AND kind IN (?2, ?3, ?4)",
        params![thread, KIND_WRAP, KIND_DAILY, KIND_DAILY_PLAIN],
        |r| r.get(0),
    )?)
}

/// Where the summary built from brief `brief_id` stands: when its turn started, and whether it was
/// said in fixed words.
pub fn daily_said(conn: &Connection, thread: &str, brief_id: &str) -> Result<(Option<i64>, bool)> {
    Ok(conn.query_row(
        "SELECT MAX(CASE WHEN kind = ?3 THEN at END), COALESCE(MAX(kind = ?4), 0)
         FROM pulse_ledger WHERE thread = ?1 AND detail = ?2 AND kind IN (?3, ?4)",
        params![thread, brief_id, KIND_DAILY, KIND_DAILY_PLAIN],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

/// What one pass reads for a thread, minus whether a chat turn is running (the caller knows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gathered {
    pub live: Live,
    pub open: Open,
    pub asks: Asks,
    pub hash: String,
    pub progress_hash: String,
}

pub fn gather(conn: &Connection, thread: &str, now: i64, owner_seen: i64) -> Result<Gathered> {
    let fresh = format!("-{FRESH_SECS} seconds");
    let count = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> Result<u32> {
        Ok(conn.query_row(sql, p, |r| r.get::<_, i64>(0))? as u32)
    };
    // Working, or with a look still owed by HQ. Idle, done and waiting-at-a-prompt helpers are not
    // work in progress: left open for hours they muted the "done" message.
    let helpers = count(
        "SELECT COUNT(*) FROM harness_sessions
         WHERE owner_thread = ?1 AND status = 'running'
           AND (pm_wake IS NOT NULL OR last_agent_status IS NULL
                OR last_agent_status NOT IN ('idle', 'done', 'blocked'))
           AND COALESCE(last_seen_at, updated_at) >= datetime('now', ?2)",
        &[&thread, &format!("-{SEEN_FRESH_SECS} seconds")],
    )?;
    let subagents = count(
        "SELECT COUNT(*) FROM subagent_runs WHERE thread_id = ?1 AND settled_at IS NULL
           AND last_activity_at >= ?2",
        &[&thread, &(now - FRESH_SECS)],
    )?;
    let queued = count(
        "SELECT COUNT(*) FROM refill_waits WHERE thread = ?1",
        &[&thread],
    )?;
    let review = count(
        concat!(
            "SELECT COUNT(*) FROM tasks t WHERE t.status = 'ready_for_review' \
             AND t.updated_at >= datetime('now', ?1) AND NOT ",
            crate::tasks::quiet_review_sql!()
        ),
        &[&fresh],
    )?;
    let blocked = count(
        "SELECT COUNT(*) FROM tasks WHERE status = 'blocked' AND updated_at >= datetime('now', ?1)",
        &[&fresh],
    )?;
    let idle_in_progress = count(
        "SELECT COUNT(*) FROM tasks t WHERE t.status = 'in_progress' AND t.updated_at >= datetime('now', ?1)
           AND NOT EXISTS (SELECT 1 FROM task_work_sessions w WHERE w.task_id = t.id AND w.ended_at IS NULL)",
        &[&fresh],
    )?;
    let finished_unseen = count(
        &format!("SELECT COUNT(*) FROM harness_sessions WHERE {FINISHED_HELPERS}"),
        &[&thread, &owner_seen, &fresh],
    )?;
    let mut parts: Vec<String> = Vec::new();
    let mut collect = |sql: &str, p: &[&dyn rusqlite::ToSql], tag: &str| -> Result<()> {
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(p, |r| {
            Ok(format!(
                "{tag}:{}:{}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?
            ))
        })?;
        parts.extend(rows.readable()?);
        Ok(())
    };
    collect(
        "SELECT id, status FROM harness_sessions WHERE owner_thread = ?1 AND updated_at >= datetime('now', ?2) ORDER BY id",
        &[&thread, &fresh],
        "s",
    )?;
    collect(
        "SELECT id, status FROM tasks WHERE status <> 'complete' AND updated_at >= datetime('now', ?1) ORDER BY id",
        &[&fresh],
        "t",
    )?;
    collect(
        "SELECT run_id, exec_status FROM subagent_runs WHERE thread_id = ?1 AND last_activity_at >= ?2 ORDER BY run_id",
        &[&thread, &(now - FRESH_SECS)],
        "r",
    )?;
    let hash = digest(&parts);
    let mut moved = parts.clone();
    let mut heads = conn.prepare(
        "SELECT c.session_id, COALESCE(c.last_head, '') FROM session_checkouts c
         JOIN harness_sessions s ON s.id = c.session_id
         WHERE s.owner_thread = ?1 AND s.updated_at >= datetime('now', ?2) ORDER BY c.session_id",
    )?;
    moved.extend(
        heads
            .query_map(params![thread, fresh], |r| {
                Ok(format!(
                    "h:{}:{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?
                ))
            })?
            .readable()?,
    );
    Ok(Gathered {
        live: Live {
            chat_turn: false,
            helpers,
            subagents,
            queued,
        },
        open: Open {
            review,
            blocked,
            idle_in_progress,
            finished_unseen,
        },
        asks: asks_facts(conn, now)?,
        hash,
        progress_hash: digest(&moved),
    })
}

/// The `ask_owner` cards waiting on the owner, as counts, and how many carry a reversible default.
fn asks_facts(conn: &Connection, now: i64) -> Result<Asks> {
    let waiting = crate::owner_asks::waiting(conn, now)?;
    Ok(Asks {
        waiting: waiting.len() as u32,
        oldest: waiting.first().map_or(0, |w| w.ask.created_at),
        defaults: waiting
            .iter()
            .filter(|w| default_of(&w.ask).is_some())
            .count() as u32,
        newest_default: waiting
            .iter()
            .filter(|w| default_of(&w.ask).is_some())
            .map(|w| w.ask.created_at)
            .max()
            .unwrap_or(0),
    })
}

/// The reversible default of an ask, if it has one: only a single-choice R0 ask whose option still
/// exists. The tool refuses anything else, and this checks again at the moment it is used.
pub fn default_of(ask: &crate::owner_asks::Ask) -> Option<(String, String)> {
    if ask.risk != "R0" {
        return None;
    }
    let default: hq_core::ask::DefaultAfter =
        serde_json::from_str(ask.default_after_json.as_deref()?).ok()?;
    if default.after != hq_core::ask::AFTER_THIRD_TRY {
        return None;
    }
    let questions: Vec<hq_core::ask::AskQuestion> =
        serde_json::from_str(&ask.questions_json).ok()?;
    let [q] = questions.as_slice() else {
        return None;
    };
    (!q.multi && q.options.iter().any(|o| o.id == default.option))
        .then(|| (q.id.clone(), default.option))
}

/// How many times the waiting question cards have been put to the owner (2 or 3: try 1 is the card's
/// own notice) and whether that was the last call. `None` while the ladder has not repeated them.
/// One indexed read, for the card the apps draw.
pub fn ask_nudge(conn: &Connection) -> Option<(u32, bool)> {
    let tries: i64 = conn
        .query_row(
            "SELECT tries FROM pulse_episodes
             WHERE ask_ref LIKE 'ask:%' AND state IN ('needs_owner', 'dormant') LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()?;
    (tries >= 2).then_some((tries as u32, tries as u32 >= hq_core::pulse::MAX_TRIES))
}

/// Whether HQ answered this ask itself, after three unanswered tries.
pub fn default_taken(conn: &Connection, ask_id: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM pulse_ledger WHERE kind = ?1 AND detail = ?2 LIMIT 1",
            params![KIND_DEFAULT_TAKEN, ask_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Takes the note back when the answer could not be stored after all.
pub fn forget_default(conn: &Connection, ask_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM pulse_ledger WHERE kind = ?1 AND detail = ?2",
        params![KIND_DEFAULT_TAKEN, ask_id],
    )?;
    Ok(())
}

/// The owner's sleep hours: their own answer on the Notifications card, else `default_spec` (the
/// config's quiet hours), read in their time zone at `now`.
pub fn sleep_window(
    db: &crate::Database,
    default_spec: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<hq_core::pulse::Sleep> {
    let spec = crate::owner_prefs::quiet_hours(db).unwrap_or_else(|| default_spec.to_string());
    let offset = crate::owner_clock::local(db, now)
        .offset()
        .local_minus_utc();
    hq_core::pulse::Sleep::parse(&spec, i64::from(offset))
}

/// The ids a wrap turn is told about, so it can look them up. Display ids only: a title may have
/// come from outside text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detail {
    pub finished: Vec<String>,
    pub review: Vec<String>,
    pub blocked: Vec<String>,
    pub idle: Vec<String>,
}

const DETAIL_ROWS: usize = 6;

pub fn detail(conn: &Connection, thread: &str, owner_seen: i64) -> Result<Detail> {
    let fresh = format!("-{FRESH_SECS} seconds");
    let ids = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> Result<Vec<String>> {
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(p, |r| r.get::<_, String>(0))?;
        Ok(rows.readable()?)
    };
    let task_ids = |status: &str| {
        ids(
            &format!(
                "SELECT display_id FROM tasks WHERE status = ?1 AND updated_at >= datetime('now', ?2)
                 ORDER BY updated_at DESC LIMIT {DETAIL_ROWS}"
            ),
            &[&status, &fresh],
        )
    };
    Ok(Detail {
        finished: ids(
            &format!(
                "SELECT id FROM harness_sessions WHERE {FINISHED_HELPERS}
                 ORDER BY COALESCE(done_reported_at, updated_at) DESC LIMIT {DETAIL_ROWS}"
            ),
            &[&thread, &owner_seen, &fresh],
        )?,
        review: ids(
            concat!(
                "SELECT t.display_id FROM tasks t WHERE t.status = 'ready_for_review' \
                 AND t.updated_at >= datetime('now', ?1) AND NOT ",
                crate::tasks::quiet_review_sql!(),
                " ORDER BY t.updated_at DESC LIMIT 6"
            ),
            &[&fresh],
        )?,
        blocked: task_ids("blocked")?,
        idle: ids(
            &format!(
                "SELECT t.display_id FROM tasks t WHERE t.status = 'in_progress' AND t.updated_at >= datetime('now', ?1)
                   AND NOT EXISTS (SELECT 1 FROM task_work_sessions w WHERE w.task_id = t.id AND w.ended_at IS NULL)
                 ORDER BY t.updated_at DESC LIMIT {DETAIL_ROWS}"
            ),
            &[&fresh],
        )?,
    })
}

/// What a finished wrap turn left in the chat: the message and whether it asks the owner something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrapReply {
    pub message_id: String,
    pub content: String,
    pub has_quick_replies: bool,
}

/// The reply of the wrap turn that started at `waking_since`, if it left one. A wrap that said
/// `NO_REPLY` saves nothing.
pub fn wrap_reply(conn: &Connection, thread: &str, waking_since: i64) -> Result<Option<WrapReply>> {
    Ok(conn
        .query_row(
            "SELECT message_id, content,
                    COALESCE(json_array_length(json_extract(meta, '$.quick_replies')), 0)
             FROM chat_messages
             WHERE thread_id = ?1 AND role = 'assistant'
               AND json_extract(meta, '$.driver.mode') = ?2
               AND json_extract(meta, '$.driver.waking_since') = ?3
             ORDER BY rowid DESC LIMIT 1",
            params![thread, WRAP_MODE, waking_since],
            |r| {
                Ok(WrapReply {
                    message_id: r.get(0)?,
                    content: r.get(1)?,
                    has_quick_replies: r.get::<_, i64>(2)? > 0,
                })
            },
        )
        .optional()?)
}

/// The driver mode a wrap turn is saved under (`meta.driver.mode`).
pub const WRAP_MODE: &str = "pulse_wrap";

/// The earliest moment every lane in `lanes` is usable again, when any of them has a window at or
/// past `block_percent` that has not reset yet. Read from the stored samples only: the pulse never
/// asks a host or a vendor. `None` means nothing is known to be blocked.
pub fn lanes_free_at(
    conn: &Connection,
    lanes: &[&str],
    block_percent: f64,
    now: i64,
) -> Result<Option<i64>> {
    let mut free_at: Option<i64> = None;
    for sample in crate::lane_quota_samples::latest_per_lane(conn)? {
        if !lanes.contains(&sample.quota.lane.as_str()) {
            continue;
        }
        for w in &sample.quota.windows {
            let (Some(used), Some(resets)) = (w.used_percent, w.resets_at) else {
                continue;
            };
            let resets = resets.timestamp();
            if used >= block_percent && resets > now {
                free_at = Some(free_at.map_or(resets, |at| at.max(resets)));
            }
        }
    }
    Ok(free_at)
}

fn digest(parts: &[String]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0]);
    }
    let out = h.finalize();
    out.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests;
