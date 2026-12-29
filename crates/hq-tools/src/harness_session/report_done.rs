//! `report_done`: how a helper says it finished, and where its output is. A helper that only
//! stops typing leaves HQ to work out from a screen that it is done and whether its result went
//! anywhere; this is the one clear signal, with the paths it produced. The harness does the rest:
//! HQ is told the helper is done and idle, asked to decide, and the helper is closed if nobody
//! does (`hq_db::harness_sessions_registry::settle`).
//!
//! A save that failed is not a finish. When the helper lists what it could not save, the call is
//! recorded as a block instead, so a result that never reached the vault or the task shows up as
//! "cannot go on" and not as a quiet success.

use super::mission::{self, Event};
use super::report_blocked::{block_note, record_block};
use crate::agent_host::{GitHead, HostBackend};
use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::Database;
use hq_db::harness_sessions_registry::HarnessSessionRow;
use hq_db::harness_sessions_registry::settle::{
    DoneReport, MAX_ARTIFACT_CHARS, MAX_ARTIFACTS, MAX_SUMMARY_CHARS, MAX_UNSURE, MAX_UNSURE_CHARS,
    one_line, store_done_report,
};
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};
use std::sync::Arc;

fn strings(args: &Value, key: &str) -> Vec<String> {
    bounded(args, key, MAX_ARTIFACT_CHARS, MAX_ARTIFACTS)
}

fn bounded(args: &Value, key: &str, chars: usize, most: usize) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|s| one_line(s, chars))
                .filter(|s| !s.is_empty())
                .take(most)
                .collect()
        })
        .unwrap_or_default()
}

/// What the helper said, bounded. `not_saved` is kept apart: any entry turns the call into a block.
pub(super) struct Told {
    pub report: DoneReport,
    pub not_saved: Vec<String>,
    /// The problem and what worked, when the helper worked something out.
    pub solution: Option<(String, String)>,
}

pub(super) fn told(args: &Value) -> Result<Told> {
    let summary = one_line(
        args.get("summary").and_then(Value::as_str).unwrap_or(""),
        MAX_SUMMARY_CHARS,
    );
    if summary.is_empty() {
        bail!("summary is required: say in a sentence or two what you did");
    }
    Ok(Told {
        report: DoneReport {
            summary,
            artifacts: strings(args, "artifacts"),
            unsure: bounded(args, "unsure", MAX_UNSURE_CHARS, MAX_UNSURE),
            checked: one_line(
                args.get("checked").and_then(Value::as_str).unwrap_or(""),
                super::proof::MAX_CHECKED_CHARS,
            ),
            untried: false,
        },
        not_saved: strings(args, "not_saved"),
        solution: solution(args),
    })
}

fn solution(args: &Value) -> Option<(String, String)> {
    let part = |key: &str| {
        let text = args.get("solution")?.get(key)?.as_str()?.trim();
        (!text.is_empty()).then(|| text.to_string())
    };
    Some((part("problem")?, part("what_worked")?))
}

/// Keeps what the helper worked out as a solution note, filed under the task's initiative when
/// the vault has a project folder of that name. A failure is logged: the report stands.
fn keep_solution(
    db: &Database,
    vault: &std::path::Path,
    row: &HarnessSessionRow,
    told: &Told,
) -> Option<String> {
    let (problem, what_worked) = told.solution.as_ref()?;
    let task = row.mission_id.as_deref().and_then(|id| {
        db.with_conn(|c| hq_db::tasks::get_task(c, id))
            .ok()
            .flatten()
    });
    let area = task.as_ref().and_then(|t| {
        db.with_conn(|c| hq_db::tasks::get_initiative(c, &t.initiative_id))
            .ok()
            .flatten()
            .map(|i| i.name)
    });
    let actor = format!("helper:{}", row.harness);
    let saved = crate::solution_notes::save(
        Some(db),
        vault,
        &crate::solution_notes::Solution {
            title: problem.clone(),
            summary: told.report.summary.clone(),
            content: what_worked.clone(),
            answers: vec![problem.clone()],
            area,
            path: None,
        },
        &crate::solution_notes::Writer {
            actor: &actor,
            session_id: Some(&row.id),
            task_id: task.as_ref().map(|t| t.id.as_str()),
            said_by: "a helper",
        },
    );
    match saved {
        Ok(saved) => saved.map(|s| s.path),
        Err(e) => {
            tracing::warn!(error = %e, session = %row.id, "solution note not written");
            None
        }
    }
}

/// The note a done report leaves on the task: the helper's words, quoted, with the paths.
pub(super) fn done_note(report: &DoneReport) -> String {
    let outputs = if report.artifacts.is_empty() {
        "It named no output files.".to_string()
    } else {
        format!(
            "Its output, as it named it: {}.",
            report
                .artifacts
                .iter()
                .map(|a| format!("`{a}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let unsure = unsure_line(report).map_or_else(String::new, |l| format!("\n{l}"));
    let tried = tried_line(report).map_or_else(String::new, |l| format!("\n{l}"));
    format!(
        "The helper's own words: \"{}\"\n{outputs}{tried}{unsure}",
        report.summary
    )
}

/// What the report says about trying the change; `None` when there was nothing to say.
pub(super) fn tried_line(report: &DoneReport) -> Option<String> {
    if !report.checked.is_empty() {
        Some(format!("How it says it tried it: \"{}\"", report.checked))
    } else {
        report
            .untried
            .then(|| "It changed files and did not say how it tried them.".to_string())
    }
}

/// The choices the helper said it is not sure about, as one line; `None` when it listed none.
pub(super) fn unsure_line(report: &DoneReport) -> Option<String> {
    (!report.unsure.is_empty()).then(|| format!("Unsure about: {}.", report.unsure.join("; ")))
}

pub struct ReportDoneTool {
    pub(super) db: Arc<Database>,
    /// Where solution notes go; the configured vault when `None`.
    pub(super) vault: Option<std::path::PathBuf>,
}

#[async_trait]
impl HqTool for ReportDoneTool {
    fn name(&self) -> &str {
        "report_done"
    }

    fn description(&self) -> &str {
        "Say you are done. Call it once, as your last step, after your result is saved: a short summary of what you did and `artifacts`, the vault paths or files you produced (or the task comment you left it in). HQ then reads it and closes you, so do not wait for further instructions. If something you meant to save could not be saved (a refused note, a failed task comment), list it in `not_saved` and HQ treats you as blocked, not done."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "summary": {
                    "type": "string",
                    "description": "One or two sentences: what you did and what you found."
                },
                "artifacts": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Where your output is: vault note paths, files, branches or pull request links. Only ones that exist."
                },
                "unsure": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Up to three choices you made that you are not confident about, one short plain sentence each, with the alternative. Leave empty if none: do not pad."
                },
                "checked": {
                    "type": "string",
                    "description": "If you changed files: what you ran or opened to try the change and what you saw, or why it cannot be tried here."
                },
                "not_saved": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "What you could not save, and why. Leave empty when everything is saved."
                },
                "solution": {
                    "type": "object",
                    "description": "Only if you worked out something that would otherwise have to be worked out again (a cause, a fix, a setup that works). HQ keeps it as a note for next time. No secrets.",
                    "properties": {
                        "problem": { "type": "string", "description": "The problem, in the words someone would have it in." },
                        "what_worked": { "type": "string", "description": "The cause, what worked and what to watch for, in a few lines." }
                    },
                    "required": ["problem", "what_worked"]
                },
                "traps": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Up to three things that cost you time and would cost the next agent in this repository too: what happens and what to do instead, one line each, no secrets."
                },
                "marks_helped": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Ids of trail marks you were shown that saved you time."
                },
                "marks_wrong": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Ids of trail marks you were shown that no longer hold."
                }
            },
            "required": ["summary"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(session) = super::caller_session(&args).map(str::to_string) else {
            bail!("only a session HQ launched can report that it is done");
        };
        let mut told = told(&args)?;
        let db = self.db.clone();
        let vault = self.vault.clone().or_else(|| {
            hq_core::config::HqConfig::load_cached()
                .ok()
                .map(|c| c.vault_path)
        });
        tokio::task::spawn_blocking(move || -> Result<Value> {
            let row = super::control::get_row(&db, &session)?;
            // What it learned about the trail is kept whether it finished or got stuck.
            let trail = crate::trail_marks::from_report(&db, &session, &row.cwd, &args);
            if !told.not_saved.is_empty() {
                let reason = format!(
                    "I finished but could not save: {}",
                    told.not_saved.join("; ")
                );
                let note = block_note("files", &reason, &[])?;
                let link = record_block(&db, &session, &note)?;
                return Ok(json!({
                    "trail": trail,
                    "recorded": "blocked",
                    "task": link.as_ref().map(|l| l.display_id.clone()),
                    "next": "Because part of your result was not saved, HQ has been told you are blocked, not done. Put the full text in a task comment if you can, then end your turn; HQ resumes you when the way to save it is open.",
                }));
            }
            // Asked before the fold, so work is folded once, with its account.
            if let Ok(host) = crate::agent_host::host(Some(&row.host)) {
                match super::proof::look(&db, &*host, &row, &told.report.checked) {
                    super::proof::Proof::Ask(answer) => return Ok(answer),
                    super::proof::Proof::Untried => told.report.untried = true,
                    super::proof::Proof::Fine => {}
                }
            }
            // A member of a team that folds into one branch is not done until its commits are on
            // it: a conflict or uncommitted work sends it back to work.
            let mut note = done_note(&told.report);
            let mut folded = None;
            match super::team_branch::fold_member(&db, &row) {
                super::team_branch::Fold::Held(answer) => return Ok(answer),
                super::team_branch::Fold::Folded { line, detail } => {
                    note.push('\n');
                    note.push_str(&line);
                    folded = Some(detail);
                }
                super::team_branch::Fold::NotApplicable => {}
            }
            let solution_note = vault
                .as_deref()
                .and_then(|vault| keep_solution(&db, vault, &row, &told));
            if let Some(path) = &solution_note {
                note.push_str(&format!("\nHow it was solved is kept in `{path}`."));
            }
            let link = db.with_conn(|c| {
                let link = mission::record_with_note(c, &row, Event::ReportedDone, Some(&note))?;
                store_done_report(c, &row.id, &told.report)?;
                Ok(link)
            })?;
            let head = crate::agent_host::host(Some(&row.host))
                .ok()
                .and_then(|host| log_head(&db, &*host, &row));
            // The report is on the task as a comment; the record carries it, labelled as the
            // helper's, with the commit and files HQ can read for itself.
            super::finish_record::write(
                &db,
                &row,
                super::finish_record::When::Reported,
                &super::finish_record::Observed {
                    head: head.as_ref(),
                    ..Default::default()
                },
            );
            let mut answer = json!({
                "recorded": "done",
                "task": link.as_ref().map(|l| l.display_id.clone()),
                "next": "HQ has your report and will close this session once it has read it. End your turn now with a one-line summary; do not start new work.",
            });
            if let Some(path) = solution_note {
                answer["solution_note"] = json!(path);
            }
            if let Some(detail) = folded {
                answer["integration"] = detail["integration"].clone();
            }
            if let Some(trail) = trail {
                answer["trail"] = trail;
            }
            Ok(answer)
        })
        .await?
    }
}

/// A commit made in the turn that reports is logged now: the session may be closed before the
/// supervisor sees that turn finish.
pub(super) fn log_head(
    db: &Arc<Database>,
    host: &dyn HostBackend,
    row: &HarnessSessionRow,
) -> Option<GitHead> {
    let head = host.head(&row.agent_name).unwrap_or_else(|e| {
        tracing::debug!(session = %row.id, error = %e, "head not read");
        None
    })?;
    super::checkout::log_commit(db, &row.id, &head);
    Some(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_needs_a_summary_and_is_bounded() {
        assert!(told(&json!({})).is_err());
        let long = "x".repeat(MAX_SUMMARY_CHARS * 2);
        let many: Vec<&str> = vec!["a\nb"; 30];
        let t = told(&json!({ "summary": long, "artifacts": many })).unwrap();
        assert!(t.report.summary.chars().count() <= MAX_SUMMARY_CHARS + 3);
        assert_eq!(t.report.artifacts.len(), MAX_ARTIFACTS);
        assert_eq!(t.report.artifacts[0], "a b");
        assert!(t.not_saved.is_empty());
    }

    #[test]
    fn unsure_choices_are_capped_at_three_and_named_in_the_note() {
        let t = told(&json!({
            "summary": "done",
            "unsure": ["Used a trait, not an enum", "", "Kept the old name", "Skipped retries", "A fourth"],
        }))
        .unwrap();
        assert_eq!(t.report.unsure.len(), 3, "empties dropped, then capped");
        let note = done_note(&t.report);
        assert!(
            note.contains(
                "Unsure about: Used a trait, not an enum; Kept the old name; Skipped retries."
            ),
            "{note}"
        );
        let none = told(&json!({ "summary": "done" })).unwrap();
        assert!(
            !done_note(&none.report).contains("Unsure"),
            "no line when it listed none"
        );
    }

    #[test]
    fn anything_listed_as_not_saved_is_kept_apart() {
        let t = told(&json!({ "summary": "done", "not_saved": ["note: 403 from the gateway"] }))
            .unwrap();
        assert_eq!(t.not_saved, vec!["note: 403 from the gateway".to_string()]);
    }

    #[test]
    fn the_task_note_quotes_the_helper_and_names_its_output() {
        let note = done_note(&DoneReport {
            summary: "Wrote the critique".into(),
            artifacts: vec!["Notebooks/Projects/X/Critique.md".into()],
            ..Default::default()
        });
        assert!(note.contains("The helper's own words: \"Wrote the critique\""));
        assert!(note.contains("`Notebooks/Projects/X/Critique.md`"));
        assert!(
            done_note(&DoneReport {
                summary: "ok".into(),
                artifacts: vec![],
                ..Default::default()
            })
            .contains("named no output")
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
                        title: "critique",
                        created_by: "test",
                        ..Default::default()
                    },
                )?;
                registry::insert(
                    c,
                    &NewSession {
                        id: "hs-rd",
                        harness: "agy",
                        label: "",
                        cwd: "/repo",
                        mission_id: Some(&t.id),
                        placement: Placement {
                            host: "local",
                            agent_name: "hs-rd",
                            workspace_id: "w1",
                            pane_id: "w1:p1",
                        },
                        purpose: None,
                    },
                )?;
                Ok(t.id)
            })
            .unwrap();
        db.with_conn(|c| mission::record(c, &registry::get(c, "hs-rd")?.unwrap(), Event::Launched))
            .unwrap();
        (db, task)
    }

    async fn call(db: &Arc<Database>, args: Value) -> Value {
        let mut args = args;
        args[super::super::origin::CALLER_SESSION_ARG] = json!("hs-rd");
        ReportDoneTool {
            db: db.clone(),
            vault: None,
        }
        .execute(args)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_done_report_moves_the_task_to_review_and_keeps_the_helpers_words() {
        use hq_db::harness_sessions_registry::settle;
        let (db, task) = db_with_task_and_session();
        let out = call(
            &db,
            json!({ "summary": "Wrote the critique", "artifacts": ["Notebooks/X/Critique.md"] }),
        )
        .await;
        assert_eq!(out["recorded"], "done", "{out}");
        let t = db
            .with_conn(|c| Ok(hq_db::tasks::get_task(c, &task)?.unwrap()))
            .unwrap();
        assert_eq!(t.status, "ready_for_review");
        let report = db
            .with_conn(|c| settle::done_report(c, "hs-rd"))
            .unwrap()
            .expect("the report is kept");
        assert_eq!(
            report.artifacts,
            vec!["Notebooks/X/Critique.md".to_string()]
        );
    }

    #[tokio::test]
    async fn a_failed_save_is_a_block_not_a_finish() {
        use hq_db::harness_sessions_registry::settle;
        let (db, task) = db_with_task_and_session();
        let out = call(
            &db,
            json!({ "summary": "Critique written", "not_saved": ["vault note: 403 Forbidden from the gateway"] }),
        )
        .await;
        assert_eq!(out["recorded"], "blocked", "{out}");
        let t = db
            .with_conn(|c| Ok(hq_db::tasks::get_task(c, &task)?.unwrap()))
            .unwrap();
        assert_eq!(t.status, "blocked");
        assert!(t.blocked_reason.unwrap().contains("403 Forbidden"));
        assert!(
            db.with_conn(|c| settle::done_report(c, "hs-rd"))
                .unwrap()
                .is_none(),
            "nothing is recorded as a finished result"
        );
    }

    #[tokio::test]
    async fn a_solution_the_helper_gives_is_kept_and_tied_to_the_task() {
        let (db, task) = db_with_task_and_session();
        let dir = tempfile::tempdir().unwrap();
        let mut args = json!({
            "summary": "The build passes again",
            "solution": {
                "problem": "Release build runs out of memory on the small runner",
                "what_worked": "The linker ran one job per core. Setting one link job at a time keeps it under the limit."
            }
        });
        args[super::super::origin::CALLER_SESSION_ARG] = json!("hs-rd");
        let tool = ReportDoneTool {
            db: db.clone(),
            vault: Some(dir.path().to_path_buf()),
        };
        let out = tool.execute(args).await.unwrap();
        let path = out["solution_note"].as_str().expect("kept").to_string();
        let note = std::fs::read_to_string(dir.path().join(&path)).unwrap();
        assert!(note.contains("Written by a helper (task "), "{note}");
        let links = db
            .with_conn(|c| hq_db::tasks::list_task_links(c, &task))
            .unwrap();
        assert!(links.iter().any(|l| l.reference == path), "{links:?}");
        let hash = hq_db::search::content_hash(&note);
        let by = db
            .with_conn(|c| hq_db::provenance::current(c, &path, &hash))
            .unwrap()
            .expect("recorded as written by someone");
        assert!(format!("{by:?}").contains("Agent"), "{by:?}");
    }
}
