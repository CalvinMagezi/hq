//! Where a coding session writes (`sql/104_session_checkouts.sql`): its own git worktree, or
//! paths it owns in a folder it shares, and the last commit seen there. Kept apart from
//! `harness_sessions` so the session row stays what it was.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// A session's checkout, as recorded when it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub session_id: String,
    /// The folder the session was asked to start in (the repository's folder).
    pub folder: String,
    /// Its own worktree, when it has one.
    pub worktree: Option<String>,
    /// The repository's main folder, for a worktree.
    pub repo: Option<String>,
    /// A writer's branch.
    pub branch: Option<String>,
    /// A reviewer's commit.
    pub detached: Option<String>,
    /// Paths it owns in a shared folder; empty means the whole folder.
    pub owns: Vec<String>,
    /// The last commit seen at a finished turn.
    pub last_head: Option<String>,
    /// The commit it started at; a resume keeps the first one.
    pub start_head: Option<String>,
    /// When its worktree was removed, if it was.
    pub removed_at: Option<String>,
}

pub struct NewCheckout<'a> {
    pub session_id: &'a str,
    pub folder: &'a str,
    pub worktree: Option<&'a str>,
    pub repo: Option<&'a str>,
    pub branch: Option<&'a str>,
    pub detached: Option<&'a str>,
    pub owns: &'a [String],
    pub head: Option<&'a str>,
}

const COLS: &str =
    "session_id, folder, worktree, repo, branch, detached, owns, last_head, removed_at, start_head";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Checkout> {
    let owns: String = r.get(6)?;
    Ok(Checkout {
        session_id: r.get(0)?,
        folder: r.get(1)?,
        worktree: r.get(2)?,
        repo: r.get(3)?,
        branch: r.get(4)?,
        detached: r.get(5)?,
        owns: serde_json::from_str(&owns).unwrap_or_default(),
        last_head: r.get(7)?,
        removed_at: r.get(8)?,
        start_head: r.get(9)?,
    })
}

pub fn record(c: &Connection, n: &NewCheckout<'_>) -> Result<()> {
    c.execute(
        "INSERT INTO session_checkouts \
         (session_id, folder, worktree, repo, branch, detached, owns, last_head, start_head) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8) \
         ON CONFLICT(session_id) DO UPDATE SET folder = excluded.folder, \
         worktree = excluded.worktree, repo = excluded.repo, branch = excluded.branch, \
         detached = excluded.detached, owns = excluded.owns, removed_at = NULL, \
         start_head = COALESCE(start_head, excluded.start_head)",
        params![
            n.session_id,
            n.folder,
            n.worktree,
            n.repo,
            n.branch,
            n.detached,
            serde_json::to_string(n.owns)?,
            n.head,
        ],
    )?;
    Ok(())
}

pub fn get(c: &Connection, session_id: &str) -> Result<Option<Checkout>> {
    Ok(c.query_row(
        &format!("SELECT {COLS} FROM session_checkouts WHERE session_id = ?1"),
        params![session_id],
        row,
    )
    .optional()?)
}

/// Checkouts on `branch`, newest first, at most `limit`. A branch name is not unique across
/// repositories: the caller checks which repository each one belongs to.
pub fn for_branch(c: &Connection, branch: &str, limit: usize) -> Result<Vec<Checkout>> {
    let mut stmt = c.prepare(&format!(
        "SELECT {COLS} FROM session_checkouts WHERE branch = ?1 ORDER BY rowid DESC LIMIT ?2"
    ))?;
    let rows = stmt
        .query_map(params![branch, limit as i64], row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Checkouts whose last seen commit is `sha` (any case), newest first, at most `limit`: the
/// builders whose work a pull request at that commit carries.
pub fn with_head(c: &Connection, sha: &str, limit: usize) -> Result<Vec<Checkout>> {
    if sha.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = c.prepare(&format!(
        "SELECT {COLS} FROM session_checkouts WHERE LOWER(last_head) = LOWER(?1) \
         AND branch IS NOT NULL ORDER BY rowid DESC LIMIT ?2"
    ))?;
    let rows = stmt
        .query_map(params![sha, limit as i64], row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Stores `sha` as the session's last seen commit. Returns the one it replaces, or `None` when
/// nothing changed (or nothing was recorded for the session).
pub fn note_head(c: &Connection, session_id: &str, sha: &str) -> Result<Option<Option<String>>> {
    let before: Option<Option<String>> = c
        .query_row(
            "SELECT last_head FROM session_checkouts WHERE session_id = ?1",
            params![session_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(before) = before else {
        return Ok(None);
    };
    if before.as_deref() == Some(sha) {
        return Ok(None);
    }
    let n = c.execute(
        "UPDATE session_checkouts SET last_head = ?2 WHERE session_id = ?1 \
         AND last_head IS ?3",
        params![session_id, sha, before],
    )?;
    Ok((n == 1).then_some(before))
}

pub fn mark_removed(c: &Connection, session_id: &str) -> Result<()> {
    c.execute(
        "UPDATE session_checkouts SET removed_at = datetime('now') WHERE session_id = ?1",
        params![session_id],
    )?;
    Ok(())
}

/// Finds a real repository folder previously used on `host` for `task_id` or `repo` (`owner/name`),
/// preferring the main repository root (`session_checkouts.repo`) over `folder` / `cwd`.
/// Ignores synthetic `edge-work/...` placeholders and relative paths.
pub fn find_repo_folder_on_host(
    c: &Connection,
    host: &str,
    task_id: &str,
    repo: Option<&str>,
) -> Result<Option<String>> {
    fn is_real_path(p: &str) -> bool {
        let trimmed = p.trim();
        !trimmed.is_empty()
            && !trimmed.starts_with("edge-work/")
            && (trimmed.starts_with('/')
                || (trimmed.len() >= 3
                    && trimmed.as_bytes()[0].is_ascii_alphabetic()
                    && trimmed.as_bytes()[1] == b':'
                    && matches!(trimmed.as_bytes()[2], b'/' | b'\\')))
    }

    // 1. A prior non-edge session on the same task and target host.
    let mut stmt = c.prepare(
        "SELECT COALESCE(sc.repo, sc.folder, hs.cwd)
         FROM harness_sessions hs
         LEFT JOIN session_checkouts sc ON sc.session_id = hs.id
         WHERE hs.mission_id = ?1 AND hs.host = ?2 AND hs.harness != 'hq-edge'
         ORDER BY hs.updated_at DESC, hs.created_at DESC
         LIMIT 20",
    )?;
    let rows = stmt
        .query_map(params![task_id, host], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if let Some(found) = rows.into_iter().find(|p| is_real_path(p)) {
        return Ok(Some(found));
    }

    // 2. Any prior non-edge session on the target host whose repo/folder basename matches `repo`.
    let Some(repo_name) = repo
        .and_then(|r| r.rsplit('/').next())
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let mut stmt = c.prepare(
        "SELECT COALESCE(sc.repo, sc.folder, hs.cwd)
         FROM harness_sessions hs
         LEFT JOIN session_checkouts sc ON sc.session_id = hs.id
         WHERE hs.host = ?1 AND hs.harness != 'hq-edge'
         ORDER BY hs.updated_at DESC, hs.created_at DESC
         LIMIT 100",
    )?;
    let rows = stmt
        .query_map(params![host], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().find(|p| {
        is_real_path(p)
            && p.trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
                .is_some_and(|base| base.eq_ignore_ascii_case(repo_name))
    }))
}

/// A running coding session that writes straight into a folder (no worktree of its own).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writer {
    pub session_id: String,
    /// Its agent's name on the host.
    pub agent_name: String,
    pub label: String,
    pub parent_session_id: Option<String>,
    /// Empty: the whole folder, which is also what a session from before `owns` existed holds.
    pub owns: Vec<String>,
}

/// The running `code` sessions on `host` whose working folder is `folder`. A session that has
/// reported done and is idle (`done_reported_at` set; working again clears it) no longer writes,
/// so it does not hold the folder or its paths while it waits to be closed: the next stage of a
/// chain may start in it.
pub fn writers_in(c: &Connection, host: &str, folder: &str) -> Result<Vec<Writer>> {
    let mut stmt = c.prepare(
        "SELECT s.id, s.label, s.parent_session_id, k.owns, s.agent_name FROM harness_sessions s \
         LEFT JOIN session_checkouts k ON k.session_id = s.id \
         WHERE s.status = 'running' AND s.host = ?1 AND s.cwd = ?2 AND s.purpose = 'code' \
         AND s.done_reported_at IS NULL \
         ORDER BY s.created_at",
    )?;
    let rows = stmt
        .query_map(params![host, folder], |r| {
            let owns: Option<String> = r.get(3)?;
            Ok(Writer {
                session_id: r.get(0)?,
                agent_name: r.get(4)?,
                label: r.get(1)?,
                parent_session_id: r.get(2)?,
                owns: owns
                    .and_then(|o| serde_json::from_str(&o).ok())
                    .unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// What a running session started for a parent holds in the parent's own folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub session_id: String,
    pub label: String,
    pub owns: Vec<String>,
}

/// The running sessions started for `parent` that write in a shared folder (no worktree of their
/// own) to paths they own. A worker with a worktree of its own, or with no `owns`, holds nothing
/// a parent could step on by path.
pub fn held_by_children(c: &Connection, parent: &str) -> Result<Vec<Held>> {
    let mut stmt = c.prepare(
        "SELECT s.id, s.label, k.owns FROM harness_sessions s \
         JOIN session_checkouts k ON k.session_id = s.id \
         WHERE s.parent_session_id = ?1 AND s.status = 'running' AND k.worktree IS NULL \
           AND s.done_reported_at IS NULL \
         ORDER BY s.created_at",
    )?;
    let rows = stmt
        .query_map(params![parent], |r| {
            let owns: Option<String> = r.get(2)?;
            Ok(Held {
                session_id: r.get(0)?,
                label: r.get(1)?,
                owns: owns
                    .and_then(|o| serde_json::from_str(&o).ok())
                    .unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().filter(|h| !h.owns.is_empty()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use crate::harness_sessions_registry as registry;

    fn session(c: &Connection, id: &str, cwd: &str, purpose: &str, parent: Option<&str>) {
        registry::insert(
            c,
            &registry::NewSession {
                id,
                harness: "claude-code",
                label: id,
                cwd,
                mission_id: None,
                placement: registry::Placement {
                    host: "native",
                    agent_name: id,
                    workspace_id: "w1",
                    pane_id: "w1:p1",
                },
                purpose: Some(purpose),
            },
        )
        .unwrap();
        if let Some(p) = parent {
            c.execute(
                "UPDATE harness_sessions SET parent_session_id = ?2 WHERE id = ?1",
                params![id, p],
            )
            .unwrap();
        }
    }

    #[test]
    fn writers_are_the_running_coding_sessions_in_that_folder() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            session(c, "hs-a", "/w/app", "code", None);
            session(c, "hs-b", "/w/app", "review", None);
            session(c, "hs-c", "/w/other", "code", None);
            session(c, "hs-d", "/w/app", "code", Some("hs-a"));
            record(
                c,
                &NewCheckout {
                    session_id: "hs-d",
                    folder: "/w/app",
                    worktree: None,
                    repo: None,
                    branch: None,
                    detached: None,
                    owns: &["src/api".to_string()],
                    head: None,
                },
            )?;
            let writers = writers_in(c, "native", "/w/app")?;
            let ids: Vec<&str> = writers.iter().map(|w| w.session_id.as_str()).collect();
            assert_eq!(ids, ["hs-a", "hs-d"]);
            assert!(writers[0].owns.is_empty(), "no record: the whole folder");
            assert_eq!(writers[1].owns, ["src/api"]);
            assert_eq!(writers[1].parent_session_id.as_deref(), Some("hs-a"));
            registry::set_status(c, "hs-a", registry::STATUS_STOPPED)?;
            assert_eq!(writers_in(c, "native", "/w/app")?.len(), 1);
            assert!(writers_in(c, "other-host", "/w/app")?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_worker_that_reported_done_no_longer_holds_the_folder() {
        use crate::harness_sessions_registry::settle::{DoneReport, clear, store_done_report};
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            session(c, "hs-lead", "/w/app", "code", None);
            // One worker with no owns (the whole folder), one with a path.
            for (id, owns) in [
                ("hs-first", vec![]),
                ("hs-api", vec!["src/api".to_string()]),
            ] {
                session(c, id, "/w/app", "code", Some("hs-lead"));
                record(
                    c,
                    &NewCheckout {
                        session_id: id,
                        folder: "/w/app",
                        worktree: None,
                        repo: None,
                        branch: None,
                        detached: None,
                        owns: &owns,
                        head: None,
                    },
                )?;
            }
            let ids = |c: &Connection| -> Result<Vec<String>> {
                Ok(writers_in(c, "native", "/w/app")?
                    .into_iter()
                    .map(|w| w.session_id)
                    .collect())
            };
            assert_eq!(ids(c)?, ["hs-lead", "hs-first", "hs-api"]);
            let report = DoneReport {
                summary: "done".into(),
                ..Default::default()
            };
            store_done_report(c, "hs-first", &report)?;
            store_done_report(c, "hs-api", &report)?;
            assert_eq!(ids(c)?, ["hs-lead"], "finished and idle: nothing held");
            assert!(held_by_children(c, "hs-lead")?.is_empty());
            // Working again takes the claim back.
            clear(c, "hs-first")?;
            assert_eq!(ids(c)?, ["hs-lead", "hs-first"]);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn what_a_parent_s_workers_hold_is_only_their_owned_paths_in_its_own_folder() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            session(c, "hs-lead", "/w/app", "code", None);
            for (id, worktree, owns) in [
                ("hs-api", None, vec!["src/api".to_string()]),
                ("hs-all", None, vec![]),
                (
                    "hs-tree",
                    Some("/h/HQ/worktrees/app/hs-tree"),
                    vec!["src/ui".to_string()],
                ),
                ("hs-done", None, vec!["docs".to_string()]),
            ] {
                session(c, id, "/w/app", "code", Some("hs-lead"));
                record(
                    c,
                    &NewCheckout {
                        session_id: id,
                        folder: "/w/app",
                        worktree,
                        repo: None,
                        branch: None,
                        detached: None,
                        owns: &owns,
                        head: None,
                    },
                )?;
            }
            registry::set_status(c, "hs-done", registry::STATUS_STOPPED)?;
            let held = held_by_children(c, "hs-lead")?;
            assert_eq!(held.len(), 1, "{held:?}");
            assert_eq!(held[0].session_id, "hs-api");
            assert_eq!(held[0].owns, ["src/api"]);
            assert!(held_by_children(c, "hs-api")?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn checkouts_are_found_by_branch_and_by_the_commit_they_ended_on() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            for (id, branch, head) in [
                ("hs-1", "hq/a", "AAA111"),
                ("hs-2", "hq/b", "bbb222"),
                ("hs-3", "hq/a", "ccc333"),
            ] {
                record(
                    c,
                    &NewCheckout {
                        session_id: id,
                        folder: "/w/app",
                        worktree: None,
                        repo: None,
                        branch: Some(branch),
                        detached: None,
                        owns: &[],
                        head: Some(head),
                    },
                )?;
            }
            let ids = |v: Vec<Checkout>| v.into_iter().map(|c| c.session_id).collect::<Vec<_>>();
            assert_eq!(
                ids(for_branch(c, "hq/a", 10)?),
                ["hs-3", "hs-1"],
                "newest first"
            );
            assert_eq!(ids(with_head(c, "aaa111", 10)?), ["hs-1"], "any case");
            assert!(with_head(c, "", 10)?.is_empty());
            assert!(with_head(c, "zzz", 10)?.is_empty());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_new_commit_is_noted_once_and_a_removal_recorded() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            record(
                c,
                &NewCheckout {
                    session_id: "hs-w",
                    folder: "/w/app",
                    worktree: Some("/h/HQ/worktrees/app/hs-w"),
                    repo: Some("/w/app"),
                    branch: Some("feature"),
                    detached: None,
                    owns: &[],
                    head: Some("aaa"),
                },
            )?;
            assert_eq!(note_head(c, "hs-w", "aaa")?, None, "same commit");
            assert_eq!(note_head(c, "hs-w", "bbb")?, Some(Some("aaa".into())));
            assert_eq!(note_head(c, "hs-w", "bbb")?, None, "noted once");
            assert_eq!(note_head(c, "nobody", "ccc")?, None);
            mark_removed(c, "hs-w")?;
            let got = get(c, "hs-w")?.unwrap();
            assert!(got.removed_at.is_some());
            assert_eq!(got.branch.as_deref(), Some("feature"));
            assert_eq!(got.last_head.as_deref(), Some("bbb"));
            assert_eq!(
                got.start_head.as_deref(),
                Some("aaa"),
                "the start stays put"
            );
            // A resume records again at a later commit; the start is still the first one.
            record(
                c,
                &NewCheckout {
                    session_id: "hs-w",
                    folder: "/w/app",
                    worktree: Some("/h/HQ/worktrees/app/hs-w"),
                    repo: Some("/w/app"),
                    branch: Some("feature"),
                    detached: None,
                    owns: &[],
                    head: Some("bbb"),
                },
            )?;
            assert_eq!(get(c, "hs-w")?.unwrap().start_head.as_deref(), Some("aaa"));
            Ok(())
        })
        .unwrap();
    }
}
