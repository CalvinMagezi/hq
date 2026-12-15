//! Messages between agent sessions, stored as task comments so the task thread
//! stays the one durable record. A message is delivered by typing it into the
//! recipient's pane, and `delivered_at` records that it was.

use super::*;

/// Kind of a comment written by one agent session to another.
pub const KIND_MESSAGE: &str = "message";

const COLUMNS: &str = "id, task_id, author, body, created_at, kind, sender_session_id, \
                       to_session_id, reply_to, delivered_at";

/// The sender of a message that is the owner's own words, relayed from chat to a running session.
/// No session has this id; only the owner's chat can queue one (`harness_session_send`, `when:
/// "next_boundary"`), and a recipient reads it as the owner's note, not as another agent's.
pub const OWNER_SENDER: &str = "owner";

/// A message from `from_session` to `to_session` on `task_id`. The author is the
/// sending session.
pub fn add_message(
    conn: &Connection,
    task_id: &str,
    from_session: &str,
    to_session: &str,
    body: &str,
    reply_to: Option<i64>,
) -> Result<TaskComment> {
    conn.execute(
        "INSERT INTO task_comments \
         (task_id, author, body, kind, sender_session_id, to_session_id, reply_to) \
         VALUES (?1, ?2, ?3, ?4, ?2, ?5, ?6)",
        params![
            task_id,
            from_session,
            body,
            KIND_MESSAGE,
            to_session,
            reply_to
        ],
    )?;
    let id = conn.last_insert_rowid();
    changed();
    Ok(conn.query_row(
        &format!("SELECT {COLUMNS} FROM task_comments WHERE id = ?1"),
        params![id],
        row_to_comment,
    )?)
}

/// A message a relay writes (an observer report, a delegated session telling its parent),
/// carrying `relay_depth` so a chain of agents waking each other can be capped.
pub fn add_relay_message(
    conn: &Connection,
    task_id: &str,
    from_session: &str,
    to_session: &str,
    body: &str,
    relay_depth: i64,
) -> Result<TaskComment> {
    let message = add_message(conn, task_id, from_session, to_session, body, None)?;
    conn.execute(
        "UPDATE task_comments SET relay_depth = ?2 WHERE id = ?1",
        params![message.id, relay_depth],
    )?;
    Ok(message)
}

/// The newest message `from_session` sent to `to_session`, if any: a worker's last report to
/// the session that started it.
pub fn last_message_between(
    conn: &Connection,
    from_session: &str,
    to_session: &str,
) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT body FROM task_comments \
             WHERE kind = ?1 AND sender_session_id = ?2 AND to_session_id = ?3 \
             ORDER BY id DESC LIMIT 1",
            params![KIND_MESSAGE, from_session, to_session],
            |r| r.get(0),
        )
        .optional()?)
}

/// A message held back until it is due, and how many such messages its sender may have waiting.
#[derive(Debug, Clone, Copy)]
pub struct Delay {
    /// Seconds from now until the message may be delivered.
    pub secs: i64,
    /// Most messages from one sender that may wait for their time at once.
    pub max_waiting: i64,
}

/// Like `add_message`, but inserts only while `from_session` has sent fewer than
/// `limit` messages in the last `window_minutes`, decided in the same statement so
/// concurrent senders cannot slip past it. None when the limit is reached.
#[allow(clippy::too_many_arguments)]
pub fn add_message_limited(
    conn: &Connection,
    task_id: &str,
    from_session: &str,
    to_session: &str,
    body: &str,
    reply_to: Option<i64>,
    limit: i64,
    window_minutes: i64,
) -> Result<Option<TaskComment>> {
    add_message_limited_at(
        conn,
        task_id,
        from_session,
        to_session,
        body,
        reply_to,
        limit,
        window_minutes,
        None,
    )
}

/// `add_message_limited` for a message that is delivered only after `delay`. It also needs
/// room among the sender's waiting delayed messages, checked in the same statement. None when
/// either limit is reached (`delayed_waiting` tells which).
#[allow(clippy::too_many_arguments)]
pub fn add_message_limited_at(
    conn: &Connection,
    task_id: &str,
    from_session: &str,
    to_session: &str,
    body: &str,
    reply_to: Option<i64>,
    limit: i64,
    window_minutes: i64,
    delay: Option<Delay>,
) -> Result<Option<TaskComment>> {
    let inserted = conn.execute(
        "INSERT INTO task_comments \
         (task_id, author, body, kind, sender_session_id, to_session_id, reply_to, deliver_after) \
         SELECT ?1, ?2, ?3, ?4, ?2, ?5, ?6, \
                CASE WHEN ?9 IS NULL THEN NULL ELSE datetime('now', ?9) END \
         WHERE (SELECT COUNT(*) FROM task_comments \
                WHERE sender_session_id = ?2 AND kind = ?4 \
                  AND created_at >= datetime('now', ?8)) < ?7 \
           AND (?9 IS NULL OR (SELECT COUNT(*) FROM task_comments \
                WHERE sender_session_id = ?2 AND kind = ?4 \
                  AND deliver_after IS NOT NULL AND delivered_at IS NULL \
                  AND deliver_after >= datetime('now', ?11)) < ?10)",
        params![
            task_id,
            from_session,
            body,
            KIND_MESSAGE,
            to_session,
            reply_to,
            limit,
            format!("-{window_minutes} minutes"),
            delay.map(|d| format!("+{} seconds", d.secs)),
            delay.map_or(0, |d| d.max_waiting),
            format!("-{MESSAGE_TTL_HOURS} hours"),
        ],
    )?;
    if inserted == 0 {
        return Ok(None);
    }
    let id = conn.last_insert_rowid();
    changed();
    Ok(Some(conn.query_row(
        &format!("SELECT {COLUMNS} FROM task_comments WHERE id = ?1"),
        params![id],
        row_to_comment,
    )?))
}

/// How many delayed messages `from_session` has waiting for their time.
pub fn delayed_waiting(conn: &Connection, from_session: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM task_comments \
         WHERE sender_session_id = ?1 AND kind = ?2 \
           AND deliver_after IS NOT NULL AND delivered_at IS NULL \
           AND deliver_after >= datetime('now', ?3)",
        params![
            from_session,
            KIND_MESSAGE,
            format!("-{MESSAGE_TTL_HOURS} hours")
        ],
        |r| r.get(0),
    )?)
}

/// When a delayed message becomes deliverable, as SQLite's UTC text; None for an ordinary one.
pub fn deliver_after_of(conn: &Connection, id: i64) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT deliver_after FROM task_comments WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?
        .flatten())
}

/// Messages older than this are not delivered: a recipient that was away that
/// long, or resumed days later, should not receive a stale instruction. A delayed message
/// counts its age from the time it was due.
const MESSAGE_TTL_HOURS: i64 = 24;

/// How long a claim holds a message before another sweep may take it: long enough to type it,
/// short enough that one lost to a crash is retried within a few sweeps.
const CLAIM_LEASE_SECS: i64 = 120;

/// Takes the oldest message nobody has delivered to `to_session` yet and that is due: a delayed
/// message waits for its time without holding back the ones behind it. The claim is a lease
/// (`claimed_at`), one conditional write, so two sweeps cannot both type it. The message counts as
/// delivered only when `confirm_message` says it was typed; `release_message` gives it back at
/// once, and a claim nobody confirms (a crash between the two) is offered again when the lease
/// runs out. A retry can type a message twice, never lose it; each typing has its own nonce.
pub fn claim_next_message(conn: &Connection, to_session: &str) -> Result<Option<TaskComment>> {
    let lease = format!("-{CLAIM_LEASE_SECS} seconds");
    let next: Option<i64> = conn
        .query_row(
            "SELECT id FROM task_comments \
             WHERE to_session_id = ?1 AND kind = ?2 AND delivered_at IS NULL \
               AND (claimed_at IS NULL OR claimed_at < datetime('now', ?4)) \
               AND (deliver_after IS NULL OR deliver_after <= datetime('now')) \
               AND COALESCE(deliver_after, created_at) >= datetime('now', ?3) \
             ORDER BY id LIMIT 1",
            params![
                to_session,
                KIND_MESSAGE,
                format!("-{MESSAGE_TTL_HOURS} hours"),
                lease
            ],
            |r| r.get(0),
        )
        .optional()?;
    let Some(id) = next else { return Ok(None) };
    let claimed = conn.execute(
        "UPDATE task_comments SET claimed_at = datetime('now') \
         WHERE id = ?1 AND delivered_at IS NULL \
           AND (claimed_at IS NULL OR claimed_at < datetime('now', ?2))",
        params![id, lease],
    )?;
    if claimed == 0 {
        return Ok(None);
    }
    Ok(Some(conn.query_row(
        &format!("SELECT {COLUMNS} FROM task_comments WHERE id = ?1"),
        params![id],
        row_to_comment,
    )?))
}

/// Marks a claimed message delivered, once it was typed.
pub fn confirm_message(conn: &Connection, id: i64) -> Result<()> {
    conn.execute(
        "UPDATE task_comments SET delivered_at = datetime('now'), claimed_at = NULL WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

/// Makes a claimed message deliverable at once, after a failed attempt to type it.
pub fn release_message(conn: &Connection, id: i64) -> Result<()> {
    conn.execute(
        "UPDATE task_comments SET delivered_at = NULL, claimed_at = NULL WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

/// A message that did not reach its recipient, for the note on its thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undelivered {
    pub id: i64,
    pub task_id: String,
    pub from: String,
    pub to: String,
}

fn note_undelivered(
    conn: &Connection,
    sql: &str,
    args: &[&dyn rusqlite::ToSql],
    marker: &str,
    text: impl Fn(&Undelivered) -> String,
) -> Result<Vec<Undelivered>> {
    let mut stmt = conn.prepare(sql)?;
    let found = stmt
        .query_map(args, |r| {
            Ok(Undelivered {
                id: r.get(0)?,
                task_id: r.get(1)?,
                from: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                to: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for m in &found {
        add_comment(conn, &m.task_id, "hq", &text(m), None)?;
        conn.execute(
            &format!("UPDATE task_comments SET {marker} = datetime('now') WHERE id = ?1"),
            params![m.id],
        )?;
    }
    Ok(found)
}

/// Messages nobody typed within `MESSAGE_TTL_HOURS`: each gets one note on its task thread, so
/// the sender can see it never arrived. The message itself is never delivered after this.
pub fn expire_stale_messages(conn: &Connection) -> Result<Vec<Undelivered>> {
    note_undelivered(
        conn,
        "SELECT id, task_id, sender_session_id, to_session_id FROM task_comments \
         WHERE kind = ?1 AND delivered_at IS NULL AND expiry_noted_at IS NULL \
           AND COALESCE(deliver_after, created_at) < datetime('now', ?2) ORDER BY id",
        &[&KIND_MESSAGE, &format!("-{MESSAGE_TTL_HOURS} hours")],
        "expiry_noted_at",
        |m| {
            format!(
                "Message {} from {} to {} expired: it was not typed within {MESSAGE_TTL_HOURS} hours, so it will not be delivered. Send it again if it still matters.",
                m.id, m.from, m.to
            )
        },
    )
}

/// Messages still waiting for a session that has ended: one note each on the task thread. They
/// stay deliverable, so a session resumed within `MESSAGE_TTL_HOURS` still receives them.
pub fn note_undelivered_at_end(conn: &Connection, session: &str) -> Result<Vec<Undelivered>> {
    note_undelivered(
        conn,
        "SELECT id, task_id, sender_session_id, to_session_id FROM task_comments \
         WHERE kind = ?1 AND to_session_id = ?2 AND delivered_at IS NULL AND exit_noted_at IS NULL \
           AND COALESCE(deliver_after, created_at) >= datetime('now', ?3) ORDER BY id",
        &[
            &KIND_MESSAGE,
            &session.to_string(),
            &format!("-{MESSAGE_TTL_HOURS} hours"),
        ],
        "exit_noted_at",
        |m| {
            format!(
                "Message {} from {} to {} was not delivered: {} ended before it was typed. It is typed if {} is resumed within {MESSAGE_TTL_HOURS} hours of the message.",
                m.id, m.from, m.to, m.to, m.to
            )
        },
    )
}

/// How many messages `from_session` has sent in the last `minutes`.
pub fn messages_sent_since(conn: &Connection, from_session: &str, minutes: i64) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM task_comments \
         WHERE sender_session_id = ?1 AND kind = ?2 \
           AND created_at >= datetime('now', ?3)",
        params![from_session, KIND_MESSAGE, format!("-{minutes} minutes")],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{make, setup as test_db};
    use super::*;
    use crate::Database;

    fn setup() -> (Database, String) {
        let (db, initiative) = test_db();
        let task = make(&db, "tk-1", &initiative, None).unwrap();
        (db, task.id)
    }

    #[test]
    fn a_message_is_a_comment_authored_by_its_sender() {
        let (db, task) = setup();
        let m = db
            .with_conn(|c| add_message(c, &task, "hs-a", "hs-b", "hello", None))
            .unwrap();
        assert_eq!((m.kind.as_str(), m.author.as_str()), ("message", "hs-a"));
        assert_eq!(m.sender_session_id.as_deref(), Some("hs-a"));
        assert_eq!(m.to_session_id.as_deref(), Some("hs-b"));
        assert!(m.delivered_at.is_none());
        let thread = db.with_conn(|c| list_comments(c, &task)).unwrap();
        assert_eq!(thread.len(), 1, "it shows up in the task thread");
    }

    #[test]
    fn a_plain_comment_has_no_recipient_and_is_never_claimed() {
        let (db, task) = setup();
        db.with_conn(|c| add_comment(c, &task, "calvin", "note", None))
            .unwrap();
        let comment = db.with_conn(|c| list_comments(c, &task)).unwrap().remove(0);
        assert_eq!(comment.kind, "comment");
        assert!(comment.to_session_id.is_none());
        assert!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn messages_are_claimed_once_in_order_and_only_by_their_recipient() {
        let (db, task) = setup();
        db.with_conn(|c| {
            add_message(c, &task, "hs-a", "hs-b", "first", None)?;
            add_message(c, &task, "hs-a", "hs-b", "second", None)?;
            add_message(c, &task, "hs-a", "hs-c", "for c", None)
        })
        .unwrap();
        let claim = |who: &str| db.with_conn(|c| claim_next_message(c, who)).unwrap();
        assert_eq!(claim("hs-b").unwrap().body, "first");
        assert_eq!(claim("hs-b").unwrap().body, "second");
        assert!(claim("hs-b").is_none(), "each is delivered once");
        assert_eq!(claim("hs-c").unwrap().body, "for c");
        assert!(claim("hs-a").is_none(), "the sender is not a recipient");
    }

    #[test]
    fn a_released_message_is_delivered_again() {
        let (db, task) = setup();
        let sent = db
            .with_conn(|c| add_message(c, &task, "hs-a", "hs-b", "retry me", None))
            .unwrap();
        let first = db
            .with_conn(|c| claim_next_message(c, "hs-b"))
            .unwrap()
            .unwrap();
        db.with_conn(|c| release_message(c, first.id)).unwrap();
        let again = db
            .with_conn(|c| claim_next_message(c, "hs-b"))
            .unwrap()
            .unwrap();
        assert_eq!(again.id, sent.id);
    }

    #[test]
    fn a_senders_recent_messages_are_counted() {
        let (db, task) = setup();
        db.with_conn(|c| {
            add_message(c, &task, "hs-a", "hs-b", "1", None)?;
            add_message(c, &task, "hs-a", "hs-c", "2", None)?;
            add_message(c, &task, "hs-z", "hs-b", "other sender", None)
        })
        .unwrap();
        assert_eq!(
            db.with_conn(|c| messages_sent_since(c, "hs-a", 60))
                .unwrap(),
            2
        );
        assert_eq!(
            db.with_conn(|c| messages_sent_since(c, "nobody", 60))
                .unwrap(),
            0
        );
    }

    #[test]
    fn the_limit_is_enforced_in_the_insert_itself() {
        let (db, task) = setup();
        let send = |n: i64| {
            db.with_conn(|c| {
                add_message_limited(c, &task, "hs-a", "hs-b", &format!("m{n}"), None, 2, 60)
            })
            .unwrap()
        };
        assert!(send(1).is_some() && send(2).is_some());
        assert!(
            send(3).is_none(),
            "the third inside the window is refused, with no separate check to race"
        );
        let other = db
            .with_conn(|c| add_message_limited(c, &task, "hs-z", "hs-b", "fine", None, 2, 60))
            .unwrap();
        assert!(other.is_some(), "the limit is per sender");
    }

    #[test]
    fn a_message_nobody_took_in_a_day_is_never_delivered() {
        let (db, task) = setup();
        let old = db
            .with_conn(|c| add_message(c, &task, "hs-a", "hs-b", "ancient", None))
            .unwrap();
        db.with_conn(|c| {
            c.execute(
                "UPDATE task_comments SET created_at = datetime('now', '-2 days') WHERE id = ?1",
                params![old.id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .is_none()
        );
        db.with_conn(|c| add_message(c, &task, "hs-a", "hs-b", "fresh", None))
            .unwrap();
        assert_eq!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .unwrap()
                .body,
            "fresh"
        );
    }

    fn delayed(
        db: &Database,
        task: &str,
        to: &str,
        body: &str,
        secs: i64,
        max: i64,
    ) -> Option<i64> {
        db.with_conn(|c| {
            add_message_limited_at(
                c,
                task,
                "hs-a",
                to,
                body,
                None,
                60,
                60,
                Some(Delay {
                    secs,
                    max_waiting: max,
                }),
            )
        })
        .unwrap()
        .map(|m| m.id)
    }

    fn make_due(db: &Database, id: i64, offset: &str) {
        db.with_conn(|c| {
            c.execute(
                "UPDATE task_comments SET deliver_after = datetime('now', ?2) WHERE id = ?1",
                params![id, offset],
            )?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_delayed_message_waits_for_its_time_without_holding_back_the_rest() {
        let (db, task) = setup();
        let later = delayed(&db, &task, "hs-b", "check CI", 300, 5).unwrap();
        let wait = db
            .with_conn(|c| deliver_after_of(c, later))
            .unwrap()
            .expect("a delayed message says when it is due");
        assert!(wait.len() == 19, "{wait}");
        assert_eq!(
            db.with_conn(|c| deliver_after_of(c, later + 99)).unwrap(),
            None
        );

        db.with_conn(|c| add_message(c, &task, "hs-a", "hs-b", "now", None))
            .unwrap();
        let claim = || db.with_conn(|c| claim_next_message(c, "hs-b")).unwrap();
        assert_eq!(
            claim().unwrap().body,
            "now",
            "the later one does not block it"
        );
        assert!(claim().is_none(), "not due yet");

        make_due(&db, later, "-1 seconds");
        let got = claim().unwrap();
        assert_eq!((got.id, got.body.as_str()), (later, "check CI"));
        assert!(claim().is_none(), "delivered once");
    }

    #[test]
    fn a_delayed_message_is_released_and_expires_from_its_due_time() {
        let (db, task) = setup();
        let id = delayed(&db, &task, "hs-b", "ping", 60, 5).unwrap();
        make_due(&db, id, "-1 seconds");
        let first = db
            .with_conn(|c| claim_next_message(c, "hs-b"))
            .unwrap()
            .unwrap();
        db.with_conn(|c| release_message(c, first.id)).unwrap();
        assert!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .is_some(),
            "a failed typing puts it back, still due"
        );

        // The day's grace runs from the due time, not from when the message was written.
        let (db, task) = setup();
        let stale = delayed(&db, &task, "hs-b", "old", 60, 5).unwrap();
        make_due(&db, stale, "-25 hours");
        assert!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .is_none()
        );
        let fresh = delayed(&db, &task, "hs-b", "new", 60, 5).unwrap();
        make_due(&db, fresh, "-23 hours");
        assert_eq!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .unwrap()
                .id,
            fresh
        );
    }

    #[test]
    fn a_sender_may_have_only_so_many_delayed_messages_waiting() {
        let (db, task) = setup();
        for i in 0..3 {
            assert!(delayed(&db, &task, "hs-a", &format!("p{i}"), 60, 3).is_some());
        }
        assert!(
            delayed(&db, &task, "hs-a", "p3", 60, 3).is_none(),
            "the fourth waits for room"
        );
        assert_eq!(db.with_conn(|c| delayed_waiting(c, "hs-a")).unwrap(), 3);
        // An ordinary message is not held by the cap, and one delivered frees a place.
        db.with_conn(|c| {
            add_message_limited(c, &task, "hs-a", "hs-b", "plain", None, 60, 60).map(|m| m.unwrap())
        })
        .unwrap();
        let first = db.with_conn(|c| delayed_waiting(c, "hs-a")).unwrap();
        assert_eq!(first, 3);
        let id = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT MIN(id) FROM task_comments WHERE deliver_after IS NOT NULL",
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .unwrap();
        make_due(&db, id, "-1 seconds");
        let typed = db
            .with_conn(|c| claim_next_message(c, "hs-a"))
            .unwrap()
            .unwrap();
        db.with_conn(|c| confirm_message(c, typed.id)).unwrap();
        assert_eq!(db.with_conn(|c| delayed_waiting(c, "hs-a")).unwrap(), 2);
        assert!(delayed(&db, &task, "hs-a", "p4", 60, 3).is_some());
    }

    #[test]
    fn a_claimed_message_is_not_delivered_until_it_is_confirmed_and_comes_back_if_nobody_does() {
        let (db, task) = setup();
        db.with_conn(|c| add_message(c, &task, "hs-a", "hs-b", "typed?", None))
            .unwrap();
        let claimed = db
            .with_conn(|c| claim_next_message(c, "hs-b"))
            .unwrap()
            .unwrap();
        assert!(claimed.delivered_at.is_none(), "claiming is not delivering");
        assert!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .is_none(),
            "nobody else takes it while the lease holds"
        );
        // A crash between claim and typing: the lease runs out and the message is offered again.
        db.with_conn(|c| {
            Ok(c.execute(
                "UPDATE task_comments SET claimed_at = datetime('now', '-10 minutes') WHERE id = ?1",
                [claimed.id],
            )?)
        })
        .unwrap();
        let again = db
            .with_conn(|c| claim_next_message(c, "hs-b"))
            .unwrap()
            .expect("an unconfirmed claim is retried");
        assert_eq!(again.id, claimed.id);
        db.with_conn(|c| confirm_message(c, again.id)).unwrap();
        db.with_conn(|c| {
            Ok(c.execute(
                "UPDATE task_comments SET claimed_at = datetime('now', '-10 minutes')",
                [],
            )?)
        })
        .unwrap();
        assert!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .is_none(),
            "a confirmed message is never typed twice"
        );
        let shown = db.with_conn(|c| list_comments(c, &task)).unwrap();
        assert!(shown[0].delivered_at.is_some());
    }

    fn age(db: &Database, id: i64, hours: i64) {
        db.with_conn(|c| {
            Ok(c.execute(
                "UPDATE task_comments SET created_at = datetime('now', ?2) WHERE id = ?1",
                params![id, format!("-{hours} hours")],
            )?)
        })
        .unwrap();
    }

    fn thread_notes(db: &Database, task: &str) -> Vec<String> {
        db.with_conn(|c| list_comments(c, task))
            .unwrap()
            .into_iter()
            .filter(|m| m.kind == "comment")
            .map(|m| m.body)
            .collect()
    }

    #[test]
    fn a_message_that_expired_unread_is_reported_once_on_the_senders_thread() {
        let (db, task) = setup();
        let old = db
            .with_conn(|c| add_message(c, &task, "hs-a", "hs-b", "stale", None))
            .unwrap();
        let fresh = db
            .with_conn(|c| add_message(c, &task, "hs-a", "hs-c", "fresh", None))
            .unwrap();
        let delivered = db
            .with_conn(|c| add_message(c, &task, "hs-a", "hs-d", "typed long ago", None))
            .unwrap();
        db.with_conn(|c| confirm_message(c, delivered.id)).unwrap();
        for id in [old.id, delivered.id] {
            age(&db, id, 30);
        }
        let expired = db.with_conn(expire_stale_messages).unwrap();
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].id, old.id);
        let notes = thread_notes(&db, &task);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].contains("hs-a") && notes[0].contains("hs-b") && notes[0].contains("expired"),
            "{notes:?}"
        );
        assert!(
            db.with_conn(expire_stale_messages).unwrap().is_empty(),
            "once"
        );
        let _ = fresh;
        assert_eq!(thread_notes(&db, &task).len(), 1);
    }

    #[test]
    fn a_message_left_for_a_session_that_ended_is_reported_once_and_stays_deliverable() {
        let (db, task) = setup();
        db.with_conn(|c| add_message(c, &task, "hs-a", "hs-b", "too late", None))
            .unwrap();
        db.with_conn(|c| add_message(c, &task, "hs-a", "hs-c", "for another", None))
            .unwrap();
        let told = db
            .with_conn(|c| note_undelivered_at_end(c, "hs-b"))
            .unwrap();
        assert_eq!(told.len(), 1);
        let notes = thread_notes(&db, &task);
        assert!(
            notes[0].contains("hs-b") && notes[0].contains("ended before"),
            "{notes:?}"
        );
        assert!(
            db.with_conn(|c| note_undelivered_at_end(c, "hs-b"))
                .unwrap()
                .is_empty(),
            "told once"
        );
        assert_eq!(thread_notes(&db, &task).len(), 1);
        // A resumed session still gets it.
        assert_eq!(
            db.with_conn(|c| claim_next_message(c, "hs-b"))
                .unwrap()
                .unwrap()
                .body,
            "too late"
        );
    }

    #[test]
    fn the_migration_adds_the_column_and_leaves_every_old_row_deliverable() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE task_comments (id INTEGER PRIMARY KEY, body TEXT, delivered_at TEXT);
             INSERT INTO task_comments (body) VALUES ('written before');",
        )
        .unwrap();
        let migration = include_str!("../../sql/169_message_deliver_after.sql");
        c.execute_batch(migration).unwrap();
        let (body, after): (String, Option<String>) = c
            .query_row("SELECT body, deliver_after FROM task_comments", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((body.as_str(), after), ("written before", None));
    }
}
