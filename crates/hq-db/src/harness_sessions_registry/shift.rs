//! Shift report roll-up for harness sessions (desks): what finished, what failed, and what is
//! waiting on the owner now.

use super::{
    STATUS_EXITED, STATUS_ORPHANED, STATUS_RUNNING, STATUS_STOPPED, WAKE_REPORTED_BLOCKED,
};
use anyhow::Result;
use chrono::{DateTime, NaiveDateTime, Utc};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;
use std::cmp::Reverse;

/// Desks named per bucket; the total still covers all of them.
pub const DESK_SHIFT_LIMIT: usize = 20;

const AGENT_STATUS_BLOCKED: &str = "blocked";
const WAKE_BLOCKED: &str = "blocked";
const EVENT_EXITED: &str = "exited";
const EVENT_STOPPED: &str = "stopped";
const STORED_TIME_FMT: &str = "%Y-%m-%d %H:%M:%S";
const STORED_TIME_FRAC_FMT: &str = "%Y-%m-%d %H:%M:%S%.f";

/// Stored facts about one harness session, ready for pure shift classification.
#[derive(Debug, Clone)]
pub struct DeskRecord {
    pub id: String,
    pub label: String,
    pub harness: String,
    pub task_display_id: Option<String>,
    pub status: String,
    pub last_agent_status: Option<String>,
    pub pm_wake: Option<String>,
    pub updated_at: String,
    /// Newest end event (`exited` or `stopped`): `(created_at, kind, detail)`.
    pub ended_event: Option<(String, String, Option<String>)>,
    /// Newest `blocked`, `question`, or `escalation` event timestamp, if recorded.
    pub waiting_since: Option<String>,
}

/// One desk entry in a shift report. Carries identifiers and timing only, never prompts or output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeskItem {
    pub session_id: String,
    pub label: String,
    pub harness: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_display_id: Option<String>,
    pub status: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::wire_time::utc_opt"
    )]
    pub ended_at: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::wire_time::utc_opt"
    )]
    pub waiting_since: Option<String>,
}

/// Desks bucketed for the shift report, each list capped at [`DESK_SHIFT_LIMIT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeskShift {
    pub finished: Vec<DeskItem>,
    pub finished_total: i64,
    pub failed: Vec<DeskItem>,
    pub failed_total: i64,
    pub waiting: Vec<DeskItem>,
    pub waiting_total: i64,
}

enum Bucket {
    Finished(DeskItem),
    Failed(DeskItem),
    Waiting(DeskItem),
}

fn parse_utc(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Some(dt.with_timezone(&Utc));
    }
    NaiveDateTime::parse_from_str(text, STORED_TIME_FMT)
        .or_else(|_| NaiveDateTime::parse_from_str(text, STORED_TIME_FRAC_FMT))
        .ok()
        .map(|naive| naive.and_utc())
}

fn at_or_after(ts: &str, since: &str) -> bool {
    match (parse_utc(ts), parse_utc(since)) {
        (Some(at), Some(cut)) => at >= cut,
        _ => ts >= since,
    }
}

fn exit_failed(detail: Option<&str>) -> bool {
    let Some(parsed) = detail.and_then(|d| serde_json::from_str::<Value>(d).ok()) else {
        return false;
    };
    let nonzero = parsed["exit_code"].as_i64().is_some_and(|code| code != 0);
    let flagged =
        parsed["failed"].as_bool() == Some(true) || parsed["crashed"].as_bool() == Some(true);
    nonzero || flagged
}

fn waiting_status(record: &DeskRecord) -> Option<&'static str> {
    if record.last_agent_status.as_deref() == Some(AGENT_STATUS_BLOCKED) {
        return Some(AGENT_STATUS_BLOCKED);
    }
    match record.pm_wake.as_deref() {
        Some(WAKE_BLOCKED) => Some(AGENT_STATUS_BLOCKED),
        Some(WAKE_REPORTED_BLOCKED) => Some(WAKE_REPORTED_BLOCKED),
        _ => None,
    }
}

fn ended_time_and_failure(record: &DeskRecord) -> Option<(String, bool)> {
    let status = record.status.as_str();
    if status != STATUS_EXITED && status != STATUS_STOPPED && status != STATUS_ORPHANED {
        return None;
    }
    let matched_event = record
        .ended_event
        .as_ref()
        .filter(|(_, kind, _)| kind == status);
    // Prefer the end event's timestamp so a later metadata edit does not shift when it ended.
    let ended_at = matched_event
        .map(|(at, _, _)| at.clone())
        .unwrap_or_else(|| record.updated_at.clone());
    let detail = matched_event.and_then(|(_, _, d)| d.as_deref());
    let failed = status == STATUS_ORPHANED || (status == STATUS_EXITED && exit_failed(detail));
    Some((ended_at, failed))
}

fn classify(record: &DeskRecord, since: &str) -> Option<Bucket> {
    if record.status == STATUS_RUNNING {
        let status = waiting_status(record)?;
        return Some(Bucket::Waiting(DeskItem {
            session_id: record.id.clone(),
            label: record.label.clone(),
            harness: record.harness.clone(),
            task_display_id: record.task_display_id.clone(),
            status: status.to_string(),
            ended_at: None,
            waiting_since: record.waiting_since.clone(),
        }));
    }
    let (ended_at, failed) = ended_time_and_failure(record)?;
    if !at_or_after(&ended_at, since) {
        return None;
    }
    let item = DeskItem {
        session_id: record.id.clone(),
        label: record.label.clone(),
        harness: record.harness.clone(),
        task_display_id: record.task_display_id.clone(),
        status: record.status.clone(),
        ended_at: Some(ended_at),
        waiting_since: None,
    };
    Some(if failed {
        Bucket::Failed(item)
    } else {
        Bucket::Finished(item)
    })
}

fn sort_ended_newest_first(items: &mut [DeskItem]) {
    items.sort_by(|a, b| {
        let ta = a.ended_at.as_deref().and_then(parse_utc);
        let tb = b.ended_at.as_deref().and_then(parse_utc);
        tb.cmp(&ta)
            .then_with(|| b.ended_at.cmp(&a.ended_at))
            .then_with(|| a.session_id.cmp(&b.session_id))
    });
}

fn sort_waiting_oldest_first(items: &mut [DeskItem]) {
    // Longest wait first; a wait with no recorded timestamp sorts last.
    items.sort_by(|a, b| {
        let key = |item: &DeskItem| {
            let parsed = item.waiting_since.as_deref().and_then(parse_utc);
            (
                parsed.is_none(),
                parsed,
                Reverse(item.waiting_since.is_some()),
            )
        };
        key(a)
            .cmp(&key(b))
            .then_with(|| a.session_id.cmp(&b.session_id))
    });
}

/// Bucket harness sessions into finished, failed, and waiting since `since`, capping each list at
/// [`DESK_SHIFT_LIMIT`] while preserving full totals.
pub fn desks_since(sessions: &[DeskRecord], since: &str) -> DeskShift {
    let mut finished = Vec::new();
    let mut failed = Vec::new();
    let mut waiting = Vec::new();
    for record in sessions {
        match classify(record, since) {
            Some(Bucket::Finished(item)) => finished.push(item),
            Some(Bucket::Failed(item)) => failed.push(item),
            Some(Bucket::Waiting(item)) => waiting.push(item),
            None => {}
        }
    }
    sort_ended_newest_first(&mut finished);
    sort_ended_newest_first(&mut failed);
    sort_waiting_oldest_first(&mut waiting);

    let finished_total = finished.len() as i64;
    let failed_total = failed.len() as i64;
    let waiting_total = waiting.len() as i64;
    finished.truncate(DESK_SHIFT_LIMIT);
    failed.truncate(DESK_SHIFT_LIMIT);
    waiting.truncate(DESK_SHIFT_LIMIT);

    DeskShift {
        finished,
        finished_total,
        failed,
        failed_total,
        waiting,
        waiting_total,
    }
}

/// Read relevant harness sessions from SQLite and build the [`DeskShift`] since `since` (UTC
/// `YYYY-MM-DD HH:MM:SS`).
pub fn desks_for_shift(conn: &Connection, since: &str) -> Result<DeskShift> {
    let mut stmt = conn.prepare(
        "WITH ends AS (
             SELECT session_id, created_at, kind, detail, MAX(id)
             FROM harness_session_events
             WHERE kind IN (?1, ?2)
             GROUP BY session_id
         ),
         blocks AS (
             SELECT session_id, created_at, MAX(id)
             FROM harness_session_events
             WHERE kind IN ('blocked', 'question', 'escalation')
             GROUP BY session_id
         )
         SELECT s.id, s.label, s.harness, t.display_id, s.status,
                s.last_agent_status, s.pm_wake, s.updated_at,
                e.created_at, e.kind, e.detail, b.created_at
         FROM harness_sessions s
         LEFT JOIN tasks t ON t.id = s.mission_id
         LEFT JOIN ends e ON e.session_id = s.id
         LEFT JOIN blocks b ON b.session_id = s.id
         WHERE s.status = ?3
            OR COALESCE(e.created_at, s.updated_at) >= ?4",
    )?;
    let records: Vec<DeskRecord> = stmt
        .query_map(
            params![EVENT_EXITED, EVENT_STOPPED, STATUS_RUNNING, since],
            |r| {
                let end_at: Option<String> = r.get(8)?;
                let end_kind: Option<String> = r.get(9)?;
                let end_detail: Option<String> = r.get(10)?;
                Ok(DeskRecord {
                    id: r.get(0)?,
                    label: r.get(1)?,
                    harness: r.get(2)?,
                    task_display_id: r.get(3)?,
                    status: r.get(4)?,
                    last_agent_status: r.get(5)?,
                    pm_wake: r.get(6)?,
                    updated_at: r.get(7)?,
                    ended_event: end_at.zip(end_kind).map(|(at, k)| (at, k, end_detail)),
                    waiting_since: r.get(11)?,
                })
            },
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(desks_since(&records, since))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, status: &str, updated_at: &str) -> DeskRecord {
        DeskRecord {
            id: id.to_string(),
            label: format!("desk-{id}"),
            harness: "claude-code".to_string(),
            task_display_id: None,
            status: status.to_string(),
            last_agent_status: None,
            pm_wake: None,
            updated_at: updated_at.to_string(),
            ended_event: None,
            waiting_since: None,
        }
    }

    #[test]
    fn buckets_finished_failed_and_waiting_and_skips_active_working() {
        let since = "2026-12-10 00:00:00";

        let mut ok_exit = record("d-ok", STATUS_EXITED, "2026-12-10 02:00:00");
        ok_exit.task_display_id = Some("WRK-001".to_string());
        ok_exit.ended_event = Some((
            "2026-12-10 02:00:00".to_string(),
            EVENT_EXITED.to_string(),
            Some(r#"{"exit_code":0}"#.to_string()),
        ));

        let normal_stop = record("d-stop", STATUS_STOPPED, "2026-12-10 03:00:00");

        let mut crash = record("d-crash", STATUS_EXITED, "2026-12-10 04:00:00");
        crash.ended_event = Some((
            "2026-12-10 04:00:00".to_string(),
            EVENT_EXITED.to_string(),
            Some(r#"{"exit_code":1}"#.to_string()),
        ));

        let orphan = record("d-orphan", STATUS_ORPHANED, "2026-12-10 01:00:00");

        let mut blocked = record("d-wait", STATUS_RUNNING, "2026-12-10 01:00:00");
        blocked.last_agent_status = Some("blocked".to_string());
        blocked.waiting_since = Some("2026-12-09 23:00:00".to_string());
        blocked.task_display_id = Some("WRK-002".to_string());

        let mut reported = record("d-reported", STATUS_RUNNING, "2026-12-10 01:30:00");
        reported.pm_wake = Some(WAKE_REPORTED_BLOCKED.to_string());

        let mut working = record("d-work", STATUS_RUNNING, "2026-12-10 05:00:00");
        working.last_agent_status = Some("working".to_string());

        let shift = desks_since(
            &[
                ok_exit,
                normal_stop,
                crash,
                orphan,
                blocked,
                reported,
                working,
            ],
            since,
        );

        assert_eq!(shift.finished_total, 2);
        assert_eq!(
            shift
                .finished
                .iter()
                .map(|d| d.session_id.as_str())
                .collect::<Vec<_>>(),
            vec!["d-stop", "d-ok"]
        );
        assert_eq!(
            shift.finished[1].task_display_id.as_deref(),
            Some("WRK-001")
        );
        assert_eq!(
            shift.finished[1].ended_at.as_deref(),
            Some("2026-12-10 02:00:00")
        );
        assert!(shift.finished[1].waiting_since.is_none());

        assert_eq!(shift.failed_total, 2);
        assert_eq!(
            shift
                .failed
                .iter()
                .map(|d| d.session_id.as_str())
                .collect::<Vec<_>>(),
            vec!["d-crash", "d-orphan"]
        );

        assert_eq!(shift.waiting_total, 2);
        assert_eq!(
            shift
                .waiting
                .iter()
                .map(|d| d.session_id.as_str())
                .collect::<Vec<_>>(),
            vec!["d-wait", "d-reported"]
        );
        assert_eq!(
            shift.waiting[0].waiting_since.as_deref(),
            Some("2026-12-09 23:00:00")
        );
        assert!(shift.waiting[0].ended_at.is_none());
        assert_eq!(shift.waiting[1].status, WAKE_REPORTED_BLOCKED);
        assert!(shift.waiting[1].waiting_since.is_none());
    }

    #[test]
    fn cutoff_at_since_is_inclusive_and_excludes_older_ends() {
        let since = "2026-12-10 06:00:00";
        let before = record("d-before", STATUS_STOPPED, "2026-12-10 05:59:59");
        let exact = record("d-exact", STATUS_STOPPED, "2026-12-10 06:00:00");
        let after = record("d-after", STATUS_STOPPED, "2026-12-10 06:00:01");

        // An older end event is not brought back by a newer row update.
        let mut stale_event = record("d-stale", STATUS_EXITED, "2026-12-10 07:00:00");
        stale_event.ended_event = Some((
            "2026-12-10 05:00:00".to_string(),
            EVENT_EXITED.to_string(),
            Some(r#"{"exit_code":0}"#.to_string()),
        ));

        let shift = desks_since(&[before, exact, after, stale_event], since);
        assert_eq!(shift.finished_total, 2);
        assert_eq!(
            shift
                .finished
                .iter()
                .map(|d| d.session_id.as_str())
                .collect::<Vec<_>>(),
            vec!["d-after", "d-exact"]
        );
    }

    #[test]
    fn caps_each_bucket_at_limit_while_keeping_totals() {
        let since = "2026-12-10 00:00:00";
        let total = DESK_SHIFT_LIMIT + 5;
        let mut sessions = Vec::new();
        for i in 0..total {
            let stamp = format!("2026-12-10 01:{i:02}:00");
            sessions.push(record(&format!("fin-{i:02}"), STATUS_STOPPED, &stamp));

            let mut fail = record(&format!("fail-{i:02}"), STATUS_EXITED, &stamp);
            fail.ended_event = Some((
                stamp.clone(),
                EVENT_EXITED.to_string(),
                Some(r#"{"exit_code":2}"#.to_string()),
            ));
            sessions.push(fail);

            let mut wait = record(&format!("wait-{i:02}"), STATUS_RUNNING, &stamp);
            wait.last_agent_status = Some("blocked".to_string());
            wait.waiting_since = Some(stamp);
            sessions.push(wait);
        }

        let shift = desks_since(&sessions, since);
        assert_eq!(shift.finished_total, total as i64);
        assert_eq!(shift.finished.len(), DESK_SHIFT_LIMIT);
        assert_eq!(
            shift.finished[0].session_id,
            format!("fin-{:02}", total - 1)
        );

        assert_eq!(shift.failed_total, total as i64);
        assert_eq!(shift.failed.len(), DESK_SHIFT_LIMIT);
        assert_eq!(shift.failed[0].session_id, format!("fail-{:02}", total - 1));

        assert_eq!(shift.waiting_total, total as i64);
        assert_eq!(shift.waiting.len(), DESK_SHIFT_LIMIT);
        assert_eq!(shift.waiting[0].session_id, "wait-00");
    }

    #[test]
    fn desks_for_shift_reads_registry_events_and_task_display_id() {
        let db = crate::Database::open_memory().unwrap();
        db.with_conn(|c| {
            crate::tasks::create_initiative(c, "in-1", "personal", None, "Work", "work", "WRK")?;
            crate::tasks::create_task(
                c,
                "tk-1",
                "in-1",
                &crate::tasks::NewTask {
                    title: "Ship desk shift",
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            let place = |name: &'static str| super::super::Placement {
                host: "local",
                agent_name: name,
                workspace_id: "w1",
                pane_id: "w1:p1",
            };
            super::super::insert(
                c,
                &super::super::NewSession {
                    id: "hs-fin",
                    harness: "claude-code",
                    label: "Finished desk",
                    cwd: "/work",
                    mission_id: Some("tk-1"),
                    placement: place("fin"),
                    purpose: None,
                },
            )?;
            super::super::set_status(c, "hs-fin", STATUS_STOPPED)?;
            super::super::record_event(c, "hs-fin", EVENT_STOPPED, "hq", None)?;

            super::super::insert(
                c,
                &super::super::NewSession {
                    id: "hs-fail",
                    harness: "codex",
                    label: "Failed desk",
                    cwd: "/work",
                    mission_id: None,
                    placement: place("fail"),
                    purpose: None,
                },
            )?;
            super::super::set_status(c, "hs-fail", STATUS_EXITED)?;
            super::super::record_event(
                c,
                "hs-fail",
                EVENT_EXITED,
                "supervisor",
                Some(r#"{"exit_code":1}"#),
            )?;

            super::super::insert(
                c,
                &super::super::NewSession {
                    id: "hs-wait",
                    harness: "claude-code",
                    label: "Waiting desk",
                    cwd: "/work",
                    mission_id: Some("tk-1"),
                    placement: place("wait"),
                    purpose: None,
                },
            )?;
            super::super::set_seen(c, "hs-wait", "blocked")?;
            super::super::record_event(c, "hs-wait", "blocked", "supervisor", None)?;

            let shift = desks_for_shift(c, "2000-01-01 00:00:00")?;
            assert_eq!(shift.finished_total, 1);
            assert_eq!(shift.finished[0].session_id, "hs-fin");
            assert_eq!(
                shift.finished[0].task_display_id.as_deref(),
                Some("WRK-001")
            );
            assert_eq!(shift.failed_total, 1);
            assert_eq!(shift.failed[0].session_id, "hs-fail");
            assert_eq!(shift.waiting_total, 1);
            assert_eq!(shift.waiting[0].session_id, "hs-wait");
            assert!(shift.waiting[0].waiting_since.is_some());
            Ok(())
        })
        .unwrap();
    }
}
