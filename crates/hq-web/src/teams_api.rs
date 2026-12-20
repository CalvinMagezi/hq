//! Teams as the owner's screens read them: one list (each team with its members, what each last
//! said and the allowance ring of its lane) and one stop for a whole team.
//!
//! The record is `hq_db::teams`; members are the harness sessions and in-process runs that carry
//! the team's id. Nothing here asks a computer: rows come from the registry as the supervisor last
//! saw them, so a phone can poll it cheaply. Owner-only; Lite does not serve it.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    response::{IntoResponse, Response},
};
use hq_db::harness_sessions_registry as registry;
use hq_db::subagent_runs as runs;
use hq_db::teams;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::WsState;
use crate::error::ApiError;

/// Teams listed at most.
const MAX_TEAMS: i64 = 20;
/// Members listed per team. A team's live cap is below this; the rest are counted, not listed.
const MAX_MEMBERS: usize = 40;
/// A quiet team stays listed this long after it was made or settled.
const KEEP_SECS: i64 = 2 * 24 * 3600;
/// Longest checkpoint line sent to a screen.
const LINE_CHARS: usize = 160;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// First line of a helper's own words, cut for a small screen.
fn short(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if line.chars().count() <= LINE_CHARS {
        return line.to_string();
    }
    let cut: String = line.chars().take(LINE_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// What a session last wrote on its task: the summary and the next step, if any.
fn checkpoint_lines(conn: &Connection, task: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(task) = task else {
        return (None, None);
    };
    match hq_db::tasks::latest_checkpoint(conn, task) {
        Ok(Some(cp)) => (
            Some(short(&cp.summary)).filter(|s| !s.is_empty()),
            Some(short(&cp.next_step)).filter(|s| !s.is_empty()),
        ),
        _ => (None, None),
    }
}

fn session_member(
    conn: &Connection,
    team: &teams::Row,
    m: &teams::Member,
) -> anyhow::Result<Option<Value>> {
    let Some(row) = registry::get(conn, &m.session_id)? else {
        return Ok(None);
    };
    let base = crate::sessions_api::session_json(conn, &row)?;
    let (line, next) = checkpoint_lines(conn, m.task_id.as_deref());
    let working = row.status == registry::STATUS_RUNNING
        && !matches!(row.last_agent_status.as_deref(), Some("idle" | "done"));
    Ok(Some(json!({
        "kind": "session",
        "id": row.id,
        "label": row.label,
        "harness": row.harness,
        "initials": base["initials"],
        "quota": base["quota"],
        "purpose": m.purpose,
        "status": row.status,
        "agent_status": row.last_agent_status,
        "working": working,
        "waiting": row.last_agent_status.as_deref() == Some("blocked"),
        "lead": team.root_session_id.as_deref() == Some(row.id.as_str()),
        "line": line,
        "next": next,
    })))
}

fn run_member(r: &teams::Run, row: Option<&runs::RunRow>, t: i64) -> Value {
    let state = row.map_or("running", |row| crate::helper_runs_api::run_state(row, t));
    let working = matches!(state, "running" | "queued" | "stalled");
    json!({
        "kind": "run",
        "id": r.run_id,
        "label": short(&r.goal),
        "harness": "in-process",
        "initials": "HQ",
        "quota": Value::Null,
        "purpose": r.role,
        "status": state,
        "agent_status": Value::Null,
        "working": working,
        "waiting": false,
        "lead": false,
        "line": row.and_then(|row| row.output_preview.as_deref()).map(short).filter(|s| !s.is_empty()),
        "next": Value::Null,
    })
}

/// One team as a screen reads it.
fn team_json(conn: &Connection, team: &teams::Row, t: i64) -> anyhow::Result<Value> {
    let live = teams::live_in_team(conn, &team.id)?;
    let sessions = teams::members(conn, &team.id)?;
    let in_process = teams::runs_in_team(conn, &team.id)?;
    let total = sessions.len() + in_process.len();
    let mut members = Vec::new();
    for m in &sessions {
        if members.len() >= MAX_MEMBERS {
            break;
        }
        if let Some(v) = session_member(conn, team, m)? {
            members.push(v);
        }
    }
    for r in &in_process {
        if members.len() >= MAX_MEMBERS {
            break;
        }
        let row = runs::get(conn, &r.run_id)?;
        members.push(run_member(r, row.as_ref(), t));
    }
    // The lead goes first, then the ones working, then the rest.
    members.sort_by_key(|m| {
        (
            !m["lead"].as_bool().unwrap_or(false),
            !m["working"].as_bool().unwrap_or(false),
        )
    });
    let waiting = members.iter().filter(|m| m["waiting"] == true).count();
    let state = if live.total() > 0 {
        "working"
    } else if team.status == teams::STATUS_SETTLED {
        "settled"
    } else {
        "quiet"
    };
    Ok(json!({
        "id": team.id,
        "goal": team.goal,
        "state": state,
        "lead": team.lead,
        "template": team.template,
        "folder": team.folder,
        "branch": team.integration_branch,
        "created_at": team.created_at,
        "settled_at": team.settled_at,
        "rollup_note": team.rollup_note,
        "has_rollup_card": team.rollup_handoff.is_some(),
        "live": live.total(),
        "waiting": waiting,
        "member_count": total,
        "members": members,
    }))
}

/// `GET /api/teams`: the teams worth looking at, working ones first.
pub(crate) async fn list_handler(State(state): State<Arc<WsState>>) -> Response {
    let db = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        let t = now();
        db.with_conn(|c| {
            teams::list_shown(c, t - KEEP_SECS, MAX_TEAMS)?
                .iter()
                .map(|team| team_json(c, team, t))
                .collect::<anyhow::Result<Vec<_>>>()
        })
    })
    .await;
    match result {
        Ok(Ok(list)) => Json(json!({ "teams": list })).into_response(),
        Ok(Err(e)) => ApiError::internal(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// What one stop of a team did.
fn stop_team(db: &Arc<hq_db::Database>, team_id: &str) -> anyhow::Result<Option<Value>> {
    let found = db.with_conn(|c| {
        let Some(team) = teams::get(c, team_id)? else {
            return Ok(None);
        };
        let sessions: Vec<_> = teams::members(c, team_id)?
            .into_iter()
            .filter_map(|m| registry::get(c, &m.session_id).ok().flatten())
            .filter(|row| row.status == registry::STATUS_RUNNING)
            .collect();
        let open: Vec<String> = teams::runs_in_team(c, team_id)?
            .into_iter()
            .filter(|r| matches!(r.exec_status.as_str(), "running" | "queued"))
            .map(|r| r.run_id)
            .collect();
        Ok(Some((team, sessions, open)))
    })?;
    let Some((_team, sessions, open)) = found else {
        return Ok(None);
    };
    let (stopped, failed) = crate::stop_everything::stop_all(db, sessions);
    let t = now();
    let cancelled = db.with_conn(|c| {
        let mut n = 0;
        for id in &open {
            if runs::cancel(c, id, t)? {
                n += 1;
            }
        }
        Ok(n)
    })?;
    Ok(Some(json!({
        "team": team_id,
        "helpers_stopped": stopped,
        "runs_cancelled": cancelled,
        "failed": failed,
    })))
}

/// `POST /api/teams/{id}/stop`: ends every running helper of one team, the lead included when it is
/// a session. HQ's own brain leading the team is not a helper and keeps going.
pub(crate) async fn stop_handler(
    State(state): State<Arc<WsState>>,
    Path(id): Path<String>,
) -> Response {
    let db = Arc::new(state.db.clone());
    let work = tokio::task::spawn_blocking(move || stop_team(&db, &id)).await;
    match work {
        Ok(Ok(Some(report))) => {
            tracing::warn!(?report, "a team was stopped from the owner's screen");
            state.announce_change("helpers");
            Json(report).into_response()
        }
        Ok(Ok(None)) => ApiError::NotFound("no such team".into()).into_response(),
        Ok(Err(e)) => ApiError::internal(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests;
