//! The owner's picture of their notes and tasks: every listed note and live task as a point,
//! and what is already recorded between them as lines. It only reads the note index, the link
//! index and the task tables, opens no file and calls no model, so drawing it costs a handful of
//! queries.
//!
//! A link index row holds the last part of a link's target, so `[[Folder/Plan]]` and `[[Plan]]`
//! look alike here. When several notes answer to one name, the one beside the linking note wins,
//! then the one with the shortest path. That is close enough for a picture; the note's own page
//! reads the link properly.

use std::collections::{BTreeSet, HashMap};

use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;

use crate::note_index::{self, links};

pub const NOTE: u8 = 0;
pub const TASK: u8 = 1;
/// A task list, drawn as the point its tasks hang from.
pub const LIST: u8 = 2;

pub const EDGE_LINK: u8 = 0;
pub const EDGE_TASK_NOTE: u8 = 1;
pub const EDGE_TASK_TASK: u8 = 2;
pub const EDGE_IN_LIST: u8 = 3;

/// A name more notes than this answer to says nothing about which one a link means.
const MOST_NAMESAKES: usize = 12;

/// One point, sent as `[kind, id, title, group, done]` to keep a few thousand of them small.
/// `id` is what opens it: a note's path, a task's id or a list's id. A task's title ends with
/// its display id, so it can be found by it and a cut label still shows what the task is.
/// `group` indexes [`Graph::groups`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Node(pub u8, pub String, pub String, pub u32, pub u8);

/// One line, sent as `[from, to, kind]` with `from` and `to` indexing [`Graph::nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Edge(pub u32, pub u32, pub u8);

#[derive(Debug, Default, Serialize)]
pub struct Graph {
    /// False until the first full pass over the notes has finished, so a half-read vault is not
    /// shown as the whole of it.
    pub ready: bool,
    /// Folder names for notes and list names for tasks, which the picture clusters by.
    pub groups: Vec<String>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// The folder a note is clustered under: up to two levels below `Notebooks/`.
fn group_of(path: &str) -> String {
    let below = path.strip_prefix("Notebooks/").unwrap_or(path);
    let mut parts: Vec<&str> = below.split('/').collect();
    parts.pop();
    parts.truncate(2);
    parts.join("/")
}

#[derive(Default)]
struct Builder {
    graph: Graph,
    group_ids: HashMap<(u8, String), u32>,
    edges: BTreeSet<Edge>,
    joined: BTreeSet<(u32, u32)>,
}

impl Builder {
    /// `space` keeps a folder and a task list of the same name apart.
    fn group(&mut self, space: u8, key: &str, name: &str) -> u32 {
        let groups = &mut self.graph.groups;
        *self
            .group_ids
            .entry((space, key.to_string()))
            .or_insert_with(|| {
                groups.push(name.to_string());
                (groups.len() - 1) as u32
            })
    }

    fn node(&mut self, node: Node) -> u32 {
        self.graph.nodes.push(node);
        (self.graph.nodes.len() - 1) as u32
    }

    /// One line per pair, whichever way it was recorded and however often.
    fn edge(&mut self, from: u32, to: u32, kind: u8) {
        if from != to && self.joined.insert((from.min(to), from.max(to))) {
            self.edges.insert(Edge(from, to, kind));
        }
    }

    fn finish(mut self) -> Graph {
        self.graph.edges = self.edges.into_iter().collect();
        self.graph
    }
}

/// Build the graph. `finished` adds completed and shelved tasks; archived ones are never drawn.
/// A note `shown` refuses is left out, with its lines.
pub fn build(conn: &Connection, finished: bool, shown: &dyn Fn(&str) -> bool) -> Result<Graph> {
    let mut b = Builder::default();
    b.graph.ready = note_index::is_complete(conn);
    let notes = add_notes(conn, &mut b, shown)?;
    add_note_links(conn, &mut b, &notes)?;
    add_tasks(conn, &mut b, &notes, finished)?;
    Ok(b.finish())
}

fn add_notes(
    conn: &Connection,
    b: &mut Builder,
    shown: &dyn Fn(&str) -> bool,
) -> Result<HashMap<String, u32>> {
    let mut stmt =
        conn.prepare("SELECT path, title FROM note_index WHERE listed = 1 ORDER BY path")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut by_path = HashMap::new();
    for row in rows {
        let (path, title) = row?;
        if !shown(&path) {
            continue;
        }
        let folder = group_of(&path);
        let group = b.group(NOTE, &folder, &folder);
        let i = b.node(Node(NOTE, path.clone(), title, group, 0));
        by_path.insert(path, i);
    }
    Ok(by_path)
}

fn add_note_links(conn: &Connection, b: &mut Builder, notes: &HashMap<String, u32>) -> Result<()> {
    // Every name a note answers to: its file name and its aliases.
    let mut named: HashMap<String, Vec<&str>> = HashMap::new();
    for path in notes.keys() {
        named.entry(links::stem_of(path)).or_default().push(path);
    }
    for (path, aliases) in links::all_aliases(conn)? {
        let Some((path, _)) = notes.get_key_value(&path) else {
            continue;
        };
        for alias in aliases {
            if let Some(key) = links::target_key(&alias) {
                named.entry(key).or_default().push(path);
            }
        }
    }
    for paths in named.values_mut() {
        paths.sort_by_key(|p| (p.len(), *p));
        paths.dedup();
    }

    let mut stmt = conn.prepare("SELECT source, target FROM note_links ORDER BY source, target")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (source, target) = row?;
        let (Some(&from), Some(paths)) = (notes.get(&source), named.get(&target)) else {
            continue;
        };
        let folder = |p: &str| p.rsplit_once('/').map_or("", |(dir, _)| dir).to_string();
        let home = folder(&source);
        let beside = paths.iter().find(|p| folder(p) == home);
        let found = beside.or_else(|| paths.first().filter(|_| paths.len() <= MOST_NAMESAKES));
        if let Some(&to) = found.and_then(|p| notes.get(*p)) {
            b.edge(from, to, EDGE_LINK);
        }
    }
    Ok(())
}

struct TaskRow {
    id: String,
    display_id: String,
    title: String,
    done: bool,
    list: String,
    list_name: String,
    parent: Option<String>,
}

fn add_tasks(
    conn: &Connection,
    b: &mut Builder,
    notes: &HashMap<String, u32>,
    finished: bool,
) -> Result<()> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.display_id, t.title,
                t.status = 'complete' OR t.shelved_at IS NOT NULL,
                t.initiative_id, i.name, t.parent_task_id
           FROM tasks t JOIN initiatives i ON i.id = t.initiative_id
          WHERE t.archived_at IS NULL
          ORDER BY t.display_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(TaskRow {
            id: r.get(0)?,
            display_id: r.get(1)?,
            title: r.get(2)?,
            done: r.get(3)?,
            list: r.get(4)?,
            list_name: r.get(5)?,
            parent: r.get(6)?,
        })
    })?;

    // Both ids of every drawn task, since a link may name either.
    let mut tasks: HashMap<String, u32> = HashMap::new();
    let mut lists: HashMap<String, u32> = HashMap::new();
    let mut parents: Vec<(u32, String)> = Vec::new();
    for row in rows {
        let row = row?;
        if row.done && !finished {
            continue;
        }
        let group = b.group(TASK, &row.list, &row.list_name);
        let list = *lists.entry(row.list.clone()).or_insert_with(|| {
            b.node(Node(
                LIST,
                row.list.clone(),
                row.list_name.clone(),
                group,
                0,
            ))
        });
        let i = b.node(Node(
            TASK,
            row.id.clone(),
            format!("{} ({})", row.title, row.display_id),
            group,
            u8::from(row.done),
        ));
        b.edge(i, list, EDGE_IN_LIST);
        if let Some(parent) = row.parent {
            parents.push((i, parent));
        }
        tasks.insert(row.id, i);
        tasks.insert(row.display_id, i);
    }
    for (child, parent) in parents {
        if let Some(&parent) = tasks.get(&parent) {
            b.edge(child, parent, EDGE_TASK_TASK);
        }
    }

    let mut stmt = conn.prepare(
        "SELECT task_id, depends_on_task_id, 'task' FROM task_dependencies
         UNION ALL
         SELECT task_id, ref, kind FROM task_links WHERE kind IN ('vault_note', 'task')",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (task, reference, kind) = row?;
        let Some(&from) = tasks.get(&task) else {
            continue;
        };
        let (to, edge) = if kind == "task" {
            (tasks.get(&reference), EDGE_TASK_TASK)
        } else {
            (notes.get(&reference), EDGE_TASK_NOTE)
        };
        if let Some(&to) = to {
            b.edge(from, to, edge);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "vault_graph_tests.rs"]
mod tests;
