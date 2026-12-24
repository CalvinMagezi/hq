//! Topics in search (`docs/TOPICS_CONTRACT.md` section 8): the `topics` result group, and the
//! `#tag` and `topic=` filters. The words searched are matched against topic names and tags here;
//! the messages are matched by `chat_search`, which also counts the matches per topic.

use anyhow::Result;

use super::store::{self, TopicRow};
use super::wire::TopicHit;
use crate::chat::ChatMessage;
use crate::chat_search::MessageHit;
use crate::thread_folds;

/// Most topics one search returns.
pub const MAX_TOPIC_HITS: usize = 8;

/// A search typed as the owner meant it: `#tag` words pulled out, and the topic they name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    /// The words left to search for; may be empty (only a `#tag` was typed).
    pub text: String,
    /// The topic a `#tag` (or the `topic=` parameter) named, followed through renames and merges.
    pub topic: Option<TopicRow>,
    /// A `#tag` or `topic=` named no topic: the search has no results rather than ignoring it.
    pub unknown_topic: bool,
}

/// Splits `#tag` tokens from the words. The last `#tag` wins when there are several. A token that
/// merely starts with a hash and names no topic (`#1`, a colour) is left in the words, so ordinary
/// searches for such text still work; only an explicit `topic` can be unknown.
pub fn parse(
    conn: &rusqlite::Connection,
    query: &str,
    topic_param: Option<&str>,
) -> Result<Parsed> {
    let mut out = Parsed::default();
    let mut words = Vec::new();
    for word in query.split_whitespace() {
        if let Some(tag) = word.strip_prefix('#')
            && !tag.is_empty()
            && let Some(t) = store::resolve(conn, tag)?
        {
            out.topic = Some(t);
            continue;
        }
        words.push(word);
    }
    out.text = words.join(" ");
    if let Some(given) = topic_param.map(str::trim).filter(|g| !g.is_empty()) {
        match store::resolve(conn, given)? {
            Some(t) => out.topic = Some(t),
            None => out.unknown_topic = true,
        }
    }
    Ok(out)
}

/// The topics a search found: those holding matching messages (`counts`, from
/// `chat_search::topic_match_counts`) and those whose name or tag holds every word typed.
pub fn find(
    conn: &rusqlite::Connection,
    text: &str,
    counts: &[(String, i64)],
) -> Result<Vec<TopicHit>> {
    let terms = crate::chat_snippet::terms(text);
    let mut hits: Vec<TopicHit> = Vec::new();
    let mut add = |row: TopicRow, match_count: i64, conn: &rusqlite::Connection| -> Result<()> {
        if hits.iter().any(|h| h.topic.id == row.id) {
            return Ok(());
        }
        hits.push(TopicHit {
            topic: row.as_ref(),
            state: row.state,
            message_count: store::message_count(conn, &row.id)?,
            match_count,
            last_activity_at: row.last_activity_at.clone(),
            settled_at: row.settled_at.clone(),
        });
        Ok(())
    };
    for (id, n) in counts {
        if let Some(row) = store::resolve(conn, id)? {
            add(row, *n, conn)?;
        }
    }
    if !terms.is_empty() {
        for row in store::list(conn, None, None, 500)? {
            let hay = format!("{} {}", row.name.to_lowercase(), row.tag);
            if terms.iter().all(|t| hay.contains(t.as_str())) {
                add(row, 0, conn)?;
            }
        }
    }
    hits.sort_by(|a, b| {
        b.match_count
            .cmp(&a.match_count)
            .then_with(|| b.last_activity_at.cmp(&a.last_activity_at))
    });
    hits.truncate(MAX_TOPIC_HITS);
    Ok(hits)
}

/// The newest messages filed in a topic, for a search that is only a `#tag`.
pub fn recent(conn: &rusqlite::Connection, topic_id: &str, limit: i64) -> Result<Vec<MessageHit>> {
    let mut stmt = conn.prepare(
        "SELECT m.message_id, m.thread_id, m.role, m.content, m.created_at,
                COALESCE(m.recorded_via, th.platform)
           FROM topic_messages tm
           JOIN chat_messages m ON m.message_id = tm.message_id
           JOIN chat_threads th ON th.thread_id = m.thread_id
          WHERE tm.topic_id = ?1 AND m.off_record = 0 AND th.private = 0
          ORDER BY m.created_at DESC, m.rowid DESC
          LIMIT ?2",
    )?;
    let rows = stmt.query_map(rusqlite::params![topic_id, limit.clamp(1, 100)], |r| {
        let message = ChatMessage {
            message_id: r.get(0)?,
            thread_id: r.get(1)?,
            role: r.get(2)?,
            content: r.get(3)?,
            created_at: r.get(4)?,
        };
        Ok(MessageHit {
            message_ref: thread_folds::message_ref(&message.message_id),
            recorded_via: r.get(5)?,
            message,
            folded_into: None,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::super::actions::{self, Ctx};
    use super::super::testkit::{main_with_messages, migrated};
    use super::super::wire::Target;
    use super::*;
    use crate::chat_search::{Filters, search_messages, topic_match_counts};

    fn filters() -> Filters {
        Filters {
            thread_platform: None,
            limit: 20,
            ..Filters::default()
        }
    }

    fn setup() -> (rusqlite::Connection, Vec<String>, String) {
        let conn = migrated();
        let (_, ids) = main_with_messages(&conn, 8);
        for (i, id) in ids.iter().enumerate() {
            conn.execute(
                "UPDATE chat_messages SET content = ?2 WHERE message_id = ?1",
                rusqlite::params![
                    id,
                    if i % 2 == 0 {
                        format!("pricing question {i}")
                    } else {
                        format!("other talk {i}")
                    }
                ],
            )
            .unwrap();
        }
        let out = actions::fold(
            &conn,
            &ids[..4],
            &Target::New {
                name: "Website".into(),
            },
            Ctx::owner(None),
        )
        .unwrap();
        let topic = out.topics[0].id.clone();
        (conn, ids, topic)
    }

    #[test]
    fn a_hash_tag_names_the_topic_and_leaves_the_words() {
        let (conn, _, topic) = setup();
        let p = parse(&conn, "pricing #website", None).unwrap();
        assert_eq!(p.text, "pricing");
        assert_eq!(p.topic.unwrap().id, topic);
        let p = parse(&conn, "#1 fix", None).unwrap();
        assert_eq!(p.text, "#1 fix", "a hash that names no topic stays a word");
        assert!(p.topic.is_none() && !p.unknown_topic);
        let p = parse(&conn, "pricing", Some("nope")).unwrap();
        assert!(p.unknown_topic);
        let p = parse(&conn, "pricing", Some(&topic)).unwrap();
        assert_eq!(p.topic.unwrap().id, topic);
    }

    #[test]
    fn matches_are_counted_per_topic_and_a_topic_filter_narrows_the_messages() {
        let (conn, _, topic) = setup();
        let counts = topic_match_counts(&conn, "pricing", &filters()).unwrap();
        assert_eq!(counts, vec![(topic.clone(), 2)], "two of the topic's four");
        let all = search_messages(&conn, "pricing", &filters()).unwrap();
        assert_eq!(all.len(), 4);
        let inside = search_messages(
            &conn,
            "pricing",
            &Filters {
                topic_id: Some(topic.clone()),
                ..filters()
            },
        )
        .unwrap();
        assert_eq!(inside.len(), 2);
        let in_any = Filters {
            in_topics: true,
            ..filters()
        };
        let filed = search_messages(&conn, "pricing", &in_any).unwrap();
        assert_eq!(filed.len(), 2, "the loose ones are left out");
        let hits = find(&conn, "pricing", &counts).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].match_count, hits[0].message_count), (2, 4));
    }

    #[test]
    fn a_topic_whose_name_matches_is_found_without_matching_messages() {
        let (conn, _, topic) = setup();
        let hits = find(&conn, "website", &[]).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].topic.id, topic);
        assert_eq!(hits[0].match_count, 0);
        assert!(find(&conn, "zebra", &[]).unwrap().is_empty());
    }

    #[test]
    fn a_tag_alone_lists_the_topics_newest_messages() {
        let (conn, ids, topic) = setup();
        let recent = recent(&conn, &topic, 3).unwrap();
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].message.message_id, ids[3]);
    }
}
