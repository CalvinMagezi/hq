//! What an action changed, as it was before: the rows Undo puts back.
//!
//! A [`Scope`] names what an action may touch: topic rows (and their tag aliases), messages (their
//! assignment and the folds hiding them), and topics taken whole (every message and fold of them).
//! [`capture`] copies those rows before the action runs; [`restore`] puts them back and removes
//! whatever the action added inside the same scope. Ids and fixed values only, never message text.

use std::collections::BTreeSet;

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use super::store::{COLUMNS, TopicRow, row_to_topic};

#[derive(Debug, Default, Clone)]
pub(super) struct Scope {
    /// Topic rows and their aliases.
    pub topics: BTreeSet<String>,
    /// Topics taken whole: all their messages and folds as well.
    pub whole: BTreeSet<String>,
    pub messages: BTreeSet<String>,
    /// Topics whose notes and bound folders the action may change (merge, and the note actions).
    pub notes: BTreeSet<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct TopicCopy {
    id: String,
    thread_id: String,
    tag: String,
    name: String,
    name_source: String,
    initiative_id: Option<String>,
    state: String,
    kept_open: i64,
    merged_into: Option<String>,
    created_at: String,
    last_activity_at: String,
    settled_at: Option<String>,
    removed_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Assignment {
    message_id: String,
    thread_id: String,
    topic_id: String,
    source: String,
    confidence: f64,
    assigned_at: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct FoldCopy {
    id: String,
    thread_id: String,
    topic_id: String,
    folded_at: String,
    folded_by: String,
    undone_at: Option<String>,
}

/// An owner decision about a note (`topic_notes`), ids and paths only.
#[derive(Debug, Serialize, Deserialize)]
struct NoteCopy {
    topic_id: String,
    note_ref: String,
    source: String,
    created_at: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct FolderCopy {
    topic_id: String,
    folder_path: String,
    created_at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Snapshot {
    topic_scope: Vec<String>,
    message_scope: Vec<String>,
    topics: Vec<TopicCopy>,
    aliases: Vec<(String, String)>,
    assignments: Vec<Assignment>,
    folds: Vec<FoldCopy>,
    fold_members: Vec<(String, String)>,
    /// Topics whose notes and folders were captured. An older event has none, and Undo then leaves
    /// notes and folders alone rather than wiping what came after it.
    #[serde(default)]
    note_scope: Vec<String>,
    #[serde(default)]
    notes: Vec<NoteCopy>,
    #[serde(default)]
    folders: Vec<FolderCopy>,
}

fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}

fn dyn_params(ids: &[String]) -> Vec<&dyn rusqlite::ToSql> {
    ids.iter().map(|s| s as &dyn rusqlite::ToSql).collect()
}

/// Copies the rows an action in `scope` may change.
pub(super) fn capture(conn: &Connection, scope: &Scope) -> Result<Snapshot> {
    let mut snap = Snapshot::default();
    let mut messages = scope.messages.clone();
    for topic in &scope.whole {
        let mut stmt = conn.prepare("SELECT message_id FROM topic_messages WHERE topic_id = ?1")?;
        for id in stmt.query_map(params![topic], |r| r.get::<_, String>(0))? {
            messages.insert(id?);
        }
    }
    snap.topic_scope = scope.topics.iter().cloned().collect();
    snap.message_scope = messages.iter().cloned().collect();

    if !snap.topic_scope.is_empty() {
        let ids = &snap.topic_scope;
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM topics WHERE id IN ({})",
            marks(ids.len())
        ))?;
        for t in stmt.query_map(dyn_params(ids).as_slice(), row_to_topic)? {
            let t: TopicRow = t?;
            snap.topics.push(TopicCopy {
                id: t.id,
                thread_id: t.thread_id,
                tag: t.tag,
                name: t.name,
                name_source: t.name_source.as_str().to_string(),
                initiative_id: t.initiative_id,
                state: match t.state {
                    super::wire::TopicState::Open => "open".into(),
                    super::wire::TopicState::Settled => "settled".into(),
                },
                kept_open: i64::from(t.kept_open),
                merged_into: t.merged_into,
                created_at: t.created_at,
                last_activity_at: t.last_activity_at,
                settled_at: t.settled_at,
                removed_at: t.removed_at,
            });
        }
        let mut stmt = conn.prepare(&format!(
            "SELECT tag, topic_id FROM topic_tag_aliases WHERE topic_id IN ({})",
            marks(ids.len())
        ))?;
        for a in stmt.query_map(dyn_params(ids).as_slice(), |r| Ok((r.get(0)?, r.get(1)?)))? {
            snap.aliases.push(a?);
        }
    }

    // Assignments and the folds that hide the messages in scope, with every member of those folds.
    for chunk in snap.message_scope.chunks(400) {
        let mut stmt = conn.prepare(&format!(
            "SELECT message_id, thread_id, topic_id, source, confidence, assigned_at
               FROM topic_messages WHERE message_id IN ({})",
            marks(chunk.len())
        ))?;
        for a in stmt.query_map(dyn_params(chunk).as_slice(), |r| {
            Ok(Assignment {
                message_id: r.get(0)?,
                thread_id: r.get(1)?,
                topic_id: r.get(2)?,
                source: r.get(3)?,
                confidence: r.get(4)?,
                assigned_at: r.get(5)?,
            })
        })? {
            snap.assignments.push(a?);
        }
    }
    let mut fold_ids: BTreeSet<String> = BTreeSet::new();
    for chunk in snap.message_scope.chunks(400) {
        let mut stmt = conn.prepare(&format!(
            "SELECT DISTINCT fold_id FROM topic_fold_messages WHERE message_id IN ({})",
            marks(chunk.len())
        ))?;
        for id in stmt.query_map(dyn_params(chunk).as_slice(), |r| r.get::<_, String>(0))? {
            fold_ids.insert(id?);
        }
    }
    for topic in &scope.whole {
        let mut stmt = conn.prepare("SELECT id FROM topic_folds WHERE topic_id = ?1")?;
        for id in stmt.query_map(params![topic], |r| r.get::<_, String>(0))? {
            fold_ids.insert(id?);
        }
    }
    for fold in &fold_ids {
        conn.query_row(
            "SELECT id, thread_id, topic_id, folded_at, folded_by, undone_at FROM topic_folds WHERE id = ?1",
            params![fold],
            |r| {
                Ok(FoldCopy {
                    id: r.get(0)?,
                    thread_id: r.get(1)?,
                    topic_id: r.get(2)?,
                    folded_at: r.get(3)?,
                    folded_by: r.get(4)?,
                    undone_at: r.get(5)?,
                })
            },
        )
        .map(|f| snap.folds.push(f))?;
        let mut stmt =
            conn.prepare("SELECT message_id FROM topic_fold_messages WHERE fold_id = ?1")?;
        for m in stmt.query_map(params![fold], |r| r.get::<_, String>(0))? {
            snap.fold_members.push((fold.clone(), m?));
        }
    }
    snap.note_scope = scope.notes.iter().cloned().collect();
    for topic in &snap.note_scope {
        let mut stmt = conn.prepare(
            "SELECT topic_id, note_ref, source, created_at FROM topic_notes WHERE topic_id = ?1",
        )?;
        for n in stmt.query_map(params![topic], |r| {
            Ok(NoteCopy {
                topic_id: r.get(0)?,
                note_ref: r.get(1)?,
                source: r.get(2)?,
                created_at: r.get(3)?,
            })
        })? {
            snap.notes.push(n?);
        }
        let mut stmt = conn.prepare(
            "SELECT topic_id, folder_path, created_at FROM topic_folders WHERE topic_id = ?1",
        )?;
        for f in stmt.query_map(params![topic], |r| {
            Ok(FolderCopy {
                topic_id: r.get(0)?,
                folder_path: r.get(1)?,
                created_at: r.get(2)?,
            })
        })? {
            snap.folders.push(f?);
        }
    }
    Ok(snap)
}

/// Puts the captured rows back and removes what the action added inside its scope.
pub(super) fn restore(conn: &Connection, snap: &Snapshot) -> Result<()> {
    // 1. Folds that now touch a message in scope go (their members with them); the old ones return
    //    below with every member they had.
    for chunk in snap.message_scope.chunks(400) {
        let mut stmt = conn.prepare(&format!(
            "SELECT DISTINCT fold_id FROM topic_fold_messages WHERE message_id IN ({})",
            marks(chunk.len())
        ))?;
        let current: Vec<String> = stmt
            .query_map(dyn_params(chunk).as_slice(), |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for fold in current {
            conn.execute("DELETE FROM topic_folds WHERE id = ?1", params![fold])?;
        }
        conn.execute(
            &format!(
                "DELETE FROM topic_messages WHERE message_id IN ({})",
                marks(chunk.len())
            ),
            dyn_params(chunk).as_slice(),
        )?;
    }
    // Folds of a topic taken whole that the action left outside the message scope.
    for fold in &snap.folds {
        conn.execute("DELETE FROM topic_folds WHERE id = ?1", params![fold.id])?;
    }
    // 2. Topic rows: the old ones are written back in place (never deleted, which would cascade);
    //    a topic in scope that did not exist before was made by the action and goes.
    let before: BTreeSet<&str> = snap.topics.iter().map(|t| t.id.as_str()).collect();
    for id in &snap.topic_scope {
        if !before.contains(id.as_str()) {
            conn.execute("DELETE FROM topics WHERE id = ?1", params![id])?;
        }
    }
    for chunk in snap.topic_scope.chunks(400) {
        conn.execute(
            &format!(
                "DELETE FROM topic_tag_aliases WHERE topic_id IN ({})",
                marks(chunk.len())
            ),
            dyn_params(chunk).as_slice(),
        )?;
    }
    for t in &snap.topics {
        conn.execute(
            "INSERT INTO topics (id, thread_id, tag, name, name_source, initiative_id, state, kept_open,
                                 merged_into, created_at, last_activity_at, settled_at, removed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(id) DO UPDATE SET tag = excluded.tag, name = excluded.name,
                name_source = excluded.name_source, initiative_id = excluded.initiative_id,
                state = excluded.state, kept_open = excluded.kept_open, merged_into = excluded.merged_into,
                last_activity_at = excluded.last_activity_at, settled_at = excluded.settled_at,
                removed_at = excluded.removed_at",
            params![
                t.id, t.thread_id, t.tag, t.name, t.name_source, t.initiative_id, t.state,
                t.kept_open, t.merged_into, t.created_at, t.last_activity_at, t.settled_at,
                t.removed_at
            ],
        )?;
    }
    for (tag, topic) in &snap.aliases {
        conn.execute(
            "INSERT OR REPLACE INTO topic_tag_aliases (tag, topic_id) VALUES (?1, ?2)",
            params![tag, topic],
        )?;
    }
    // 3. Assignments and folds, skipping any message the chat no longer has.
    for a in &snap.assignments {
        conn.execute(
            "INSERT OR REPLACE INTO topic_messages (message_id, thread_id, topic_id, source, confidence, assigned_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6 WHERE EXISTS (SELECT 1 FROM chat_messages WHERE message_id = ?1)",
            params![a.message_id, a.thread_id, a.topic_id, a.source, a.confidence, a.assigned_at],
        )?;
    }
    for f in &snap.folds {
        conn.execute(
            "INSERT OR REPLACE INTO topic_folds (id, thread_id, topic_id, folded_at, folded_by, undone_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![f.id, f.thread_id, f.topic_id, f.folded_at, f.folded_by, f.undone_at],
        )?;
    }
    for (fold, message) in &snap.fold_members {
        conn.execute(
            "INSERT OR IGNORE INTO topic_fold_messages (fold_id, message_id)
             SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM chat_messages WHERE message_id = ?2)",
            params![fold, message],
        )?;
    }
    // 4. Notes and folders of the topics whose were captured, as they were. A topic the action
    //    made is gone by now, and its rows went with it.
    for topic in &snap.note_scope {
        conn.execute(
            "DELETE FROM topic_notes WHERE topic_id = ?1",
            params![topic],
        )?;
        conn.execute(
            "DELETE FROM topic_folders WHERE topic_id = ?1",
            params![topic],
        )?;
    }
    for n in &snap.notes {
        conn.execute(
            "INSERT OR REPLACE INTO topic_notes (topic_id, note_ref, source, created_at)
             SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM topics WHERE id = ?1)",
            params![n.topic_id, n.note_ref, n.source, n.created_at],
        )?;
    }
    for f in &snap.folders {
        conn.execute(
            "INSERT OR REPLACE INTO topic_folders (topic_id, folder_path, created_at)
             SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM topics WHERE id = ?1)",
            params![f.topic_id, f.folder_path, f.created_at],
        )?;
    }
    Ok(())
}
