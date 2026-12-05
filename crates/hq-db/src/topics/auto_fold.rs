//! Folding quiet topics by themselves, with no model (spec section 6).
//!
//! After the owner has been away for `fold_after` (nothing sent, no device showing the chat), each
//! open topic's messages that are not yet folded become one card, as if the owner had folded them
//! (`folded_by = 'idle'`, recorded as a `job` event, so Undo works the same). Three things are never
//! folded:
//!
//! * a message the owner has not seen: written after the last time a device showed the chat or the
//!   owner sent something ([`owner_last_active`]);
//! * a topic the owner kept open;
//! * a stretch of fewer than [`MIN_MESSAGES`] messages, since a card for one line saves nothing.
//!
//! Messages that belong to no topic are not touched here; sorting them is the classifier's job
//! (`classify`). The caller decides when this is allowed to run (no reply streaming, no device
//! looking right now) because those are facts only the live server has.

use std::collections::BTreeMap;

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, params};

use super::actions::{self, Actor, Ctx, Outcome};
use super::wire::Target;

/// The shortest stretch worth a card.
pub const MIN_MESSAGES: usize = 3;
/// The most topics folded in one pass, so a first run after a long idle spreads out.
pub const MAX_TOPICS_PER_RUN: usize = 8;

/// A stretch of one topic that would be folded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stretch {
    pub topic_id: String,
    pub message_ids: Vec<String>,
}

/// The last moment the owner was provably there: the later of a device showing the chat and their
/// own newest message. `None` when neither ever happened (then nothing is seen, so nothing folds).
pub fn owner_last_active(conn: &Connection, thread_id: &str) -> Result<Option<String>> {
    let sent: Option<String> = conn.query_row(
        "SELECT MAX(created_at) FROM chat_messages WHERE thread_id = ?1 AND role = 'user'",
        params![thread_id],
        |r| r.get(0),
    )?;
    let seen = super::seen::seen_at(conn, thread_id)?;
    Ok(match (sent, seen) {
        (Some(a), Some(b)) => Some(if a > b { a } else { b }),
        (a, b) => a.or(b),
    })
}

/// The stretches that should fold at `now` when the owner has been away `fold_after`.
pub fn plan(
    conn: &Connection,
    thread_id: &str,
    now: DateTime<Utc>,
    fold_after: Duration,
) -> Result<Vec<Stretch>> {
    let Some(active) = owner_last_active(conn, thread_id)? else {
        return Ok(Vec::new());
    };
    let away_since: DateTime<Utc> = match DateTime::parse_from_rfc3339(&active) {
        Ok(t) => t.with_timezone(&Utc),
        Err(_) => return Ok(Vec::new()),
    };
    if now - away_since < fold_after {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT tm.topic_id, m.message_id
           FROM topic_messages tm
           JOIN topics t ON t.id = tm.topic_id AND t.thread_id = ?1 AND t.state = 'open'
                AND t.kept_open = 0 AND t.merged_into IS NULL AND t.removed_at IS NULL
           JOIN chat_messages m ON m.message_id = tm.message_id AND m.off_record = 0
          WHERE tm.thread_id = ?1 AND m.created_at <= ?2
            AND NOT EXISTS (SELECT 1 FROM topic_fold_messages fm
                              JOIN topic_folds f ON f.id = fm.fold_id AND f.undone_at IS NULL
                             WHERE fm.message_id = m.message_id)
          ORDER BY tm.topic_id, m.created_at, m.rowid",
    )?;
    let mut by_topic: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in stmt.query_map(params![thread_id, active], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })? {
        let (topic, message) = row?;
        by_topic.entry(topic).or_default().push(message);
    }
    Ok(by_topic
        .into_iter()
        .filter(|(_, ids)| ids.len() >= MIN_MESSAGES)
        .take(MAX_TOPICS_PER_RUN)
        .map(|(topic_id, message_ids)| Stretch {
            topic_id,
            message_ids,
        })
        .collect())
}

/// Folds what [`plan`] says, one fold per topic. A stretch that cannot be folded (a message left
/// meanwhile) is skipped; the next pass plans again.
pub fn run(
    conn: &Connection,
    thread_id: &str,
    now: DateTime<Utc>,
    fold_after: Duration,
) -> Result<Vec<Outcome>> {
    let mut done = Vec::new();
    for stretch in plan(conn, thread_id, now, fold_after)? {
        let ctx = Ctx {
            actor: Actor::Job,
            op: None,
        };
        let into = Target::Topic {
            id: stretch.topic_id.clone(),
        };
        match actions::fold(conn, &stretch.message_ids, &into, ctx) {
            Ok(o) => done.push(o),
            Err(e) => tracing::debug!(
                topic = stretch.topic_id,
                "topics: a quiet stretch was not folded: {}",
                e.code()
            ),
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{main_with_messages, migrated};
    use super::super::{filing, seen, store};
    use super::*;
    use store::NameSource;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    /// A topic holding messages `which` of `m`.
    fn topic_with(conn: &Connection, thread: &str, m: &[String], which: &[usize]) -> String {
        let t = store::create(conn, thread, "Website", NameSource::Owner, None).unwrap();
        for i in which {
            filing::file(conn, &m[*i], &t.id, filing::Source::Composer).unwrap();
        }
        t.id
    }

    #[test]
    fn a_stretch_folds_once_the_owner_has_been_away_long_enough() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 6);
        let topic = topic_with(&conn, &thread, &m, &[1, 2, 3, 4]);
        // The newest owner message is message 4 at 10:04 (even index = user), so 10:04 is "active".
        let hour = Duration::minutes(60);
        assert!(
            plan(&conn, &thread, at("2026-12-01T10:50:00Z"), hour)
                .unwrap()
                .is_empty(),
            "not away for an hour yet"
        );
        let stretches = plan(&conn, &thread, at("2026-12-01T11:10:00Z"), hour).unwrap();
        assert_eq!(stretches.len(), 1);
        assert_eq!(stretches[0].topic_id, topic);
        // Message 5 was written after the owner's last message and nobody showed the chat since.
        assert_eq!(stretches[0].message_ids, m[1..5].to_vec());
    }

    #[test]
    fn a_message_the_owner_has_not_seen_is_never_folded() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 8);
        topic_with(&conn, &thread, &m, &[1, 2, 3, 5, 6, 7]);
        // Message 6 is the owner's newest at 10:06, so 7 (10:07) arrived after they left.
        let stretches = plan(
            &conn,
            &thread,
            at("2026-12-01T12:00:00Z"),
            Duration::minutes(60),
        )
        .unwrap();
        assert_eq!(
            stretches[0].message_ids,
            [1, 2, 3, 5, 6].map(|i| m[i].clone()).to_vec()
        );
        // Once a device shows the chat, the reply is seen and folds on the next quiet hour.
        seen::mark(&conn, &thread, at("2026-12-01T10:30:00Z")).unwrap();
        assert!(
            plan(
                &conn,
                &thread,
                at("2026-12-01T11:00:00Z"),
                Duration::minutes(60)
            )
            .unwrap()
            .is_empty()
        );
        let stretches = plan(
            &conn,
            &thread,
            at("2026-12-01T11:31:00Z"),
            Duration::minutes(60),
        )
        .unwrap();
        assert!(stretches[0].message_ids.contains(&m[7]));
    }

    #[test]
    fn a_topic_the_owner_kept_open_or_with_too_few_messages_stays_as_it_is() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 8);
        let kept = topic_with(&conn, &thread, &m, &[1, 2, 3]);
        actions::keep_open(&conn, &kept, true, Ctx::owner(None)).unwrap();
        let tiny = store::create(&conn, &thread, "Tiny", NameSource::Owner, None).unwrap();
        filing::file(&conn, &m[4], &tiny.id, filing::Source::Composer).unwrap();
        filing::file(&conn, &m[5], &tiny.id, filing::Source::Composer).unwrap();
        assert!(
            plan(
                &conn,
                &thread,
                at("2026-12-02T10:00:00Z"),
                Duration::minutes(60)
            )
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn running_it_folds_as_the_idle_job_and_undo_still_works() {
        let conn = migrated();
        let (thread, m) = main_with_messages(&conn, 6);
        let topic = topic_with(&conn, &thread, &m, &[0, 1, 2, 3]);
        let done = run(
            &conn,
            &thread,
            at("2026-12-02T10:00:00Z"),
            Duration::minutes(60),
        )
        .unwrap();
        assert_eq!(done.len(), 1);
        let by: String = conn
            .query_row(
                "SELECT folded_by FROM topic_folds WHERE topic_id = ?1",
                params![topic],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(by, "idle");
        let actor: String = conn
            .query_row(
                "SELECT actor FROM topic_events WHERE id = ?1",
                params![done[0].event_id.unwrap()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(actor, "job");
        // Folded already: nothing more to plan.
        assert!(
            plan(
                &conn,
                &thread,
                at("2026-12-02T10:00:00Z"),
                Duration::minutes(60)
            )
            .unwrap()
            .is_empty()
        );
        actions::undo(&conn, done[0].event_id.unwrap(), Ctx::owner(None)).unwrap();
        assert_eq!(
            plan(
                &conn,
                &thread,
                at("2026-12-02T10:00:00Z"),
                Duration::minutes(60)
            )
            .unwrap()
            .len(),
            1
        );
    }

    #[test]
    fn nothing_folds_when_the_owner_was_never_seen() {
        let conn = migrated();
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        assert!(
            plan(&conn, &thread, Utc::now(), Duration::minutes(60))
                .unwrap()
                .is_empty()
        );
    }
}
