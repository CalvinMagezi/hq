//! Topic rows: reading, resolving a tag, making a tag, and the wire form of a topic.

use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::wire::{Topic, TopicRef, TopicState};

/// The longest name a topic may have, in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// The longest tag, before a numeric suffix.
const MAX_TAG_CHARS: usize = 40;
/// Merge chains and alias hops followed before giving up (a loop is a bug, not a topic).
const MAX_HOPS: usize = 8;

/// Where a topic's name came from. Only `Owner` and `Initiative` may reach a model, and an
/// initiative's only while none of its tasks is `origin_tainted` (`topics::trust`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameSource {
    Owner,
    Initiative,
    Hq,
}

impl NameSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Initiative => "initiative",
            Self::Hq => "hq",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "initiative" => Self::Initiative,
            "hq" => Self::Hq,
            _ => Self::Owner,
        }
    }
}

/// A `topics` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicRow {
    pub id: String,
    pub thread_id: String,
    pub tag: String,
    pub name: String,
    pub name_source: NameSource,
    pub initiative_id: Option<String>,
    pub state: TopicState,
    pub kept_open: bool,
    pub merged_into: Option<String>,
    pub created_at: String,
    pub last_activity_at: String,
    pub settled_at: Option<String>,
    pub removed_at: Option<String>,
}

impl TopicRow {
    pub fn as_ref(&self) -> TopicRef {
        TopicRef {
            id: self.id.clone(),
            tag: self.tag.clone(),
            name: self.name.clone(),
        }
    }
}

pub(super) const COLUMNS: &str = "id, thread_id, tag, name, name_source, initiative_id, state, kept_open, merged_into, created_at, last_activity_at, settled_at, removed_at";

pub(super) fn row_to_topic(r: &Row<'_>) -> rusqlite::Result<TopicRow> {
    let source: String = r.get(4)?;
    let state: String = r.get(6)?;
    Ok(TopicRow {
        id: r.get(0)?,
        thread_id: r.get(1)?,
        tag: r.get(2)?,
        name: r.get(3)?,
        name_source: NameSource::parse(&source),
        initiative_id: r.get(5)?,
        state: if state == "settled" {
            TopicState::Settled
        } else {
            TopicState::Open
        },
        kept_open: r.get::<_, i64>(7)? != 0,
        merged_into: r.get(8)?,
        created_at: r.get(9)?,
        last_activity_at: r.get(10)?,
        settled_at: r.get(11)?,
        removed_at: r.get(12)?,
    })
}

/// The topic with exactly this id, merged or not.
pub fn get(conn: &Connection, id: &str) -> Result<Option<TopicRow>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM topics WHERE id = ?1"),
            params![id],
            row_to_topic,
        )
        .optional()?)
}

/// The live topic a client's `id_or_tag` means: an id, a tag, or a tag the topic once had, followed
/// through merges. `None` for anything unknown.
pub fn resolve(conn: &Connection, id_or_tag: &str) -> Result<Option<TopicRow>> {
    let wanted = id_or_tag.trim().trim_start_matches('#').to_lowercase();
    let mut current = conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM topics WHERE id = ?1 OR tag = ?2"),
            params![id_or_tag.trim(), wanted],
            row_to_topic,
        )
        .optional()?;
    if current.is_none() {
        current = conn
            .query_row(
                &format!(
                    "SELECT {} FROM topics WHERE id = (SELECT topic_id FROM topic_tag_aliases WHERE tag = ?1)",
                    COLUMNS
                ),
                params![wanted],
                row_to_topic,
            )
            .optional()?;
    }
    for _ in 0..MAX_HOPS {
        match current {
            Some(t) if t.merged_into.is_some() => {
                current = get(conn, t.merged_into.as_deref().unwrap_or_default())?;
            }
            Some(t) if t.removed_at.is_some() => return Ok(None),
            other => return Ok(other),
        }
    }
    Ok(None)
}

/// A name the owner typed, trimmed and checked. `None` when it is empty or too long.
pub fn clean_name(raw: &str) -> Option<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty() && name.chars().count() <= MAX_NAME_CHARS).then_some(name)
}

/// Lowercase words joined by `-`, from a name. Empty for a name with no letter or digit.
pub(super) fn slug(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    trimmed
        .chars()
        .take(MAX_TAG_CHARS)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string()
}

fn tag_taken(conn: &Connection, tag: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM topics WHERE tag = ?1) OR EXISTS (SELECT 1 FROM topic_tag_aliases WHERE tag = ?1)",
        params![tag],
        |r| r.get(0),
    )?)
}

/// A tag nobody has used (as a tag or an alias): the name's words, then `-2`, `-3` and so on.
pub fn new_tag(conn: &Connection, name: &str) -> Result<String> {
    let base = Some(slug(name))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "topic".to_string());
    let mut tag = base.clone();
    let mut n = 2;
    while tag_taken(conn, &tag)? {
        tag = format!("{base}-{n}");
        n += 1;
    }
    Ok(tag)
}

/// Makes a topic. The tag is derived from the name.
pub fn create(
    conn: &Connection,
    thread_id: &str,
    name: &str,
    source: NameSource,
    initiative_id: Option<&str>,
) -> Result<TopicRow> {
    let id = uuid::Uuid::new_v4().to_string();
    let tag = new_tag(conn, name)?;
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO topics (id, thread_id, tag, name, name_source, initiative_id, created_at, last_activity_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        params![id, thread_id, tag, name, source.as_str(), initiative_id, now],
    )?;
    get(conn, &id)?.ok_or_else(|| anyhow::anyhow!("topic vanished after insert"))
}

/// The revision clients compare: it moves on every topic change and never goes back.
pub fn rev(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'topic_events'), 0)",
        [],
        |r| r.get(0),
    )?)
}

/// Topics for a picker, most recently active first. `q` matches a name or a tag.
pub fn list(
    conn: &Connection,
    state: Option<TopicState>,
    q: Option<&str>,
    limit: i64,
) -> Result<Vec<TopicRow>> {
    let state = state.map(|s| match s {
        TopicState::Open => "open",
        TopicState::Settled => "settled",
    });
    let like = q
        .map(|q| q.trim().trim_start_matches('#').to_lowercase())
        .filter(|q| !q.is_empty())
        .map(|q| format!("%{}%", q.replace('%', "\\%").replace('_', "\\_")));
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM topics
          WHERE merged_into IS NULL AND removed_at IS NULL
            AND (?1 IS NULL OR state = ?1)
            AND (?2 IS NULL OR lower(name) LIKE ?2 ESCAPE '\\' OR tag LIKE ?2 ESCAPE '\\')
          ORDER BY last_activity_at DESC, id LIMIT ?3"
    ))?;
    let rows = stmt.query_map(params![state, like, limit], row_to_topic)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Messages assigned to the topic.
pub fn message_count(conn: &Connection, topic_id: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM topic_messages WHERE topic_id = ?1",
        params![topic_id],
        |r| r.get(0),
    )?)
}

/// The topic a message is assigned to, if any.
pub fn topic_of_message(conn: &Connection, message_id: &str) -> Result<Option<TopicRef>> {
    Ok(conn
        .query_row(
            "SELECT t.id, t.tag, t.name FROM topic_messages tm JOIN topics t ON t.id = tm.topic_id
              WHERE tm.message_id = ?1",
            params![message_id],
            |r| {
                Ok(TopicRef {
                    id: r.get(0)?,
                    tag: r.get(1)?,
                    name: r.get(2)?,
                })
            },
        )
        .optional()?)
}

/// The topics of a chat that are still alive: not merged away, not removed, and either holding a
/// message or tied to an initiative. Open and settled both, newest activity first.
pub fn list_live(conn: &Connection, thread_id: &str) -> Result<Vec<TopicRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM topics t
          WHERE t.thread_id = ?1 AND t.merged_into IS NULL AND t.removed_at IS NULL
            AND (t.initiative_id IS NOT NULL
                 OR EXISTS (SELECT 1 FROM topic_messages tm WHERE tm.topic_id = t.id))
          ORDER BY t.last_activity_at DESC, t.id"
    ))?;
    let rows = stmt.query_map(params![thread_id], row_to_topic)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Whether the topic's latest stretch is folded: it has a live fold.
fn is_folded(conn: &Connection, topic_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM topic_folds WHERE topic_id = ?1 AND undone_at IS NULL)",
        params![topic_id],
        |r| r.get(0),
    )?)
}

/// Tasks of the topic: its initiative's, and any a message of the topic is stamped with.
pub(super) fn task_ids(conn: &Connection, topic: &TopicRow) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM tasks WHERE initiative_id = ?1 AND archived_at IS NULL
         UNION
         SELECT DISTINCT json_extract(m.meta, '$.work.task_id')
           FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
          WHERE tm.topic_id = ?2 AND json_valid(m.meta)
            AND json_extract(m.meta, '$.work.task_id') IS NOT NULL",
    )?;
    let ids = stmt
        .query_map(
            params![topic.initiative_id.as_deref().unwrap_or(""), topic.id],
            |r| r.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(ids)
}

/// Something of this topic waits on the owner himself ([`super::open_work::owner_waits`]): what
/// its "Needs you" mark means.
pub fn needs_owner(conn: &Connection, topic: &TopicRow) -> Result<bool> {
    let waiting = super::open_work::owner_waits(conn)?;
    Ok(task_ids(conn, topic)?.iter().any(|t| waiting.contains(t)))
}

/// Something of this topic is unfinished, whoever it waits on: a blocked task, one ready for
/// review, or an inbox item still open for one of its tasks. Such a topic does not settle.
pub fn has_open_work(conn: &Connection, topic: &TopicRow) -> Result<bool> {
    let now = Utc::now().to_rfc3339();
    for task in task_ids(conn, topic)? {
        let waiting: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM tasks WHERE id = ?1 AND status IN ('blocked', 'ready_for_review'))
                 OR EXISTS (SELECT 1 FROM value_items WHERE source_task = ?1
                              AND state IN ('pending', 'routed', 'delivered')
                              AND (expires_at IS NULL OR expires_at > ?2))",
            params![task, now],
            |r| r.get(0),
        )?;
        if waiting {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A helper of this topic is running: a session stamped on one of its messages, or working on one
/// of its tasks.
pub fn running(conn: &Connection, topic: &TopicRow) -> Result<bool> {
    for task in task_ids(conn, topic)? {
        let any: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM harness_sessions WHERE mission_id = ?1 AND status = 'running')",
            params![task],
            |r| r.get(0),
        )?;
        if any {
            return Ok(true);
        }
    }
    Ok(conn.query_row(
        "SELECT EXISTS (
            SELECT 1 FROM topic_messages tm JOIN chat_messages m ON m.message_id = tm.message_id
              JOIN harness_sessions s ON s.id = json_extract(m.meta, '$.work.session_id')
             WHERE tm.topic_id = ?1 AND json_valid(m.meta) AND s.status = 'running')",
        params![topic.id],
        |r| r.get(0),
    )?)
}

/// The topic as the apps read it.
pub fn to_wire(conn: &Connection, topic: &TopicRow) -> Result<Topic> {
    Ok(Topic {
        topic: topic.as_ref(),
        state: topic.state,
        kept_open: topic.kept_open,
        initiative_id: topic.initiative_id.clone(),
        created_at: topic.created_at.clone(),
        last_activity_at: topic.last_activity_at.clone(),
        settled_at: topic.settled_at.clone(),
        message_count: message_count(conn, &topic.id)?,
        folded: is_folded(conn, &topic.id)?,
        needs_owner: needs_owner(conn, topic)?,
        open_work: super::open_work::headline(
            &task_ids(conn, topic)?,
            &super::open_work::left(conn)?,
            &super::open_work::owner_waits(conn)?,
        ),
        running: running(conn, topic)?,
        line: super::summary::valid(conn, &topic.id)?
            .map(|s| s.line)
            .filter(|l| !l.trim().is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(
            clean_name("  Website   redesign "),
            Some("Website redesign".into())
        );
        assert_eq!(clean_name("   "), None);
        assert_eq!(clean_name(&"x".repeat(81)), None);
        assert!(clean_name(&"x".repeat(80)).is_some());
    }

    #[test]
    fn a_tag_is_the_names_words_and_never_repeats() {
        let conn = crate::topics::testkit::migrated();
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        let a = create(&conn, &thread, "Website redesign!", NameSource::Owner, None).unwrap();
        assert_eq!(a.tag, "website-redesign");
        let b = create(&conn, &thread, "Website Redesign", NameSource::Owner, None).unwrap();
        assert_eq!(b.tag, "website-redesign-2");
        let c = create(&conn, &thread, "???", NameSource::Owner, None).unwrap();
        assert_eq!(c.tag, "topic");
    }

    #[test]
    fn resolve_takes_an_id_a_tag_a_hash_tag_and_an_alias() {
        let conn = crate::topics::testkit::migrated();
        let thread = crate::chat::main_thread(&conn).unwrap().thread_id;
        let t = create(&conn, &thread, "Fees", NameSource::Owner, None).unwrap();
        conn.execute(
            "INSERT INTO topic_tag_aliases (tag, topic_id) VALUES ('old-fees', ?1)",
            params![t.id],
        )
        .unwrap();
        for key in [t.id.as_str(), "fees", "#Fees", "old-fees"] {
            assert_eq!(resolve(&conn, key).unwrap().unwrap().id, t.id, "{key}");
        }
        assert!(resolve(&conn, "nope").unwrap().is_none());
        // An alias is a taken tag: a new topic cannot reuse it.
        assert_eq!(new_tag(&conn, "Old fees").unwrap(), "old-fees-2");
    }

    #[test]
    fn rev_only_moves_forward() {
        let conn = crate::topics::testkit::migrated();
        assert_eq!(rev(&conn).unwrap(), 0);
    }
}
