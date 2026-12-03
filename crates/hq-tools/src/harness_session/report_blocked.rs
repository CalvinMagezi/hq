//! `report_blocked`: how a helper says it cannot go on. Until now a helper that hit a wall had
//! `task_comment_add` and nothing else, so its task stayed in progress while it sat idle. This
//! moves the helper's own task to blocked, waiting on the owner, with a reason and the kind of
//! thing it needs. It touches no other task and no other status.

use super::mission::{self, Event};
use crate::registry::HqTool;
use crate::util::arg_str;
use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use serde_json::{Value, json};
use std::sync::Arc;

/// Longest of the helper's own words kept, so the reason around them always fits the task field.
const MAX_REASON_CHARS: usize = 240;

/// What a helper can say it needs, in words HQ chooses. The task shows the label, so the owner
/// sees which permission to give without reading the helper's text.
const KINDS: &[(&str, &str)] = &[
    (
        "files",
        "access to files or folders outside its sandbox (the helper asks with sandbox_request)",
    ),
    (
        "network",
        "a network host its sandbox refuses (the helper asks with sandbox_request)",
    ),
    (
        "credentials",
        "a login or credential HQ does not give helpers (for a cloud login folder such as ~/.azure the helper asks with sandbox_request; otherwise the owner signs in)",
    ),
    ("command", "a command HQ's command policy refuses"),
    ("decision", "a decision or an answer from the owner"),
    ("other", "something else, in its own words"),
];

fn label(kind: &str) -> Option<&'static str> {
    KINDS.iter().find(|(k, _)| *k == kind).map(|(_, l)| *l)
}

/// One line, no control characters, no more than [`MAX_REASON_CHARS`] characters.
fn one_line(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(MAX_REASON_CHARS) {
        Some((cut, _)) => format!("{}...", &flat[..cut]),
        None => flat,
    }
}

/// The note a block leaves on the task: HQ's words for the kind, then the helper's own, quoted.
pub(super) fn block_note(kind: &str, reason: &str) -> Result<String> {
    let Some(needs) = label(kind) else {
        bail!(
            "kind must be one of {}",
            KINDS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", ")
        );
    };
    let reason = one_line(reason);
    if reason.is_empty() {
        bail!("reason is required: say in a sentence what stopped you");
    }
    Ok(format!(
        "It needs {needs}. The helper's own words: \"{reason}\""
    ))
}

pub struct ReportBlockedTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for ReportBlockedTool {
    fn name(&self) -> &str {
        "report_blocked"
    }

    fn description(&self) -> &str {
        "Say you cannot go on. Marks your own task blocked, waiting on the owner, with what you need. Use it when a sandbox denial, a missing login or a decision stops the work and sandbox_request cannot or did not settle it. Do not use task_update or task_release: HQ moves your task itself when your turn ends. kind: files, network, credentials, command, decision or other."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": KINDS.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
                    "description": "What kind of thing you need."
                },
                "reason": {
                    "type": "string",
                    "description": "One or two sentences: what you tried, what refused it, and the exact path, host or login."
                }
            },
            "required": ["kind", "reason"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(session) = super::caller_session(&args).map(str::to_string) else {
            bail!("only a session HQ launched can report that it is blocked");
        };
        let note = block_note(&arg_str(&args, "kind"), &arg_str(&args, "reason"))?;
        let db = self.db.clone();
        let link = tokio::task::spawn_blocking(move || -> Result<Option<mission::TaskLink>> {
            let row = super::control::get_row(&db, &session)?;
            db.with_conn(|c| {
                mission::record_with_note(c, &row, Event::ReportedBlocked, Some(&note))
            })
        })
        .await??;
        Ok(match link {
            None => json!({
                "recorded": false,
                "note": "This session has no task, or its task is archived, so there was nothing to mark. Say what you need in your final message.",
            }),
            Some(link) => json!({
                "recorded": true,
                "task": link.display_id,
                "status": link.status,
                "moved": link.moved,
                "next": "The owner has been told. Stop here and end your turn with a short summary of what you did and what is missing; HQ resumes you when it is settled.",
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_names_the_kind_in_hq_words_and_quotes_the_helper() {
        let note = block_note("credentials", "az login   failed\nreading ~/.azure").unwrap();
        assert!(note.contains("a login or credential"));
        assert!(
            note.contains("\"az login failed reading ~/.azure\""),
            "{note}"
        );
    }

    #[test]
    fn an_unknown_kind_or_an_empty_reason_is_refused() {
        assert!(block_note("root", "x").is_err());
        assert!(block_note("files", "  \n ").is_err());
    }

    #[test]
    fn a_long_reason_is_cut_and_stays_under_the_task_field_limit() {
        let note = block_note("other", &"word ".repeat(400)).unwrap();
        assert!(note.contains("..."));
        assert!(
            note.chars().count() < hq_db::tasks::MAX_BLOCK_TEXT_CHARS - 100,
            "{}",
            note.chars().count()
        );
    }

    fn db_with_task_and_session() -> (Arc<Database>, String) {
        use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};
        let db = Arc::new(Database::open_memory().unwrap());
        let task = db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO initiatives (id, space_id, name, slug, id_prefix) VALUES ('in-1', 'personal', 'Work', 'work', 'FR')",
                    [],
                )?;
                let t = hq_db::tasks::create_task(
                    c,
                    "tk-1",
                    "in-1",
                    &hq_db::tasks::NewTask {
                        title: "audit",
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
                registry::insert(
                    c,
                    &NewSession {
                        id: "hs-rb",
                        harness: "claude-code",
                        label: "",
                        cwd: "/repo",
                        mission_id: Some(&t.id),
                        placement: Placement {
                            host: "local",
                            agent_name: "hs-rb",
                            workspace_id: "w1",
                            pane_id: "w1:p1",
                        },
                        purpose: None,
                    },
                )?;
                Ok(t.id)
            })
            .unwrap();
        db.with_conn(|c| mission::record(c, &registry::get(c, "hs-rb")?.unwrap(), Event::Launched))
            .unwrap();
        (db, task)
    }

    #[tokio::test]
    async fn the_tool_blocks_the_callers_own_task_and_nothing_else() {
        let (db, task) = db_with_task_and_session();
        let tool = ReportBlockedTool { db: db.clone() };
        let out = tool
            .execute(json!({
                "kind": "files",
                "reason": "Operation not permitted reading /srv/work/app",
                super::super::origin::CALLER_SESSION_ARG: "hs-rb",
            }))
            .await
            .unwrap();
        assert_eq!(out["recorded"], true, "{out}");
        assert_eq!(out["status"], "blocked");
        let t = db
            .with_conn(|c| Ok(hq_db::tasks::get_task(c, &task)?.unwrap()))
            .unwrap();
        assert_eq!(t.status, "blocked");
        let reason = t.blocked_reason.unwrap();
        assert!(reason.contains("access to files or folders"), "{reason}");
    }

    #[tokio::test]
    async fn a_caller_without_a_proven_session_is_refused() {
        let (db, task) = db_with_task_and_session();
        let tool = ReportBlockedTool { db: db.clone() };
        // A session id in the arguments is not proof: only the gateway's marker counts.
        let err = tool
            .execute(json!({"kind": "files", "reason": "x", "session_id": "hs-rb"}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("only a session HQ launched"));
        let status = db
            .with_conn(|c| Ok(hq_db::tasks::get_task(c, &task)?.unwrap().status))
            .unwrap();
        assert_eq!(status, "in_progress");
    }
}
