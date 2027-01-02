//! Native task management: replaces ClickUp. Spaces > initiatives > tasks >
//! comments, tags as a join table (the primary filter/routing dimension).
//! Single write surface for both the MCP tool layer (`hq-tools::tasks`) and
//! the web REST layer (`hq-web::tasks_api`) — see docs/plans/native-tasks.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

pub const STATUS_TO_DO: &str = "to_do";
pub const STATUS_IN_PROGRESS: &str = "in_progress";
pub const STATUS_BLOCKED: &str = "blocked";
/// Owner-neutral handoff state (ClickUp's "ready for <person>" columns map here).
pub const STATUS_READY_FOR_REVIEW: &str = "ready_for_review";
pub const STATUS_COMPLETE: &str = "complete";

/// Every status a task may hold. Validation names these in its error.
pub const STATUSES: [&str; 5] = [
    STATUS_TO_DO,
    STATUS_IN_PROGRESS,
    STATUS_BLOCKED,
    STATUS_READY_FOR_REVIEW,
    STATUS_COMPLETE,
];

pub const EVENT_ENTERED_TO_DO: &str = "entered_to_do";
pub const EVENT_ENTERED_IN_PROGRESS: &str = "entered_in_progress";
pub const EVENT_ENTERED_BLOCKED: &str = "entered_blocked";
pub const EVENT_ENTERED_READY_FOR_REVIEW: &str = "entered_ready_for_review";
pub const EVENT_ENTERED_COMPLETE: &str = "entered_complete";

pub const PRIORITY_URGENT: &str = "urgent";
pub const PRIORITY_HIGH: &str = "high";
pub const PRIORITY_NORMAL: &str = "normal";
pub const PRIORITY_LOW: &str = "low";
const PRIORITY_MEDIUM_ALIAS: &str = "medium";

pub const PRIORITIES: [&str; 4] = [
    PRIORITY_URGENT,
    PRIORITY_HIGH,
    PRIORITY_NORMAL,
    PRIORITY_LOW,
];

/// Longest estimate accepted: a year of minutes. Anything larger is a typo.
pub const MAX_ESTIMATE_MINUTES: i64 = 525_600;

/// Largest page `list_tasks` returns. Larger lists are read with `offset`.
pub const MAX_LIST_LIMIT: usize = 500;

type ChangeHook = Box<dyn Fn() + Send + Sync>;

static CHANGE_HOOKS: std::sync::RwLock<Vec<ChangeHook>> = std::sync::RwLock::new(Vec::new());

/// Run `hook` after every task write in this process, so a watcher can react at
/// once instead of polling. Writes from other processes are not seen.
pub fn on_change(hook: impl Fn() + Send + Sync + 'static) {
    CHANGE_HOOKS
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .push(Box::new(hook));
}

fn changed() {
    for hook in CHANGE_HOOKS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
    {
        hook();
    }
}

/// Runs `f` in one write transaction that takes the write lock up front, so a
/// read-then-write sequence decides on the state it then changes. Joins a
/// transaction the caller already holds, which then owns the commit.
pub fn in_write_tx<T>(conn: &Connection, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    if !conn.is_autocommit() {
        return f(conn);
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let out = f(&tx)?;
    tx.commit()?;
    changed();
    Ok(out)
}

/// Refuses a status the board and every status query would not recognise.
pub fn validate_status(status: &str) -> Result<()> {
    if STATUSES.contains(&status) {
        return Ok(());
    }
    anyhow::bail!(
        "unknown status '{status}', expected one of {}",
        STATUSES.join(", ")
    )
}

/// Longest blocked reason or waiting-on text kept.
pub const MAX_BLOCK_TEXT_CHARS: usize = 500;

/// A one-line reason or waiting-on text, or an error when it is too long. Empty is `None`.
pub fn clean_block_text(field: &str, text: &str) -> Result<Option<String>> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control() && !leases::is_invisible(*c))
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.chars().count() > MAX_BLOCK_TEXT_CHARS {
        anyhow::bail!("{field} is longer than {MAX_BLOCK_TEXT_CHARS} characters");
    }
    Ok((!cleaned.is_empty()).then(|| cleaned.to_string()))
}

/// An estimate is a whole number of minutes, at least one.
pub fn validate_estimate(minutes: i64) -> Result<()> {
    if (1..=MAX_ESTIMATE_MINUTES).contains(&minutes) {
        return Ok(());
    }
    anyhow::bail!("estimate_minutes must be between 1 and {MAX_ESTIMATE_MINUTES}, got {minutes}")
}

pub fn validate_priority(priority: &str) -> Result<()> {
    canonical_priority(priority).map(|_| ())
}

/// The stored spelling of a priority. Agents often say "medium", so it is taken as `normal`.
pub fn canonical_priority(priority: &str) -> Result<&'static str> {
    let wanted = priority.trim().to_ascii_lowercase();
    if wanted == PRIORITY_MEDIUM_ALIAS {
        return Ok(PRIORITY_NORMAL);
    }
    if let Some(known) = PRIORITIES.iter().find(|p| **p == wanted) {
        return Ok(known);
    }
    anyhow::bail!(
        "unknown priority '{priority}', expected one of {}",
        PRIORITIES.join(", ")
    )
}

/// Fires the change hooks after a successful write, unless the connection is
/// inside a transaction: the transaction's owner fires them once it commits, so
/// a watcher never reads state that is about to roll back.
fn notify_on_ok<T>(conn: &Connection, result: Result<T>) -> Result<T> {
    if result.is_ok() {
        changed_outside_tx(conn);
    }
    result
}

pub(crate) fn changed_outside_tx(conn: &Connection) {
    if conn.is_autocommit() {
        changed();
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub slug: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Folder {
    pub id: String,
    pub space_id: String,
    pub name: String,
    pub slug: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Initiative {
    pub id: String,
    pub space_id: String,
    /// `None` = folderless, directly under the Space (ClickUp allows both).
    pub folder_id: Option<String>,
    pub name: String,
    pub slug: String,
    pub id_prefix: String,
    pub next_sequence: i64,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
    /// UTC timestamp the owner shelved the list. `None` = shown. Display only: its tasks
    /// stay valid for agents, the queue and the graph. See `shelf.rs`.
    pub shelved_at: Option<String>,
    /// The list this one was folded into. Its name, id and prefix resolve there. See `merge.rs`.
    pub merged_into: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Task {
    pub id: String,
    pub initiative_id: String,
    pub display_id: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: Option<String>,
    pub due_date: Option<String>,
    #[serde(skip_serializing)]
    pub clickup_task_id: Option<String>,
    pub created_by: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub updated_at: String,
    /// The last real work: a comment, checkpoint, lease, link, status move or edit. Unlike
    /// `updated_at`, bulk housekeeping does not move it (`task_last_activity`).
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub last_activity_at: String,
    /// `None` = top level. Sub-tasks nest one level only.
    pub parent_task_id: Option<String>,
    pub start_date: Option<String>,
    /// Populated by a `task_tags` join, not a raw column.
    pub tags: Vec<String>,
    /// Who the task is for (agents or people), from `task_assignees`. Tags say what it is about.
    pub assignees: Vec<String>,
    /// Internal ids of every task this one depends on (finish-to-start).
    pub depends_on: Vec<String>,
    /// Display ids of the dependencies that are not yet complete.
    pub blocked_by: Vec<String>,
    pub subtask_count: i64,
    pub subtask_done: i64,
    /// UTC `YYYY-MM-DD HH:MM:SS` of the first move into in_progress. `None` = unknown
    /// (legacy task) or never started; later attempts are in `list_task_events`.
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub work_started_at: Option<String>,
    /// UTC timestamp of the first move into ready_for_review, `None` as above.
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub first_ready_for_review_at: Option<String>,
    /// UTC timestamp of the latest move into complete, cleared when the task
    /// reopens. `None` = not complete, or completed before it was recorded.
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub completed_at: Option<String>,
    /// Planned effort in minutes. `None` = no estimate.
    pub estimate_minutes: Option<i64>,
    /// Why a blocked task is stuck. Cleared when it leaves blocked.
    pub blocked_reason: Option<String>,
    /// What a blocked task waits on: a person, a task, an outside thing.
    pub waiting_on: Option<String>,
    /// UTC timestamp of the move into blocked.
    pub blocked_since: Option<String>,
    /// A finished turn or an exit of a session on this task does not move it.
    pub long_horizon: bool,
    /// UTC timestamp it was removed (`task_delete`). `None` = not removed. A removed task
    /// leaves lists, the queue and the graph, and can only be restored or purged.
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub archived_at: Option<String>,
    /// UTC timestamp the owner shelved it. `None` = shown. Display only: a shelved task
    /// stays in the graph and can be changed and linked as usual. Whether the queue offers it
    /// is `hold`'s business, not this column's.
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub shelved_at: Option<String>,
    /// `parked` or `proposed`: kept out of the queue, the open counts and the stale pass, and
    /// refused a claim, until the owner or a named rule lifts it. `None` = a normal task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<String>,
    /// Moves on every change to the row. Send it back as `if_version` to apply an update only
    /// if nobody changed the task since you read it.
    pub version: i64,
    /// Caller-supplied idempotency key, unique within the task's space.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
}

/// One lifecycle transition. `list_task_events` returns them oldest first.
#[derive(Debug, Clone, Serialize)]
pub struct TaskEvent {
    pub id: i64,
    pub task_id: String,
    pub event_type: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub occurred_at: String,
    /// `None` on events recorded before the full log existed.
    pub from_status: Option<String>,
    pub to_status: Option<String>,
    /// Who made the move. `None` when the writer did not say, or before this was recorded.
    pub actor: Option<String>,
    /// The work lease the move was made under, if any.
    pub work_session_id: Option<String>,
}

/// The actor the web board writes under: a person using the app, as opposed to any agent. Agents
/// cannot take the name, so an event under it was made by someone at the board.
pub const WEB_ACTOR: &str = "web";

/// Who a write is made by, recorded on the events it produces.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteCtx<'a> {
    pub actor: Option<&'a str>,
    pub work_session_id: Option<&'a str>,
    /// The write is the owner's, made at the board. While completion is verified, this and a
    /// passing verdict are the only ways a task becomes complete. Agents and the supervisor
    /// never set it.
    pub owner: bool,
    /// A passing, applied verdict that allows the completion this write makes.
    pub verdict_id: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskComment {
    pub id: i64,
    pub task_id: String,
    pub author: String,
    pub body: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
    /// `comment`, or `message` for one agent session writing to another.
    pub kind: String,
    pub sender_session_id: Option<String>,
    pub to_session_id: Option<String>,
    pub reply_to: Option<i64>,
    #[serde(serialize_with = "crate::wire_time::utc_opt")]
    pub delivered_at: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TaskFilter {
    pub space_id: Option<String>,
    pub initiative_id: Option<String>,
    pub status: Option<String>,
    pub tag: Option<String>,
    pub priority: Option<String>,
    /// `Some(None)` = top-level tasks only; `Some(Some(id))` = that task's sub-tasks.
    pub parent_task_id: Option<Option<String>>,
    /// Page size, at most `MAX_LIST_LIMIT`. `None` = the maximum.
    pub limit: Option<usize>,
    pub offset: usize,
    /// `false` = tasks that are not removed (the default); `true` = only removed ones.
    pub archived: bool,
    /// Whether shelved tasks are listed. The default lists them, so agent reads are unchanged.
    pub shelf: Shelf,
    /// Tasks assigned to this name.
    pub assignee: Option<String>,
    /// Every word must appear in the title, description or display id (case-insensitive).
    pub search: Option<String>,
    /// Only tasks changed after this UTC `YYYY-MM-DD HH:MM:SS` (see `normalize_since`).
    pub updated_since: Option<String>,
    /// Only these tasks (by internal id). `Some(vec![])` matches nothing. Applied in the query,
    /// so paging and the total count the same set, instead of listing everything and keeping a few.
    pub ids: Option<Vec<String>>,
    pub sort: TaskSort,
}

/// Which side of the shelf a list reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shelf {
    /// Shelved and shown tasks alike.
    #[default]
    Include,
    /// Only tasks the owner has not shelved: the web's everyday view.
    Exclude,
    /// Only shelved tasks.
    Only,
}

impl Shelf {
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "include" | "" => Ok(Self::Include),
            "exclude" => Ok(Self::Exclude),
            "only" => Ok(Self::Only),
            other => anyhow::bail!("unknown shelf '{other}', expected include, exclude or only"),
        }
    }
}

/// How a task list is ordered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TaskSort {
    /// Latest write first.
    #[default]
    Updated,
    /// Latest real work first (`Task::last_activity_at`).
    Activity,
    /// Newest first.
    Created,
    /// Most urgent first, then soonest due, then oldest.
    Priority,
}

impl TaskSort {
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "updated" | "" => Ok(Self::Updated),
            "activity" => Ok(Self::Activity),
            "created" => Ok(Self::Created),
            "priority" => Ok(Self::Priority),
            other => anyhow::bail!(
                "unknown sort '{other}', expected activity, updated, created or priority"
            ),
        }
    }
}

/// Most assignees one task keeps.
pub const MAX_ASSIGNEES: usize = 20;

/// A time given as `YYYY-MM-DD HH:MM:SS`, ISO 8601 (`...T...Z`) or a bare date, as the UTC
/// `YYYY-MM-DD HH:MM:SS` the database compares against.
pub fn normalize_since(text: &str) -> Result<String> {
    let text = text.trim();
    let parsed = chrono::DateTime::parse_from_rfc3339(text)
        .map(|d| d.naive_utc())
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S"))
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S"))
        .or_else(|_| {
            chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .map(|d| d.and_hms_opt(0, 0, 0).unwrap_or_default())
        })
        .map_err(|_| anyhow::anyhow!("updated_since must be a UTC time such as 2026-10-09 12:00:00 or 2026-10-09T12:00:00Z, got '{text}'"))?;
    Ok(parsed.format("%Y-%m-%d %H:%M:%S").to_string())
}

/// Everything a new task needs besides its id and initiative.
#[derive(Debug, Clone, Default)]
pub struct NewTask<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub priority: Option<&'a str>,
    pub due_date: Option<&'a str>,
    pub start_date: Option<&'a str>,
    /// Id or display id of the parent; the sub-task must share its initiative.
    pub parent_task_id: Option<&'a str>,
    pub tags: &'a [String],
    pub assignees: &'a [String],
    pub created_by: &'a str,
    /// Idempotency key, unique per space. See `create_task_dedup`.
    pub external_id: Option<&'a str>,
    pub estimate_minutes: Option<i64>,
    pub long_horizon: bool,
}

/// A field left `None` is untouched. The `Option<Option<String>>` fields
/// distinguish "don't touch" from "clear to NULL".
#[derive(Debug, Clone, Default)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub priority: Option<Option<String>>,
    pub due_date: Option<Option<String>>,
    pub start_date: Option<Option<String>>,
    pub parent_task_id: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
    pub estimate_minutes: Option<Option<i64>>,
    pub blocked_reason: Option<Option<String>>,
    pub waiting_on: Option<Option<String>>,
    pub long_horizon: Option<bool>,
    /// Replaces the whole assignee list.
    pub assignees: Option<Vec<String>>,
    /// Apply only when the task's `version` still equals this; otherwise the update is refused
    /// and the current values are returned in the error.
    pub if_version: Option<i64>,
    /// Add or remove single tags and assignees without replacing the set, so two writers
    /// changing different entries never undo each other.
    pub add_tags: Vec<String>,
    pub remove_tags: Vec<String>,
    pub add_assignees: Vec<String>,
    pub remove_assignees: Vec<String>,
}

#[cfg(test)]
mod activity_tests;
mod archive;
mod board;
mod briefing;
mod bulk;
#[cfg(test)]
mod bulk_tests;
mod calibration;
#[cfg(test)]
mod calibration_tests;
mod checkpoints;
mod crud;
mod due;
mod field_changes;
mod free;
#[cfg(test)]
mod free_tests;
mod handover;
mod hold;
#[cfg(test)]
mod hold_tests;
#[cfg(test)]
mod hygiene_tests;
mod inbox;
#[cfg(test)]
mod inbox_tests;
#[cfg(test)]
mod job_tests;
mod job_unblocks;
mod jobs;
mod leases;
mod links;
mod merge;
#[cfg(test)]
mod merge_tests;
mod messages;
mod names;
mod now;
mod org;
mod origin;
mod outside_work;
mod overview;
#[cfg(test)]
mod overview_tests;
mod pickup;
mod queue;
mod quiet;
#[cfg(test)]
mod quiet_tests;
mod refs;
mod related;
mod reverify;
mod rework;
mod rollout;
#[cfg(test)]
mod rollout_tests;
mod rollup;
#[cfg(test)]
mod rollup_tests;
mod rows;
mod search;
#[cfg(test)]
mod search_tests;
mod shadow;
mod shelf;
#[cfg(test)]
mod shelf_tests;
mod stale;
mod stale_pass;
mod sweeps;
#[cfg(test)]
mod takeover_tests;
#[cfg(test)]
mod tests;
mod tidy;
#[cfg(test)]
mod tidy_tests;
mod time;
mod unblock;
mod verification;
#[cfg(test)]
mod verification_tests;
#[cfg(test)]
mod version_tests;
mod veto;
mod waits;

pub use archive::*;
pub use board::*;
pub use briefing::*;
pub use bulk::*;
pub use calibration::*;
pub use checkpoints::*;
pub use crud::*;
pub use due::*;
pub use field_changes::{FieldChange, Marks, diff as field_diff, diff_marks, marks};
pub use free::*;
pub use handover::*;
pub use hold::*;
pub use inbox::*;
pub use job_unblocks::*;
pub use jobs::*;
pub use leases::*;
pub use links::*;
pub use merge::*;
pub use messages::*;
pub use names::*;
pub use now::*;
pub use org::*;
pub use origin::{is_origin_tainted, mark_origin_tainted, names_origin_tainted};
pub use outside_work::*;
pub use overview::{INITIATIVE_AGE_COLUMNS, initiative_ages, overview};
pub use pickup::*;
pub use queue::*;
pub use quiet::*;
pub use refs::*;
pub use related::*;
pub use reverify::*;
pub use rework::*;
pub use rollout::*;
pub(crate) use rollup::quiet_review_sql;
pub use rollup::*;
use rows::*;
pub use rows::{list_task_events, validate_date};
pub use search::*;
pub use shadow::*;
pub use shelf::*;
pub use stale::*;
pub use stale_pass::*;
pub use sweeps::*;
pub use tidy::*;
pub use time::*;
pub use unblock::*;
pub use verification::*;
pub use veto::*;
pub use waits::*;
