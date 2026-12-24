//! A way back around a `host_run` command: take a restore point before it runs, close it after,
//! and remember it so Undo can be offered (`host_undo`, the walk-away summary).
//!
//! The host keeps the pictures in the repository (`hq-host`'s `restore`, `hq_core::restore_point`).
//! This is the hub's half: it decides how much a command needs a point, asks the host before the
//! command runs, and handles the answer.
//!
//! - A delete, move or copy, `git reset --hard` and `git clean` ([`walk_away::Kind::Reversible`])
//!   run under a walk-away charter only with a point (`Mode::Required`). If the host cannot take one
//!   (not a git repository, a file git ignores in the way, too much to keep, a host too old to know
//!   the method) the command does not run, and the step waits for the owner as it did before.
//! - Every other command a walk-away charter covers gets a point when the host can (`IfPossible`).
//! - The same shapes the owner approves on a card get a point when possible, so even a carded
//!   delete can be put back.
//! - A command that runs sealed in a project may change that project only with a point
//!   (`everyday::Changes`): one that is there to write does not run without it, any other runs as a
//!   look.
//! - Nothing else is touched: a read, a push, a background job.
//!
//! Governance sets [`RESTORE_ARG`] only on a call a charter covered. A caller's own value is
//! stripped before it, so the model cannot ask for less.

use anyhow::{Result, bail};
use hq_core::restore_point::{Begun, Mode, Sealed, command_head};
use serde_json::{Value, json};

use super::walk_away::{self, Kind};
use crate::agent_host::{AgentHostError, Host};

/// Set by the governance layer on a call a charter covered; never by a caller.
pub const RESTORE_ARG: &str = "_hq_native_restore";
const REQUIRED: &str = "required";
const IF_POSSIBLE: &str = "if_possible";

/// What the calls to a computer need. `Host` is the real one; a test supplies its own.
pub trait Link {
    fn name(&self) -> &str;
    fn call(&self, method: &str, params: &Value) -> Result<Value, AgentHostError>;
}

impl Link for Host {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn call(&self, method: &str, params: &Value) -> Result<Value, AgentHostError> {
        (**self).restore(method, params)
    }
}

/// How much the call needs a restore point.
pub fn mode(args: &Value) -> Mode {
    match args.get(RESTORE_ARG).and_then(Value::as_str) {
        Some(REQUIRED) => Mode::Required,
        Some(IF_POSSIBLE) => Mode::IfPossible,
        _ => match walk_away::kind(args) {
            Some(Kind::Reversible { .. }) => Mode::IfPossible,
            _ => Mode::Off,
        },
    }
}

/// Called by governance when a charter covers a `host_run` call: a delete, move, copy, reset or
/// clean needs a point, any other covered command gets one when it can.
pub fn mark_cover(args: &mut Value) {
    let value = match walk_away::kind(args) {
        Some(Kind::Reversible { .. }) => REQUIRED,
        Some(Kind::Command) => IF_POSSIBLE,
        _ => return,
    };
    if let Some(map) = args.as_object_mut() {
        map.insert(RESTORE_ARG.into(), Value::String(value.into()));
    }
}

fn paths_of(args: &Value) -> Vec<String> {
    match walk_away::kind(args) {
        Some(Kind::Reversible { paths }) => paths,
        _ => Vec::new(),
    }
}

fn why(e: &AgentHostError) -> String {
    match e {
        AgentHostError::Api { code, message }
            if code == "unsupported" || code == "unknown_method" =>
        {
            format!(
                "its host program is too old to keep restore points (update it with host_update): {message}"
            )
        }
        AgentHostError::Api { message, .. } => message.clone(),
        AgentHostError::Unreachable { detail, .. } => detail.clone(),
    }
}

/// Runs `run` with a restore point around it as `args` needs. `db` records the point so Undo can
/// be offered; without one the point still exists on the computer.
pub fn around(
    link: &dyn Link,
    db: Option<&hq_db::Database>,
    args: &Value,
    argv: &[String],
    run: impl FnOnce() -> Result<Value>,
) -> Result<Value> {
    around_with(link, db, args, argv, mode(args), |_| run())
}

/// Like [`around`], needing a point as `need` says, for a command that runs another way when none
/// could be kept: `run` is told why not.
pub fn around_with(
    link: &dyn Link,
    db: Option<&hq_db::Database>,
    args: &Value,
    argv: &[String],
    need: Mode,
    run: impl FnOnce(Option<&str>) -> Result<Value>,
) -> Result<Value> {
    if need == Mode::Off {
        return run(None);
    }
    let cwd = walk_away::folder(args);
    let begun = link
        .call(
            "host.restore_begin",
            &json!({ "cwd": cwd, "paths": paths_of(args) }),
        )
        .map_err(|e| why(&e))
        .and_then(|v| {
            serde_json::from_value::<Begun>(v).map_err(|_| "its answer was unreadable".to_string())
        });
    let begun = match begun {
        Ok(b) => b,
        Err(reason) if need == Mode::Required => bail!(
            "Nothing was run. This command may run without a card only when {} can keep a way back from it, and it could not: {reason}. If it is still needed, make the same call with full_access: true, which the owner approves on a card.",
            link.name()
        ),
        Err(reason) => {
            let mut outcome = run(Some(&reason))?;
            if outcome.get("restore_note").is_none() {
                outcome["restore_note"] = json!(format!(
                    "No restore point was kept for this command ({reason}), so it cannot be undone with host_undo."
                ));
            }
            return Ok(outcome);
        }
    };
    let label = command_head(argv);
    let ran = run(None);
    // Close the point even when the call failed on the way: the command may have changed files.
    let sealed = link
        .call(
            "host.restore_seal",
            &json!({ "cwd": cwd, "id": begun.id, "command": label }),
        )
        .map_err(|e| why(&e))
        .and_then(|v| {
            serde_json::from_value::<Sealed>(v).map_err(|_| "its answer was unreadable".to_string())
        });
    let mut outcome = ran?;
    match sealed {
        Ok(s) if s.kept => {
            if let Some(db) = db {
                let _ = hq_db::restore_points::record(
                    db,
                    &hq_db::restore_points::New {
                        id: &s.id,
                        host: link.name(),
                        cwd: &cwd,
                        command: &label,
                        changed: s.changed,
                        head_moved: s.head_moved,
                        walk_away: args.get(RESTORE_ARG).is_some(),
                    },
                    chrono::Utc::now().timestamp(),
                );
            }
            outcome["restore"] = json!({
                "id": s.id,
                "changed_files": s.changed,
                "files": s.files,
                "undo": format!("host_undo with action undo, host {}, cwd {cwd} and id {}", link.name(), s.id),
            });
        }
        Ok(_) => {}
        Err(reason) => {
            outcome["restore_note"] = json!(format!(
                "The command ran, but its restore point could not be closed ({reason}), so it cannot be undone with host_undo."
            ));
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests;
