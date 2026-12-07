//! The table pass of `locate`. The schema is read at run time, so every table is reached. A table
//! in [`MAPPED`] holds something the person can open or delete in HQ, and a hit there is listed
//! under that thing. Every other table is counted as not editable by the person (indexes,
//! embeddings, audit and verdict rows, counters and the like).
//!
//! Each mapping below was read from the code that removes that kind of thing, in `crates/hq-db`:
//! a task and its comments, events and checkpoints go together in `tasks/archive.rs::purge_task`;
//! a memory in `hq-memory/src/forget.rs`; a note's previous text, provenance and cached copy in
//! `note_keep.rs::purge_records`, `provenance.rs` and `search/reconcile.rs`; a reminder is
//! cancelled by `reminders.rs::cancel`. No code deletes a chat thread yet, so a thread is something
//! to open, and its messages and folds go with the thread (`ON DELETE CASCADE`).

use std::path::Path;

use rusqlite::{Connection, params};

use crate::db::{Mode, open_read_only, quote, side_files};
use crate::error::Result;
use crate::locate::{Sink, Thing, db_item};
use crate::needle::{Needle, spelling_hits};
use crate::places::Place;
use crate::report::DatabaseCount;

/// A table whose rows belong to something the person can open or delete. `ident` is an SQL
/// expression over the row that gives the id to show.
pub(crate) struct Mapped {
    pub table: &'static str,
    pub ident: &'static str,
    pub thing: Thing,
}

pub(crate) const MAPPED: &[Mapped] = &[
    m("chat_threads", "thread_id", Thing::ChatThread),
    m("chat_messages", "thread_id", Thing::ChatThread),
    m("thread_folds", "thread_id", Thing::ChatThread),
    // Topics are a view over a chat: a topic's name, its tag and what the owner did with it belong
    // to the chat, and they go with it (`ON DELETE CASCADE`).
    m("topics", "thread_id", Thing::ChatThread),
    m("topic_messages", "thread_id", Thing::ChatThread),
    m("topic_folds", "thread_id", Thing::ChatThread),
    m("topic_events", "thread_id", Thing::ChatThread),
    m("chat_seen", "thread_id", Thing::ChatThread),
    m("topic_classified", "thread_id", Thing::ChatThread),
    m("topic_tidy_log", "thread_id", Thing::ChatThread),
    m("topic_links", "thread_id", Thing::ChatThread),
    m("topic_route_log", "thread_id", Thing::ChatThread),
    m(
        "topic_edges",
        "(SELECT t.thread_id FROM topics t WHERE t.id = topic_id)",
        Thing::ChatThread,
    ),
    m(
        "topic_vectors",
        "(SELECT t.thread_id FROM topics t WHERE t.id = topic_id)",
        Thing::ChatThread,
    ),
    m(
        "topic_fold_messages",
        "(SELECT f.thread_id FROM topic_folds f WHERE f.id = fold_id)",
        Thing::ChatThread,
    ),
    m(
        "topic_summaries",
        "(SELECT t.thread_id FROM topics t WHERE t.id = topic_id)",
        Thing::ChatThread,
    ),
    m(
        "topic_folders",
        "(SELECT t.thread_id FROM topics t WHERE t.id = topic_id)",
        Thing::ChatThread,
    ),
    m(
        "topic_work",
        "(SELECT t.thread_id FROM topics t WHERE t.id = topic_id)",
        Thing::ChatThread,
    ),
    m(
        "topic_tag_aliases",
        "(SELECT t.thread_id FROM topics t WHERE t.id = topic_id)",
        Thing::ChatThread,
    ),
    m("tasks", "display_id", Thing::Task),
    m(
        "task_comments",
        "(SELECT t.display_id FROM tasks t WHERE t.id = task_id)",
        Thing::Task,
    ),
    m(
        "task_events",
        "(SELECT t.display_id FROM tasks t WHERE t.id = task_id)",
        Thing::Task,
    ),
    m(
        "task_checkpoints",
        "(SELECT t.display_id FROM tasks t WHERE t.id = task_id)",
        Thing::Task,
    ),
    m("memories", "CAST(id AS TEXT)", Thing::Memory),
    m("reminders", "id", Thing::Reminder),
    m("vault_cache", "path", Thing::Note),
    m("note_index", "path", Thing::Note),
    m("topic_notes", "note_ref", Thing::Note),
    m("note_prev", "path", Thing::Note),
    m("note_provenance", "path", Thing::Note),
    m("link_captures", "path", Thing::Note),
];

const fn m(table: &'static str, ident: &'static str, thing: Thing) -> Mapped {
    Mapped {
        table,
        ident,
        thing,
    }
}

pub(crate) fn locate_database(
    path: &Path,
    needle: &Needle,
    sink: &mut Sink,
) -> Result<DatabaseCount> {
    let mut out = DatabaseCount::default();
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        out.not_found = true;
        return Ok(out);
    };
    if !meta.file_type().is_file() {
        out.not_regular_file = true;
        return Ok(out);
    }
    out.present = true;
    let before = side_files(path);
    let mode = before.mode();
    match mode {
        Mode::Unreplayed => {
            out.skipped_unreplayed_wal = true;
            return Ok(out);
        }
        Mode::HotJournal => {
            out.skipped_hot_journal = true;
            return Ok(out);
        }
        Mode::Live | Mode::Quiet => {}
    }
    let conn = open_read_only(path, &mode)?;
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    for table in tables {
        let mapped = MAPPED.iter().find(|x| x.table == table);
        match locate_table(&conn, &table, mapped, needle, sink) {
            Ok(columns) => {
                out.tables_scanned += 1;
                out.columns_scanned += columns;
            }
            Err(_) => out.tables_unreadable += 1,
        }
    }
    drop(conn);
    out.side_files_changed = !before.same_as(&side_files(path));
    Ok(out)
}

fn locate_table(
    conn: &Connection,
    table: &str,
    mapped: Option<&Mapped>,
    needle: &Needle,
    sink: &mut Sink,
) -> rusqlite::Result<u64> {
    let columns: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_xinfo(?1) WHERE hidden IN (0, 2, 3)")?
        .query_map([table], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let t = quote(table);
    let ident = mapped.map_or("NULL", |x| x.ident);
    for col in &columns {
        let c = quote(col);
        let sql = format!(
            "SELECT {ident}, CAST({c} AS TEXT) FROM {t} \
             WHERE typeof({c}) IN ('text', 'integer', 'real') \
             AND instr(lower(CAST({c} AS TEXT)), ?1) > 0"
        );
        let mut stmt = conn.prepare(&sql)?;
        for spelling in needle.texts() {
            let mut rows = stmt.query(params![spelling])?;
            while let Some(row) = rows.next()? {
                let id: Option<String> = row.get(0)?;
                let value: String = row.get(1)?;
                let (whole, inside) = spelling_hits(spelling, &value.to_ascii_lowercase());
                match (mapped, id) {
                    (Some(x), Some(id)) => {
                        sink.editable(db_item(x.thing, Place::Database, id), whole, inside)
                    }
                    // A mapped row with no id (an orphan comment, say) cannot be pointed at.
                    _ => sink.not_editable(whole, inside),
                }
            }
        }
    }
    Ok(columns.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table that hangs off a topic (or a chat) holds what the person said or named, so a new one
    /// must be listed in [`MAPPED`] or `locate` counts it as something the person cannot open. This
    /// fails the day a topics migration adds a table and forgets this list.
    #[test]
    fn every_table_that_hangs_off_a_topic_is_mapped() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        hq_db::migrations::run(&conn).unwrap();
        let tables: Vec<String> = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut unmapped = Vec::new();
        for table in tables {
            let refs: Vec<String> = conn
                .prepare(&format!("PRAGMA foreign_key_list(\"{table}\")"))
                .unwrap()
                .query_map([], |r| r.get::<_, String>(2))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            let on_topic = table.starts_with("topic") || refs.iter().any(|t| t == "topics");
            if on_topic && !MAPPED.iter().any(|m| m.table == table) {
                unmapped.push(table);
            }
        }
        assert!(unmapped.is_empty(), "add to MAPPED: {unmapped:?}");
    }
}
