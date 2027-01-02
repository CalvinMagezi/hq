//! Native task management tools: replaces ClickUp. Spaces > initiatives >
//! tasks > comments, tags as the filter/routing dimension. Unlike Missions
//! (creation is chat-flow only), task creation is a direct tool in both
//! directions — agents and humans both create/update tasks. See
//! docs/plans/native-tasks for the design.

use hq_core::config::TasksConfig;
use hq_db::Database;
use hq_vault::VaultClient;
use std::path::PathBuf;
use std::sync::Arc;

use hq_tool_api::registry::HqTool;

pub mod activity;
mod compact;
mod field_ledger;
mod from_note;
mod json;
pub mod next_step;
use crate::task_placement as placement;
pub mod bulk_plan;
mod completed;
mod tools_board;
mod tools_bulk;
mod tools_claim;
mod tools_comment;
mod tools_graph;
mod tools_history;
mod tools_job;
mod tools_lease;
mod tools_links;
mod tools_ops;
mod tools_org;
mod tools_read;
mod tools_remove;
mod tools_shelf;
mod tools_task;
mod tools_time;
mod tools_verify;
pub mod verify;
pub use completed::{TASK_COMPLETED_SOURCE, completion_item, notify_completed};

use activity::TaskActivityTool;
use from_note::TaskCreateFromNoteTool;
pub use json::{
    TASK_AUDIT_SOURCE, TASK_AUTONOMY_SOURCE, TASK_BRIEFING_SOURCE, TASK_EXCEPTION_SOURCE,
    TASK_QUEUE_ALERT_SOURCE, TASK_REVIEW_SOURCE, TASK_VETO_SOURCE, apply_dependency_changes,
    notify_audit_digest, notify_autonomy_withdrawn, notify_briefing, notify_owner_exception,
    notify_queue_alert, notify_ready_for_review, notify_veto_window, task_json,
    task_json_with_warnings, task_review_link, unblocked_by_transition,
};
pub use placement::{
    Placement, create_task_in, derive_id_prefix, find_or_create_folder, find_or_create_initiative,
    resolve_space_id, slug,
};
use tools_board::{TaskInboxTool, TaskPickupTool, WorkBoardTool};
use tools_bulk::{TaskCreateManyTool, TaskUpdateManyTool};
use tools_comment::*;
use tools_graph::TaskRelatedTool;
use tools_job::{TaskJobTool, TaskUnblocksTool};
pub(crate) use tools_lease::is_outside_agent;
use tools_lease::*;
pub use tools_lease::{lease_ttl_secs, task_settings};
use tools_links::*;
use tools_ops::{InitiativeProgressTool, TaskStaleTool};
use tools_org::*;
use tools_read::*;
use tools_remove::*;
use tools_shelf::*;
pub use tools_task::TAINTED_SESSION_ARG;
use tools_task::*;
use tools_time::TaskTimeReportTool;
use tools_verify::TaskVerifyTool;

pub fn create_task_tools(
    vault_path: PathBuf,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
) -> Vec<Box<dyn HqTool>> {
    create_task_tools_from_config(vault_path, vault, db, None)
}

/// The tools for a process that loads its own configuration (the MCP server, HQ's chat
/// sessions). It records the completion policy only when that configuration was really read:
/// a process that fell back to defaults would otherwise switch verification off for everyone.
pub fn create_task_tools_from_config(
    vault_path: PathBuf,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    origin_thread: Option<String>,
) -> Vec<Box<dyn HqTool>> {
    let (settings, read) = task_settings_read();
    build_task_tools(
        vault_path,
        vault,
        db,
        settings,
        origin_thread,
        Arc::new(verify::GhCli),
        read,
    )
}

/// `create_task_tools` with explicit task settings, for tests and callers that
/// already hold the loaded config.
pub fn create_task_tools_with(
    vault_path: PathBuf,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    settings: TasksConfig,
) -> Vec<Box<dyn HqTool>> {
    create_task_tools_for_chat(vault_path, vault, db, settings, None)
}

/// The tools for one web chat. A task it creates gets that thread as its origin
/// link, with nothing for the agent to remember.
pub fn create_task_tools_for_chat(
    vault_path: PathBuf,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    settings: TasksConfig,
    origin_thread: Option<String>,
) -> Vec<Box<dyn HqTool>> {
    build_task_tools(
        vault_path,
        vault,
        db,
        settings,
        origin_thread,
        Arc::new(verify::GhCli),
        true,
    )
}

/// The task tools reading GitHub through `gh`. The release check is the only tool code that does;
/// tests pass a client with canned answers.
pub(crate) fn build_task_tools(
    vault_path: PathBuf,
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    settings: TasksConfig,
    origin_thread: Option<String>,
    gh: Arc<dyn verify::GitHubRead>,
    record_policy: bool,
) -> Vec<Box<dyn HqTool>> {
    // The completion policy lives in the database, so the web server, the daemon and an MCP
    // server all meet the same rule. A process that holds a configuration it really read writes
    // it there (the daemon also does, on every verification pass); one that fell back to defaults
    // leaves the owner's policy alone.
    if record_policy
        && let Err(e) = db.with_conn(|c| {
            hq_db::tasks::sync_verification_policy(c, &settings.verification).map(|_| ())
        })
    {
        tracing::warn!(error = %e, "could not record the task verification policy");
    }
    let create = || TaskCreateTool {
        settings: settings.clone(),
        origin_thread: origin_thread.clone(),
        db: db.clone(),
    };
    let update = || TaskUpdateTool {
        settings: settings.clone(),
        vault_path: vault_path.clone(),
        db: db.clone(),
        gh: gh.clone(),
    };
    vec![
        Box::new(create()),
        Box::new(TaskCreateManyTool { inner: create() }),
        Box::new(bulk_plan::TaskBulkTool { db: db.clone() }),
        Box::new(TaskUpdateManyTool { inner: update() }),
        Box::new(TaskListTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskGetTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(update()),
        Box::new(TaskRelatedTool { db: db.clone() }),
        Box::new(TaskJobTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskUnblocksTool { db: db.clone() }),
        Box::new(tools_ops::TaskOverviewTool { db: db.clone() }),
        Box::new(TaskDeleteTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskRestoreTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskShelveTool { db: db.clone() }),
        Box::new(TaskUnshelveTool { db: db.clone() }),
        Box::new(TaskShelveCompletedTool { db: db.clone() }),
        Box::new(InitiativeShelveTool { db: db.clone() }),
        Box::new(TaskCommentAddTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskCommentListTool { db: db.clone() }),
        Box::new(tools_history::TaskHistoryTool { db: db.clone() }),
        Box::new(TaskClaimTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskVerifyTool { db: db.clone() }),
        Box::new(TaskInboxTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskPickupTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(WorkBoardTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskNextTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskHeartbeatTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskReleaseTool {
            settings: settings.clone(),
            vault_path: vault_path.clone(),
            db: db.clone(),
            gh: gh.clone(),
        }),
        Box::new(TaskTimeReportTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskStaleTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(InitiativeProgressTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskLinkAddTool {
            settings: settings.clone(),
            db: db.clone(),
        }),
        Box::new(TaskLinkRemoveTool { db: db.clone() }),
        Box::new(TaskLinkListTool { db: db.clone() }),
        Box::new(SpaceListTool { db: db.clone() }),
        Box::new(SpaceCreateTool { db: db.clone() }),
        Box::new(SpaceUpdateTool { db: db.clone() }),
        Box::new(FolderListTool { db: db.clone() }),
        Box::new(FolderCreateTool { db: db.clone() }),
        Box::new(InitiativeListTool { db: db.clone() }),
        Box::new(InitiativeCreateTool { db: db.clone() }),
        Box::new(InitiativeMergeTool { db: db.clone() }),
        Box::new(TaskActivityTool {
            vault: vault.clone(),
            db: db.clone(),
        }),
        Box::new(TaskCreateFromNoteTool { vault, db }),
    ]
}

#[cfg(test)]
mod board_tests;
#[cfg(test)]
mod compact_tests;
#[cfg(test)]
mod field_ledger_tests;
#[cfg(test)]
mod job_tool_tests;
#[cfg(test)]
mod org_tests;
#[cfg(test)]
mod team_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod verify_tests;
