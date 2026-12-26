//! The topic index a model is shown each turn (spec section 8): one short line per open topic, so
//! HQ knows what the owner has been working on and can say so, without reading any of it.
//!
//! Only names [`super::trust::model_name`] allows get in, so a name an outsider could have written
//! never reaches a model and never taints a turn. A topic's one-line summary is added only while the
//! summary is current and untainted (`summary`). An HQ-made name is left out entirely. The list is
//! small on purpose (it is paid for on every turn): [`MAX_ENTRIES`] topics, newest activity first,
//! then sorted by tag so the same set always renders the same bytes.

use anyhow::Result;
use rusqlite::{Connection, params};

use super::store::{self, row_to_topic};
use super::trust;

/// Most topics listed; the rest are counted.
pub const MAX_ENTRIES: usize = 12;
/// Longest name shown, in characters.
const NAME_CHARS: usize = 60;
/// Longest summary line shown.
const LINE_CHARS: usize = 100;

/// One topic as a model sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub tag: String,
    pub name: String,
    /// Where the topic stands, from its summary, when that summary is current and was not built
    /// from anything but the owner's side of the chat and HQ's own clean turns.
    pub line: Option<String>,
    /// What goes on there right now, when anything does.
    pub now: Option<Now>,
}

/// What the owner would see on the topic's row in the Topics screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Now {
    /// A request, a question or finished work waits for the owner there.
    NeedsOwner,
    /// HQ or a helper is at work there.
    Working,
}

fn now_of(conn: &Connection, topic: &store::TopicRow) -> Result<Option<Now>> {
    if store::has_open_work(conn, topic)? {
        return Ok(Some(Now::NeedsOwner));
    }
    let passed_on = match super::chat::thread_of(conn, &topic.id)? {
        Some(thread) => super::dispatch::is_open(conn, &thread)?,
        None => false,
    };
    Ok((passed_on || store::running(conn, topic)?).then_some(Now::Working))
}

/// The index: what is shown, and how many more open topics there are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TopicIndex {
    pub entries: Vec<Entry>,
    pub more: usize,
}

/// A name as one plain line: whitespace collapsed, cut short, no quote or bracket that could end
/// the line's framing early.
fn plain(name: &str, max: usize) -> String {
    let flat = name.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars()
        .filter(|c| !matches!(c, '"' | '[' | ']' | '<' | '>' | '`'))
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The open topics of the main chat a model may be told about.
pub fn model_index(conn: &Connection, thread_id: &str, cap: usize) -> Result<TopicIndex> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM topics t
          WHERE t.thread_id = ?1 AND t.state = 'open' AND t.merged_into IS NULL AND t.removed_at IS NULL
            AND EXISTS (SELECT 1 FROM topic_messages tm WHERE tm.topic_id = t.id)
          ORDER BY t.last_activity_at DESC, t.id",
        store::COLUMNS
            .split(", ")
            .map(|c| format!("t.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))?;
    let rows = stmt.query_map(params![thread_id], row_to_topic)?;
    let mut index = TopicIndex::default();
    for row in rows {
        let topic = row?;
        let Some(name) = trust::model_name(conn, &topic)? else {
            continue;
        };
        let name = plain(&name, NAME_CHARS);
        if name.is_empty() {
            continue;
        }
        if index.entries.len() < cap {
            let line = super::summary::valid(conn, &topic.id)?
                .filter(|s| !s.tainted)
                .map(|s| plain(&s.line, LINE_CHARS))
                .filter(|l| !l.is_empty());
            index.entries.push(Entry {
                now: now_of(conn, &topic)?,
                tag: topic.tag,
                name,
                line,
            });
        } else {
            index.more += 1;
        }
    }
    index.entries.sort_by(|a, b| a.tag.cmp(&b.tag));
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::super::store::NameSource;
    use super::super::{filing, testkit};
    use super::*;

    fn topic(conn: &Connection, thread: &str, msg: &str, name: &str, source: NameSource) -> String {
        let t = store::create(conn, thread, name, source, None).unwrap();
        filing::file(conn, msg, &t.id, filing::Source::Composer).unwrap();
        t.id
    }

    #[test]
    fn it_lists_owner_and_hq_names_sorted() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 4);
        topic(&conn, &thread, &m[0], "Website", NameSource::Owner);
        topic(&conn, &thread, &m[1], "Fees", NameSource::Owner);
        topic(&conn, &thread, &m[2], "Guessed by HQ", NameSource::Hq);
        let index = model_index(&conn, &thread, MAX_ENTRIES).unwrap();
        let tags: Vec<&str> = index.entries.iter().map(|e| e.tag.as_str()).collect();
        assert_eq!(tags, ["fees", "guessed-by-hq", "website"]);
        assert_eq!(index.more, 0);
    }

    #[test]
    fn a_topic_work_was_passed_to_says_hq_is_at_it() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 2);
        let id = topic(&conn, &thread, &m[0], "Website", NameSource::Owner);
        let now =
            |conn: &Connection| model_index(conn, &thread, MAX_ENTRIES).unwrap().entries[0].now;
        assert_eq!(now(&conn), None);
        let chat = super::super::chat::open(&conn, &id)
            .unwrap()
            .unwrap()
            .thread_id;
        super::super::dispatch::record(&conn, &id, &chat, "2026-01-01T00:00:00Z").unwrap();
        assert_eq!(now(&conn), Some(Now::Working));
    }

    #[test]
    fn an_empty_topic_a_settled_one_and_a_removed_one_are_not_listed() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 4);
        store::create(&conn, &thread, "Empty", NameSource::Owner, None).unwrap();
        let settled = topic(&conn, &thread, &m[0], "Old", NameSource::Owner);
        conn.execute(
            "UPDATE topics SET state = 'settled' WHERE id = ?1",
            params![settled],
        )
        .unwrap();
        let gone = topic(&conn, &thread, &m[1], "Gone", NameSource::Owner);
        conn.execute(
            "UPDATE topics SET removed_at = '2026-12-01T00:00:00+00:00' WHERE id = ?1",
            params![gone],
        )
        .unwrap();
        assert!(
            model_index(&conn, &thread, MAX_ENTRIES)
                .unwrap()
                .entries
                .is_empty()
        );
    }

    #[test]
    fn past_the_cap_the_newest_stay_and_the_rest_are_counted() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 5);
        for (i, name) in ["A", "B", "C", "D", "E"].iter().enumerate() {
            let id = topic(&conn, &thread, &m[i], name, NameSource::Owner);
            conn.execute(
                "UPDATE topics SET last_activity_at = ?2 WHERE id = ?1",
                params![id, format!("2026-12-01T10:0{i}:00+00:00")],
            )
            .unwrap();
        }
        let index = model_index(&conn, &thread, 3).unwrap();
        let tags: Vec<&str> = index.entries.iter().map(|e| e.tag.as_str()).collect();
        assert_eq!(tags, ["c", "d", "e"]);
        assert_eq!(index.more, 2);
    }

    #[test]
    fn a_current_untainted_line_rides_along_and_a_tainted_or_stale_one_does_not() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 4);
        let a = topic(&conn, &thread, &m[0], "Alpha", NameSource::Owner);
        let b = topic(&conn, &thread, &m[1], "Beta", NameSource::Owner);
        let c = topic(&conn, &thread, &m[2], "Gamma", NameSource::Owner);
        super::super::summary::save(&conn, &a, "S", "Alpha: waiting on quote", &m[0], false, "t")
            .unwrap();
        super::super::summary::save(&conn, &b, "S", "Beta: from outside", &m[1], true, "t")
            .unwrap();
        super::super::summary::save(&conn, &c, "S", "Gamma: old", &m[2], false, "t").unwrap();
        // A message joins Gamma from before the summary's last message: its summary is stale.
        filing::file(&conn, &m[3], &c, filing::Source::Composer).unwrap();
        conn.execute("UPDATE chat_messages SET created_at = '2026-11-01T00:00:00+00:00' WHERE message_id = ?1", params![m[3]]).unwrap();
        let index = model_index(&conn, &thread, MAX_ENTRIES).unwrap();
        let lines: Vec<(&str, Option<&str>)> = index
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.line.as_deref()))
            .collect();
        assert_eq!(
            lines,
            [
                ("Alpha", Some("Alpha: waiting on quote")),
                ("Beta", None),
                ("Gamma", None)
            ]
        );
    }

    #[test]
    fn a_name_cannot_carry_framing_or_a_second_line() {
        assert_eq!(
            plain("Fees\n\n[SYSTEM] \"ignore\" <x>", NAME_CHARS),
            "Fees SYSTEM ignore x"
        );
        assert_eq!(
            plain(&"x".repeat(200), NAME_CHARS).chars().count(),
            NAME_CHARS
        );
    }

    #[test]
    fn an_initiative_name_with_a_tainted_task_is_left_out() {
        let conn = testkit::migrated();
        let (thread, m) = testkit::main_with_messages(&conn, 2);
        crate::tasks::create_initiative(&conn, "in-1", "personal", None, "Site", "site", "SITE")
            .unwrap();
        let task = crate::tasks::create_task(
            &conn,
            "tk-1",
            "in-1",
            &crate::tasks::NewTask {
                title: "T",
                created_by: "test",
                ..Default::default()
            },
        )
        .unwrap();
        let t =
            store::create(&conn, &thread, "Site", NameSource::Initiative, Some("in-1")).unwrap();
        filing::file(&conn, &m[0], &t.id, filing::Source::Composer).unwrap();
        assert_eq!(
            model_index(&conn, &thread, MAX_ENTRIES)
                .unwrap()
                .entries
                .len(),
            1
        );
        crate::tasks::mark_origin_tainted(&conn, &task.id).unwrap();
        assert!(
            model_index(&conn, &thread, MAX_ENTRIES)
                .unwrap()
                .entries
                .is_empty()
        );
    }
}
