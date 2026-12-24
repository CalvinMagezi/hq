//! What the owner does with a topic's notes and folders: add or remove a note, bind or unbind a
//! folder, and make an empty topic to bind a folder to. Each is one event Undo takes back, like
//! the other topic actions (`actions`). Reading is `notes`.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params};

use super::actions::{
    ActionError, Ctx, Detail, Outcome, Result, atomically, live_topics, now, record, replay,
};
use super::snapshot::{self, Scope, Snapshot};
use super::store::{self, NameSource, TopicRow};

/// The note path in its one form, or `BadPath`. Refuses anything that is not a plain `.md` note
/// under `Notebooks/` (the folder the index covers).
fn note_path(conn: &Connection, raw: &str) -> Result<String> {
    let path = crate::search::indexable_rel_path(raw.trim()).ok_or(ActionError::BadPath)?;
    // While the index is still filling, a note it does not hold may just not be read yet; the
    // route checks the file itself. Once it is complete, a note it lacks is not there.
    if crate::note_index::is_complete(conn) {
        let known: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM note_index WHERE path = ?1)",
            params![path],
            |r| r.get(0),
        )?;
        if !known {
            return Err(ActionError::UnknownNote);
        }
    }
    Ok(path)
}

/// The folder path in its one form, or `BadPath`. `Notebooks` itself is refused: it would hold the
/// whole vault.
fn folder_path(raw: &str) -> Result<String> {
    let path = crate::search::indexable_dir_path(raw.trim().trim_end_matches('/'))
        .ok_or(ActionError::BadPath)?;
    if path == crate::search::NOTEBOOKS_DIR {
        return Err(ActionError::BadPath);
    }
    Ok(path)
}

/// Runs a change to one topic's notes or folders as an event. `change` returns whether anything
/// changed; when nothing did, there is no event and nothing to undo.
fn on_topic(
    conn: &Connection,
    topic: &str,
    action: &str,
    ctx: Ctx<'_>,
    change: impl FnOnce(&Connection, &TopicRow) -> Result<bool>,
) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let t = store::resolve(conn, topic)?.ok_or(ActionError::UnknownTopic)?;
    atomically(conn, || {
        let scope = Scope {
            notes: [t.id.clone()].into(),
            ..Scope::default()
        };
        let snap = snapshot::capture(conn, &scope)?;
        if !change(conn, &t)? {
            return Ok(Outcome {
                event_id: None,
                topics: vec![t.clone()],
                fold_id: None,
                replay: false,
            });
        }
        let topic_ids: BTreeSet<String> = [t.id.clone()].into();
        let detail = Detail {
            snapshot: snap,
            created: vec![],
            fold_id: None,
        };
        let event = record(conn, &t.thread_id, action, ctx, &topic_ids, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, std::slice::from_ref(&t.id))?,
            fold_id: None,
            replay: false,
        })
    })
}

/// The owner puts a note in the topic. Clears an earlier removal.
pub fn add_note(conn: &Connection, topic: &str, path: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    let path = note_path(conn, path)?;
    on_topic(conn, topic, "note_add", ctx, |conn, t| {
        let had: Option<String> = conn
            .query_row(
                "SELECT source FROM topic_notes WHERE topic_id = ?1 AND note_ref = ?2",
                params![t.id, path],
                |r| r.get(0),
            )
            .optional()?;
        if had.as_deref() == Some("owner") {
            return Ok(false);
        }
        conn.execute(
            "INSERT OR REPLACE INTO topic_notes (topic_id, note_ref, source, created_at)
             VALUES (?1, ?2, 'owner', ?3)",
            params![t.id, path, now()],
        )?;
        Ok(true)
    })
}

/// The owner takes a note out of the topic, whichever way it was in, and the topic remembers it:
/// a task or a folder does not bring it back.
pub fn remove_note(conn: &Connection, topic: &str, path: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    let path = note_path_for_removal(path)?;
    on_topic(conn, topic, "note_remove", ctx, |conn, t| {
        let had: Option<String> = conn
            .query_row(
                "SELECT source FROM topic_notes WHERE topic_id = ?1 AND note_ref = ?2",
                params![t.id, path],
                |r| r.get(0),
            )
            .optional()?;
        if had.as_deref() == Some("removed") {
            return Ok(false);
        }
        conn.execute(
            "INSERT OR REPLACE INTO topic_notes (topic_id, note_ref, source, created_at)
             VALUES (?1, ?2, 'removed', ?3)",
            params![t.id, path, now()],
        )?;
        Ok(true)
    })
}

/// A removal does not need the note to exist (a note deleted since still has a record to clear).
fn note_path_for_removal(raw: &str) -> Result<String> {
    crate::search::indexable_rel_path(raw.trim()).ok_or(ActionError::BadPath)
}

/// Every note in the folder and below it belongs to the topic.
pub fn bind_folder(conn: &Connection, topic: &str, path: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    let path = folder_path(path)?;
    on_topic(conn, topic, "folder_bind", ctx, |conn, t| {
        let n = conn.execute(
            "INSERT OR IGNORE INTO topic_folders (topic_id, folder_path, created_at)
             VALUES (?1, ?2, ?3)",
            params![t.id, path, now()],
        )?;
        Ok(n > 0)
    })
}

/// Stops a folder's notes belonging to the topic. Notes the owner added by hand stay.
pub fn unbind_folder(conn: &Connection, topic: &str, path: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    let path = folder_path(path)?;
    on_topic(conn, topic, "folder_unbind", ctx, |conn, t| {
        let n = conn.execute(
            "DELETE FROM topic_folders WHERE topic_id = ?1 AND folder_path = ?2",
            params![t.id, path],
        )?;
        Ok(n > 0)
    })
}

/// Makes a topic with no messages: named by the owner to give a folder a subject, or by HQ for work
/// it passes there (`ctx.actor`). Undo removes it.
pub fn create_topic(conn: &Connection, name: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let name = store::clean_name(name).ok_or(ActionError::BadName)?;
    atomically(conn, || {
        let thread = super::actions::main_chat(conn)?;
        let source = match ctx.actor {
            super::actions::Actor::Hq => NameSource::Hq,
            _ => NameSource::Owner,
        };
        let t = store::create(conn, &thread, &name, source, None)?;
        let topic_ids: BTreeSet<String> = [t.id.clone()].into();
        let detail = Detail {
            snapshot: Snapshot::default(),
            created: vec![t.id.clone()],
            fold_id: None,
        };
        let event = record(conn, &thread, "create", ctx, &topic_ids, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, std::slice::from_ref(&t.id))?,
            fold_id: None,
            replay: false,
        })
    })
}
