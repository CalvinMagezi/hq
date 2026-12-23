//! What follows a settled team (`a2a::team_settle`): the roll-up note in the team's folder, the one
//! card for the owner, and the close of the workers that are done.
//!
//! HQ writes the note from what the workers reported, by reference: each worker's own words are
//! quoted as it worded them and labelled unchecked, and the paths it named are listed, not read.
//! The lead may add its own check beside it. The note is staged as a research handoff, so the
//! owner has one card, whatever the size of the team. A team that works again and settles again
//! gets a new note over the old one and a new card in place of the old (one stage key per team).
//!
//! Run by the session supervisor's sweep, which also settles a team that no finished turn did
//! (the last worker was stopped, or exited).

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use chrono::Utc;
use hq_core::text::counted;
use hq_core::types::Note;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry};
use hq_db::teams::{self, Run};
use hq_tool_api::registry::HqTool;
use hq_vault::VaultClient;
use serde_json::json;

use crate::a2a::refused::{self, NotRun};
use crate::a2a::team_settle::{
    self, MemberResult, Outcome, counts, needs_a_look, results, rollup_path,
};

/// The note, as markdown. Everything quoted from a helper is already one plain line.
pub fn rollup_markdown(
    team: &teams::Row,
    workers: &[MemberResult],
    runs: &[Run],
    not_run: &[NotRun],
    settled_on: &str,
) -> String {
    let goal = team
        .goal
        .as_deref()
        .map(team_settle_plain)
        .filter(|g| !g.is_empty());
    let mut out = vec![format!(
        "# Roll-up: {}",
        goal.as_deref().unwrap_or(team.id.as_str())
    )];
    out.push(format!(
        "Team `{}`, led by `{}`. Settled {settled_on}. {} ({}).{}",
        team.id,
        team.lead,
        counts(workers, runs),
        counted(workers.len(), "worker"),
        if not_run.is_empty() {
            String::new()
        } else {
            format!(
                " **{} did not run: the team is not finished.**",
                counted(not_run.len(), "part")
            )
        }
    ));
    out.push(
        "HQ wrote this from the workers' own reports. What a worker said is quoted as it worded it and was not checked by HQ; the paths are the ones it named, not confirmed to exist."
            .to_string(),
    );
    if let Some(done) = team.done_criteria.as_deref() {
        let lines: Vec<String> = done
            .lines()
            .map(team_settle_plain)
            .filter(|l| !l.is_empty())
            .map(|l| format!("- {l}"))
            .collect();
        if !lines.is_empty() {
            out.push(format!("## Done criteria\n\n{}", lines.join("\n")));
        }
    }
    let mut body = vec!["## Workers".to_string()];
    for w in workers {
        let task = w
            .task
            .as_deref()
            .map_or(String::new(), |d| format!(", task {d}"));
        let word = match &w.outcome {
            Outcome::Finished => "finished".to_string(),
            Outcome::Blocked => "blocked".to_string(),
            Outcome::Ended(s) => format!("ended without a report ({s})"),
        };
        let mut part = vec![format!(
            "### {} (session `{}`{task}): {word}",
            w.label, w.id
        )];
        match (&w.summary, w.said_done) {
            (Some(s), true) => part.push(format!("It said: \"{s}\"")),
            (Some(s), false) => part.push(format!("Its last checkpoint: \"{s}\"")),
            (None, _) => part.push("It left no report and no checkpoint.".to_string()),
        }
        if !w.artifacts.is_empty() {
            let list: Vec<String> = w.artifacts.iter().map(|a| format!("`{a}`")).collect();
            part.push(format!("Output it named: {}.", list.join(", ")));
        }
        for u in &w.unsure {
            part.push(format!("Not sure about: {u}"));
        }
        body.push(part.join("\n\n"));
    }
    for run in runs {
        body.push(format!(
            "### in-process {} (run `{}`): {}\n\nGoal: {}. `subagent_run_result` reads its output.",
            team_settle_plain(&run.role),
            run.run_id,
            team_settle_plain(&run.exec_status),
            team_settle_plain(&run.goal)
        ));
    }
    out.push(body.join("\n\n"));
    if !not_run.is_empty() {
        let lines: Vec<String> = refused::lines(not_run)
            .iter()
            .map(|l| format!("- {}", team_settle_plain(l)))
            .collect();
        out.push(format!(
            "## Did not run\n\nThe lead asked for these and HQ refused them. No worker did them, so what they would have produced is missing.\n\n{}",
            lines.join("\n")
        ));
    }
    let look = needs_a_look(workers);
    if !look.is_empty() {
        let lines: Vec<String> = look.iter().map(|l| format!("- {l}")).collect();
        out.push(format!("## Needs a look\n\n{}", lines.join("\n")));
    }
    out.join("\n\n") + "\n"
}

fn team_settle_plain(text: &str) -> String {
    hq_db::harness_sessions_registry::settle::one_line(&text.replace('`', "'"), 220)
}

/// Makes the team's folder exist, with a note that says what the team is for, the first time a
/// team asked to hear once. Workers add their deliverables beside it and HQ writes `rollup.md` there
/// when the team settles. Best effort and never over an existing note.
pub fn ensure_folder(db: &Arc<Database>, vault: &Path, team_id: &str) {
    let path = format!("{}/team.md", teams::vault_folder(team_id));
    let client = match VaultClient::new(vault.to_path_buf()) {
        Ok(c) => c,
        Err(_) => return,
    };
    if client.note_exists(&path) {
        return;
    }
    let team = match db.with_conn(|c| teams::get(c, team_id)) {
        Ok(Some(t)) => t,
        _ => return,
    };
    let mut lines = vec![
        format!(
            "# Team {}",
            team.goal
                .as_deref()
                .map(team_settle_plain)
                .filter(|g| !g.is_empty())
                .unwrap_or_else(|| team.id.clone())
        ),
        format!(
            "Led by `{}`. Workers of this team read and add notes in this folder; each worker's result goes in a note named for its task. HQ writes `rollup.md` here when every worker has settled.",
            team.lead
        ),
    ];
    if let Some(done) = team.done_criteria.as_deref() {
        let items: Vec<String> = done
            .lines()
            .map(team_settle_plain)
            .filter(|l| !l.is_empty())
            .map(|l| format!("- {l}"))
            .collect();
        if !items.is_empty() {
            lines.push(format!("## Done criteria\n\n{}", items.join("\n")));
        }
    }
    let content = lines.join("\n\n") + "\n";
    let mut frontmatter = std::collections::HashMap::new();
    frontmatter.insert(
        "title".into(),
        serde_yaml::Value::String(format!("Team {team_id}")),
    );
    let note = Note {
        title: format!("Team {team_id}"),
        content: content.clone(),
        path: path.clone(),
        frontmatter,
        note_type: None,
        tags: vec!["team".to_string()],
        pinned: false,
        source: None,
        embedding_status: None,
        created_at: None,
        updated_at: None,
        modified_at: Utc::now(),
    };
    if client.write_note(&path, &note).is_ok() {
        crate::vault::sync_note_index_and_cache(Some(db), &path, &content, &note.title, &note.tags);
        crate::provenance::Recorder::new(db.clone(), vault.to_path_buf())
            .record(&path, &crate::provenance::Writer::system("team_folder"));
    }
}

/// Writes the note (replacing an earlier roll-up of the same team) and returns the title and the
/// card text.
fn write_note(
    db: &Arc<Database>,
    vault: &Path,
    team: &teams::Row,
) -> Result<(String, String, String)> {
    let (workers, runs, not_run) = db.with_conn(|c| {
        let workers = results(c, team)?;
        let not_run = refused::not_run(c, team, &workers)?;
        Ok((workers, teams::runs_in_team(c, &team.id)?, not_run))
    })?;
    let day = Utc::now().format("%Y-%m-%d %H:%M UTC").to_string();
    let content = rollup_markdown(team, &workers, &runs, &not_run, &day);
    let path = rollup_path(&team.id);
    let title: String = format!(
        "{}: {}",
        if not_run.is_empty() {
            "Team finished".to_string()
        } else {
            format!(
                "Team stopped short, {} did not run",
                counted(not_run.len(), "part")
            )
        },
        team.goal
            .as_deref()
            .map(team_settle_plain)
            .filter(|g| !g.is_empty())
            .unwrap_or_else(|| team.id.clone())
    )
    .chars()
    .take(hq_core::handoff::MAX_TITLE)
    .collect();
    let mut frontmatter = std::collections::HashMap::new();
    frontmatter.insert("title".into(), serde_yaml::Value::String(title.clone()));
    frontmatter.insert("team".into(), serde_yaml::Value::String(team.id.clone()));
    let note = Note {
        title: title.clone(),
        content: content.clone(),
        path: path.clone(),
        frontmatter,
        note_type: None,
        tags: vec!["team-rollup".to_string()],
        pinned: false,
        source: None,
        embedding_status: None,
        created_at: None,
        updated_at: None,
        modified_at: Utc::now(),
    };
    VaultClient::new(vault.to_path_buf())?.write_note(&path, &note)?;
    crate::vault::sync_note_index_and_cache(Some(db), &path, &content, &title, &note.tags);
    crate::provenance::Recorder::new(db.clone(), vault.to_path_buf())
        .record(&path, &crate::provenance::Writer::system("team_rollup"));
    let look = needs_a_look(&workers).len();
    let summary: String = format!(
        "{} ({}).{}{} Read the note, then approve to mark it reviewed.",
        counts(&workers, &runs),
        counted(workers.len(), "worker"),
        if not_run.is_empty() {
            String::new()
        } else {
            format!(
                " {} did not run: {}.",
                counted(not_run.len(), "part"),
                not_run
                    .iter()
                    .map(|n| n.title.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        },
        if look == 0 {
            String::new()
        } else {
            format!(
                " {} {} a look.",
                counted(look, "point"),
                if look == 1 { "needs" } else { "need" }
            )
        }
    )
    .chars()
    .take(hq_core::handoff::MAX_SUMMARY)
    .collect();
    Ok((path, title, summary))
}

/// Puts the note on the owner's Inbox. Returns the handoff id, or None when the queue is full or
/// staging was refused (the note stays where it is, and the lead was told its path).
async fn stage(
    db: &Arc<Database>,
    vault: &Path,
    team: &teams::Row,
    path: &str,
    title: &str,
    summary: &str,
) -> Option<String> {
    let tool = crate::handoff::HandoffTool::new(db.clone(), vault.to_path_buf());
    let mut args = json!({
        "action": "stage",
        "kind": "research",
        "title": title,
        "summary": summary,
        "note": path,
        "key": format!("team-rollup-{}", team.id),
        // The runtime's marks, set here as they are for any helper: the note quotes helpers.
        crate::reminders::tools::TAINTED_SESSION_ARG: true,
    });
    if let Some(lead) = team.root_session_id.as_deref() {
        args["_hq_caller_session"] = json!(lead);
    }
    match tool.execute(args).await {
        Ok(v) => v.get("id").and_then(|i| i.as_str()).map(str::to_string),
        Err(e) => {
            tracing::warn!(team = %team.id, error = %e, "team roll-up: the card was not staged");
            None
        }
    }
}

/// Stops the finished workers of a team that has stayed settled for `close_secs`, keeping their
/// output and resume point. A worker the lead kept open, or that is working again, stays.
fn close_finished(db: &Arc<Database>, team: &teams::Row) -> Vec<String> {
    let ids: Vec<String> = db
        .with_conn(|c| {
            let root = team.root_session_id.as_deref().unwrap_or_default();
            let mut out = Vec::new();
            for m in teams::members(c, &team.id)? {
                let kept: i64 = c
                    .query_row(
                        "SELECT keep_open FROM harness_sessions WHERE id = ?1",
                        [&m.session_id],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                let idle = matches!(m.agent_status.as_deref(), Some("idle" | "done"));
                if m.session_id != root && m.status == registry::STATUS_RUNNING && idle && kept == 0
                {
                    out.push(m.session_id);
                }
            }
            Ok(out)
        })
        .unwrap_or_default();
    let mut closed = Vec::new();
    for id in ids {
        match crate::harness_session::stop_with_reason(db, &id, registry::STOP_SETTLE_AUTO_CLOSE) {
            Ok(_) => {
                let _ = db.with_conn(|c| {
                    registry::record_event(
                        c,
                        &id,
                        registry::settle::EVENT_AUTO_CLOSED,
                        registry::ACTOR_GUARD,
                        Some("its team settled and it was done and idle"),
                    )
                });
                closed.push(id);
            }
            // The computer cannot be reached: the next sweep tries again.
            Err(e) => {
                tracing::debug!(session = %id, error = %e, "team settle: could not close a finished worker yet")
            }
        }
    }
    closed
}

/// One sweep: reopen teams whose workers work again, settle the ones that have settled without a
/// finished turn to say so, write and stage the roll-up of each settled team that has none, and
/// close the finished workers of teams settled for `close_secs` (0 never closes).
pub async fn pass(db: &Arc<Database>, vault: &Path, close_secs: i64) {
    let quiet = {
        let db = db.clone();
        tokio::task::spawn_blocking(move || -> Result<Vec<teams::Row>> {
            db.with_conn(teams::reopen_working)?;
            for team in db.with_conn(teams::quiet_teams)? {
                if team.status == teams::STATUS_RUNNING {
                    team_settle::settle_now(&db, &team.id, None)?;
                }
            }
            db.with_conn(teams::quiet_teams)
        })
        .await
    };
    let quiet = match quiet {
        Ok(Ok(rows)) => rows,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "team settle: the sweep failed");
            return;
        }
        Err(e) => {
            tracing::warn!(error = %e, "team settle: the sweep task failed");
            return;
        }
    };
    let now = Utc::now().timestamp();
    for team in &quiet {
        // The folder the team's workers write in, with a note saying what it is for.
        let (db2, vault2, id) = (db.clone(), vault.to_path_buf(), team.id.clone());
        let _ = tokio::task::spawn_blocking(move || ensure_folder(&db2, &vault2, &id)).await;
    }
    for team in quiet
        .into_iter()
        .filter(|t| t.status == teams::STATUS_SETTLED)
    {
        if team.rollup_note.is_none() {
            let (db2, vault2, team2) = (db.clone(), vault.to_path_buf(), team.clone());
            let written =
                tokio::task::spawn_blocking(move || write_note(&db2, &vault2, &team2)).await;
            match written {
                Ok(Ok((path, title, summary))) => {
                    let handoff = stage(db, vault, &team, &path, &title, &summary).await;
                    let _ =
                        db.with_conn(|c| teams::set_rollup(c, &team.id, &path, handoff.as_deref()));
                }
                Ok(Err(e)) => {
                    tracing::warn!(team = %team.id, error = %e, "team roll-up: the note was not written");
                }
                Err(e) => {
                    tracing::warn!(team = %team.id, error = %e, "team roll-up: the write task failed")
                }
            }
        }
        if close_secs > 0 && team.settled_at.is_some_and(|at| now - at >= close_secs) {
            let (db2, team2) = (db.clone(), team.clone());
            let _ = tokio::task::spawn_blocking(move || close_finished(&db2, &team2)).await;
        }
    }
}
