//! Everything recorded as belonging with one thing: a note's tasks and topics, a task's notes,
//! topics and neighbouring tasks, a topic's notes and tasks. It only joins what is already stored
//! (`task_links`, `note_provenance`, the topic tables) and reads no file, so the answer is the
//! same for every caller and costs a few queries. Links between notes come from the files
//! (`hq_tools::vault::linked`).
//!
//! A topic's name is shown only when [`crate::topics::trust::model_name`] allows it, and a topic
//! found through a note or task is left out altogether when it does not: its tag is made from the
//! same words.

use std::collections::BTreeSet;

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::tasks::{self, Task, TaskLink};
use crate::topics::{notes, store, trust, work};

/// Most rows of one kind in an answer, so a hub note cannot flood it.
pub const MOST: usize = 30;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TaskTie {
    /// The display id.
    pub task: String,
    pub title: String,
    pub status: String,
    /// `linked`, `named in the note` or `shares a note`.
    pub how: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TopicTie {
    pub tag: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NoteTie {
    pub path: String,
    /// `linked`, `written for it`, `names it`, `added`, `task` or `folder`.
    pub how: &'static str,
}

fn tie(task: &Task, how: &'static str) -> TaskTie {
    TaskTie {
        task: task.display_id.clone(),
        title: task.title.clone(),
        status: task.status.as_str().to_string(),
        how,
    }
}

/// A live task by internal or display id. Archived ones are history, not part of the thing.
fn live_task(conn: &Connection, id: &str) -> Result<Option<Task>> {
    Ok(tasks::get_task(conn, id)?.filter(|t| t.archived_at.is_none()))
}

/// Words in `text` shaped like a task's display id (`KOLA-012`, `DRAWIT-UIGEN-020`), in order and
/// without repeats. Whether one is a task is for the caller to ask.
pub fn task_id_words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        let word = word.trim_matches('-');
        let Some((prefix, number)) = word.rsplit_once('-') else {
            continue;
        };
        if number.len() >= 3
            && number.bytes().all(|b| b.is_ascii_digit())
            && prefix.starts_with(|c: char| c.is_ascii_uppercase())
            && prefix
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
            && !out.iter().any(|w| w == word)
        {
            out.push(word.to_string());
        }
    }
    out
}

/// The tasks a note belongs to: those that link it, then those it names.
pub fn tasks_of_note(conn: &Connection, path: &str, text: &str) -> Result<Vec<TaskTie>> {
    let mut out: Vec<TaskTie> = Vec::new();
    for task in tasks::tasks_linked_to(conn, tasks::LINK_VAULT_NOTE, path)? {
        out.push(tie(&task, "linked"));
    }
    for word in task_id_words(text).into_iter().take(MOST * 2) {
        if out.iter().any(|t| t.task == word) {
            continue;
        }
        if let Some(task) = live_task(conn, &word)? {
            out.push(tie(&task, "named in the note"));
        }
    }
    out.truncate(MOST);
    Ok(out)
}

fn named_topics(conn: &Connection, rows: Vec<store::TopicRow>) -> Result<Vec<TopicTie>> {
    let mut out = Vec::new();
    for row in rows {
        if let Some(name) = trust::model_name(conn, &row)? {
            out.push(TopicTie { tag: row.tag, name });
        }
    }
    Ok(out)
}

pub fn topics_of_note(conn: &Connection, path: &str) -> Result<Vec<TopicTie>> {
    named_topics(conn, notes::topics_of_note(conn, path)?)
}

/// What is stored around one task.
#[derive(Debug, Serialize)]
pub struct AroundTask {
    pub task: String,
    pub title: String,
    pub status: String,
    pub notes: Vec<NoteTie>,
    /// Its other links: pull requests, commits, mail, events, addresses, other tasks.
    pub links: Vec<TaskLink>,
    pub topics: Vec<TopicTie>,
    /// Other tasks that link one of the same notes.
    pub tasks: Vec<TaskTie>,
}

/// `None` when there is no such task. The notes that only mention it are for the caller to add.
pub fn around_task(conn: &Connection, id: &str) -> Result<Option<AroundTask>> {
    let Some(task) = tasks::get_task(conn, id)? else {
        return Ok(None);
    };
    let mut linked = Vec::new();
    let mut others = Vec::new();
    for link in tasks::list_task_links(conn, &task.id)? {
        if link.kind == tasks::LINK_VAULT_NOTE {
            linked.push(link.reference);
        } else {
            others.push(link);
        }
    }
    let mut notes: Vec<NoteTie> = linked
        .iter()
        .map(|path| NoteTie {
            path: path.clone(),
            how: "linked",
        })
        .collect();
    for record in crate::provenance::for_task(conn, &task.id, MOST)? {
        if !notes.iter().any(|n| n.path == record.path) {
            notes.push(NoteTie {
                path: record.path,
                how: "written for it",
            });
        }
    }

    let mut shared: Vec<TaskTie> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::from([task.display_id.clone()]);
    for path in &linked {
        for other in tasks::tasks_linked_to(conn, tasks::LINK_VAULT_NOTE, path)? {
            if shared.len() < MOST && seen.insert(other.display_id.clone()) {
                shared.push(tie(&other, "shares a note"));
            }
        }
    }

    let mut stmt = conn.prepare(
        "SELECT id FROM topics
          WHERE merged_into IS NULL AND removed_at IS NULL
            AND (initiative_id = ?1
                 OR id IN (SELECT topic_id FROM topic_work WHERE ref = 'task:' || ?2))
          ORDER BY last_activity_at DESC, id",
    )?;
    let ids = stmt
        .query_map(params![task.initiative_id, task.id], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows = Vec::new();
    for id in ids {
        rows.extend(store::get(conn, &id)?);
    }

    notes.truncate(MOST);
    others.truncate(MOST);
    Ok(Some(AroundTask {
        title: task.title,
        status: task.status.as_str().to_string(),
        task: task.display_id,
        notes,
        links: others,
        topics: named_topics(conn, rows)?,
        tasks: shared,
    }))
}

/// What is stored around one topic.
#[derive(Debug, Serialize)]
pub struct AroundTopic {
    pub tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub notes: Vec<NoteTie>,
    pub note_count: usize,
    /// Open work first.
    pub tasks: Vec<TaskTie>,
    pub task_count: usize,
}

/// The topic with this tag (`#` optional). Its messages are `topic_read`'s to give, not this.
pub fn around_topic(conn: &Connection, tag: &str) -> Result<Option<AroundTopic>> {
    let tag = tag.trim().trim_start_matches('#').to_lowercase();
    let Some(topic) = store::resolve(conn, &tag)? else {
        return Ok(None);
    };
    let page = notes::list(conn, &topic, &|_| true, 0, MOST)?;
    let mut found = Vec::new();
    for id in work::task_ids(conn, &topic)? {
        found.extend(live_task(conn, &id)?);
    }
    found.sort_by(|a, b| {
        let done = |t: &Task| t.status.as_str() == "complete";
        done(a)
            .cmp(&done(b))
            .then(b.updated_at.cmp(&a.updated_at))
            .then(a.display_id.cmp(&b.display_id))
    });
    let task_count = found.len();
    Ok(Some(AroundTopic {
        name: trust::model_name(conn, &topic)?,
        tag: topic.tag,
        notes: page
            .items
            .into_iter()
            .map(|n| NoteTie {
                path: n.path,
                how: match n.source {
                    notes::Source::Owner => "added",
                    notes::Source::Task => "task",
                    notes::Source::Folder => "folder",
                },
            })
            .collect(),
        note_count: page.total,
        tasks: found.iter().take(MOST).map(|t| tie(t, "linked")).collect(),
        task_count,
    }))
}

#[cfg(test)]
#[path = "connections_tests.rs"]
mod tests;
