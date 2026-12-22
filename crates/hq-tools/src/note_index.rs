//! The search index and topic records after a note moves.

use hq_db::Database;
use hq_vault::VaultClient;
use std::sync::Arc;

pub(crate) fn reindex_moved_note(
    db: Option<&Arc<Database>>,
    vault: &VaultClient,
    from: &str,
    to: &str,
) {
    let Some(db) = db else { return };
    let from = from.to_string();
    let to = to.to_string();
    let note = vault.read_note(&to).ok();
    let _ = db.with_conn(move |conn| {
        let _ = hq_db::search::remove_note(conn, &from);
        // So do the topics it is in and the tasks that link it.
        let _ = hq_db::topics::notes::note_moved(conn, &from, &to);
        // A note moved into a background folder leaves the index, as it would on the next sync.
        if let Some(note) = note.filter(|_| !hq_db::search::is_background(&to)) {
            let tags = note.tags.join(" ");
            let _ = hq_db::search::index_note(conn, &to, &note.title, &note.content, &tags);
        }
        Ok(())
    });
}
