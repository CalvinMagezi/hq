//! The quiet-time tidy-up, as a record the owner can read and a budget the server keeps
//! (`sql/192_topic_tidy_log.sql`).
//!
//! While the owner is away HQ sorts loose chat into topics and folds quiet stretches
//! (`auto_fold`, the classifier). Three things need remembering between passes:
//!
//! * how many model calls were made in the last 24 hours, so the classifier and the summary
//!   writer stop at a cap whatever else happens ([`calls_since`]);
//! * what was done, so that the owner's next look shows one plain line ("Tidied 14 messages into
//!   3 topics") instead of a chat that quietly changed ([`post_notice`]);
//! * the numbers behind the scorecard line ([`week`]).
//!
//! Nothing here reads or moves a message. A notice is an owner-facing chat line no model reads
//! (`chat::NOTICE_KEY`), and Undo stays where it always was: on each topic's card.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, params};

/// What a log row records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One call to the sorting model (counted whether it worked or not).
    ClassifyCall,
    /// One call to the summary model.
    SummaryCall,
    /// Loose messages folded into a topic HQ made.
    New,
    /// A quiet stretch folded by the idle job.
    Folded,
    /// Loose messages put under one of the owner's topics (not yet folded out of view).
    Filed,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::ClassifyCall => "classify_call",
            Self::SummaryCall => "summary_call",
            Self::New => "new",
            Self::Folded => "folded",
            Self::Filed => "filed",
        }
    }
}

/// Writes one row.
pub fn record(
    conn: &Connection,
    thread_id: &str,
    kind: Kind,
    messages: usize,
    topics: usize,
    events: &[i64],
) -> Result<()> {
    conn.execute(
        "INSERT INTO topic_tidy_log (thread_id, at, kind, messages, topics, events)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            thread_id,
            Utc::now().to_rfc3339(),
            kind.as_str(),
            messages as i64,
            topics as i64,
            serde_json::to_string(events)?
        ],
    )?;
    Ok(())
}

/// Model calls of one kind made in the 24 hours before `now`.
pub fn calls_since(
    conn: &Connection,
    thread_id: &str,
    kind: Kind,
    now: DateTime<Utc>,
) -> Result<u32> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM topic_tidy_log WHERE thread_id = ?1 AND kind = ?2 AND at > ?3",
        params![
            thread_id,
            kind.as_str(),
            (now - Duration::hours(24)).to_rfc3339()
        ],
        |r| r.get(0),
    )?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

/// How many more calls of this kind the cap allows right now.
pub fn calls_left(
    conn: &Connection,
    thread_id: &str,
    kind: Kind,
    cap: u32,
    now: DateTime<Utc>,
) -> Result<u32> {
    Ok(cap.saturating_sub(calls_since(conn, thread_id, kind, now)?))
}

/// The `notice.kind` of the tidy-up line.
pub const NOTICE_KIND: &str = "tidy";

/// What the owner is told: messages that went behind a card since the last notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub messages: usize,
    pub topics: usize,
    pub events: Vec<i64>,
    /// When the newest counted row was written.
    pub latest_at: String,
    last_id: i64,
}

/// The work done since the last notice, or `None` when nothing went behind a card.
pub fn unannounced(conn: &Connection, thread_id: &str) -> Result<Option<Summary>> {
    let mut stmt = conn.prepare(
        "SELECT id, messages, topics, events, at FROM topic_tidy_log
          WHERE thread_id = ?1 AND kind IN ('new', 'folded') AND noticed_at IS NULL
          ORDER BY id",
    )?;
    let rows = stmt.query_map(params![thread_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut sum = Summary {
        messages: 0,
        topics: 0,
        events: Vec::new(),
        latest_at: String::new(),
        last_id: 0,
    };
    for row in rows {
        let (id, messages, topics, events, at) = row?;
        sum.latest_at = at;
        sum.messages += usize::try_from(messages).unwrap_or(0);
        sum.topics += usize::try_from(topics).unwrap_or(0);
        sum.events
            .extend(serde_json::from_str::<Vec<i64>>(&events).unwrap_or_default());
        sum.last_id = id;
    }
    Ok((sum.last_id > 0 && sum.messages > 0).then_some(sum))
}

/// The sentence the owner reads.
pub fn notice_text(messages: usize, topics: usize) -> String {
    let m = if messages == 1 {
        "1 message".to_string()
    } else {
        format!("{messages} messages")
    };
    let t = if topics == 1 {
        "1 topic".to_string()
    } else {
        format!("{topics} topics")
    };
    format!("Tidied {m} into {t} while you were away. Each topic card has Undo.")
}

/// How long the tidy-up must have been still before its line is posted, so a night of batches
/// makes one line, not one per batch.
pub const SETTLE: Duration = Duration::minutes(10);

/// [`post_notice`], once the work has stopped for [`SETTLE`] or the owner has come back
/// (`looking`): the line must be there when they open the chat.
pub fn post_notice_if_ready(
    conn: &Connection,
    thread_id: &str,
    now: DateTime<Utc>,
    looking: bool,
) -> Result<Option<String>> {
    let Some(sum) = unannounced(conn, thread_id)? else {
        return Ok(None);
    };
    let quiet = DateTime::parse_from_rfc3339(&sum.latest_at)
        .map(|t| now - t.with_timezone(&Utc) >= SETTLE)
        .unwrap_or(true);
    if !(quiet || looking) {
        return Ok(None);
    }
    post_notice(conn, thread_id)
}

/// Posts the one line and marks the rows counted. Returns what it said, if it posted.
///
/// A row that holds nothing the owner would notice (`filed` only) never posts. The line carries
/// `meta.tidy` (`messages`, `topics`, `undo_events`) for a client that wants to draw it better;
/// clients that know nothing of it show the sentence.
pub fn post_notice(conn: &Connection, thread_id: &str) -> Result<Option<String>> {
    let Some(sum) = unannounced(conn, thread_id)? else {
        return Ok(None);
    };
    let text = notice_text(sum.messages, sum.topics);
    let meta = serde_json::json!({
        crate::chat::NOTICE_KEY: {"kind": NOTICE_KIND, "subject": format!("t{}", sum.last_id)},
        "tidy": {"messages": sum.messages, "topics": sum.topics, "undo_events": sum.events},
    });
    crate::chat::add_message_with_meta(conn, thread_id, "assistant", &text, Some(&meta))?;
    conn.execute(
        "UPDATE topic_tidy_log SET noticed_at = ?2
          WHERE thread_id = ?1 AND kind IN ('new', 'folded') AND noticed_at IS NULL AND id <= ?3",
        params![thread_id, Utc::now().to_rfc3339(), sum.last_id],
    )?;
    Ok(Some(text))
}

/// A week of it, for the scorecard.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Week {
    pub messages: usize,
    pub topics: usize,
    pub filed: usize,
    pub classify_calls: usize,
    pub summary_calls: usize,
    /// The most sorting calls on any one calendar day (UTC) of the week.
    pub busiest_day_calls: usize,
}

/// Totals for the seven days before `now`.
pub fn week(conn: &Connection, now: DateTime<Utc>) -> Result<Week> {
    let since = (now - Duration::days(7)).to_rfc3339();
    let mut stmt = conn.prepare(
        "SELECT kind, COALESCE(SUM(messages), 0), COALESCE(SUM(topics), 0), COUNT(*)
           FROM topic_tidy_log WHERE at > ?1 GROUP BY kind",
    )?;
    let mut w = Week::default();
    let rows = stmt.query_map(params![since], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    for row in rows {
        let (kind, messages, topics, rows) = row?;
        let (messages, topics, rows) = (messages as usize, topics as usize, rows as usize);
        match kind.as_str() {
            "new" | "folded" => {
                w.messages += messages;
                w.topics += topics;
            }
            "filed" => w.filed += messages,
            "classify_call" => w.classify_calls = rows,
            "summary_call" => w.summary_calls = rows,
            _ => {}
        }
    }
    w.busiest_day_calls = conn.query_row(
        "SELECT COALESCE(MAX(n), 0) FROM (
           SELECT COUNT(*) AS n FROM topic_tidy_log
            WHERE kind = 'classify_call' AND at > ?1 GROUP BY substr(at, 1, 10))",
        params![since],
        |r| r.get::<_, i64>(0),
    )? as usize;
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::super::testkit::migrated;
    use super::*;

    #[test]
    fn calls_are_counted_per_kind_over_a_rolling_day() {
        let conn = migrated();
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        let now = Utc::now();
        for _ in 0..3 {
            record(&conn, &thread, Kind::ClassifyCall, 0, 0, &[]).unwrap();
        }
        record(&conn, &thread, Kind::SummaryCall, 0, 0, &[]).unwrap();
        conn.execute(
            "INSERT INTO topic_tidy_log (thread_id, at, kind) VALUES (?1, ?2, 'classify_call')",
            params![thread, (now - Duration::hours(25)).to_rfc3339()],
        )
        .unwrap();
        assert_eq!(
            calls_since(&conn, &thread, Kind::ClassifyCall, now).unwrap(),
            3
        );
        assert_eq!(
            calls_left(&conn, &thread, Kind::ClassifyCall, 5, now).unwrap(),
            2
        );
        assert_eq!(
            calls_left(&conn, &thread, Kind::ClassifyCall, 2, now).unwrap(),
            0
        );
        assert_eq!(
            calls_left(&conn, &thread, Kind::SummaryCall, 24, now).unwrap(),
            23
        );
    }

    #[test]
    fn one_notice_counts_everything_since_the_last_and_only_once() {
        let conn = migrated();
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        assert_eq!(post_notice(&conn, &thread).unwrap(), None);
        record(&conn, &thread, Kind::Filed, 4, 1, &[]).unwrap();
        assert_eq!(
            post_notice(&conn, &thread).unwrap(),
            None,
            "filing alone says nothing"
        );
        record(&conn, &thread, Kind::New, 6, 1, &[11]).unwrap();
        record(&conn, &thread, Kind::Folded, 8, 2, &[12, 13]).unwrap();
        let said = post_notice(&conn, &thread).unwrap().unwrap();
        assert_eq!(
            said,
            "Tidied 14 messages into 3 topics while you were away. Each topic card has Undo."
        );
        let last = crate::chat::get_messages_page(&conn, &thread, 1, None)
            .unwrap()
            .remove(0);
        assert!(last.is_notice());
        let meta = last.meta.unwrap();
        assert_eq!(meta["tidy"]["undo_events"], serde_json::json!([11, 12, 13]));
        assert_eq!(post_notice(&conn, &thread).unwrap(), None, "counted once");
        record(&conn, &thread, Kind::New, 6, 1, &[20]).unwrap();
        let now = Utc::now();
        assert_eq!(
            post_notice_if_ready(&conn, &thread, now, false).unwrap(),
            None,
            "still working"
        );
        assert!(
            post_notice_if_ready(&conn, &thread, now, true)
                .unwrap()
                .is_some(),
            "owner is back"
        );
        record(&conn, &thread, Kind::New, 6, 1, &[21]).unwrap();
        let later = now + Duration::minutes(11);
        assert!(
            post_notice_if_ready(&conn, &thread, later, false)
                .unwrap()
                .is_some()
        );
        record(&conn, &thread, Kind::Folded, 3, 1, &[14]).unwrap();
        assert_eq!(
            post_notice(&conn, &thread).unwrap().as_deref(),
            Some("Tidied 3 messages into 1 topic while you were away. Each topic card has Undo.")
        );
        let w = week(&conn, Utc::now()).unwrap();
        assert_eq!((w.messages, w.topics, w.filed), (29, 6, 4));
    }
}
