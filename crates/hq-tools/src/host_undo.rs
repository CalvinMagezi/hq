//! `host_undo`: put back what a command changed on a computer, from a restore point.
//!
//! `host_run` takes a restore point around a delete, move, copy, reset or clean, and around any
//! command a walk-away charter covers (`host_run/restore.rs`). `list` says which commands have one
//! (no card). `undo` puts back what one command changed after one card; the host puts a file back
//! only while it still is what the command left, so nothing done after the command is touched, and
//! it says which files it left (`hq-host`'s `restore`).
//!
//! The computer and the folder come from HQ's own record of the point, never from the call: a
//! caller names a point id and the computer it was made on, nothing else becomes a path. After a
//! spent approval the governance layer sets [`MARKER_ARG`] to the digest of the approved arguments
//! and `undo` does nothing without it. A helper, a connector, a team or a turn with nobody to ask
//! never runs it. The owner's own Undo (the end summary, the web and the phone) does not go
//! through a chat card: the owner pressed it.

#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::restore_point::{Undone, valid_id};
use hq_db::Database;
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, blocking};
use crate::host_run::restore::Link;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "host_undo";
/// Set by the governance layer after the owner approved exactly this call; never by a caller.
pub const MARKER_ARG: &str = "_hq_native_host_undo";
const MAX_HOST_CHARS: usize = 80;
/// How far back a list looks, in days (the host keeps a point this long).
const LIST_DAYS: i64 = hq_core::restore_point::KEEP_DAYS;
const LIST_MAX: usize = 30;

/// Whether this call changes a computer: only `undo` does.
pub fn changes_computer(args: &Value) -> bool {
    arg_str(args, "action") == "undo"
}

fn host_word(args: &Value) -> String {
    arg_str(args, "host").trim().to_string()
}

fn id_word(args: &Value) -> String {
    arg_str(args, "id").trim().to_string()
}

/// Why a call may not be asked about at all, or `None`. Checked before any card is made and again
/// in the tool, so a refusal never costs the owner an approval.
pub fn refusal(args: &Value) -> Option<String> {
    match arg_str(args, "action").as_str() {
        "" | "list" => return None,
        "undo" => {}
        other => return Some(format!("unknown action '{other}': use list or undo")),
    }
    if crate::host_update::acting_for_another(args) {
        return Some(
            "Only the owner's own chat can put back a computer's files, not a helper, a team or a connector."
                .into(),
        );
    }
    let host = host_word(args);
    let plain_host = !host.is_empty()
        && host.chars().count() <= MAX_HOST_CHARS
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !plain_host {
        return Some(
            "Name the computer the point was made on (host), as host_undo list shows it.".into(),
        );
    }
    if !valid_id(&id_word(args)) {
        return Some("Give the restore point's id (id) from host_undo list.".into());
    }
    None
}

/// Whether the owner approved exactly this call.
pub fn authorised(args: &Value) -> bool {
    args.get(MARKER_ARG)
        .and_then(Value::as_str)
        .is_some_and(|m| m == hq_core::approval_key::args_digest(args))
}

/// The card's account of what an undo does, built from the arguments alone, never from anything
/// the model says about itself. `None` for a call that changes nothing.
pub fn describe(args: &Value) -> Option<String> {
    if !changes_computer(args) {
        return None;
    }
    Some(format!(
        "This puts back the files that one earlier command changed on {host}: restore point {id}.\n\n\
         The computer compares the folder with what the command left and puts a file back only if it \
         still is exactly that: a file you or a helper changed after the command is left as it is and \
         named. Nothing else is touched and no commit is rewritten, except that a branch the command \
         moved is moved back when nothing has been committed on it since. HQ tells you what came back \
         and what was left.",
        host = host_word(args),
        id = id_word(args),
    ))
}

fn host_error(name: &str, e: &AgentHostError) -> anyhow::Error {
    match e {
        AgentHostError::Api { code, .. } if code == "unsupported" || code == "unknown_method" => {
            anyhow::anyhow!(
                "{name} cannot put files back yet: its host program is too old to know how. Update it with host_update, then try again."
            )
        }
        AgentHostError::Api { code, message } => {
            anyhow::anyhow!("{name} did not put anything back ({code}): {message}")
        }
        AgentHostError::Unreachable { host, detail } => {
            anyhow::anyhow!("{host} did not answer: {detail}")
        }
    }
}

fn ago(secs: i64) -> String {
    match secs {
        s if s < 90 => "a minute ago".into(),
        s if s < 3600 => format!("{} minutes ago", s / 60),
        s if s < 86_400 => format!("{} hours ago", s / 3600),
        s => format!("{} days ago", s / 86_400),
    }
}

/// The points HQ knows of, newest first, for the owner's chat.
pub fn list(db: &Database, now: i64) -> Result<Value> {
    let rows = hq_db::restore_points::since(db, now - LIST_DAYS * 86_400, LIST_MAX)?;
    let points: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.id,
                "host": r.host,
                "folder": r.cwd,
                "command": r.command,
                "files_changed": r.changed,
                "branch_moved": r.head_moved,
                "ran": ago(now - r.created_at),
                "state": r.state,
                "while_walking_away": r.walk_away,
            })
        })
        .collect();
    let next = if points.is_empty() {
        "No command has a restore point right now. A restore point is kept for a delete, move, copy, reset or clean, and for commands run while walking away.".to_string()
    } else {
        "Tell the owner what each command was and when it ran. To put one back, call host_undo with action undo, its host and id; the owner approves that on a card.".to_string()
    };
    Ok(json!({ "points": points, "next": next }))
}

/// Lines for a walk-away's end summary: the steps run while away that have a restore point and
/// have not been put back, newest first. Folder names only, never a path or an argument.
pub fn summary_lines(db: &Database, from: i64, to: i64) -> Vec<String> {
    const MAX: usize = 10;
    let rows: Vec<_> = hq_db::restore_points::since(db, from, 200)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.walk_away && r.created_at <= to && r.state == "ready")
        .collect();
    if rows.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "{} step{} can be put back. Tell HQ in the chat to undo one, with its id:",
        rows.len(),
        if rows.len() == 1 { "" } else { "s" }
    )];
    for r in rows.iter().take(MAX) {
        let folder = r.cwd.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        lines.push(format!(
            "  - {} in {folder}: {} file{} ({})",
            r.command,
            r.changed,
            if r.changed == 1 { "" } else { "s" },
            r.id
        ));
    }
    if rows.len() > MAX {
        lines.push(format!("  - and {} more", rows.len() - MAX));
    }
    lines
}

/// What an undo did, in the owner's words.
pub fn undone_reply(name: &str, cwd: &str, u: &Undone) -> Value {
    let left: Vec<Value> = u
        .left
        .iter()
        .map(|l| json!({ "file": l.path, "left_because": l.why }))
        .collect();
    let mut line = format!(
        "{name}: put back {} file{} and removed {} the command had made",
        u.restored,
        if u.restored == 1 { "" } else { "s" },
        u.removed
    );
    if u.head_restored {
        line.push_str(", and moved the branch back");
    }
    if !u.left.is_empty() {
        line.push_str(&format!(
            "; left {} as {} changed since",
            u.left.len(),
            if u.left.len() == 1 {
                "it was"
            } else {
                "they were"
            }
        ));
    }
    if let Some(note) = &u.head_note {
        line.push_str(&format!("; {note}"));
    }
    line.push('.');
    json!({
        "ok": u.complete(),
        "host": name,
        "folder": cwd,
        "restored": u.restored,
        "removed": u.removed,
        "left": left,
        "branch_moved_back": u.head_restored,
        "tell_the_owner": line,
    })
}

/// Puts back what a point recorded, after the owner approved exactly `args`. `db` is HQ's record.
pub fn undo(link: &dyn Link, db: &Database, args: &Value, now: i64) -> Result<Value> {
    if let Some(why) = refusal(args) {
        bail!(why);
    }
    if !authorised(args) {
        bail!(
            "Putting files back needs the owner's approval of exactly this call, which only the owner's own chat in its normal permission mode can get. Nothing was changed. Ask the owner."
        );
    }
    let id = id_word(args);
    let Some(row) = hq_db::restore_points::get(db, &id)?.filter(|r| r.host == host_word(args))
    else {
        bail!(
            "HQ has no restore point {id} on {}. host_undo list shows the ones it has.",
            host_word(args)
        );
    };
    if row.state != "ready" {
        bail!("Restore point {id} was already used ({}).", row.state);
    }
    let raw = link
        .call("host.restore_undo", &json!({ "cwd": row.cwd, "id": id }))
        .map_err(|e| host_error(link.name(), &e))?;
    let done: Undone = serde_json::from_value(raw)
        .map_err(|_| anyhow::anyhow!("{} answered with something HQ cannot read", link.name()))?;
    let _ = hq_db::restore_points::mark(db, &row.host, &id, !done.complete(), now);
    Ok(undone_reply(link.name(), &row.cwd, &done))
}

pub struct HostUndoTool {
    db: Arc<Database>,
}

impl HostUndoTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for HostUndoTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Put back what a command changed on a computer. HQ keeps a restore point around a delete, move, copy, reset or clean run with host_run, and around commands run while walking away. `list` (no approval) shows them: command, folder, how many files changed, how long ago. `undo` puts one back after the owner approves it on a card: files the command changed or removed come back only while they still are what the command left, so work done since is never overwritten, and the answer names any file it left."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list", "undo"], "default": "list" },
                "host": { "type": "string", "description": "undo: the computer the point was made on, as list shows it" },
                "id": { "type": "string", "description": "undo: the restore point's id from list" }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        match refusal(args) {
            Some(message) => hq_core::types::ValidationResult::Err {
                message,
                error_code: 0,
                behavior: hq_core::types::ValidationBehavior::Block,
            },
            None => hq_core::types::ValidationResult::ok(),
        }
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(why) = refusal(&args) {
            bail!(why);
        }
        let db = self.db.clone();
        let now = chrono::Utc::now().timestamp();
        if !changes_computer(&args) {
            return blocking(move || list(&db, now)).await?;
        }
        let named = host_word(&args);
        let host = blocking(move || crate::agent_host::host(Some(&named))).await??;
        blocking(move || undo(&host, &db, &args, now)).await?
    }
}
