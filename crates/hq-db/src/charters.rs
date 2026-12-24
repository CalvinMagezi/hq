//! Charters, their grants and their log (`sql/231_charters.sql`). A charter's own rules live in
//! `hq_core::charter`; this module stores and reads rows. Only the `charter` tool, after the owner
//! approved the call, creates one, and a grant is added only from the owner's answer.

use anyhow::{Result, bail};
use hq_core::charter::{Allowance, Charter, Class, EndWhy, Fields, Pace, Scope};
use rusqlite::{OptionalExtension, Row as SqlRow, params};
use serde_json::Value;

use crate::Database;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub scope: String,
    pub goal: String,
    pub done: Vec<String>,
    pub hosts: Vec<String>,
    pub folders: Vec<String>,
    pub repos: Vec<String>,
    pub tasks: Vec<String>,
    pub classes: Vec<String>,
    pub expected: Vec<String>,
    pub reserve_percent: f64,
    pub pace_to: String,
    pub metered_soft_cents: Option<i64>,
    pub helpers_at_once: i64,
    pub no_progress_turns: i64,
    pub time_limit_secs: i64,
    pub created_at: i64,
    pub ends_at: i64,
    pub no_progress_count: i64,
    pub next_wake_at: Option<i64>,
    pub wait_line: Option<String>,
}

fn list(text: String) -> Vec<String> {
    serde_json::from_str(&text).unwrap_or_default()
}

fn read(r: &SqlRow<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get("id")?,
        scope: r.get("scope")?,
        goal: r.get("goal")?,
        done: list(r.get("done")?),
        hosts: list(r.get("hosts")?),
        folders: list(r.get("folders")?),
        repos: list(r.get("repos")?),
        tasks: list(r.get("tasks")?),
        classes: r
            .get::<_, String>("classes")?
            .split(',')
            .map(str::to_string)
            .collect(),
        expected: list(r.get("expected")?),
        reserve_percent: r.get("reserve_percent")?,
        pace_to: r.get("pace_to")?,
        metered_soft_cents: r.get("metered_soft_cents")?,
        helpers_at_once: r.get("helpers_at_once")?,
        no_progress_turns: r.get("no_progress_turns")?,
        time_limit_secs: r.get("time_limit_secs")?,
        created_at: r.get("created_at")?,
        ends_at: r.get("ends_at")?,
        no_progress_count: r.get("no_progress_count")?,
        next_wake_at: r.get("next_wake_at")?,
        wait_line: r.get("wait_line")?,
    })
}

fn json(items: &[String]) -> String {
    serde_json::to_string(items).unwrap_or_else(|_| "[]".into())
}

impl Row {
    /// The charter this row stores, built again through `hq_core::charter` so a row that was
    /// changed outside HQ cannot widen one.
    pub fn charter(&self) -> Result<Charter, String> {
        let classes: Vec<Class> = self
            .classes
            .iter()
            .filter_map(|c| Class::parse(c))
            .collect();
        let pace = if self.pace_to == "block" {
            Pace::Block
        } else {
            Pace::Warn
        };
        let allowance = Allowance::new(self.reserve_percent, pace, self.metered_soft_cents)?;
        Charter::from_fields(Fields {
            goal: &self.goal,
            done: self.done.clone(),
            scope: Scope {
                hosts: self.hosts.clone(),
                folders: self.folders.clone(),
                repos: self.repos.clone(),
                tasks: self.tasks.clone(),
            },
            classes: Some(classes),
            allowance: Some(allowance),
            helpers_at_once: Some(self.helpers_at_once),
            no_progress_turns: Some(self.no_progress_turns),
            time_limit_secs: Some(self.time_limit_secs),
            expected: self.expected.clone(),
            walk_away: self.scope == hq_core::walk_away::SCOPE,
        })
    }

    /// The facts the charter's clock and progress rule need.
    pub fn state(&self, now: i64) -> hq_core::charter::State {
        hq_core::charter::State {
            age_secs: (now - self.created_at).max(0),
            no_progress: self.no_progress_count,
            ended: false,
        }
    }
}

/// What helpers on the given lanes have spent since `since`, in US cents, from the usage ledger
/// rows the harness collector wrote under their session ids. The charter's metered soft line
/// reads it (`hq_core::charter::Allowance::metered_soft_cents`).
pub fn lane_spend_cents(db: &Database, since: i64, lanes: &[String]) -> Result<i64> {
    if lanes.is_empty() {
        return Ok(0);
    }
    let per_lane: Vec<(String, f64)> = db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT h.harness, COALESCE(SUM(o.cost_usd), 0) FROM task_outcomes o
             JOIN harness_sessions h ON h.id = o.session_id
             WHERE o.origin = 'harness' AND o.recorded_at >= ?1
             GROUP BY h.harness",
        )?;
        let rows = stmt.query_map(params![since], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<(String, f64)>>>()?)
    })?;
    let usd: f64 = per_lane
        .iter()
        .filter(|(lane, _)| lanes.iter().any(|l| l == lane))
        .map(|(_, usd)| usd)
        .sum();
    Ok((usd * 100.0).round() as i64)
}

/// Stores a new charter for `scope`, ending the one it had (a second charter is a second approval).
pub fn create(db: &Database, scope: &str, c: &Charter, now: i64) -> Result<Row> {
    let id = format!("charter-{}", uuid::Uuid::new_v4().simple());
    let classes: Vec<&str> = c.classes().iter().map(|k| k.as_str()).collect();
    let pace = match c.allowance().pace() {
        Pace::Warn => "warn",
        Pace::Block => "block",
    };
    let s = c.scope();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE charters SET ended_at = ?2, ended_why = 'replaced'
             WHERE scope = ?1 AND ended_at IS NULL",
            params![scope, now],
        )?;
        conn.execute(
            "INSERT INTO charters (id, scope, goal, done, hosts, folders, repos, tasks, classes,
                expected, reserve_percent, pace_to, metered_soft_cents, helpers_at_once,
                no_progress_turns, time_limit_secs, created_at, ends_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                id,
                scope,
                c.goal(),
                json(c.done()),
                json(&s.hosts),
                json(&s.folders),
                json(&s.repos),
                json(&s.tasks),
                classes.join(","),
                json(c.expected()),
                c.allowance().reserve_percent(),
                pace,
                c.allowance().metered_soft_cents(),
                c.helpers_at_once(),
                c.no_progress_turns(),
                c.time_limit_secs(),
                now,
                now + c.time_limit_secs(),
            ],
        )?;
        Ok(())
    })?;
    get(db, &id)?.ok_or_else(|| anyhow::anyhow!("the charter was not stored"))
}

pub fn get(db: &Database, id: &str) -> Result<Option<Row>> {
    db.with_conn(|c| {
        Ok(
            c.query_row("SELECT * FROM charters WHERE id = ?1", params![id], read)
                .optional()?,
        )
    })
}

/// The newest charter of chat `scope`, in force or over, for its brief.
pub fn latest_for_scope(db: &Database, scope: &str) -> Result<Option<Row>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT * FROM charters WHERE scope = ?1 ORDER BY created_at DESC LIMIT 1",
            params![scope],
            read,
        )
        .optional()?)
    })
}

/// When and why a charter ended, or `None` while it is in force or when it is unknown.
pub fn ended(db: &Database, id: &str) -> Result<Option<(i64, String)>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT ended_at, COALESCE(ended_why, '') FROM charters
             WHERE id = ?1 AND ended_at IS NOT NULL",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    })
}

/// The charter in force for chat `scope` at `now`: not ended, not past its time, not out of
/// turns that made progress. A charter that ran out is ended here too, so nothing waits for a
/// sweep to take its boundaries back.
pub fn active_for_scope(db: &Database, scope: &str, now: i64) -> Result<Option<Row>> {
    let row = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT * FROM charters WHERE scope = ?1 AND ended_at IS NULL ORDER BY created_at DESC LIMIT 1",
            params![scope],
            read,
        )
        .optional()?)
    })?;
    let Some(row) = row else { return Ok(None) };
    let why = if now >= row.ends_at {
        Some(EndWhy::TimeUp)
    } else if scope != hq_core::walk_away::SCOPE && row.no_progress_count >= row.no_progress_turns {
        Some(EndWhy::NoProgress)
    } else {
        None
    };
    match why {
        Some(w) => {
            end(db, &row.id, w, now)?;
            Ok(None)
        }
        None => Ok(Some(row)),
    }
}

/// Every charter in force at `now`, whichever chat holds it.
pub fn active(db: &Database, now: i64) -> Result<Vec<Row>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT * FROM charters WHERE ended_at IS NULL AND ends_at > ?1 ORDER BY created_at",
        )?;
        let rows = stmt.query_map(params![now], read)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Ends one charter. False when it was already over, so the first reason stands.
pub fn end(db: &Database, id: &str, why: EndWhy, now: i64) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE charters SET ended_at = ?2, ended_why = ?3, next_wake_at = NULL
             WHERE id = ?1 AND ended_at IS NULL",
            params![id, now, why.as_str()],
        )?;
        Ok(n > 0)
    })
}

/// The owner's walk-away charter in force at `now`, if any (`hq_core::walk_away`).
pub fn walk_away_now(db: &Database, now: i64) -> Result<Option<Row>> {
    active_for_scope(db, hq_core::walk_away::SCOPE, now)
}

/// The newest walk-away and when it ended, or will: the one in force, or the last one there was.
/// What was raised between its start and that moment was set aside, not asked.
pub fn last_walk_away(db: &Database) -> Result<Option<(Row, i64)>> {
    let Some(row) = latest_for_scope(db, hq_core::walk_away::SCOPE)? else {
        return Ok(None);
    };
    let end = ended(db, &row.id)?.map_or(row.ends_at, |(at, _)| at.min(row.ends_at));
    Ok(Some((row, end)))
}

/// Whether the owner is walking away at `now`. A store that cannot be read says no.
pub fn walking_away(db: &Database, now: i64) -> bool {
    walk_away_now(db, now).ok().flatten().is_some()
}

/// Moves a charter's end later by `extra` seconds, never past `latest` (unix seconds). Returns the
/// new end, or `None` when the charter is not in force. The time limit grows with it, so the
/// charter's own clock reads the same end.
pub fn extend(db: &Database, id: &str, extra: i64, latest: i64, now: i64) -> Result<Option<i64>> {
    db.with_conn(|c| {
        let row: Option<(i64, i64)> = c
            .query_row(
                "SELECT ends_at, created_at FROM charters WHERE id = ?1 AND ended_at IS NULL AND ends_at > ?2",
                params![id, now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((ends_at, created_at)) = row else {
            return Ok(None);
        };
        let new_end = (ends_at + extra).min(latest);
        c.execute(
            "UPDATE charters SET ends_at = ?2, time_limit_secs = ?3 WHERE id = ?1",
            params![id, new_end, new_end - created_at],
        )?;
        Ok(Some(new_end))
    })
}

/// The owner's Stop for one chat: ends its charter in force. The ended row, or `None`.
pub fn end_scope(db: &Database, scope: &str, why: EndWhy, now: i64) -> Result<Option<Row>> {
    let Some(row) = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT * FROM charters WHERE scope = ?1 AND ended_at IS NULL ORDER BY created_at DESC LIMIT 1",
            params![scope],
            read,
        )
        .optional()?)
    })?
    else {
        return Ok(None);
    };
    end(db, &row.id, why, now)?;
    Ok(Some(row))
}

/// "Stop everything": ends every charter of every chat before any helper is stopped.
pub fn end_all(db: &Database, now: i64) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "UPDATE charters SET ended_at = ?1, ended_why = 'stop_everything', next_wake_at = NULL
             WHERE ended_at IS NULL",
            params![now],
        )?)
    })
}

/// Ends the charters whose time is up and returns them, for the brief. The charter's own reading
/// (`active_for_scope`) never waits for this.
pub fn sweep_expired(db: &Database, now: i64) -> Result<Vec<Row>> {
    let due = db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT * FROM charters WHERE ended_at IS NULL AND ends_at <= ?1")?;
        let rows = stmt.query_map(params![now], read)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;
    let mut ended_rows = Vec::new();
    for row in due {
        if end(db, &row.id, EndWhy::TimeUp, now)? {
            ended_rows.push(row);
        }
    }
    Ok(ended_rows)
}

/// Charters that ended at or after `since` (the owner's return brief is raised once for each).
pub fn ended_since(db: &Database, since: i64) -> Result<Vec<Row>> {
    db.with_conn(|c| {
        let mut stmt =
            c.prepare("SELECT * FROM charters WHERE ended_at >= ?1 ORDER BY ended_at")?;
        let rows = stmt.query_map(params![since], read)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// Records one turn's progress fields (the pulse hashes new commits, task status changes and
/// helper results into `hash`). Unchanged for `no_progress_turns` in a row ends the charter with
/// `no_progress`. Returns the count after this turn and whether the charter just ended.
pub fn note_progress(db: &Database, id: &str, hash: &str, now: i64) -> Result<(i64, bool)> {
    let Some(row) = get(db, id)? else {
        bail!("no such charter");
    };
    let previous: Option<String> = db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT progress_hash FROM charters WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?)
    })?;
    let count =
        hq_core::charter::next_no_progress(row.no_progress_count, previous.as_deref(), hash);
    db.with_conn(|c| {
        c.execute(
            "UPDATE charters SET progress_hash = ?2, no_progress_count = ?3
             WHERE id = ?1 AND ended_at IS NULL",
            params![id, hash, count],
        )?;
        Ok(())
    })?;
    let over = count >= row.no_progress_turns;
    if over {
        end(db, id, EndWhy::NoProgress, now)?;
    }
    Ok((count, over))
}

/// Remembers that every lane is out of room until `wake_at` (the earliest reset), and the one line
/// the owner reads about it. True the first time, so the owner is told once; the same wake again
/// changes nothing.
pub fn note_wait(db: &Database, id: &str, wake_at: i64, line: &str) -> Result<bool> {
    db.with_conn(|c| {
        let n = c.execute(
            "UPDATE charters SET next_wake_at = ?2, wait_line = ?3
             WHERE id = ?1 AND ended_at IS NULL AND (next_wake_at IS NULL OR next_wake_at != ?2)",
            params![id, wake_at, line],
        )?;
        Ok(n > 0)
    })
}

/// A lane has room again: the wait is over.
pub fn clear_wait(db: &Database, id: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE charters SET next_wake_at = NULL, wait_line = NULL WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    })
}

// --- grants ---------------------------------------------------------------------------------

/// What a stored grant matches: every named argument must be a string equal to the value, or start
/// with it when the value ends in `*`.
pub fn pattern_matches(pattern: &Value, args: &Value) -> bool {
    let Some(map) = pattern.as_object().filter(|m| !m.is_empty()) else {
        return false;
    };
    map.iter().all(|(k, want)| {
        let (Some(want), Some(have)) = (want.as_str(), args.get(k).and_then(Value::as_str)) else {
            return false;
        };
        match want.strip_suffix('*') {
            Some(prefix) => !prefix.is_empty() && have.starts_with(prefix),
            None => have == want,
        }
    })
}

/// Adds a grant answered "for this charter". Refused for a tool that is the floor by name, and for
/// a pattern that names nothing (it would cover every call of the tool).
pub fn add_grant(
    db: &Database,
    charter_id: &str,
    tool: &str,
    pattern: &Value,
    now: i64,
) -> Result<bool> {
    if let Some(floor) = hq_core::charter::floor_of_tool(tool) {
        bail!("{tool} always asks: {}", floor.why());
    }
    if !pattern.as_object().is_some_and(|m| !m.is_empty()) {
        bail!("a grant names the arguments it covers");
    }
    let text = serde_json::to_string(pattern)?;
    db.with_conn(|c| {
        let n = c.execute(
            "INSERT OR IGNORE INTO charter_grants (charter_id, tool, pattern, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![charter_id, tool, text, now],
        )?;
        Ok(n > 0)
    })
}

/// Whether a grant of `charter_id` covers this call. The use is counted. Never for a tool that is
/// the floor by name, whatever rows exist.
pub fn grant_covers(
    db: &Database,
    charter_id: &str,
    tool: &str,
    args: &Value,
    now: i64,
) -> Result<bool> {
    if hq_core::charter::floor_of_tool(tool).is_some() {
        return Ok(false);
    }
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT id, pattern FROM charter_grants WHERE charter_id = ?1 AND tool = ?2",
        )?;
        let rows = stmt
            .query_map(params![charter_id, tool], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, pattern) in rows {
            let Ok(pattern) = serde_json::from_str::<Value>(&pattern) else {
                continue;
            };
            if pattern_matches(&pattern, args) {
                c.execute(
                    "UPDATE charter_grants SET uses = uses + 1, last_used_at = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// Removes log rows older than 90 days; the table refuses any younger delete.
pub fn prune(db: &Database) -> Result<usize> {
    db.with_conn(|c| {
        Ok(c.execute(
            "DELETE FROM charter_audit
             WHERE at < CAST(strftime('%s', 'now') AS INTEGER) - 90 * 86400",
            [],
        )?)
    })
}

pub fn grant_count(db: &Database, charter_id: &str) -> Result<i64> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT COUNT(*) FROM charter_grants WHERE charter_id = ?1",
            params![charter_id],
            |r| r.get(0),
        )?)
    })
}

// --- the log --------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub at: i64,
    pub class: String,
    pub tool: String,
    pub subject: String,
    pub verdict: String,
    pub why: String,
}

fn clip(s: &str) -> String {
    s.chars().take(300).collect()
}

/// Adds one row for `charter`. `class` is `Class::as_str` (or `floor:<name>`), `verdict` the word
/// of `Cover::verdict`.
pub fn append(
    db: &Database,
    charter: &str,
    (class, tool, subject, verdict, why): (&str, &str, &str, &str, &str),
    now: i64,
) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO charter_audit (charter_id, at, class, tool, subject, verdict, why)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![charter, now, class, tool, clip(subject), verdict, clip(why)],
        )?;
        Ok(())
    })
}

/// The newest `limit` rows of `charter`, oldest first.
pub fn log(db: &Database, charter: &str, limit: usize) -> Result<Vec<Entry>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT at, class, tool, subject, verdict, why FROM (
                 SELECT * FROM charter_audit WHERE charter_id = ?1 ORDER BY id DESC LIMIT ?2
             ) ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![charter, limit as i64], |r| {
            Ok(Entry {
                at: r.get(0)?,
                class: r.get(1)?,
                tool: r.get(2)?,
                subject: r.get(3)?,
                verdict: r.get(4)?,
                why: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

#[cfg(test)]
mod tests;
