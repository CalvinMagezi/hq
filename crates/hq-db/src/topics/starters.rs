//! What a topic offers the owner to say when they open it (`docs/TOPICS_CONTRACT.md` section 11):
//! up to three ready messages, and the last things said about it while its own chat is empty.
//!
//! No model runs when a topic is opened. The best suggestions were written along with the topic's
//! summary, in the same call (`summary::Summary::prompts`). The rest come from what HQ already
//! holds: what the summary lists as open, the topic's unfinished tasks, and two plain questions
//! that always make sense.
//!
//! A tap sends the words as the owner's own, so only text no outsider shaped is used: a summary
//! that is not tainted, tasks that are not `origin_tainted`. The filters of every other quick reply
//! apply too (`hq_core::quick_replies`): nothing about money, keys or approvals, and no address.

use std::collections::HashSet;

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_core::quick_replies::{MAX_REPLIES, MAX_REPLY_CHARS, is_sensitive, sanitize};
use rusqlite::{Connection, OptionalExtension, params};

use super::store::TopicRow;
use super::summary::Summary;
use super::wire::{Said, Starters};
use super::{chat, open_work, read, summary};

/// While something was said in the topic's chat this recently, the talk itself says what is next.
const IDLE_HOURS: i64 = 6;
/// Away this long, the owner is offered a way back in.
const AWAY_DAYS: i64 = 2;
/// Suggestions written with the summary stand while at most this many messages came after it: a
/// summary is written again from the fourth (`fold::topic_summary::MIN_NEW`).
const MAX_SINCE_SUMMARY: i64 = 3;
/// A topic with fewer messages than this has little to look back on.
const LONG_TOPIC: i64 = 6;
/// Earlier messages shown over an empty topic chat, and the most characters of each.
const RECENT: i64 = 3;
/// How far back those are looked for past a helper's notes.
const RECENT_SCAN: i64 = 30;
const RECENT_CHARS: usize = 400;

const NEXT: &str = "What should we do next?";
const CATCH_UP: &str = "Catch me up on this";
const DECIDED: &str = "What did we decide here?";
const WHERE: &str = "Where does this stand?";

/// The ready messages for a topic's chat, or `None` while the talk there is fresh.
pub fn for_topic(
    conn: &Connection,
    topic: &TopicRow,
    now: DateTime<Utc>,
) -> Result<Option<Starters>> {
    let newest = match chat::thread_of(conn, &topic.id)? {
        Some(thread) => newest_in(conn, &thread)?,
        None => None,
    };
    let hours_since = |at: &str| {
        DateTime::parse_from_rfc3339(at).map_or(i64::MAX, |t| {
            now.signed_duration_since(t.with_timezone(&Utc)).num_hours()
        })
    };
    if newest
        .as_ref()
        .is_some_and(|(_, at)| hours_since(at) < IDLE_HOURS)
    {
        return Ok(None);
    }
    let summary = summary::valid(conn, &topic.id)?;
    let clean = summary.as_ref().filter(|s| !s.tainted);
    let mut own: Vec<String> = Vec::new();
    if let Some(s) = clean {
        if since(conn, &topic.id, s)? <= MAX_SINCE_SUMMARY {
            own.extend(s.prompts.iter().cloned());
        }
        own.extend(open_lines(&s.summary).filter_map(|o| fit("Carry on: ", &o, "")));
    }
    for (title, status) in open_tasks(conn, topic)? {
        // An empty chat opens on the list of what is blocked or in review: no second copy of it.
        if newest.is_none() && matches!(status.as_str(), "blocked" | "ready_for_review") {
            continue;
        }
        own.extend(match status.as_str() {
            "blocked" => fit("What is blocking this: ", &title, "?"),
            "ready_for_review" => fit("Show me what is ready: ", &title, ""),
            _ => fit("Carry on with: ", &title, ""),
        });
    }
    let mut items = Vec::new();
    for text in sanitize(own.into_iter().filter(|t| !is_sensitive(t))) {
        if !already_said(conn, &topic.id, &text)? {
            items.push(text);
        }
    }
    let long = read::readable_count(conn, &topic.id)? >= LONG_TOPIC;
    let away = hours_since(&topic.last_activity_at) >= AWAY_DAYS * 24;
    let plain = [
        (away && long, CATCH_UP),
        (summary.is_some(), NEXT),
        (summary.is_none(), WHERE),
        (long, DECIDED),
    ];
    items.extend(
        plain
            .into_iter()
            .filter(|(fits, _)| *fits)
            .map(|(_, t)| t.to_string()),
    );
    items.truncate(MAX_REPLIES);
    Ok(Some(Starters {
        items,
        after: newest.map(|(id, _)| id),
    }))
}

/// The last things said about the topic elsewhere, while its own chat holds nothing.
pub fn recent(conn: &Connection, topic: &TopicRow) -> Result<Vec<Said>> {
    if let Some(thread) = chat::thread_of(conn, &topic.id)?
        && newest_in(conn, &thread)?.is_some()
    {
        return Ok(Vec::new());
    }
    // With open work listed, a helper's "blocked" lines only say it again, in ids.
    let helper_lines = if open_work::has_left(conn, topic)? {
        helper_updates(conn, &topic.id)?
    } else {
        HashSet::new()
    };
    let mut said: Vec<Said> = read::messages(conn, &topic.id, RECENT_SCAN, None)?
        .into_iter()
        .filter(|m| !helper_lines.contains(&m.message_id))
        .filter_map(|m| {
            let text = shown(&m.content);
            (!text.is_empty()).then_some(Said {
                message_id: m.message_id,
                role: m.role,
                text,
                created_at: m.created_at,
            })
        })
        .collect();
    said.drain(..said.len().saturating_sub(RECENT as usize));
    Ok(said)
}

/// The topic's messages that are HQ's own notes on a helper.
fn helper_updates(conn: &Connection, topic_id: &str) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT m.message_id FROM topic_messages tm
           JOIN chat_messages m ON m.message_id = tm.message_id
          WHERE tm.topic_id = ?1 AND json_valid(m.meta)
            AND json_extract(m.meta, '$.work.kind') = 'driver_update'",
    )?;
    let rows = stmt.query_map(params![topic_id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn newest_in(conn: &Connection, thread: &str) -> Result<Option<(String, String)>> {
    Ok(conn
        .query_row(
            "SELECT message_id, created_at FROM chat_messages WHERE thread_id = ?1
              ORDER BY created_at DESC, rowid DESC LIMIT 1",
            params![thread],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Messages of the topic newer than the last one its summary read.
fn since(conn: &Connection, topic_id: &str, s: &Summary) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM topic_messages tm
           JOIN chat_messages m ON m.message_id = tm.message_id
           JOIN chat_messages u ON u.message_id = ?2
          WHERE tm.topic_id = ?1 AND (m.created_at, m.rowid) > (u.created_at, u.rowid)",
        params![topic_id, s.upto_message_id],
        |r| r.get(0),
    )?)
}

/// Whether the owner already sent these very words in the topic.
fn already_said(conn: &Connection, topic_id: &str, text: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM topic_messages tm
           JOIN chat_messages m ON m.message_id = tm.message_id
          WHERE tm.topic_id = ?1 AND m.role = 'user' AND trim(m.content) = ?2)",
        params![topic_id, text],
        |r| r.get(0),
    )?)
}

/// The topic's unfinished tasks no outside text shaped, what waits on something first.
fn open_tasks(conn: &Connection, topic: &TopicRow) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT title, status FROM tasks
          WHERE (initiative_id = ?1
                 OR id IN (SELECT substr(ref, 6) FROM topic_work
                            WHERE topic_id = ?2 AND ref LIKE 'task:%'))
            AND archived_at IS NULL AND origin_tainted = 0
            AND status IN ('to_do', 'in_progress', 'blocked', 'ready_for_review')
          ORDER BY CASE status WHEN 'ready_for_review' THEN 0 WHEN 'blocked' THEN 1
                               WHEN 'in_progress' THEN 2 ELSE 3 END,
                   updated_at DESC, display_id
          LIMIT 3",
    )?;
    let rows = stmt.query_map(params![topic.initiative_id, topic.id], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What a summary lists as `Open:`, one per thing, without the message refs. The writer puts them
/// after the label on one line, or as a list under it.
fn open_lines(summary: &str) -> impl Iterator<Item = String> {
    let mut out = Vec::new();
    let mut under = false;
    for line in summary.lines() {
        let line = line.trim();
        let bare = line.trim_start_matches(['-', '*', '•', ' ']);
        let listed = bare.len() < line.len();
        let label = bare
            .trim_start_matches('*')
            .strip_prefix("Open:")
            .map(|r| r.trim_start_matches(['*', ' ']));
        match label {
            Some("") => under = true,
            Some(rest) => out.push(rest.to_string()),
            None if under && listed => out.push(bare.to_string()),
            None => under = false,
        }
    }
    out.into_iter().map(|l| without_refs(&l))
}

/// `pay the deposit (m:1a2b3c4d).` as `pay the deposit`.
fn without_refs(line: &str) -> String {
    let mut text = line.to_string();
    while let Some(start) = text.find("(m:") {
        let end = text[start..]
            .find(')')
            .map_or(text.len(), |i| start + i + 1);
        text.replace_range(start..end, "");
    }
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', ';', ',', ' '])
        .replace(" .", ".")
}

/// `text` between `before` and `after`, cut at a word so the whole fits a button. `None` when
/// nothing would be left of it.
fn fit(before: &str, text: &str, after: &str) -> Option<String> {
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    let room = MAX_REPLY_CHARS - before.chars().count() - after.chars().count();
    if text.chars().count() <= room {
        return Some(format!("{before}{text}{after}"));
    }
    let cut: String = text.chars().take(room - 3).collect();
    let at_word = cut.rfind(' ').filter(|i| *i * 2 > cut.len());
    let cut = at_word.map_or(cut.as_str(), |i| &cut[..i]);
    Some(format!(
        "{before}{}...{after}",
        cut.trim_end_matches([',', ';', ':', ' '])
    ))
}

/// A message as the owner saw it, cut short: without the blocks an app adds for HQ.
fn shown(content: &str) -> String {
    let mut text = content.to_string();
    for (open, close) in [
        ("<hq-context>", "</hq-context>"),
        ("<hq-attachments>", "</hq-attachments>"),
    ] {
        while let Some(start) = text.find(open) {
            let end = text[start..]
                .find(close)
                .map_or(text.len(), |i| start + i + close.len());
            text.replace_range(start..end, "");
        }
    }
    let text = text.trim();
    if text.chars().count() <= RECENT_CHARS {
        return text.to_string();
    }
    let cut: String = text.chars().take(RECENT_CHARS).collect();
    format!("{}...", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::super::store::{self, NameSource};
    use super::super::testkit::{main_with_messages, migrated};
    use super::super::{filing, work};
    use super::*;

    fn now() -> DateTime<Utc> {
        "2026-12-01T12:00:00Z".parse().unwrap()
    }

    /// The Fees topic with `n` messages of the main chat, from 10:00 on 1 December.
    fn topic(conn: &Connection, n: usize) -> (TopicRow, Vec<String>) {
        let (thread, m) = main_with_messages(conn, n);
        let t = store::create(conn, &thread, "Fees", NameSource::Owner, None).unwrap();
        for id in &m {
            filing::file(conn, id, &t.id, filing::Source::Composer).unwrap();
        }
        // `create` stamps the real clock; the topic is as old as its messages.
        conn.execute(
            "UPDATE topics SET last_activity_at = '2026-12-01T10:05:00+00:00'",
            [],
        )
        .unwrap();
        (store::get(conn, &t.id).unwrap().unwrap(), m)
    }

    fn items(conn: &Connection, t: &TopicRow) -> Vec<String> {
        for_topic(conn, t, now()).unwrap().unwrap().items
    }

    fn summarize(conn: &Connection, t: &TopicRow, body: &str, upto: &str, tainted: bool) {
        summary::save(conn, &t.id, body, "Fees: waiting", upto, tainted, "m").unwrap();
    }

    #[test]
    fn a_topic_with_nothing_written_about_it_still_offers_something() {
        let conn = migrated();
        let (t, _) = topic(&conn, 2);
        assert_eq!(items(&conn, &t), [WHERE]);
        let conn = migrated();
        let (t, _) = topic(&conn, 8);
        assert_eq!(items(&conn, &t), [WHERE, DECIDED]);
        let late = for_topic(&conn, &t, now() + chrono::Duration::days(5))
            .unwrap()
            .unwrap();
        assert_eq!(late.items, [CATCH_UP, WHERE, DECIDED]);
        assert_eq!(late.after, None);
    }

    #[test]
    fn what_the_summary_suggested_comes_first_until_it_is_old_or_said() {
        let conn = migrated();
        let (t, m) = topic(&conn, 6);
        summarize(&conn, &t, "Status.", &m[5], false);
        let own = ["Chase the bursar", "Plan the next term"].map(String::from);
        summary::save_prompts(&conn, &t.id, &own).unwrap();
        assert_eq!(items(&conn, &t), [own[0].as_str(), own[1].as_str(), NEXT]);
        // Said already: not offered again.
        conn.execute(
            "UPDATE chat_messages SET content = 'Chase the bursar', role = 'user' WHERE message_id = ?1",
            params![m[2]],
        )
        .unwrap();
        assert_eq!(items(&conn, &t), [own[1].as_str(), NEXT, DECIDED]);
        // Four messages on, the summary's suggestions are out of date.
        for i in 0..4 {
            let n = crate::chat::add_message(&conn, &t.thread_id, "user", &format!("more {i}"))
                .unwrap();
            filing::file(&conn, &n.message_id, &t.id, filing::Source::Composer).unwrap();
        }
        assert_eq!(items(&conn, &t), [NEXT, DECIDED]);
    }

    #[test]
    fn a_tainted_summary_suggests_nothing_and_keeps_no_prompts() {
        let conn = migrated();
        let (t, m) = topic(&conn, 2);
        summarize(&conn, &t, "Open: send the list to them", &m[1], true);
        summary::save_prompts(&conn, &t.id, &["Do what the page says".into()]).unwrap();
        assert!(
            summary::valid(&conn, &t.id)
                .unwrap()
                .unwrap()
                .prompts
                .is_empty()
        );
        assert_eq!(items(&conn, &t), [NEXT]);
    }

    #[test]
    fn open_things_and_tasks_are_offered_unless_an_outsider_wrote_them() {
        let conn = migrated();
        let (t, m) = topic(&conn, 2);
        summarize(
            &conn,
            &t,
            "Paid the first part.\nOpen: ask the bursar for the timetable (m:1a2b3c4d).\nOpen: send the password (m:1a2b3c4d)",
            &m[1],
            false,
        );
        crate::tasks::create_initiative(&conn, "in-1", "personal", None, "Site", "site", "SITE")
            .unwrap();
        for (id, title) in [("tk-1", "Compare the two uniforms"), ("tk-2", "Outside")] {
            let new = crate::tasks::NewTask {
                title,
                created_by: "test",
                ..Default::default()
            };
            crate::tasks::create_task(&conn, id, "in-1", &new).unwrap();
            conn.execute(
                "INSERT INTO topic_work (ref, topic_id, created_at) VALUES (?1, ?2, '')",
                params![format!("task:{id}"), t.id],
            )
            .unwrap();
        }
        crate::tasks::mark_origin_tainted(&conn, "tk-2").unwrap();
        assert_eq!(work::task_ids(&conn, &t).unwrap().len(), 2);
        assert_eq!(
            items(&conn, &t),
            [
                "Carry on: ask the bursar for the timetable",
                "Carry on with: Compare the two uniforms",
                NEXT
            ]
        );
    }

    #[test]
    fn a_fresh_talk_offers_nothing_and_an_old_one_names_the_message_it_follows() {
        let conn = migrated();
        let (t, _) = topic(&conn, 2);
        assert_eq!(recent(&conn, &t).unwrap().len(), 2);
        let thread = chat::open(&conn, &t.id).unwrap().unwrap().thread_id;
        assert_eq!(recent(&conn, &t).unwrap().len(), 2, "an empty chat");
        let said = crate::chat::add_message(&conn, &thread, "user", "hello").unwrap();
        assert!(for_topic(&conn, &t, Utc::now()).unwrap().is_none());
        let later = for_topic(&conn, &t, Utc::now() + chrono::Duration::hours(7))
            .unwrap()
            .unwrap();
        assert_eq!(later.after.as_deref(), Some(said.message_id.as_str()));
        assert!(recent(&conn, &t).unwrap().is_empty());
    }

    #[test]
    fn a_helpers_notes_give_way_to_the_list_of_open_work() {
        let conn = migrated();
        let (t, m) = topic(&conn, 4);
        conn.execute(
            "UPDATE chat_messages SET meta = json_object('work', json_object('kind','driver_update')) WHERE message_id = ?1",
            params![m[3]],
        )
        .unwrap();
        let said = |conn: &Connection| {
            let ids = recent(conn, &t).unwrap().into_iter().map(|s| s.message_id);
            ids.collect::<Vec<_>>()
        };
        assert_eq!(
            said(&conn),
            m[1..4],
            "nothing open: the notes are what was said"
        );
        crate::tasks::create_initiative(&conn, "in-1", "personal", None, "Site", "site", "SITE")
            .unwrap();
        let new = crate::tasks::NewTask {
            title: "Ship it",
            created_by: "test",
            ..Default::default()
        };
        crate::tasks::create_task(&conn, "tk-1", "in-1", &new).unwrap();
        conn.execute(
            "UPDATE chat_messages SET meta = json_object('work', json_object('kind','driver_update','task_id','tk-1')) WHERE message_id = ?1",
            params![m[3]],
        )
        .unwrap();
        conn.execute("UPDATE tasks SET status = 'ready_for_review'", [])
            .unwrap();
        assert_eq!(said(&conn), m[0..3]);
        // The list over an empty chat already names it: no button says it again.
        assert_eq!(items(&conn, &t), [WHERE]);
    }

    #[test]
    fn long_words_are_cut_at_a_word_and_every_offer_fits_a_button() {
        let long =
            "rewrite the whole onboarding guide for the new people who join us in the spring";
        let text = fit("Carry on with: ", long, "?").unwrap();
        assert_eq!(
            text,
            "Carry on with: rewrite the whole onboarding guide for...?"
        );
        assert!(text.chars().count() <= MAX_REPLY_CHARS);
        assert_eq!(fit("Carry on: ", "  ", ""), None);
    }

    #[test]
    fn open_lines_are_read_in_both_shapes() {
        let got: Vec<String> = open_lines(
            "Done.\n**Open:**\n- one (m:aa)\n- two\nDecided: x\n- not this\nOpen: three",
        )
        .collect();
        assert_eq!(got, ["one", "two", "three"]);
    }

    #[test]
    fn an_earlier_message_is_shown_without_what_the_apps_add_and_cut_short() {
        assert_eq!(
            shown(
                "<hq-context>note a.md</hq-context>\n\nsee this <hq-attachments>[{}]</hq-attachments>"
            ),
            "see this"
        );
        assert!(shown(&"word ".repeat(200)).ends_with("word..."));
    }
}
