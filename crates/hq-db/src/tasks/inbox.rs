//! An agent's inbox: what happened on the tasks it cares about since it last touched them.
//!
//! No state of its own and no new message system: task threads stay the channel. A task is the
//! agent's business when it held it, is assigned to it, created it, waits on it, was named in a
//! comment there, or asked about it. "New" means newer than the agent's own last comment, status
//! move or lease on that task, so answering or picking a task up reads it.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// How far back the inbox looks when the caller does not say.
pub const INBOX_DEFAULT_SINCE_HOURS: i64 = 72;
/// The furthest back it looks.
pub const INBOX_MAX_SINCE_HOURS: i64 = 720;
pub const INBOX_DEFAULT_LIMIT: usize = 20;
pub const INBOX_MAX_LIMIT: usize = 100;
/// Longest comment text an entry carries; the thread has the rest.
const TEXT_CHARS: usize = 400;
/// An outside agent posting the same words on a task again within this many minutes is a retry.
const REPEAT_WINDOW_MINUTES: i64 = 10;
/// The first words of the line a claim writes. Routine claims are not news.
const CLAIM_LINE: &str = "Work lease started by ";

#[derive(Debug, Clone)]
pub struct InboxQuery<'a> {
    /// Every name this agent goes by: its lease name and the names tasks are assigned to it by.
    pub names: &'a [String],
    /// Task ids or display ids the caller wants to hear about whether or not they are its own.
    pub watch: &'a [String],
    /// Only what is newer than this (the `as_of` of an earlier read).
    pub after: Option<&'a str>,
    pub since_hours: i64,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct InboxItem {
    /// The task's internal id, for the caller's access check. Not part of the answer.
    #[serde(skip)]
    pub task_id: String,
    pub task: String,
    pub title: String,
    /// `comment`, or the status the task reached: `complete`, `blocked`, `ready_for_review`.
    pub kind: String,
    pub by: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub at: String,
    pub text: String,
    /// Why it is in this inbox: `mentioned`, `held`, `assigned`, `created`, `waiting_on`,
    /// `watched`.
    pub because: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inbox {
    pub items: Vec<InboxItem>,
    /// Items left out by `limit`.
    pub more: usize,
    /// Pass as `after` next time to hear only what is newer.
    pub as_of: String,
}

fn clip(text: &str) -> String {
    let flat = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= TEXT_CHARS {
        return flat;
    }
    let cut: String = flat.chars().take(TEXT_CHARS).collect();
    format!("{cut}…")
}

/// Whether `body` names one of `names` as `@name`, ending there.
fn mentions(body: &str, names: &BTreeSet<String>) -> bool {
    let lower = body.to_ascii_lowercase();
    let part_of_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | ':');
    names.iter().any(|name| {
        let at = format!("@{name}");
        lower
            .match_indices(&at)
            .any(|(i, _)| !lower[i + at.len()..].starts_with(part_of_name))
    })
}

fn ids(conn: &Connection, sql: &str, value: &str, extra: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt
        .query_map(params![value, extra], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The tasks that are this agent's business, each with why.
fn relevant(
    conn: &Connection,
    names: &BTreeSet<String>,
    watch: &[String],
    window: &str,
) -> Result<BTreeMap<String, BTreeSet<&'static str>>> {
    let mut out: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
    for name in names {
        let found = [
            (
                "held",
                "SELECT task_id FROM task_work_sessions WHERE lower(actor) = ?1 \
                 AND COALESCE(ended_at, last_heartbeat_at) >= datetime('now', ?2)",
            ),
            (
                "assigned",
                "SELECT a.task_id FROM task_assignees a JOIN tasks t ON t.id = a.task_id \
                 WHERE lower(a.assignee) = ?1 AND t.archived_at IS NULL \
                 AND t.updated_at >= datetime('now', ?2)",
            ),
            (
                "created",
                "SELECT id FROM tasks WHERE lower(created_by) = ?1 AND archived_at IS NULL \
                 AND updated_at >= datetime('now', ?2)",
            ),
        ];
        for (why, sql) in found {
            for id in ids(conn, sql, name, window)? {
                out.entry(id).or_default().insert(why);
            }
        }
        // A mention is found by its text first, then checked for a whole name.
        let mut stmt = conn.prepare(
            "SELECT task_id, body FROM task_comments \
             WHERE instr(lower(body), '@' || ?1) > 0 AND created_at >= datetime('now', ?2)",
        )?;
        let named = stmt
            .query_map(params![name, window], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let one = BTreeSet::from([name.clone()]);
        for (id, body) in named {
            if mentions(&body, &one) {
                out.entry(id).or_default().insert("mentioned");
            }
        }
    }
    // What the agent's own open work waits on.
    let mine: Vec<String> = out
        .iter()
        .filter(|(_, why)| why.contains("held") || why.contains("assigned"))
        .map(|(id, _)| id.clone())
        .collect();
    for id in mine {
        let blockers = ids(
            conn,
            "SELECT d.depends_on_task_id FROM task_dependencies d \
             JOIN tasks t ON t.id = d.task_id WHERE d.task_id = ?1 AND t.status <> ?2",
            &id,
            STATUS_COMPLETE,
        )?;
        for blocker in blockers {
            out.entry(blocker).or_default().insert("waiting_on");
        }
    }
    for task_ref in watch {
        let task =
            get_task(conn, task_ref)?.ok_or_else(|| anyhow::anyhow!("no task '{task_ref}'"))?;
        out.entry(task.id).or_default().insert("watched");
    }
    Ok(out)
}

/// The later of the agent's own last comment, status move and lease on a task, as a julian day.
fn last_touch(conn: &Connection, task_id: &str, names: &BTreeSet<String>) -> Result<f64> {
    let mut latest = 0.0_f64;
    for name in names {
        let seen: Option<f64> = conn.query_row(
            "SELECT MAX(at) FROM ( \
               SELECT julianday(created_at) AS at FROM task_comments \
                WHERE task_id = ?1 AND lower(author) = ?2 \
               UNION ALL SELECT julianday(occurred_at) FROM task_events \
                WHERE task_id = ?1 AND lower(actor) = ?2 \
               UNION ALL SELECT julianday(COALESCE(ended_at, last_heartbeat_at)) \
                 FROM task_work_sessions WHERE task_id = ?1 AND lower(actor) = ?2 \
             )",
            params![task_id, name],
            |r| r.get(0),
        )?;
        latest = latest.max(seen.unwrap_or(0.0));
    }
    Ok(latest)
}

pub fn agent_inbox(conn: &Connection, q: &InboxQuery) -> Result<Inbox> {
    let names: BTreeSet<String> = q
        .names
        .iter()
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect();
    if names.is_empty() {
        anyhow::bail!("an inbox belongs to someone: pass your name as actor");
    }
    let hours = q.since_hours.clamp(1, INBOX_MAX_SINCE_HOURS);
    let window = format!("-{hours} hours");
    let as_of: String = conn.query_row("SELECT datetime('now')", [], |r| r.get(0))?;
    let after: f64 = match q.after {
        Some(stamp) => conn
            .query_row("SELECT julianday(?1)", params![stamp], |r| {
                r.get::<_, Option<f64>>(0)
            })?
            .ok_or_else(|| anyhow::anyhow!("after must be a time, such as an earlier as_of"))?,
        None => 0.0,
    };

    let mut items: Vec<(f64, InboxItem)> = Vec::new();
    for (task_id, why) in relevant(conn, &names, q.watch, &window)? {
        let Some(task) = get_task(conn, &task_id)? else {
            continue;
        };
        let cursor = last_touch(conn, &task.id, &names)?.max(after);
        // A task only waited on is news when it moves, not when someone talks on it.
        let talk = why.iter().any(|w| *w != "waiting_on");
        let because: Vec<&'static str> = why.iter().copied().collect();
        let item = |kind: &str, by: String, at: String, text: String| InboxItem {
            task_id: task.id.clone(),
            task: task.display_id.clone(),
            title: task.title.clone(),
            kind: kind.to_string(),
            by,
            at,
            text,
            because: because.clone(),
        };
        if talk {
            let mut stmt = conn.prepare(
                "SELECT author, body, created_at, julianday(created_at) FROM task_comments \
                 WHERE task_id = ?1 AND kind = 'comment' AND julianday(created_at) >= ?2 \
                   AND created_at >= datetime('now', ?3) ORDER BY id",
            )?;
            let comments = stmt
                .query_map(params![task.id, cursor, window], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, f64>(3)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (author, body, at, day) in comments {
                if names.contains(&author.to_ascii_lowercase()) {
                    continue;
                }
                let lower = body.to_ascii_lowercase();
                let taken_from_me = names
                    .iter()
                    .any(|n| lower.contains(&format!("takes over from {n},")));
                if body.starts_with(CLAIM_LINE) && !taken_from_me {
                    continue;
                }
                let mut entry = item("comment", author, at, clip(&body));
                if mentions(&body, &names) && !entry.because.contains(&"mentioned") {
                    entry.because.push("mentioned");
                }
                items.push((day, entry));
            }
        }
        if !matches!(
            task.status.as_str(),
            STATUS_COMPLETE | STATUS_BLOCKED | STATUS_READY_FOR_REVIEW
        ) {
            continue;
        }
        let moved = conn
            .query_row(
                "SELECT COALESCE(actor, ''), occurred_at, julianday(occurred_at) FROM task_events \
                 WHERE task_id = ?1 AND to_status = ?2 AND julianday(occurred_at) >= ?3 \
                   AND occurred_at >= datetime('now', ?4) ORDER BY id DESC LIMIT 1",
                params![task.id, task.status, cursor, window],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, f64>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((by, at, day)) = moved
            && !names.contains(&by.to_ascii_lowercase())
        {
            let why_stuck = task.blocked_reason.clone().unwrap_or_default();
            items.push((day, item(&task.status, by, at, clip(&why_stuck))));
        }
    }
    items.sort_by(|a, b| b.0.total_cmp(&a.0));
    let limit = q.limit.clamp(1, INBOX_MAX_LIMIT);
    let more = items.len().saturating_sub(limit);
    Ok(Inbox {
        items: items.into_iter().take(limit).map(|(_, i)| i).collect(),
        more,
        as_of,
    })
}

/// The comment `author` already left on this task with these words a moment ago, so a retried
/// call does not fill the thread.
pub fn recent_same_comment(
    conn: &Connection,
    task_id: &str,
    author: &str,
    body: &str,
) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM task_comments WHERE task_id = ?1 AND author = ?2 AND body = ?3 \
             AND created_at >= datetime('now', ?4) ORDER BY id DESC LIMIT 1",
            params![
                task_id,
                author,
                body,
                format!("-{REPEAT_WINDOW_MINUTES} minutes")
            ],
            |r| r.get(0),
        )
        .optional()?)
}
