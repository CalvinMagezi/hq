//! Topics that went quiet with something still open: what the "Now" suggestions
//! (`hq_tools::capabilities::now`) may offer to pick up again.
//!
//! Pure reads of the topic tables, no model. A topic qualifies when it is live (not merged,
//! removed or settled), has been quiet for a few days but not for weeks, has a few messages (a
//! stray tag is not a thread of work), and, when it belongs to an initiative, that initiative still
//! has an open task. Whether a model may be told the name is [`super::trust::model_name`], decided
//! by the caller.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, params};

/// A topic quiet for less than this is probably still being worked on.
pub const MIN_QUIET_DAYS: i64 = 2;
/// A topic quiet for longer than this is more likely finished than waiting.
pub const MAX_QUIET_DAYS: i64 = 21;
/// Fewer messages than this is not a thread of work.
pub const MIN_MESSAGES: i64 = 3;
/// Rows read before the age window is applied in Rust, newest first.
const SCAN: i64 = 60;

/// One quiet topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quiet {
    pub id: String,
    pub tag: String,
    pub name: String,
    pub messages: i64,
    /// Whole days since its last message.
    pub quiet_days: i64,
}

/// Quiet topics (topics only ever cover the main chat), most recently active first, at most `limit`.
pub fn quiet_topics(conn: &Connection, now: DateTime<Utc>, limit: usize) -> Result<Vec<Quiet>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.tag, t.name, t.last_activity_at,
                (SELECT COUNT(*) FROM topic_messages tm WHERE tm.topic_id = t.id)
           FROM topics t
          WHERE t.state = 'open' AND t.merged_into IS NULL AND t.removed_at IS NULL
            AND (t.initiative_id IS NULL
                 OR EXISTS (SELECT 1 FROM tasks k
                             WHERE k.initiative_id = t.initiative_id AND k.status <> ?1
                               AND k.archived_at IS NULL AND k.shelved_at IS NULL))
          ORDER BY t.last_activity_at DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![crate::tasks::STATUS_COMPLETE, SCAN], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    let (youngest, oldest) = (
        now - Duration::days(MIN_QUIET_DAYS),
        now - Duration::days(MAX_QUIET_DAYS),
    );
    let mut out = Vec::new();
    for row in rows {
        let (id, tag, name, last, messages) = row?;
        let Ok(last) = DateTime::parse_from_rfc3339(&last).map(|d| d.with_timezone(&Utc)) else {
            continue;
        };
        if messages < MIN_MESSAGES || last > youngest || last < oldest {
            continue;
        }
        out.push(Quiet {
            id,
            tag,
            name,
            messages,
            quiet_days: (now - last).num_days(),
        });
        if out.len() == limit {
            break;
        }
    }
    Ok(out)
}

/// The owner picked a topic up again: counts as activity, so it stops being quiet. Does nothing for
/// an unknown id.
pub fn touch(conn: &Connection, topic_id: &str, now: DateTime<Utc>) -> Result<()> {
    conn.execute(
        "UPDATE topics SET last_activity_at = ?2 WHERE id = ?1 AND last_activity_at < ?2",
        params![topic_id, now.to_rfc3339()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::store::{self, NameSource};
    use super::super::testkit::{main_with_messages, migrated};
    use super::*;
    use chrono::TimeZone;

    fn at(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, 9, 0, 0).unwrap()
    }

    /// A topic with `n` of the main chat's messages filed in it, last active at `last`.
    fn topic(conn: &Connection, name: &str, n: usize, last: DateTime<Utc>) -> String {
        let (thread, ids) = main_with_messages(conn, n);
        let t = store::create(conn, &thread, name, NameSource::Owner, None).unwrap();
        for id in &ids {
            conn.execute(
                "INSERT INTO topic_messages (message_id, thread_id, topic_id, source, assigned_at)
                 VALUES (?1, ?2, ?3, 'owner', ?4)",
                params![id, thread, t.id, last.to_rfc3339()],
            )
            .unwrap();
        }
        conn.execute(
            "UPDATE topics SET last_activity_at = ?2 WHERE id = ?1",
            params![t.id, last.to_rfc3339()],
        )
        .unwrap();
        t.id
    }

    #[test]
    fn a_topic_quiet_for_days_with_some_history_qualifies() {
        let conn = migrated();
        let id = topic(&conn, "Fees", 4, at(1));
        let q = quiet_topics(&conn, at(5), 3).unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].id, id);
        assert_eq!(q[0].tag, "fees");
        assert_eq!(q[0].quiet_days, 4);
        assert_eq!(q[0].messages, 4);
    }

    #[test]
    fn too_fresh_too_old_and_too_thin_do_not() {
        let conn = migrated();
        // Fresh: yesterday.
        topic(&conn, "Fresh", 4, at(4));
        assert!(quiet_topics(&conn, at(5), 3).unwrap().is_empty());
        // Old: a month.
        let conn = migrated();
        topic(&conn, "Old", 4, at(1));
        let later = Utc.with_ymd_and_hms(2027, 1, 20, 9, 0, 0).unwrap();
        assert!(quiet_topics(&conn, later, 3).unwrap().is_empty());
        // Thin: two messages.
        let conn = migrated();
        topic(&conn, "Thin", 2, at(1));
        assert!(quiet_topics(&conn, at(5), 3).unwrap().is_empty());
    }

    #[test]
    fn settled_and_removed_topics_do_not() {
        let conn = migrated();
        let a = topic(&conn, "Settled", 4, at(1));
        conn.execute(
            "UPDATE topics SET state = 'settled' WHERE id = ?1",
            params![a],
        )
        .unwrap();
        let conn2 = migrated();
        let b = topic(&conn2, "Removed", 4, at(1));
        conn2
            .execute(
                "UPDATE topics SET removed_at = '2026-12-02T00:00:00+00:00' WHERE id = ?1",
                params![b],
            )
            .unwrap();
        assert!(quiet_topics(&conn, at(5), 3).unwrap().is_empty());
        assert!(quiet_topics(&conn2, at(5), 3).unwrap().is_empty());
    }

    #[test]
    fn an_initiative_topic_needs_an_open_task() {
        let conn = migrated();
        crate::tasks::create_initiative(&conn, "in-1", "personal", None, "Site", "site", "SITE")
            .unwrap();
        let (thread, ids) = main_with_messages(&conn, 4);
        let t =
            store::create(&conn, &thread, "Site", NameSource::Initiative, Some("in-1")).unwrap();
        for id in &ids {
            conn.execute(
                "INSERT INTO topic_messages (message_id, thread_id, topic_id, source, assigned_at)
                 VALUES (?1, ?2, ?3, 'work', ?4)",
                params![id, thread, t.id, at(1).to_rfc3339()],
            )
            .unwrap();
        }
        conn.execute(
            "UPDATE topics SET last_activity_at = ?2 WHERE id = ?1",
            params![t.id, at(1).to_rfc3339()],
        )
        .unwrap();
        // No task at all: nothing is open.
        assert!(quiet_topics(&conn, at(5), 3).unwrap().is_empty());
        let task = crate::tasks::create_task(
            &conn,
            "tk-1",
            "in-1",
            &crate::tasks::NewTask {
                title: "Fix header",
                created_by: "test",
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(quiet_topics(&conn, at(5), 3).unwrap().len(), 1);
        conn.execute(
            "UPDATE tasks SET status = ?2 WHERE id = ?1",
            params![task.id, crate::tasks::STATUS_COMPLETE],
        )
        .unwrap();
        assert!(quiet_topics(&conn, at(5), 3).unwrap().is_empty());
    }

    #[test]
    fn picking_a_topic_up_ends_the_quiet() {
        let conn = migrated();
        let id = topic(&conn, "Fees", 4, at(1));
        touch(&conn, &id, at(5)).unwrap();
        assert!(quiet_topics(&conn, at(5), 3).unwrap().is_empty());
        // Touching never moves activity backwards.
        touch(&conn, &id, at(2)).unwrap();
        assert!(quiet_topics(&conn, at(6), 3).unwrap().is_empty());
    }
}
