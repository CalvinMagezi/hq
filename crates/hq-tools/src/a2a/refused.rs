//! A delegation that was refused is a part of the plan that never ran. HQ cannot know what a lead
//! intended, but it can remember what the lead asked for and was told no to: each refusal is kept
//! as an audit record on the delegating session, and the team's roll-up and settle message list
//! the ones that no worker later made up for. Without this a team whose second writer was refused
//! settled and read "Team finished" with half its parts missing.

use hq_db::Database;
use hq_db::harness_sessions_registry::settle::one_line;
use hq_db::harness_sessions_registry::{self as registry};
use hq_db::teams;

use super::team_settle::MemberResult;

/// The audit record kind of a refused delegation.
pub const EVENT: &str = "delegation_refused";

/// Longest title and reason kept, in characters.
const TITLE_CHARS: usize = 120;
const REASON_CHARS: usize = 240;

/// The label a delegated worker's session carries (`delegate: <title>`).
pub(super) fn worker_label(title: &str) -> String {
    format!("delegate: {title}")
}

/// A part the team was asked to do and never did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRun {
    pub title: String,
    pub reason: String,
}

/// Keeps a refusal against the session that asked. Best effort: a refusal is already the answer
/// the caller gets, and this only remembers it.
pub(super) fn record(db: &Database, caller: &str, title: &str, reason: &str) {
    let detail = format!(
        "{}\n{}",
        one_line(title, TITLE_CHARS),
        one_line(reason, REASON_CHARS)
    );
    let caller = caller.to_string();
    if let Err(e) = db.with_conn(move |c| {
        registry::record_event(c, &caller, EVENT, registry::ACTOR_GUARD, Some(&detail))
    }) {
        tracing::debug!(error = %e, "a delegation refusal was not recorded");
    }
}

/// The parts of `team` that were refused and have no worker since: a retry that started under the
/// same title makes the earlier refusal moot. Newest reason per title, in the order first refused.
pub fn not_run(
    c: &rusqlite::Connection,
    team: &teams::Row,
    workers: &[MemberResult],
) -> anyhow::Result<Vec<NotRun>> {
    let mut stmt = c.prepare(
        "SELECT e.detail FROM harness_session_events e \
         JOIN harness_sessions h ON h.id = e.session_id \
         WHERE e.kind = ?1 AND h.team_id = ?2 ORDER BY e.id",
    )?;
    let details = stmt
        .query_map(rusqlite::params![EVENT, team.id], |r| {
            r.get::<_, Option<String>>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out: Vec<NotRun> = Vec::new();
    for detail in details.into_iter().flatten() {
        let (title, reason) = detail.split_once('\n').unwrap_or((detail.as_str(), ""));
        match out.iter_mut().find(|n| n.title == title) {
            Some(n) => n.reason = reason.to_string(),
            None => out.push(NotRun {
                title: title.to_string(),
                reason: reason.to_string(),
            }),
        }
    }
    out.retain(|n| {
        let label = one_line(&worker_label(&n.title).replace('`', "'"), 220);
        !workers.iter().any(|w| w.label == label)
    });
    Ok(out)
}

/// One line per part, for the roll-up and the lead's message.
pub fn lines(parts: &[NotRun]) -> Vec<String> {
    parts
        .iter()
        .map(|n| {
            if n.reason.is_empty() {
                format!("{} was asked for and never started", n.title)
            } else {
                format!("{} was asked for and never started: {}", n.title, n.reason)
            }
        })
        .collect()
}
