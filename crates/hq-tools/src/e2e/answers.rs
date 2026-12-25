//! Tells a helper what the owner said to its browser test, so that it carries on without being asked to.
//!
//! A helper that has to wait for the owner ends its turn. The card is noted on its session, and the
//! session supervisor's sweep sends it one line once the owner answers.

use std::collections::HashSet;

use hq_db::{Database, harness_sessions_registry as registry};

use super::*;
use lockbox::door::{Answer, test_run};

const ASKED: &str = "test_run_asked";
const TOLD: &str = "test_run_told";
/// A card lives a day.
const SWEEP_DAYS: i64 = 2;

fn keys(db: &Database, kind: &str) -> Result<Vec<(String, Value)>> {
    let events = db.with_conn(|c| registry::events_of_kind_since(c, kind, SWEEP_DAYS))?;
    Ok(events
        .into_iter()
        .filter_map(|e| {
            Some((
                e.session_id,
                serde_json::from_str(e.detail.as_deref()?).ok()?,
            ))
        })
        .collect())
}

/// Each wait has a number of its own: the same test can be asked for again once its yes is over.
fn waits(db: &Database) -> Result<Vec<(String, Value)>> {
    let told: HashSet<String> = keys(db, TOLD)?
        .into_iter()
        .map(|(_, d)| d["wait"].to_string())
        .collect();
    let mut open = keys(db, ASKED)?;
    open.retain(|(_, d)| !told.contains(&d["wait"].to_string()));
    Ok(open)
}

fn record(db: &Database, session: &str, kind: &str, detail: &Value) -> Result<()> {
    let detail = detail.to_string();
    db.with_conn(|c| registry::record_event(c, session, kind, "hq", Some(&detail)))
}

/// `session` waits for the owner's answer to the card with this key.
pub(super) fn waiting(db: &Database, session: &str, key: &str, target: &str) -> Result<()> {
    if waits(db)?
        .iter()
        .any(|(s, d)| s == session && d["key"] == json!(key))
    {
        return Ok(());
    }
    let wait = uuid::Uuid::new_v4().to_string();
    let detail = json!({ "wait": wait, "key": key, "target": target });
    record(db, session, ASKED, &detail)
}

/// `session` has the answer already.
pub(super) fn heard(db: &Database, session: &str, key: &str) -> Result<()> {
    for (s, d) in waits(db)? {
        if s == session && d["key"] == json!(key) {
            record(db, &s, TOLD, &json!({ "wait": d["wait"] }))?;
        }
    }
    Ok(())
}

/// Tells each waiting helper what the owner answered. The session supervisor calls this on every sweep.
pub fn tell_waiting(db: &Database) -> Result<()> {
    tell(db, |row, text| {
        if let Ok(host) = crate::agent_host::host(Some(&row.host)) {
            let _ = host.submit(&row.agent_name, text);
        }
    })
}

fn tell(db: &Database, send: impl Fn(&registry::HarnessSessionRow, &str)) -> Result<()> {
    for (session, detail) in waits(db)? {
        let target = detail["target"].as_str().unwrap_or_default();
        let text = match test_run::answer(db, detail["key"].as_str().unwrap_or_default())? {
            Some(Answer::Waiting) => continue,
            Some(Answer::Yes) => Some(format!(
                "The owner said yes to your browser test of {target}. Make the same `test_browser` start call again and carry on."
            )),
            Some(Answer::No) => Some(format!(
                "The owner said no to your browser test of {target}. Do not ask again: finish what needs no browser and say in your report what was not tested."
            )),
            None => None,
        };
        // Written first: a line that is lost costs the helper a wait, one sent at every sweep its work.
        record(db, &session, TOLD, &json!({ "wait": detail["wait"] }))?;
        let row = db.with_conn(|c| registry::get(c, &session))?;
        if let (Some(text), Some(row)) = (text, row)
            && row.status == registry::STATUS_RUNNING
        {
            send(&row, &text);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
