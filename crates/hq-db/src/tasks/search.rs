//! Task search for someone who does not know the words a task was filed under. [`list_tasks`] asks
//! that every word appear, so one extra word in a natural question finds nothing; this ranks by how
//! many of the words each task holds.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::Connection;

use super::{Task, TaskFilter, list_tasks};

/// Most words looked for, and most tasks read for each.
const MAX_WORDS: usize = 8;
const PER_WORD: usize = 100;

fn words_of(query: &str) -> Vec<String> {
    let words = crate::chat_snippet::terms(&crate::search::content_words(query));
    words.into_iter().take(MAX_WORDS).collect()
}

/// Tasks that pass `filter` and hold any word of `query`, those holding the most words first and
/// then the latest active, each with how many it holds. Words that only make a question a question
/// are not looked for. `filter`'s own search, sort, limit and offset are not used.
pub fn search_any_word(
    conn: &Connection,
    filter: &TaskFilter,
    query: &str,
) -> Result<Vec<(Task, usize)>> {
    let mut order: Vec<String> = Vec::new();
    let mut found: HashMap<String, (Task, usize)> = HashMap::new();
    for word in words_of(query) {
        let one = TaskFilter {
            search: Some(word),
            limit: Some(PER_WORD),
            offset: 0,
            ..filter.clone()
        };
        for task in list_tasks(conn, &one)? {
            match found.get_mut(&task.id) {
                Some((_, held)) => *held += 1,
                None => {
                    order.push(task.id.clone());
                    found.insert(task.id.clone(), (task, 1));
                }
            }
        }
    }
    let mut out: Vec<(Task, usize)> = order.iter().filter_map(|id| found.remove(id)).collect();
    out.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| b.0.updated_at.cmp(&a.0.updated_at))
    });
    Ok(out)
}

/// One report an agent left on a task: a checkpoint or a comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkReport {
    /// The task's display id and title.
    pub task: String,
    pub title: String,
    /// Who wrote it.
    pub by: String,
    pub text: String,
    pub at: String,
}

/// The newest report per task that holds any content word of `query`, newest first. This is how
/// one agent learns what another already tried. Removed tasks are left out.
pub fn search_work(
    conn: &Connection,
    query: &str,
    checkpoints: bool,
    comments: bool,
    limit: usize,
) -> Result<Vec<WorkReport>> {
    let words = words_of(query);
    if words.is_empty() || !(checkpoints || comments) {
        return Ok(Vec::new());
    }
    let mut sources = Vec::new();
    if checkpoints {
        sources.push(
            "SELECT task_id, actor AS by_whom,
                    trim(summary || ' ' || next_step || ' ' || open_questions) AS body, created_at
               FROM task_checkpoints",
        );
    }
    if comments {
        sources.push("SELECT task_id, author AS by_whom, body, created_at FROM task_comments");
    }
    let held = (1..=words.len())
        .map(|i| format!("w.body LIKE ?{i} ESCAPE '\\'"))
        .collect::<Vec<_>>()
        .join(" OR ");
    // SQLite takes the bare columns of a group from the row that holds its MAX.
    let sql = format!(
        "SELECT t.display_id, t.title, w.by_whom, w.body, MAX(w.created_at) AS at
           FROM ({}) w JOIN tasks t ON t.id = w.task_id
          WHERE t.archived_at IS NULL AND ({held})
          GROUP BY w.task_id
          ORDER BY at DESC
          LIMIT {}",
        sources.join(" UNION ALL "),
        limit.min(100)
    );
    let patterns = words.iter().map(|w| {
        let escaped = w
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        format!("%{escaped}%")
    });
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(patterns), |r| {
        Ok(WorkReport {
            task: r.get(0)?,
            title: r.get(1)?,
            by: r.get(2)?,
            text: r.get(3)?,
            at: r.get(4)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}
