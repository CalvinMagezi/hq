//! What may leave Needs you without the owner touching it, and the one place that says so.
//!
//! The daily tidy ([`crate::inbox_tidy`]) and HQ's `inbox_clear` tool both ask [`judge`]. Nothing
//! is deleted: a cleared item goes to `expired` with its reason, shows in Activity as "No longer
//! waiting" and comes back with Restore for 30 days.
//!
//! A request is cleared when it can no longer be answered or no longer matters:
//! * its own time ran out (`expires_at`), which no approval gate accepts any more;
//! * the helper session it is about ended or is gone;
//! * the task it is about was finished, shelved, archived or removed;
//! * it is a look-only notice (`inbox_prefs::NOTICE_KEYS`) older than three days;
//! * it is not the owner's to decide and has waited a week.
//!
//! A request the owner has to decide is never cleared by age: an owner-only item, a proposal, an
//! exact-call approval, anything from a source that asks for a sign-in, a connector, access,
//! credentials, a publish or merge, spending or a skill change, a helper's exit that left its task
//! blocked, and an item the owner restored. HQ may still clear a young request that is none of
//! those, by naming it with a reason ([`clear_items`]); a protected one is refused.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::Database;
use crate::inbox_prefs::is_notice;
use crate::inbox_tidy::{
    CANDIDATE_COLUMNS, Candidate, Rule, Session, candidate_of, expire, session_of, session_state,
};

/// A look-only notice nobody acted on for this long is stale.
pub const NOTICE_DAYS: i64 = 3;
/// A request that is not the owner's to decide is stale after this long.
pub const STALE_DAYS: i64 = 7;
/// Most items one `clear` or `restore` call takes.
pub const MAX_IDS: usize = 100;

/// Sources whose requests only the owner can answer: sign-ins, the connector, an exact-call
/// approval, helper setup, access and folder grants, a publish or merge, spending and a skill
/// change. Their age never clears them.
const OWNER_SOURCES: &[&str] = &[
    "device-sign-in",
    "mcp-connector",
    "owner-approval",
    "helper-setup",
    "helper-setup-offer",
    "lockbox",
    "sandbox-grants",
    "session-folders",
    "session-publish",
    "session-merge",
    "budget",
    "skill_hold",
];

/// Why an item stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    /// The owner decides it. Not even HQ clears it.
    Decision,
    /// Not owner-only and not old enough to clear by itself. HQ may clear it with a reason.
    Fresh,
}

/// What [`judge`] says about one waiting request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Clear(Rule),
    Keep(Keep),
}

/// The task an item is about, read from its dedup key: `task-review-<id>` or `task-exception-<id>`.
fn task_of(key: &str) -> Option<(&'static str, &str)> {
    key.strip_prefix("task-review-")
        .map(|id| ("review", id))
        .or_else(|| {
            key.strip_prefix("task-exception-")
                .map(|id| ("exception", id))
        })
}

/// Whether the task behind a task request has moved on: finished (or for a review, no longer
/// waiting for one), shelved, archived or gone.
fn task_settled(conn: &Connection, key: &str) -> Result<bool> {
    let Some((what, id)) = task_of(key) else {
        return Ok(false);
    };
    let row: Option<(String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT status, archived_at, shelved_at FROM tasks WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(match row {
        None => true,
        Some((status, archived, shelved)) => {
            archived.is_some()
                || shelved.is_some()
                || match what {
                    "review" => status != crate::tasks::STATUS_READY_FOR_REVIEW,
                    _ => status == crate::tasks::STATUS_COMPLETE,
                }
        }
    })
}

/// The one rule for whether a waiting request leaves Needs you. Pure reading: it changes nothing.
pub(crate) fn judge(
    conn: &Connection,
    c: &Candidate,
    now: DateTime<Utc>,
    swept: bool,
) -> Result<Verdict> {
    if c.kind != "action_needed" && c.kind != "proposal" {
        return Ok(Verdict::Keep(Keep::Fresh));
    }
    // The owner put it back on purpose.
    if c.restored {
        return Ok(Verdict::Keep(Keep::Decision));
    }
    if c.expires_at.is_some_and(|at| at <= now) {
        return Ok(Verdict::Clear(Rule::RequestExpired));
    }
    let key = c.dedup_key.as_deref().unwrap_or("");
    // A helper's exit that left its task blocked is the owner's whatever became of the session.
    let exit = key.starts_with("session-exit-");
    let session = session_of(key).or(c.dialog_session.as_deref());
    if let Some(id) = session.filter(|_| !exit)
        && matches!(
            session_state(conn, id, now, swept)?,
            Session::Gone | Session::Ended
        )
    {
        return Ok(Verdict::Clear(Rule::SessionEnded));
    }
    if c.owner_only || c.kind == "proposal" || c.approval || exit {
        return Ok(Verdict::Keep(Keep::Decision));
    }
    let age = now - c.created_at;
    if is_notice(Some(key)) {
        return Ok(if age > Duration::days(NOTICE_DAYS) {
            Verdict::Clear(Rule::StaleNotice)
        } else {
            Verdict::Keep(Keep::Fresh)
        });
    }
    if OWNER_SOURCES.contains(&c.source.as_str()) {
        return Ok(Verdict::Keep(Keep::Decision));
    }
    if task_settled(conn, key)? {
        return Ok(Verdict::Clear(Rule::TaskSettled));
    }
    Ok(if age > Duration::days(STALE_DAYS) {
        Verdict::Clear(Rule::Stale)
    } else {
        Verdict::Keep(Keep::Fresh)
    })
}

/// One waiting request as HQ sees it when it reviews the list.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Reviewed {
    pub id: String,
    pub title: String,
    pub source: String,
    pub age_days: i64,
    /// `clears:<rule>` (the rules would clear it), `needs_you` (the owner decides it) or `fresh`.
    pub verdict: String,
}

fn verdict_word(v: Verdict) -> String {
    match v {
        Verdict::Clear(rule) => format!("clears:{}", rule.as_str()),
        Verdict::Keep(Keep::Decision) => "needs_you".to_string(),
        Verdict::Keep(Keep::Fresh) => "fresh".to_string(),
    }
}

/// A title short and plain enough to show back to HQ: one line, no control characters.
fn plain(title: &str) -> String {
    let one: String = title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 80 {
        format!("{}…", one.chars().take(79).collect::<String>())
    } else {
        one
    }
}

/// The waiting requests, newest first, at most `limit`, each with what the rules say. The totals
/// count every waiting request, not just the page.
pub fn review(
    db: &Database,
    now: DateTime<Utc>,
    swept: bool,
    limit: usize,
) -> Result<(Vec<Reviewed>, usize)> {
    db.with_conn(|conn| {
        let mut all = crate::inbox_tidy::waiting_candidates(conn)?;
        all.retain(|c| c.kind == "action_needed" || c.kind == "proposal");
        all.sort_by_key(|c| std::cmp::Reverse(c.created_at));
        let total = all.len();
        let mut out = Vec::new();
        for c in all.into_iter().take(limit) {
            let v = judge(conn, &c, now, swept)?;
            out.push(Reviewed {
                age_days: (now - c.created_at).num_days(),
                verdict: verdict_word(v),
                title: plain(&c.title),
                source: c.source,
                id: c.id,
            });
        }
        Ok((out, total))
    })
}

/// What happened to one item HQ named.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Cleared {
    pub id: String,
    pub title: String,
    pub rule: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Kept {
    pub id: String,
    pub why: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct ClearOutcome {
    pub cleared: Vec<Cleared>,
    pub kept: Vec<Kept>,
}

fn one(conn: &Connection, id: &str) -> Result<Option<(Candidate, bool)>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {CANDIDATE_COLUMNS}, v.state IN ('pending','routed','delivered') \
                 FROM value_items v WHERE v.id = ?1"
            ),
            params![id],
            |r| Ok((candidate_of(r)?, r.get::<_, i64>(11)? != 0)),
        )
        .optional()?)
}

/// Clears the items HQ names, each with `note` as the reason Activity shows. An item the rules
/// clear goes under its rule; a young one that is not the owner's to decide goes as
/// [`Rule::HqJudged`]; one the owner decides, or one not waiting, stays and is reported. Every id
/// must be a whole item id, never a prefix.
pub fn clear_items(
    db: &Database,
    ids: &[String],
    note: &str,
    now: DateTime<Utc>,
    swept: bool,
) -> Result<ClearOutcome> {
    db.with_conn(|conn| {
        let mut out = ClearOutcome::default();
        for id in ids {
            let Some((c, waiting)) = one(conn, id)? else {
                out.kept.push(Kept {
                    id: id.clone(),
                    why: "no such item",
                });
                continue;
            };
            if !waiting {
                out.kept.push(Kept {
                    id: id.clone(),
                    why: "not waiting",
                });
                continue;
            }
            let rule = match judge(conn, &c, now, swept)? {
                Verdict::Clear(rule) => rule,
                Verdict::Keep(Keep::Fresh) if c.kind == "action_needed" => Rule::HqJudged,
                Verdict::Keep(_) => {
                    out.kept.push(Kept {
                        id: id.clone(),
                        why: "it waits on the owner",
                    });
                    continue;
                }
            };
            if expire(conn, id, &rule.reason(Some(note)), now)? {
                out.cleared.push(Cleared {
                    id: id.clone(),
                    title: plain(&c.title),
                    rule: rule.as_str().to_string(),
                });
            }
        }
        Ok(out)
    })
}

/// Brings back the items HQ or the tidy cleared. Returns the ids that came back.
pub fn restore_items(db: &Database, ids: &[String]) -> Result<Vec<String>> {
    let mut back = Vec::new();
    for id in ids {
        if crate::inbox_tidy::restore_expired_item(db, id)? {
            back.push(id.clone());
        }
    }
    Ok(back)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness_sessions_registry as registry;
    use crate::tasks::{
        NewTask, STATUS_COMPLETE, STATUS_READY_FOR_REVIEW, TaskPatch, create_initiative,
        create_task, update_task,
    };
    use hq_core::config::FleetInboxConfig;
    use hq_core::types::{ValueItem, ValueKind};

    fn put(db: &Database, source: &str, key: &str, age_hours: i64, owner_only: bool) -> String {
        let mut item = ValueItem::new(source, ValueKind::ActionNeeded, "A title", "body")
            .with_dedup_key(key)
            .owner_only(owner_only);
        item.created_at = Utc::now() - Duration::hours(age_hours);
        crate::value_items::insert(db, &item).unwrap();
        // The phone marks an item delivered once it has been shown; it still waits.
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET state = 'delivered' WHERE id = ?1",
                [&item.id],
            )?;
            Ok(())
        })
        .unwrap();
        item.id
    }

    fn state(db: &Database, id: &str) -> (String, Option<String>) {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT state, expired_reason FROM value_items WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap()
    }

    fn sweep_now(db: &Database) -> crate::inbox_tidy::TidyReport {
        crate::inbox_tidy::tidy_with(db, Utc::now(), &FleetInboxConfig::default(), false, true)
            .unwrap()
    }

    fn ended_session(db: &Database, id: &str) {
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id,
                    harness: "claude",
                    label: "",
                    cwd: "/tmp/example",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )?;
            registry::set_status(c, id, "exited")?;
            Ok(())
        })
        .unwrap();
    }

    fn task(db: &Database, id: &str, status: &str) {
        db.with_conn(|c| {
            create_initiative(c, "in-1", "personal", None, "List", "list", "LIST")?;
            Ok(())
        })
        .ok();
        db.with_conn(|c| {
            create_task(
                c,
                id,
                "in-1",
                &NewTask {
                    title: "Task",
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            update_task(
                c,
                id,
                &TaskPatch {
                    status: Some(status.to_string()),
                    ..Default::default()
                },
                None,
            )?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_request_whose_time_ran_out_leaves_even_when_delivered_and_owner_only() {
        let db = Database::open_memory().unwrap();
        let id = put(&db, "owner-approval", "owner-approval-1", 30, true);
        db.with_conn(|c| {
            c.execute(
                "UPDATE value_items SET expires_at = ?2 WHERE id = ?1",
                params![id, (Utc::now() - Duration::hours(1)).to_rfc3339()],
            )?;
            Ok(())
        })
        .unwrap();
        let live = put(&db, "owner-approval", "owner-approval-2", 30, true);
        sweep_now(&db);
        assert_eq!(
            state(&db, &id).1.as_deref(),
            Some("auto_tidy:request_expired")
        );
        assert_eq!(state(&db, &live).0, "delivered");
    }

    #[test]
    fn what_the_owner_decides_is_never_cleared_by_age() {
        let db = Database::open_memory().unwrap();
        let owner_only = put(&db, "hq-thing", "k-owner", 24 * 60, true);
        let grant = put(&db, "sandbox-grants", "sandbox-grant:a", 24 * 60, false);
        let connector = put(&db, "mcp-connector", "mcp-connector-x", 24 * 60, false);
        let budget = put(&db, "budget", "budget-over", 24 * 60, false);
        let approval = put(&db, "hq-thing", "k-approval", 24 * 60, false);
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO owner_approvals (item_id, tool, args) VALUES (?1, 'bash', '{}')",
                [&approval],
            )?;
            Ok(())
        })
        .unwrap();
        let proposal = {
            let mut item = ValueItem::new("hq-thing", ValueKind::Proposal, "t", "b")
                .with_dedup_key("k-proposal");
            item.created_at = Utc::now() - Duration::days(60);
            crate::value_items::insert(&db, &item).unwrap();
            item.id
        };
        let report = sweep_now(&db);
        assert_eq!(report.total, 0);
        for id in [owner_only, grant, connector, budget, approval, proposal] {
            assert_ne!(state(&db, &id).0, "expired");
        }
    }

    #[test]
    fn an_owner_only_helper_request_on_an_ended_session_leaves_but_an_exit_stays() {
        let db = Database::open_memory().unwrap();
        ended_session(&db, "hs-done");
        let reported = put(
            &db,
            "session-supervisor",
            "session-reported-blocked-hs-done",
            3,
            true,
        );
        let stalled = put(
            &db,
            "session-supervisor",
            "session-stalled-hs-done-77",
            3,
            false,
        );
        let errored = put(
            &db,
            "session-supervisor",
            "session-error-screen-hs-done",
            3,
            false,
        );
        let exit = put(&db, "session-supervisor", "session-exit-hs-done", 3, true);
        sweep_now(&db);
        for id in [&reported, &stalled, &errored] {
            assert_eq!(
                state(&db, id).1.as_deref(),
                Some("auto_tidy:session_ended"),
                "{id}"
            );
        }
        assert_eq!(state(&db, &exit).0, "delivered");
    }

    #[test]
    fn a_task_request_leaves_once_its_task_has_moved_on() {
        let db = Database::open_memory().unwrap();
        task(&db, "t-done", STATUS_COMPLETE);
        task(&db, "t-waiting", STATUS_READY_FOR_REVIEW);
        let done = put(&db, "task_ready_for_review", "task-review-t-done", 2, false);
        let gone = put(&db, "task_ready_for_review", "task-review-t-gone", 2, false);
        let waiting = put(
            &db,
            "task_ready_for_review",
            "task-review-t-waiting",
            2,
            false,
        );
        let exception = put(&db, "task_needs_owner", "task-exception-t-done", 2, false);
        sweep_now(&db);
        for id in [&done, &gone, &exception] {
            assert_eq!(
                state(&db, id).1.as_deref(),
                Some("auto_tidy:task_settled"),
                "{id}"
            );
        }
        assert_eq!(state(&db, &waiting).0, "delivered");
    }

    #[test]
    fn notices_and_other_requests_leave_by_age_only() {
        let db = Database::open_memory().unwrap();
        let old_notice = put(&db, "disk-watchdog", "disk-watchdog-1", 24 * 4, false);
        let new_notice = put(&db, "disk-watchdog", "disk-watchdog-2", 24, false);
        let old_other = put(&db, "email_triage", "mail-1", 24 * 8, false);
        let new_other = put(&db, "email_triage", "mail-2", 24 * 2, false);
        sweep_now(&db);
        assert_eq!(
            state(&db, &old_notice).1.as_deref(),
            Some("auto_tidy:stale_notice")
        );
        assert_eq!(state(&db, &old_other).1.as_deref(), Some("auto_tidy:stale"));
        assert_eq!(state(&db, &new_notice).0, "delivered");
        assert_eq!(state(&db, &new_other).0, "delivered");
    }

    #[test]
    fn hq_clears_a_young_request_with_a_reason_and_it_comes_back() {
        let db = Database::open_memory().unwrap();
        let young = put(&db, "email_triage", "mail-3", 2, false);
        let owner = put(&db, "hq-thing", "k-own", 2, true);
        let out = clear_items(
            &db,
            &[young.clone(), owner.clone(), "nope".into()],
            "the PR it asked about merged",
            Utc::now(),
            true,
        )
        .unwrap();
        assert_eq!(out.cleared.len(), 1);
        assert_eq!(out.cleared[0].rule, "hq_judged");
        assert_eq!(out.kept.len(), 2);
        assert_eq!(
            state(&db, &young).1.as_deref(),
            Some("hq_cleared:hq_judged: the PR it asked about merged")
        );
        assert_eq!(state(&db, &owner).0, "delivered");

        assert_eq!(
            restore_items(&db, std::slice::from_ref(&young)).unwrap(),
            vec![young.clone()]
        );
        assert_eq!(state(&db, &young), ("delivered".into(), None));
        // Put back on purpose: neither the tidy nor HQ takes it again.
        let again = clear_items(&db, std::slice::from_ref(&young), "x", Utc::now(), true).unwrap();
        assert!(again.cleared.is_empty());
        assert_eq!(state(&db, &young).0, "delivered");
    }

    #[test]
    fn the_sweep_records_hqs_note_and_a_dry_run_changes_nothing() {
        let db = Database::open_memory().unwrap();
        let old = put(&db, "email_triage", "mail-4", 24 * 9, false);
        let cfg = FleetInboxConfig::default();
        let dry = crate::inbox_tidy::sweep(&db, Utc::now(), &cfg, true, "backlog").unwrap();
        assert_eq!((dry.total, state(&db, &old).0.as_str()), (1, "delivered"));
        let done = crate::inbox_tidy::sweep(&db, Utc::now(), &cfg, false, "backlog").unwrap();
        assert_eq!(done.total, 1);
        assert_eq!(
            state(&db, &old).1.as_deref(),
            Some("hq_cleared:stale: backlog")
        );
        assert_eq!(
            crate::inbox_tidy::restore_expired(&db, Utc::now() - Duration::hours(1)).unwrap(),
            1
        );
    }

    #[test]
    fn review_tells_hq_what_each_request_would_do() {
        let db = Database::open_memory().unwrap();
        put(&db, "email_triage", "mail-5", 24 * 9, false);
        put(&db, "email_triage", "mail-6", 2, false);
        put(&db, "hq-thing", "k-o", 2, true);
        let (items, total) = review(&db, Utc::now(), true, 10).unwrap();
        assert_eq!(total, 3);
        let mut words: Vec<_> = items.iter().map(|i| i.verdict.as_str()).collect();
        words.sort();
        assert_eq!(words, ["clears:stale", "fresh", "needs_you"]);
    }
}
