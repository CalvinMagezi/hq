//! Maps a notification row to the web chat thread it belongs to, using only stored keys and tables
//! (never model-written titles or bodies).

use rusqlite::{Connection, OptionalExtension, params};

const MAX_PARENT_DEPTH: usize = 8;

/// The web chat thread a notification belongs to, or `None` when it does not belong to a single
/// web chat.
pub fn chat_of(
    conn: &Connection,
    source_task: &str,
    dedup_key: Option<&str>,
    dialog_session_id: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    // Only the governance layer's own approvals are attributed by key: another source (the notify
    // tool takes a model-chosen `dedup_key`) could otherwise write a key that names any chat.
    if source_task == crate::owner_approvals::SOURCE
        && let Some(thread) = dedup_key.and_then(web_chat_of)
    {
        return Ok(Some(thread.to_string()));
    }
    if let Some(sid) = dialog_session_id.filter(|s| !s.is_empty()) {
        return chat_for_session(conn, sid);
    }
    let Some(key) = dedup_key else {
        return Ok(None);
    };
    match source_task {
        "sandbox-grants" => {
            let Some(grant_id) = key.strip_prefix("sandbox-grant:").filter(|s| !s.is_empty())
            else {
                return Ok(None);
            };
            chat_for_sandbox_grant(conn, grant_id)
        }
        "session-command" => {
            let Some(sid) = command_session_of(key) else {
                return Ok(None);
            };
            chat_for_session(conn, sid)
        }
        "session-supervisor" => {
            let Some(sid) = crate::inbox_tidy::session_of(key).filter(|s| !s.is_empty()) else {
                return Ok(None);
            };
            chat_for_session(conn, sid)
        }
        "edge-worker-dispatch" => {
            let Some(task_id) = coder_task_of(key) else {
                return Ok(None);
            };
            chat_for_job(conn, task_id)
        }
        // session-folders, session-publish, session-merge, spawn-limits and others carry no
        // session or job id in their key or stored payload.
        _ => Ok(None),
    }
}

/// The web chat an owner approval came from (`owner-approval:web:<thread>:...`).
pub fn web_chat_of(dedup_key: &str) -> Option<&str> {
    let rest = dedup_key.strip_prefix("owner-approval:web:")?;
    let (thread, _) = rest.split_once(':')?;
    (!thread.is_empty() && thread != "new").then_some(thread)
}

/// Session id from `command-approval:<session_id>:<digest>`.
fn command_session_of(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("command-approval:")?;
    let (sid, _) = rest.rsplit_once(':')?;
    (!sid.is_empty()).then_some(sid)
}

/// Task id from an HQ Coder (`edge-worker-dispatch`) dedup key.
fn coder_task_of(key: &str) -> Option<&str> {
    if let Some(id) = key.strip_prefix("edge-worker-dispatch-first-task#") {
        return (!id.is_empty()).then_some(id);
    }
    if let Some(rest) = key.strip_prefix("edge-worker-dispatch-repo:") {
        let (_, id) = rest.rsplit_once('#')?;
        return (!id.is_empty()).then_some(id);
    }
    for prefix in [
        "edge-worker-dispatch-budget-",
        "edge-worker-dispatch-parked-",
    ] {
        if let Some(rest) = key.strip_prefix(prefix) {
            return strip_iso_date_suffix(rest);
        }
    }
    None
}

/// Strips `-YYYY-MM-DD...` from `<task_id>-<updated_at>`.
fn strip_iso_date_suffix(rest: &str) -> Option<&str> {
    let bytes = rest.as_bytes();
    // Look for `-DDDD-DD-DD` where D is an ASCII digit.
    for i in 1..bytes.len().saturating_sub(10) {
        if bytes[i] == b'-'
            && bytes[i + 1..i + 5].iter().all(u8::is_ascii_digit)
            && bytes[i + 5] == b'-'
            && bytes[i + 6..i + 8].iter().all(u8::is_ascii_digit)
            && bytes[i + 8] == b'-'
            && bytes[i + 9..i + 11].iter().all(u8::is_ascii_digit)
        {
            let id = &rest[..i];
            return (!id.is_empty()).then_some(id);
        }
    }
    None
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|v| !v.trim().is_empty())
}

/// The chat watching `session_id` (or its ancestor session, or the job that started its task).
pub fn chat_for_session(conn: &Connection, session_id: &str) -> rusqlite::Result<Option<String>> {
    let mut cur = session_id.to_string();
    let mut mission: Option<String> = None;
    for _ in 0..MAX_PARENT_DEPTH {
        let row: Option<(Option<String>, Option<String>, Option<String>)> = conn
            .query_row(
                "SELECT owner_thread, parent_session_id, mission_id FROM harness_sessions WHERE id = ?1",
                params![cur],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((owner, parent, task)) = row else {
            break;
        };
        if let Some(thread) = non_empty(owner) {
            return Ok(Some(thread));
        }
        if mission.is_none() {
            mission = non_empty(task);
        }
        match non_empty(parent) {
            Some(p) => cur = p,
            None => break,
        }
    }
    if let Some(task_id) = mission {
        return chat_for_job(conn, &task_id);
    }
    Ok(None)
}

/// The chat associated with a `sandbox_grants` row (its asking session, or its task's job).
fn chat_for_sandbox_grant(conn: &Connection, grant_id: &str) -> rusqlite::Result<Option<String>> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT session_id, task_id FROM sandbox_grants WHERE id = ?1",
            params![grant_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((session_id, task_id)) = row else {
        return Ok(None);
    };
    if !session_id.is_empty()
        && !session_id.starts_with(crate::sandbox_grants::REPO_SCOPE)
        && !session_id.starts_with(crate::sandbox_grants::TASK_SCOPE)
        && let Some(thread) = chat_for_session(conn, &session_id)?
    {
        return Ok(Some(thread));
    }
    if let Some(tid) = non_empty(task_id) {
        return chat_for_job(conn, &tid);
    }
    Ok(None)
}

/// The chat that started a coder job (`coder_jobs.origin_thread`), or the most recently updated
/// watched session on that task.
pub fn chat_for_job(conn: &Connection, task_id: &str) -> rusqlite::Result<Option<String>> {
    let origin: Option<Option<String>> = conn
        .query_row(
            "SELECT origin_thread FROM coder_jobs WHERE task_id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(thread) = origin.flatten().and_then(|s| non_empty(Some(s))) {
        return Ok(Some(thread));
    }
    let watched: Option<String> = conn
        .query_row(
            "SELECT owner_thread FROM harness_sessions
             WHERE mission_id = ?1 AND owner_thread IS NOT NULL AND owner_thread != ''
             ORDER BY updated_at DESC LIMIT 1",
            params![task_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(non_empty(watched))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    #[test]
    fn maps_owner_approval_keys() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            assert_eq!(
                chat_of(
                    c,
                    "owner-approval",
                    Some("owner-approval:web:th-1:abc"),
                    None
                )?,
                Some("th-1".into())
            );
            assert_eq!(
                chat_of(
                    c,
                    "owner-approval",
                    Some("owner-approval:web:new:abc"),
                    None
                )?,
                None
            );
            assert_eq!(
                chat_of(
                    c,
                    "owner-approval",
                    Some("owner-approval:telegram:99:abc"),
                    None
                )?,
                None
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_key_naming_a_chat_counts_only_for_owner_approvals() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            assert_eq!(
                chat_of(c, "notify", Some("owner-approval:web:th-spoof:1"), None)?,
                None
            );
            Ok(())
        })
        .unwrap();
    }

    fn add_session(c: &Connection, id: &str, thread: &str) -> anyhow::Result<()> {
        crate::harness_sessions_registry::insert(
            c,
            &crate::harness_sessions_registry::NewSession {
                id,
                harness: "claude-code",
                label: "helper",
                cwd: "/tmp",
                mission_id: None,
                placement: crate::harness_sessions_registry::Placement {
                    host: "local",
                    agent_name: id,
                    workspace_id: "",
                    pane_id: "",
                },
                purpose: None,
            },
        )?;
        crate::harness_sessions_registry::watch_from_chat(c, id, thread, true)?;
        Ok(())
    }

    #[test]
    fn maps_session_sources_and_coder_jobs() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            add_session(c, "hs-1", "th-watch")?;
            c.execute(
                "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'W')",
                [],
            )?;
            crate::tasks::create_task(
                c,
                "tk-42",
                "in-1",
                &crate::tasks::NewTask {
                    title: "job",
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            crate::coder_jobs::ensure(
                c,
                &crate::coder_jobs::NewJob {
                    task_id: "tk-42",
                    repo: "owner/demo",
                    budget_usd: 5.0,
                    credit_cap: None,
                    model: None,
                    origin_thread: Some("th-coder"),
                    budget_firm: false,
                },
            )?;
            // Dialog alert
            assert_eq!(
                chat_of(c, "session-supervisor", Some("session-blocked-hs-1-3"), Some("hs-1"))?,
                Some("th-watch".into())
            );
            // report_blocked
            assert_eq!(
                chat_of(c, "session-supervisor", Some("session-reported-blocked-hs-1"), None)?,
                Some("th-watch".into())
            );
            // session-command
            assert_eq!(
                chat_of(c, "session-command", Some("command-approval:hs-1:deadbeef"), None)?,
                Some("th-watch".into())
            );
            // HQ Coder keys
            for key in [
                "edge-worker-dispatch-first-task#tk-42",
                "edge-worker-dispatch-repo:owner/demo#tk-42",
                "edge-worker-dispatch-budget-tk-42-2026-12-13T10:00:00Z",
                "edge-worker-dispatch-parked-tk-42-2026-12-13",
            ] {
                assert_eq!(
                    chat_of(c, "edge-worker-dispatch", Some(key), None)?,
                    Some("th-coder".into()),
                    "key={key}"
                );
            }
            assert_eq!(
                chat_of(c, "edge-worker-dispatch", Some("edge-worker-dispatch-model-foo"), None)?,
                None
            );
            // Unmapped sources return None
            assert_eq!(
                chat_of(c, "session-publish", Some("publish-grant:owner/demo"), None)?,
                None
            );
            assert_eq!(
                chat_of(c, "session-merge", Some("merge-approval:owner/demo#1:abc"), None)?,
                None
            );
            assert_eq!(
                chat_of(c, "spawn-limits", Some("spawn-limit-ok:live"), None)?,
                None
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn maps_sandbox_grant_by_stored_payload() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| add_session(c, "hs-sg", "th-sg")).unwrap();
        let gid = crate::sandbox_grants::file(
            &db,
            &crate::sandbox_grants::NewGrant {
                session_id: "hs-sg",
                task_id: None,
                host: "local",
                repo: "owner/demo",
                capability: "egress",
                resource: "example.com:443",
                delta: &hq_core::grants::SandboxDelta::default(),
                state: crate::sandbox_grants::PENDING,
                decided_by: crate::sandbox_grants::BY_OWNER,
                helper_reason: "need api",
                decision_note: "",
                expires_at: None,
            },
            1000,
        )
        .unwrap();
        let key = format!("sandbox-grant:{gid}");
        db.with_conn(|c| {
            assert_eq!(
                chat_of(c, "sandbox-grants", Some(&key), None)?,
                Some("th-sg".into())
            );
            Ok(())
        })
        .unwrap();
    }
}
