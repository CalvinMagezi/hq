//! Which note paths a model may be told about when a topic card names notes.
//!
//! A path is text a model reads, and a note's name can be chosen by whoever wrote it. So a path
//! reaches a card only when its newest recorded version was written by the owner, or has been
//! reviewed or accepted (`provenance`). A note with no record, or whose newest record is an agent's
//! unreviewed write, is left out. A note the owner added to the topic by hand is their own decision
//! and always counts.

use rusqlite::{Connection, params};

use crate::provenance::{self, ReviewState, SourceKind};

/// Whether the newest recorded version of `path` was the owner's or has been reviewed.
pub fn written_or_reviewed_by_owner(conn: &Connection, path: &str) -> bool {
    let Ok(history) = provenance::history(conn, path, 1) else {
        return false;
    };
    history.first().is_some_and(|p| {
        p.source_kind == SourceKind::Human
            || matches!(
                p.review_state,
                ReviewState::Reviewed | ReviewState::Accepted
            )
    })
}

/// Whether the owner added this note to the topic by hand.
pub fn added_by_owner(conn: &Connection, topic_id: &str, path: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM topic_notes WHERE topic_id = ?1 AND note_ref = ?2 AND source = 'owner')",
        params![topic_id, path],
        |r| r.get(0),
    )
    .unwrap_or(false)
}

/// The gate for a card: owner-added, or owner-written or reviewed.
pub fn may_be_named(conn: &Connection, topic_id: &str, path: &str) -> bool {
    added_by_owner(conn, topic_id, path) || written_or_reviewed_by_owner(conn, path)
}
