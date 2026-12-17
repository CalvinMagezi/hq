//! A helper lost with its computer. A laptop that lost power or its network comes back with its
//! host started afresh, and the agents that ran on it are gone: the sweep finds them missing and
//! marks them exited. Nobody ended that work, so it is started again here, where the task's
//! checkpoint (written at each finished turn and at the exit) and the branch let it go on, instead
//! of waiting for someone to notice.
//!
//! Only when the host went silent just before: `host_gap` (a short silence) and `host_back` or
//! `host_unreachable` (a long one) are written by `hosts.rs`. A helper that exited on its own, with
//! no such gap, is left to the exit path as before. Two restarts per session, then the owner hears.

use super::*;

/// Restarts one session may have this way.
const MAX_RESUMES: usize = 2;

/// How long after the host's gap an exit still counts as the gap's doing.
const WINDOW_SECS: i64 = 30 * 60;

/// The event this module writes when it starts a lost helper again.
pub(super) const EVENT_RESUMED: &str = "auto_resumed";

const GAP_EVENTS: &[&str] = &["host_gap", "host_back", "host_unreachable"];
/// Events that show the helper worked after the gap, so its end was its own.
const WORK_EVENTS: &[&str] = &["finished", "commit", "report_done", "reported_done"];

pub(super) fn at(created: &str) -> Option<i64> {
    chrono::NaiveDateTime::parse_from_str(created, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|t| t.and_utc().timestamp())
}

/// Whether a helper's events say it was lost with its host: a gap in the last half hour, nothing
/// done since, and fewer than `MAX_RESUMES` restarts of this kind already.
pub(super) fn lost_with_its_host(events: &[registry::SessionEvent], now: i64) -> bool {
    let Some(gap) = events
        .iter()
        .rposition(|e| GAP_EVENTS.contains(&e.kind.as_str()))
    else {
        return false;
    };
    if at(&events[gap].created_at).is_none_or(|t| now - t > WINDOW_SECS) {
        return false;
    }
    let after = &events[gap + 1..];
    if after.iter().any(|e| WORK_EVENTS.contains(&e.kind.as_str())) {
        return false;
    }
    events.iter().filter(|e| e.kind == EVENT_RESUMED).count() < MAX_RESUMES
}

/// Starts the session again when it was lost with its host. True when it runs again and the
/// normal exit handling should be skipped.
pub(super) async fn try_resume(db: &Database, row: &registry::HarnessSessionRow) -> bool {
    // A one-shot stack run is never resumed, and a session with nothing to go on has no work to lose.
    if row.origin == registry::ORIGIN_STACK || (row.mission_id.is_none() && row.goal.is_none()) {
        return false;
    }
    let id = row.id.clone();
    let events = match db.with_conn(move |c| registry::list_events(c, &id, 500)) {
        Ok(events) => events,
        Err(_) => return false,
    };
    if !lost_with_its_host(&events, chrono::Utc::now().timestamp()) {
        return false;
    }
    let arc = Arc::new(db.clone());
    let prompt = "HQ: your computer lost power or its network for a while and this session was started again. Your task's last checkpoint and your branch are where you left them: read them, check the state of the folder, and carry on from the next step.";
    match hq_tools::harness_session::resume(&arc, &row.id, Some(prompt)).await {
        Ok(_) => {
            record_event(
                db,
                &row.id,
                EVENT_RESUMED,
                serde_json::json!({ "why": "its computer went away and came back" }),
            );
            tracing::info!(session = %row.id, "session-supervisor: a helper lost with its computer was started again");
            alerts::hand_to_chat(db, row, registry::WAKE_RESUMED);
            true
        }
        Err(e) => {
            tracing::warn!(session = %row.id, error = %e, "session-supervisor: a helper lost with its computer could not be started again");
            record_event(
                db,
                &row.id,
                "auto_resume_failed",
                serde_json::json!({ "error": e.to_string().chars().take(200).collect::<String>() }),
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str, created: &str) -> registry::SessionEvent {
        registry::SessionEvent {
            kind: kind.into(),
            actor: "hq".into(),
            goal: None,
            done_criteria: None,
            detail: None,
            created_at: created.into(),
        }
    }

    fn now() -> i64 {
        at("2026-12-15 12:00:00").unwrap()
    }

    #[test]
    fn a_gap_just_before_with_no_work_since_means_lost_with_the_host() {
        let events = [
            ev("finished", "2026-12-15 10:00:00"),
            ev("host_gap", "2026-12-15 11:50:00"),
        ];
        assert!(lost_with_its_host(&events, now()));
    }

    #[test]
    fn an_old_gap_work_after_it_or_two_restarts_already_mean_its_own_end() {
        let old = [ev("host_gap", "2026-12-15 09:00:00")];
        assert!(!lost_with_its_host(&old, now()));
        let worked = [
            ev("host_back", "2026-12-15 11:50:00"),
            ev("finished", "2026-12-15 11:55:00"),
        ];
        assert!(!lost_with_its_host(&worked, now()));
        let twice = [
            ev("host_gap", "2026-12-15 11:50:00"),
            ev(EVENT_RESUMED, "2026-12-15 11:51:00"),
            ev(EVENT_RESUMED, "2026-12-15 11:52:00"),
        ];
        assert!(!lost_with_its_host(&twice, now()));
        assert!(!lost_with_its_host(
            &[ev("exited", "2026-12-15 11:59:00")],
            now()
        ));
    }
}
