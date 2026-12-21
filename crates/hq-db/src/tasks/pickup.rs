//! Everything an agent needs to carry on another agent's work, read in one go: where the last
//! session stopped, the decisions and moves since, the notes and links that belong to the task,
//! and what changed after the last checkpoint, so the new holder checks those before acting
//! rather than trusting a stale summary. Typed fields, links to notes instead of copies of
//! them. Read only; `task_pickup` claims the task around it.

use super::*;
use crate::provenance;

/// Most entries the decision log keeps, newest of each kind first, shown oldest first.
const LOG_ENTRIES: usize = 20;
/// Longest text of one log entry.
const LOG_TEXT_CHARS: usize = 300;
/// Notes the task produced, at most.
const NOTES_KEPT: usize = 25;
/// Most "changed since" lines.
const CHANGES_KEPT: usize = 12;

#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub at: String,
    pub by: String,
    /// `status` for a move between states, `comment` for something said on the thread.
    pub kind: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct NoteRef {
    pub path: String,
    pub by: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PickupState {
    pub task: Task,
    pub holder: Option<WorkSession>,
    pub checkpoint: Option<TaskCheckpoint>,
    /// Checkpoints older than the latest one, so the reader knows there is more to ask for.
    pub earlier_checkpoints: usize,
    pub log: Vec<LogEntry>,
    pub links: Vec<TaskLink>,
    /// Notes written under this task's lease, as paths: read them, they are not copied here.
    pub notes: Vec<NoteRef>,
    /// What happened after the latest checkpoint, to check before relying on it.
    pub changed_since_checkpoint: Vec<String>,
}

fn clip(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= LOG_TEXT_CHARS {
        return flat;
    }
    let cut: String = flat.chars().take(LOG_TEXT_CHARS).collect();
    format!("{cut}…")
}

/// Whether `a` is later than `b`, for stamps in either of the formats the tables use.
fn later(conn: &Connection, a: &str, b: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT COALESCE(julianday(?1) > julianday(?2), 0)",
        params![a, b],
        |r| r.get::<_, i64>(0),
    )? != 0)
}

fn status_text(e: &TaskEvent) -> String {
    match (&e.from_status, &e.to_status) {
        (Some(from), Some(to)) => format!("moved from {from} to {to}"),
        (None, Some(to)) => format!("moved to {to}"),
        _ => e.event_type.clone(),
    }
}

/// The task's state for a pick-up. `ttl_secs` is the lease time, so a silent holder is not
/// reported as present.
pub fn pickup_state(conn: &Connection, task_ref: &str, ttl_secs: i64) -> Result<PickupState> {
    let task = get_task(conn, task_ref)?.ok_or_else(|| anyhow::anyhow!("no task '{task_ref}'"))?;
    let holder = live_lease(conn, &task.id, ttl_secs)?;
    let mut checkpoints = list_checkpoints(conn, &task.id, MAX_CHECKPOINTS_PER_TASK as usize)?;
    let earlier_checkpoints = checkpoints.len().saturating_sub(1);
    let checkpoint = (!checkpoints.is_empty()).then(|| checkpoints.swap_remove(0));

    let mut log: Vec<LogEntry> = Vec::new();
    for e in list_task_events(conn, &task.id)? {
        // A lease start and finish move the task too; the move is what the reader wants.
        log.push(LogEntry {
            at: e.occurred_at.clone(),
            by: e.actor.clone().unwrap_or_default(),
            kind: "status",
            text: status_text(&e),
        });
    }
    for c in list_comments(conn, &task.id)? {
        if c.kind != "comment" {
            continue;
        }
        log.push(LogEntry {
            at: c.created_at,
            by: c.author,
            kind: "comment",
            text: clip(&c.body),
        });
    }
    // Both lists are oldest first already; one pass keeps the merge in time order.
    log.sort_by(|a, b| a.at.cmp(&b.at));
    let skip = log.len().saturating_sub(LOG_ENTRIES);
    let log: Vec<LogEntry> = log.into_iter().skip(skip).collect();

    let links = list_task_links(conn, &task.id)?;
    let notes: Vec<NoteRef> = provenance::for_task(conn, &task.id, NOTES_KEPT)?
        .into_iter()
        .map(|p| NoteRef {
            path: p.path,
            by: p.actor_id,
            at: p.written_at,
        })
        .collect();

    let mut changed = Vec::new();
    match &checkpoint {
        None => changed.push(
            "No checkpoint was left: nothing here says where the last session stopped. Read the log and the code before you start."
                .to_string(),
        ),
        Some(cp) => {
            for e in list_task_events(conn, &task.id)? {
                if later(conn, &e.occurred_at, &cp.created_at)? {
                    changed.push(format!(
                        "{} {}",
                        e.actor.as_deref().unwrap_or("someone"),
                        status_text(&e)
                    ));
                }
            }
            let comments = list_comments(conn, &task.id)?;
            let mut newer = 0usize;
            let mut last_by = String::new();
            for c in comments.iter().filter(|c| c.kind == "comment") {
                if c.author != cp.actor && later(conn, &c.created_at, &cp.created_at)? {
                    newer += 1;
                    last_by = c.author.clone();
                }
            }
            if newer > 0 {
                changed.push(format!(
                    "{newer} comment(s) by others since the checkpoint, the latest by {last_by}"
                ));
            }
            for l in &links {
                if later(conn, &l.created_at, &cp.created_at)? {
                    changed.push(format!("link added after the checkpoint: {} {}", l.kind, l.reference));
                }
            }
            for n in &notes {
                if n.by != cp.actor && later(conn, &n.at, &cp.created_at)? {
                    changed.push(format!(
                        "{} was written by {} after the checkpoint",
                        n.path, n.by
                    ));
                }
            }
        }
    }
    if !task.blocked_by.is_empty() {
        changed.push(format!("still blocked by {}", task.blocked_by.join(", ")));
    }
    changed.truncate(CHANGES_KEPT);

    Ok(PickupState {
        task,
        holder,
        checkpoint,
        earlier_checkpoints,
        log,
        links,
        notes,
        changed_since_checkpoint: changed,
    })
}
