//! The vault notes a topic holds, and the topics a note or folder belongs to
//! (`docs/TOPICS_CONTRACT.md` section 10).
//!
//! A note is in a topic three ways, and none of them reads the note's words:
//!
//! * `task`: a task of the topic's initiative links it (`task_links`, kind `vault_note`). Tasks of
//!   topics merged into this one count, and so do their links.
//! * `folder`: it sits in a folder the owner bound (`topic_folders`), or below one.
//! * `owner`: the owner added it by hand (`topic_notes`, source `owner`).
//!
//! Only the owner's decisions are stored: a hand-added note, and a removal (`topic_notes`, source
//! `removed`) that keeps a task or folder from bringing the note back. Everything else is read when
//! asked, so a new task link or a note saved into a bound folder shows at once and a topic needs no
//! upkeep. Notes are listed from the note index (`note_index`): one the index does not hold is not
//! listed, which is also how a deleted note disappears.
//!
//! A consumer that wants "the notes of this topic" calls [`list`]; "the topics of this note" is
//! [`topics_of_note`]. Both are plain reads, safe to call from anywhere.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;

use super::store::{self, TopicRow};

/// Most notes [`list`] looks through for one topic. A topic is a handful of subjects, not a vault.
const LIST_CAP: usize = 5000;
/// Most topics [`topics_of_note`] and [`topics_of_folder`] name.
pub const MOST_TOPICS_NAMED: usize = 5;

/// How a note is in a topic. When it is in by several ways the first of owner, task, folder shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Owner,
    Task,
    Folder,
}

impl Source {
    fn parse(s: &str) -> Self {
        match s {
            "owner" => Self::Owner,
            "task" => Self::Task,
            _ => Self::Folder,
        }
    }
}

/// One note of a topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicNote {
    pub path: String,
    pub title: String,
    /// Seconds since the Unix epoch, the file's own time.
    pub mtime: i64,
    pub source: Source,
}

/// A page of a topic's notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotesPage {
    pub items: Vec<TopicNote>,
    /// How many notes the topic holds that the caller may see.
    pub total: usize,
    /// The note index has not finished a full pass yet, so notes reached through a task or a
    /// folder may be missing. Ask again later.
    pub partial: bool,
}

/// Every topic, with the live topic its notes count for: itself, or the one it was merged into
/// (through any number of merges).
const ROOTS: &str = "WITH RECURSIVE roots(id, root_id) AS (
    SELECT id, id FROM topics WHERE merged_into IS NULL
    UNION
    SELECT t.id, r.root_id FROM topics t JOIN roots r ON t.merged_into = r.id
) ";

/// `folder` is `dir` or below it, for a `dir` without a trailing slash.
fn within(folder: &str, dir: &str) -> String {
    format!("({folder} = {dir} OR ({folder} >= {dir} || '/' AND {folder} < {dir} || '0'))")
}

/// Whether the topic's note index is ready, see [`NotesPage::partial`].
fn index_ready(conn: &Connection) -> bool {
    crate::note_index::is_complete(conn)
}

/// The topic's notes, newest first, keeping only paths `allow` accepts (the caller's gates: Lite,
/// Private, off-limits folders). `offset` and `limit` page the allowed ones.
pub fn list(
    conn: &Connection,
    topic: &TopicRow,
    allow: &dyn Fn(&str) -> bool,
    offset: usize,
    limit: usize,
) -> Result<NotesPage> {
    let sql = format!(
        "{ROOTS}
         SELECT n.path, n.title, n.mtime, src.source, MAX(src.rank)
           FROM (
                SELECT note_ref AS path, 'owner' AS source, 3 AS rank
                  FROM topic_notes WHERE topic_id = ?1 AND source = 'owner'
                UNION ALL
                SELECT l.ref, 'task', 2
                  FROM task_links l JOIN tasks k ON k.id = l.task_id
                 WHERE l.kind = 'vault_note' AND k.archived_at IS NULL
                   AND k.initiative_id IN (
                        SELECT t.initiative_id FROM topics t JOIN roots r ON r.id = t.id
                         WHERE r.root_id = ?1 AND t.initiative_id IS NOT NULL)
                UNION ALL
                SELECT ni.path, 'folder', 1
                  FROM topic_folders f
                  JOIN note_index ni ON ni.listed = 1 AND {in_folder}
                 WHERE f.topic_id = ?1
           ) src
           JOIN note_index n ON n.path = src.path AND n.listed = 1
          WHERE NOT EXISTS (SELECT 1 FROM topic_notes x
                             WHERE x.topic_id = ?1 AND x.note_ref = src.path AND x.source = 'removed')
          GROUP BY n.path
          ORDER BY n.mtime DESC, n.path ASC
          LIMIT {LIST_CAP}",
        in_folder = within("ni.folder", "f.folder_path"),
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![topic.id], |r| {
        Ok(TopicNote {
            path: r.get(0)?,
            title: r.get(1)?,
            mtime: r.get(2)?,
            source: Source::parse(&r.get::<_, String>(3)?),
        })
    })?;
    let mut allowed = Vec::new();
    for note in rows {
        let note = note?;
        if allow(&note.path) {
            allowed.push(note);
        }
    }
    Ok(NotesPage {
        total: allowed.len(),
        items: allowed.into_iter().skip(offset).take(limit).collect(),
        partial: !index_ready(conn),
    })
}

/// The folders the owner bound to the topic, sorted.
pub fn folders(conn: &Connection, topic_id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT folder_path FROM topic_folders WHERE topic_id = ?1 ORDER BY folder_path",
    )?;
    Ok(stmt
        .query_map(params![topic_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

fn named(conn: &Connection, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<TopicRow>> {
    let mut stmt = conn.prepare(sql)?;
    let ids: Vec<String> = stmt
        .query_map(args, |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for id in ids {
        out.extend(store::get(conn, &id)?);
    }
    Ok(out)
}

/// The live topics a note belongs to (open or settled), most recently active first, at most
/// [`MOST_TOPICS_NAMED`]. A removed or merged topic never appears.
pub fn topics_of_note(conn: &Connection, path: &str) -> Result<Vec<TopicRow>> {
    let folder = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let sql = format!(
        "{ROOTS}
         SELECT t.id FROM topics t
          WHERE t.merged_into IS NULL AND t.removed_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM topic_notes x
                             WHERE x.topic_id = t.id AND x.note_ref = ?1 AND x.source = 'removed')
            AND (
                EXISTS (SELECT 1 FROM topic_notes x
                         WHERE x.topic_id = t.id AND x.note_ref = ?1 AND x.source = 'owner')
                OR EXISTS (SELECT 1 FROM topic_folders f
                            WHERE f.topic_id = t.id AND {in_folder})
                OR EXISTS (SELECT 1 FROM task_links l
                             JOIN tasks k ON k.id = l.task_id
                             JOIN topics ti ON ti.initiative_id = k.initiative_id
                             JOIN roots r ON r.id = ti.id
                            WHERE l.kind = 'vault_note' AND l.ref = ?1 AND k.archived_at IS NULL
                              AND r.root_id = t.id)
            )
          ORDER BY t.last_activity_at DESC, t.id
          LIMIT {MOST_TOPICS_NAMED}",
        in_folder = within("?2", "f.folder_path"),
    );
    named(conn, &sql, params![path, folder])
}

/// The live topics a folder is bound to, directly or through a parent folder. Same order and cap
/// as [`topics_of_note`].
pub fn topics_of_folder(conn: &Connection, folder: &str) -> Result<Vec<TopicRow>> {
    let folder = folder.trim_matches('/');
    let sql = format!(
        "SELECT t.id FROM topics t
          WHERE t.merged_into IS NULL AND t.removed_at IS NULL
            AND EXISTS (SELECT 1 FROM topic_folders f WHERE f.topic_id = t.id AND {in_folder})
          ORDER BY t.last_activity_at DESC, t.id
          LIMIT {MOST_TOPICS_NAMED}",
        in_folder = within("?1", "f.folder_path"),
    );
    named(conn, &sql, params![folder])
}

/// A merge: the owner's notes, removals and bound folders of `from` become `into`'s (what `into`
/// already holds for the same note or folder wins). Its tasks' notes follow through the merge on
/// their own.
pub(super) fn carry(conn: &Connection, from: &str, into: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO topic_notes (topic_id, note_ref, source, created_at)
         SELECT ?2, note_ref, source, created_at FROM topic_notes WHERE topic_id = ?1",
        params![from, into],
    )?;
    conn.execute("DELETE FROM topic_notes WHERE topic_id = ?1", params![from])?;
    conn.execute(
        "INSERT OR IGNORE INTO topic_folders (topic_id, folder_path, created_at)
         SELECT ?2, folder_path, created_at FROM topic_folders WHERE topic_id = ?1",
        params![from, into],
    )?;
    conn.execute(
        "DELETE FROM topic_folders WHERE topic_id = ?1",
        params![from],
    )?;
    Ok(())
}

/// A note moved or was renamed through HQ's tools: what points at its path follows it. That is
/// the owner's records here and the tasks' links to it.
pub fn note_moved(conn: &Connection, from: &str, to: &str) -> Result<()> {
    if from == to {
        return Ok(());
    }
    conn.execute(
        "UPDATE OR REPLACE topic_notes SET note_ref = ?2 WHERE note_ref = ?1",
        params![from, to],
    )?;
    conn.execute(
        "UPDATE OR IGNORE task_links SET ref = ?2 WHERE kind = 'vault_note' AND ref = ?1",
        params![from, to],
    )?;
    Ok(())
}

/// A folder moved or was renamed through HQ's tools: bindings of it and of folders below it follow.
pub fn folder_moved(conn: &Connection, from: &str, to: &str) -> Result<()> {
    let (from, to) = (from.trim_matches('/'), to.trim_matches('/'));
    if from == to {
        return Ok(());
    }
    conn.execute(
        &format!(
            "UPDATE OR REPLACE topic_folders SET folder_path = ?2 || substr(folder_path, length(?1) + 1)
              WHERE {}",
            within("folder_path", "?1")
        ),
        params![from, to],
    )?;
    Ok(())
}
