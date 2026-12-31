//! How long each gate held work for the owner, read from the inbox: the morning brief's "held for
//! you overnight" line. Local only, never sent anywhere, and it names a kind of gate, never a task
//! title or the call behind an approval.
//!
//! A request counts from when it was raised to when the owner answered it, or to now when it still
//! waits. One that was dismissed or ran out unanswered has no answer time and is left out, so the
//! line never claims a wait it cannot measure.

use crate::Database;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::night::{Gate, GateHold};

/// Most rows read in one look.
const READ_LIMIT: i64 = 300;

/// Producers whose action-needed items are a gate on the owner.
const GATE_SOURCES: &[&str] = &[
    "session-merge",
    "session-publish",
    "device-sign-in",
    "mcp-connector",
    "sandbox-grants",
    "session-folders",
    "session-command",
    "screen-control",
    "job-envelope",
    "helper-setup",
    "work-pass",
    "desk-terminal",
    "full-pass",
];

/// The gate a request is, from the producer that raised it and, for an exact-call approval, the
/// tool it asked about. `None` for anything that is not a gate (a notice, a reminder).
pub fn gate_of(source: &str, tool: Option<&str>) -> Option<Gate> {
    if let Some(tool) = tool {
        return Some(match tool {
            "pr_merge" => Gate::Merge,
            "publish_workflows" => Gate::Publish,
            "job_card" => Gate::Card,
            "host_run" | "host_update" => Gate::Command,
            _ => Gate::Approval,
        });
    }
    Some(match source {
        "session-merge" => Gate::Merge,
        "session-publish" => Gate::Publish,
        "device-sign-in" | "mcp-connector" => Gate::Login,
        "sandbox-grants" | "session-folders" | "helper-setup" | "screen-control" | "work-pass"
        | "desk-terminal" | "full-pass" => Gate::Access,
        "session-command" => Gate::Command,
        "job-envelope" => Gate::Card,
        _ => return None,
    })
}

fn parse(ts: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// Requests raised at or after `since` that waited on the owner, answered or not. The caller's
/// own cut-off ([`hq_core::night::HELD_MIN_MINUTES`]) decides which count as a hold.
pub fn since(db: &Database, since: DateTime<Utc>, now: DateTime<Utc>) -> Result<Vec<GateHold>> {
    let marks = vec!["?"; GATE_SOURCES.len()].join(",");
    let sql = format!(
        "SELECT v.source_task, v.state, v.created_at, v.engaged_at, v.expires_at,
                (SELECT a.tool FROM owner_approvals a WHERE a.item_id = v.id LIMIT 1)
         FROM value_items v
         WHERE v.created_at >= ?
           AND v.state IN ('pending','routed','delivered','engaged')
           AND (v.id IN (SELECT item_id FROM owner_approvals)
                OR (v.kind = 'action_needed' AND v.source_task IN ({marks})))
         ORDER BY v.created_at LIMIT {READ_LIMIT}"
    );
    db.with_conn(|c| {
        let from = since.to_rfc3339();
        let mut args: Vec<&dyn rusqlite::ToSql> = vec![&from];
        args.extend(GATE_SOURCES.iter().map(|s| s as &dyn rusqlite::ToSql));
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt
            .query_map(args.as_slice(), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut out = Vec::new();
        for (source, state, created, engaged, expires, tool) in rows {
            let Some(gate) = gate_of(&source, tool.as_deref()) else {
                continue;
            };
            let Some(created) = parse(&created) else {
                continue;
            };
            let (end, still_waiting) = if state == "engaged" {
                match engaged.as_deref().and_then(parse) {
                    Some(at) => (at, false),
                    None => continue,
                }
            } else if expires.as_deref().and_then(parse).is_some_and(|e| e <= now) {
                // Ran out unanswered and the sweep has not marked it yet.
                continue;
            } else {
                (now, true)
            };
            out.push(GateHold {
                gate,
                minutes: (end - created).num_minutes().max(0),
                still_waiting,
            });
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use hq_core::types::{ValueItem, ValueKind};
    use rusqlite::params;

    fn raise(db: &Database, source: &str, kind: ValueKind, at: DateTime<Utc>) -> String {
        let mut item = ValueItem::new(source, kind, "t", "b");
        item.created_at = at;
        crate::value_items::insert(db, &item).unwrap();
        item.id
    }

    #[test]
    fn a_waiting_merge_counts_to_now_and_an_answered_one_to_its_answer() {
        let db = Database::open_memory().unwrap();
        let now = Utc::now();
        raise(
            &db,
            "session-merge",
            ValueKind::ActionNeeded,
            now - Duration::hours(7),
        );
        let done = raise(
            &db,
            "session-publish",
            ValueKind::ActionNeeded,
            now - Duration::hours(6),
        );
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET state='engaged', engaged_at=?2 WHERE id=?1",
                params![done, (now - Duration::hours(2)).to_rfc3339()],
            )?;
            Ok(())
        })
        .unwrap();
        let mut holds = since(&db, now - Duration::hours(12), now).unwrap();
        holds.sort_by_key(|h| h.minutes);
        assert_eq!(holds.len(), 2);
        assert_eq!(holds[0].gate, Gate::Publish);
        assert_eq!(holds[0].minutes, 240);
        assert!(!holds[0].still_waiting);
        assert_eq!(holds[1].gate, Gate::Merge);
        assert!((419..=421).contains(&holds[1].minutes));
        assert!(holds[1].still_waiting);
    }

    #[test]
    fn an_exact_call_approval_is_named_by_its_tool() {
        let db = Database::open_memory().unwrap();
        let now = Utc::now();
        let id = raise(
            &db,
            "owner-approval",
            ValueKind::ActionNeeded,
            now - Duration::hours(3),
        );
        crate::owner_approvals::record(&db, &id, "pr_merge", &serde_json::json!({})).unwrap();
        let holds = since(&db, now - Duration::hours(12), now).unwrap();
        assert_eq!(holds.len(), 1);
        assert_eq!(holds[0].gate, Gate::Merge);
    }

    #[test]
    fn notices_dismissed_items_and_old_items_are_not_holds() {
        let db = Database::open_memory().unwrap();
        let now = Utc::now();
        raise(
            &db,
            "agent_notify",
            ValueKind::ActionNeeded,
            now - Duration::hours(5),
        );
        raise(
            &db,
            "session-merge",
            ValueKind::Fyi,
            now - Duration::hours(5),
        );
        let old = raise(
            &db,
            "session-merge",
            ValueKind::ActionNeeded,
            now - Duration::hours(30),
        );
        let dismissed = raise(
            &db,
            "session-publish",
            ValueKind::ActionNeeded,
            now - Duration::hours(5),
        );
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET state='dismissed' WHERE id=?1",
                params![dismissed],
            )?;
            Ok(())
        })
        .unwrap();
        let _ = old;
        assert!(
            since(&db, now - Duration::hours(12), now)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_request_past_its_own_expiry_is_not_a_wait_we_can_measure() {
        let db = Database::open_memory().unwrap();
        let now = Utc::now();
        let mut item = ValueItem::new("session-merge", ValueKind::ActionNeeded, "t", "b");
        item.created_at = now - Duration::hours(30);
        item.expires_at = Some(now - Duration::hours(6));
        crate::value_items::insert(&db, &item).unwrap();
        assert!(
            since(&db, now - Duration::hours(40), now)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn gate_of_names_each_producer_and_ignores_the_rest() {
        assert_eq!(gate_of("device-sign-in", None), Some(Gate::Login));
        assert_eq!(gate_of("sandbox-grants", None), Some(Gate::Access));
        assert_eq!(
            gate_of("owner-approval", Some("host_run")),
            Some(Gate::Command)
        );
        assert_eq!(
            gate_of("owner-approval", Some("anything")),
            Some(Gate::Approval)
        );
        assert_eq!(gate_of("agent_notify", None), None);
    }
}
