//! Settling quiet topics (spec section 6, `docs/TOPICS_CONTRACT.md`): a topic that has had no new
//! message for `settle_after_days` goes back into the chat at its original time, under a `#tag`
//! header, and its card and markers go. No model takes part.
//!
//! Four things hold a topic open, and each is a fact the database already has:
//!
//! * the owner kept it open;
//! * something of it waits on the owner (a blocked task, one ready for review, an open inbox item);
//! * a helper of it is running;
//! * one of its tasks is in progress. A task still in the backlog does **not** hold it.
//!
//! A topic with no messages is left alone. A message filed into a settled topic wakes it
//! (`filing::file`), and the owner or HQ can bring it back (`actions::bring_back`).

use anyhow::Result;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{Connection, params};

use super::actions::{self, Actor, Ctx, Outcome};
use super::store::{self, TopicRow, row_to_topic};

/// The most topics settled in one pass, so a first run on an old chat spreads out.
pub const MAX_PER_RUN: usize = 8;

/// Why a topic is not settling, for the tests and for HQ to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    KeptOpen,
    NeedsOwner,
    HelperRunning,
    TaskInProgress,
}

/// What holds this topic open right now, if anything.
pub fn hold(conn: &Connection, topic: &TopicRow) -> Result<Option<Hold>> {
    if topic.kept_open {
        return Ok(Some(Hold::KeptOpen));
    }
    if store::has_open_work(conn, topic)? {
        return Ok(Some(Hold::NeedsOwner));
    }
    if store::running(conn, topic)? {
        return Ok(Some(Hold::HelperRunning));
    }
    for task in store::task_ids(conn, topic)? {
        let working: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM tasks WHERE id = ?1 AND status = ?2)",
            params![task, crate::tasks::STATUS_IN_PROGRESS],
            |r| r.get(0),
        )?;
        if working {
            return Ok(Some(Hold::TaskInProgress));
        }
    }
    Ok(None)
}

/// Open topics of the chat that have been quiet for `after` at `now` and nothing holds open.
pub fn due(
    conn: &Connection,
    thread_id: &str,
    now: DateTime<Utc>,
    after: Duration,
) -> Result<Vec<TopicRow>> {
    let cutoff = (now - after).to_rfc3339_opts(SecondsFormat::Secs, true);
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM topics t
          WHERE t.thread_id = ?1 AND t.state = 'open' AND t.kept_open = 0
            AND t.merged_into IS NULL AND t.removed_at IS NULL
            AND t.last_activity_at <= ?2
            AND EXISTS (SELECT 1 FROM topic_messages tm WHERE tm.topic_id = t.id)
          ORDER BY t.last_activity_at, t.id",
        store::COLUMNS
            .split(", ")
            .map(|c| format!("t.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))?;
    let rows = stmt.query_map(params![thread_id, cutoff], row_to_topic)?;
    let mut out = Vec::new();
    for row in rows {
        let topic = row?;
        // Timestamps are RFC 3339 in more than one offset notation; compare as instants.
        let quiet_enough = DateTime::parse_from_rfc3339(&topic.last_activity_at)
            .map(|t| t.with_timezone(&Utc) <= now - after)
            .unwrap_or(false);
        if quiet_enough && hold(conn, &topic)?.is_none() {
            out.push(topic);
        }
    }
    Ok(out)
}

/// Settles every topic [`due`] says, one event each (a `job` event, so Undo works).
pub fn run(
    conn: &Connection,
    thread_id: &str,
    now: DateTime<Utc>,
    after: Duration,
) -> Result<Vec<Outcome>> {
    let mut done = Vec::new();
    for topic in due(conn, thread_id, now, after)?
        .into_iter()
        .take(MAX_PER_RUN)
    {
        let ctx = Ctx {
            actor: Actor::Job,
            op: None,
        };
        match actions::settle(conn, &topic.id, ctx) {
            Ok(o) => done.push(o),
            Err(e) => tracing::debug!(topic = topic.id, "topics: not settled: {}", e.code()),
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{main_with_messages, migrated};
    use super::super::{filing, wire::TopicState};
    use super::*;
    use store::NameSource;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn quiet_topic(conn: &Connection, last_activity: &str) -> TopicRow {
        let (thread, ids) = main_with_messages(conn, 3);
        let t = store::create(conn, &thread, "Fees", NameSource::Owner, None).unwrap();
        for id in &ids {
            filing::file(conn, id, &t.id, filing::Source::Composer).unwrap();
        }
        conn.execute(
            "UPDATE topics SET last_activity_at = ?2 WHERE id = ?1",
            params![t.id, last_activity],
        )
        .unwrap();
        store::get(conn, &t.id).unwrap().unwrap()
    }

    fn week() -> Duration {
        Duration::days(7)
    }

    #[test]
    fn a_topic_quiet_for_a_week_settles_and_a_newer_one_does_not() {
        let conn = migrated();
        let t = quiet_topic(&conn, "2026-12-01T10:00:00+00:00");
        let thread = t.thread_id.clone();
        assert!(
            run(&conn, &thread, at("2026-12-07T10:00:00Z"), week())
                .unwrap()
                .is_empty()
        );
        let done = run(&conn, &thread, at("2026-12-08T10:00:01Z"), week()).unwrap();
        assert_eq!(done.len(), 1);
        let settled = store::get(&conn, &t.id).unwrap().unwrap();
        assert_eq!(settled.state, TopicState::Settled);
        assert!(settled.settled_at.is_some());
        // Nothing to do the second time.
        assert!(
            run(&conn, &thread, at("2026-12-09T10:00:00Z"), week())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn undo_puts_a_settled_topic_back_and_the_event_is_the_jobs() {
        let conn = migrated();
        let t = quiet_topic(&conn, "2026-12-01T10:00:00+00:00");
        let done = run(&conn, &t.thread_id, at("2026-12-20T00:00:00Z"), week()).unwrap();
        let event = done[0].event_id.unwrap();
        let actor: String = conn
            .query_row(
                "SELECT actor FROM topic_events WHERE id = ?1",
                params![event],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(actor, "job");
        actions::undo(&conn, event, Ctx::owner(None)).unwrap();
        let back = store::get(&conn, &t.id).unwrap().unwrap();
        assert_eq!((back.state, back.settled_at), (TopicState::Open, None));
    }

    #[test]
    fn a_kept_open_topic_never_settles() {
        let conn = migrated();
        let t = quiet_topic(&conn, "2026-01-01T00:00:00+00:00");
        conn.execute(
            "UPDATE topics SET kept_open = 1 WHERE id = ?1",
            params![t.id],
        )
        .unwrap();
        assert!(
            run(&conn, &t.thread_id, at("2026-12-20T00:00:00Z"), week())
                .unwrap()
                .is_empty()
        );
        let row = store::get(&conn, &t.id).unwrap().unwrap();
        assert_eq!(hold(&conn, &row).unwrap(), Some(Hold::KeptOpen));
    }

    fn with_task(conn: &Connection, status: &str) -> TopicRow {
        let t = quiet_topic(conn, "2026-12-01T10:00:00+00:00");
        crate::tasks::create_initiative(conn, "in-1", "personal", None, "Site", "site", "SITE")
            .unwrap();
        crate::tasks::create_task(
            conn,
            "tk-1",
            "in-1",
            &crate::tasks::NewTask {
                title: "T",
                created_by: "test",
                ..Default::default()
            },
        )
        .unwrap();
        conn.execute(
            "UPDATE tasks SET status = ?1 WHERE id = 'tk-1'",
            params![status],
        )
        .unwrap();
        conn.execute(
            "UPDATE topics SET initiative_id = 'in-1' WHERE id = ?1",
            params![t.id],
        )
        .unwrap();
        store::get(conn, &t.id).unwrap().unwrap()
    }

    #[test]
    fn a_task_in_progress_or_waiting_on_the_owner_holds_it_and_a_backlog_task_does_not() {
        for (status, expected) in [
            ("in_progress", Some(Hold::TaskInProgress)),
            ("blocked", Some(Hold::NeedsOwner)),
            ("ready_for_review", Some(Hold::NeedsOwner)),
            ("to_do", None),
        ] {
            let conn = migrated();
            let t = with_task(&conn, status);
            assert_eq!(hold(&conn, &t).unwrap(), expected, "{status}");
            let settled = run(&conn, &t.thread_id, at("2026-12-20T00:00:00Z"), week()).unwrap();
            assert_eq!(settled.len(), usize::from(expected.is_none()), "{status}");
        }
    }

    #[test]
    fn a_message_filed_into_a_settled_topic_wakes_it() {
        let conn = migrated();
        let t = quiet_topic(&conn, "2026-12-01T10:00:00+00:00");
        run(&conn, &t.thread_id, at("2026-12-20T00:00:00Z"), week()).unwrap();
        let m = crate::chat::add_message(&conn, &t.thread_id, "user", "back on fees").unwrap();
        filing::file(&conn, &m.message_id, &t.id, filing::Source::Composer).unwrap();
        let row = store::get(&conn, &t.id).unwrap().unwrap();
        assert_eq!(row.state, TopicState::Open);
    }

    #[test]
    fn settling_an_already_settled_topic_is_refused() {
        let conn = migrated();
        let t = quiet_topic(&conn, "2026-12-01T10:00:00+00:00");
        actions::settle(&conn, &t.id, Ctx::owner(None)).unwrap();
        let again = actions::settle(&conn, &t.id, Ctx::owner(None)).unwrap_err();
        assert_eq!(again.code(), "not_open");
    }
}
