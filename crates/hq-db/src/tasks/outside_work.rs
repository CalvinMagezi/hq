//! Work HQ cannot see: which task a pull request belongs to, and whether a claim covered it.
//!
//! An agent can write code without telling HQ. The sweep (`hq_tools::work_sweep`) reads the
//! owner's repositories and asks here about each pull request. Nothing here blocks a merge or
//! changes a task's status, and nothing but ids is kept.

use super::*;

/// The line a commit or a pull request body names its task with.
pub const TASK_LINE: &str = "HQ-Task:";
/// Branches too common to say which claim a push belongs to.
const SHARED_BRANCHES: &[&str] = &["main", "master", "develop", "trunk"];
/// A session reference shorter than this could match a commit message by chance.
const MIN_SESSION_REF: usize = 12;
/// Merged pull requests are forgotten after this long.
const KEEP_MERGED_DAYS: i64 = 30;

/// What a pull request says about whose work it is.
#[derive(Debug, Clone, Default)]
pub struct Clues {
    /// The body, then every commit message.
    pub texts: Vec<String>,
    /// The head branch.
    pub branch: String,
    /// When the newest commit was made, as GitHub writes it.
    pub pushed_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkResult {
    /// It belongs to a task and a claim covers it.
    Matched,
    /// It names a task that nobody, or somebody else, holds.
    Unheld,
    /// It names no task.
    Unnamed,
}

impl WorkResult {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkResult::Matched => "matched",
            WorkResult::Unheld => "unheld",
            WorkResult::Unnamed => "unnamed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub task_id: Option<String>,
    pub result: WorkResult,
    /// The live claim a new push is a sign of life for.
    pub lease_id: Option<String>,
}

/// One pull request as last seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutsidePr {
    pub repo: String,
    pub number: i64,
    pub head_sha: String,
    /// `open` or `merged`.
    pub state: String,
    pub task_id: Option<String>,
    pub result: String,
}

/// The task ids on `HQ-Task:` lines, in the order they appear.
fn named(texts: &[String]) -> impl Iterator<Item = &str> {
    texts
        .iter()
        .flat_map(|t| t.lines())
        .filter_map(|line| line.trim().strip_prefix(TASK_LINE))
        .flat_map(|rest| rest.split([',', ' ']))
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

/// Links in the texts that point at a coding session.
fn session_links(texts: &[String]) -> Vec<&str> {
    texts
        .iter()
        .flat_map(|t| t.split_whitespace())
        .filter(|w| w.starts_with("https://") && w.contains("session"))
        .collect()
}

fn says_session(texts: &[String], session_ref: &str) -> bool {
    session_ref.len() >= MIN_SESSION_REF && texts.iter().any(|t| t.contains(session_ref))
}

fn on_branch(lease: &WorkSession, branch: &str) -> bool {
    !branch.is_empty() && lease.branch == branch && !SHARED_BRANCHES.contains(&branch)
}

/// The newest claim whose session or branch this work carries.
fn claim_shown(conn: &Connection, clues: &Clues) -> Result<Option<WorkSession>> {
    let recent = list_recent_work_sessions(conn, KEEP_MERGED_DAYS, 500)?;
    let by_session = recent
        .iter()
        .find(|l| says_session(&clues.texts, &l.external_session_ref));
    Ok(by_session
        .or_else(|| recent.iter().find(|l| on_branch(l, &clues.branch)))
        .cloned())
}

/// Whether some claim on the task was running when the newest commit was made.
fn covered_at(conn: &Connection, task_id: &str, at: &str, ttl_secs: i64) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM task_work_sessions WHERE task_id = ?1 \
         AND started_at <= datetime(?2) \
         AND datetime(?2) <= datetime(COALESCE(ended_at, last_heartbeat_at), ?3))",
        params![task_id, at, format!("+{ttl_secs} seconds")],
        |r| r.get(0),
    )?)
}

/// Which task this work belongs to, matched in this order: the `HQ-Task:` line, a session link
/// equal to a claim's `session_ref`, then the branch a claim recorded.
pub fn match_work(conn: &Connection, clues: &Clues, ttl_secs: i64) -> Result<Match> {
    let mut task = None;
    for id in named(&clues.texts) {
        task = get_task(conn, id)?;
        if task.is_some() {
            break;
        }
    }
    let Some(task) = task else {
        return Ok(match claim_shown(conn, clues)? {
            Some(lease) => Match {
                task_id: Some(lease.task_id.clone()),
                result: WorkResult::Matched,
                lease_id: lease.ended_at.is_none().then_some(lease.id),
            },
            None => Match {
                task_id: None,
                result: WorkResult::Unnamed,
                lease_id: None,
            },
        });
    };
    let found = |result, lease_id| Match {
        task_id: Some(task.id.clone()),
        result,
        lease_id,
    };
    let claims = list_work_sessions(conn, &task.id, 100)?;
    if let Some(shown) = claims
        .iter()
        .find(|l| says_session(&clues.texts, &l.external_session_ref))
        .or_else(|| claims.iter().find(|l| on_branch(l, &clues.branch)))
    {
        let live = shown.ended_at.is_none().then(|| shown.id.clone());
        return Ok(found(WorkResult::Matched, live));
    }
    if let Some(holder) = live_lease(conn, &task.id, ttl_secs)? {
        // Only two session links can disagree: a plain id cannot be compared with a link.
        let another = holder.external_session_ref.contains("session")
            && holder.external_session_ref.starts_with("https://")
            && !session_links(&clues.texts).is_empty();
        return Ok(match another {
            true => found(WorkResult::Unheld, None),
            false => found(WorkResult::Matched, Some(holder.id)),
        });
    }
    Ok(
        match covered_at(conn, &task.id, &clues.pushed_at, ttl_secs)? {
            true => found(WorkResult::Matched, None),
            false => found(WorkResult::Unheld, None),
        },
    )
}

/// A push is a sign of life for the claim it belongs to, as of the time it was made. It never
/// revives a claim that has ended, and a commit dated in the future counts for nothing.
pub fn sign_of_life(conn: &Connection, lease_id: &str, pushed_at: &str) -> Result<bool> {
    let moved = conn.execute(
        "UPDATE task_work_sessions SET last_heartbeat_at = datetime(?2) \
         WHERE id = ?1 AND ended_at IS NULL AND harness_session_id IS NULL \
           AND last_heartbeat_at < datetime(?2) AND datetime(?2) <= datetime('now')",
        params![lease_id, pushed_at],
    )?;
    Ok(moved > 0)
}

fn row_to_outside(r: &rusqlite::Row<'_>) -> rusqlite::Result<OutsidePr> {
    Ok(OutsidePr {
        repo: r.get(0)?,
        number: r.get(1)?,
        head_sha: r.get(2)?,
        state: r.get(3)?,
        task_id: r.get(4)?,
        result: r.get(5)?,
    })
}

const COLS: &str = "repo, number, head_sha, state, task_id, result";

pub fn outside_pr(conn: &Connection, repo: &str, number: i64) -> Result<Option<OutsidePr>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM outside_work WHERE repo = ?1 AND number = ?2"),
            params![repo, number],
            row_to_outside,
        )
        .optional()?)
}

pub fn save_outside_pr(conn: &Connection, pr: &OutsidePr) -> Result<()> {
    conn.execute(
        "INSERT INTO outside_work (repo, number, head_sha, state, task_id, result) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (repo, number) DO UPDATE SET head_sha = ?3, state = ?4, task_id = ?5, \
           result = ?6, seen_at = datetime('now')",
        params![
            pr.repo,
            pr.number,
            pr.head_sha,
            pr.state,
            pr.task_id,
            pr.result
        ],
    )?;
    Ok(())
}

/// Forgets the pull requests of a repository that left the lists: one closed without a merge stops
/// counting at once, a merged one is kept a while.
pub fn drop_unlisted(conn: &Connection, repo: &str, listed: &[i64]) -> Result<()> {
    let listed = serde_json::to_string(listed)?;
    conn.execute(
        "DELETE FROM outside_work WHERE repo = ?1 \
         AND number NOT IN (SELECT value FROM json_each(?2)) \
         AND (state = 'open' OR seen_at < datetime('now', ?3))",
        params![repo, listed, format!("-{KEEP_MERGED_DAYS} days")],
    )?;
    Ok(())
}

/// The pull requests that name this task while nobody, or somebody else, held it.
pub fn unheld_for_task(conn: &Connection, task_id: &str) -> Result<Vec<OutsidePr>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLS} FROM outside_work WHERE task_id = ?1 AND result = 'unheld' \
         ORDER BY repo, number"
    ))?;
    let rows = stmt
        .query_map(params![task_id], row_to_outside)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// What the morning brief says: every unheld pull request (with the task's display id), and how
/// many open or just merged ones name no task.
pub fn unclaimed_work(conn: &Connection) -> Result<(Vec<(OutsidePr, String)>, usize)> {
    let mut stmt = conn.prepare(
        "SELECT o.repo, o.number, o.head_sha, o.state, o.task_id, o.result, t.display_id \
         FROM outside_work o JOIN tasks t ON t.id = o.task_id \
         WHERE o.result = 'unheld' AND o.seen_at >= datetime('now', '-2 days') \
         ORDER BY o.state DESC, o.repo, o.number",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((row_to_outside(r)?, r.get(6)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let unnamed: i64 = conn.query_row(
        "SELECT COUNT(*) FROM outside_work WHERE result = 'unnamed' \
         AND seen_at >= datetime('now', '-2 days')",
        [],
        |r| r.get(0),
    )?;
    Ok((rows, unnamed as usize))
}

#[cfg(test)]
mod tests;
