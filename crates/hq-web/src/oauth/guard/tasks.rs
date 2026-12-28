//! A connector call that waits on the owner, as an MCP task (`io.modelcontextprotocol/tasks`):
//! the client is answered at once with a task id and asks after it, and the call runs when the
//! owner has said yes, so nobody has to send it again.
//!
//! The call still runs only on a signed approval, spent once, and only while the client asks with
//! a live token. A client that never asks leaves the approval for the same call sent again.

use super::{
    APPROVAL_TTL_HOURS, Call, Gate, Stop, attested_body, batch, declined, gate, log, lookup_failed,
    record_run, tool_text, unchanged, why_not_now,
};
use crate::WsState;
use crate::mcp_http::{CallCaller, call_tool, grant_allowlist, rpc_err, rpc_ok};
use axum::Json;
use hq_db::connector_requests::{self as requests, Run};
use hq_db::mcp_connector::GrantAccess;
use hq_db::mcp_tasks::{self as rows, State, Task};
use hq_db::value_items;
use hq_tools::own_approvals as own;
use serde_json::{Value, json};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

/// A task outlives the approval it waits on by an hour.
const WAITING_TTL_SECS: i64 = (APPROVAL_TTL_HOURS + 1) * 3600;
/// How long a finished task keeps its result for the client to fetch.
const RESULT_KEEP_SECS: i64 = 3600;
const POLL_WAITING_MS: u64 = 5_000;
const POLL_RUNNING_MS: u64 = 2_000;
/// The ask that starts the call waits this long for a quick tool, so it carries the result.
const FIRST_WAIT: Duration = if cfg!(test) {
    Duration::from_millis(500)
} else {
    Duration::from_secs(5)
};
/// One ask at a time decides whether a waiting task runs: the approval can be spent only once.
static DECIDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// This process, so a task it is running is told from one a restart cut off.
static RUNNER: LazyLock<String> = LazyLock::new(|| uuid::Uuid::new_v4().simple().to_string());

/// Keeps a waiting call as a task and answers with it. The same call sent again gets the same one.
pub(super) fn keep(
    state: &WsState,
    id: Value,
    body: &Value,
    grant: &GrantAccess,
    call: &Call,
    key: &str,
    stored: Option<&str>,
) -> Json<Value> {
    let now = crate::oauth::now();
    let expires = now + WAITING_TTL_SECS;
    let params = body["params"].to_string();
    let task = state.db.with_conn(|c| {
        if let Some(task) = rows::waiting_for_key(c, &grant.grant_id, key, now)? {
            rows::keep_until(c, &task.id, expires, now)?;
            return Ok(Task {
                expires_at: task.expires_at.max(expires),
                updated_at: now,
                ..task
            });
        }
        let new = rows::NewTask {
            id: &format!("task_{}", uuid::Uuid::new_v4().simple()),
            grant_id: &grant.grant_id,
            approval_key: key,
            call: &params,
            stored,
            tool: &call.tool,
            args_sha256: &call.digest,
        };
        rows::insert(c, &new, now, expires)
    });
    let task = match task {
        Ok(task) => task,
        Err(e) => {
            tracing::warn!("mcp tasks: keeping a call failed: {e}");
            let stop = lookup_failed();
            log(&state.db, &grant.grant_id, call, stop.outcome);
            return tool_text(id, stop.is_error, &stop.text);
        }
    };
    log(&state.db, &grant.grant_id, call, "pending");
    let message = waiting_message(&state.db, &grant.grant_id, &call.tool, key);
    let mut result = view(&task, "working", Some(&message));
    result["resultType"] = json!("task");
    result["pollIntervalMs"] = json!(POLL_WAITING_MS);
    rpc_ok(id, result)
}

/// `tasks/get`, `tasks/update` and `tasks/cancel`. A task is its grant's alone: every other
/// caller, a configured key included, is told there is no such task.
pub(crate) async fn request(
    state: &Arc<WsState>,
    id: Value,
    method: &str,
    body: &Value,
    grant: Option<&GrantAccess>,
    actor: &str,
) -> Json<Value> {
    let task_id = body["params"]["taskId"].as_str().unwrap_or_default();
    let unknown = |id| rpc_err(id, -32602, "Unknown or expired task");
    let Some(grant) = grant else {
        return unknown(id);
    };
    let task = match find(state, grant, task_id) {
        Ok(Some(task)) => task,
        Ok(None) => return unknown(id),
        Err(()) => return rpc_err(id, -32603, "HQ could not read its tasks just now"),
    };
    match method {
        "tasks/get" => match get(state, grant, actor, task_id).await {
            Some(result) => rpc_ok(id, result),
            None => unknown(id),
        },
        "tasks/cancel" => {
            cancel(state, grant, &task);
            rpc_ok(id, json!({}))
        }
        // HQ never asks for input through a task, so there is nothing to take.
        _ => rpc_ok(id, json!({})),
    }
}

fn find(state: &WsState, grant: &GrantAccess, task_id: &str) -> Result<Option<Task>, ()> {
    state
        .db
        .with_conn(|c| rows::get(c, &grant.grant_id, task_id, crate::oauth::now()))
        .map_err(|e| tracing::warn!("mcp tasks: reading a task failed: {e}"))
}

/// Cancels a waiting task and takes its card back. A running call cannot be stopped.
fn cancel(state: &WsState, grant: &GrantAccess, task: &Task) {
    let now = crate::oauth::now();
    let cancelled = state
        .db
        .with_conn(|c| rows::cancel(c, &task.id, now))
        .unwrap_or(false);
    if !cancelled {
        return;
    }
    let why = "the connection cancelled the call";
    if let Err(e) = hq_db::card_withdraw::withdraw_key(&state.db, &task.approval_key, why) {
        tracing::warn!("mcp tasks: withdrawing a card failed: {e}");
    }
    let call = logged(task);
    log(&state.db, &grant.grant_id, &call, "cancelled");
}

/// Where the task stands, running its call first when the owner's yes is in.
async fn get(
    state: &Arc<WsState>,
    grant: &GrantAccess,
    actor: &str,
    task_id: &str,
) -> Option<Value> {
    let deciding = DECIDING.lock().await;
    let task = find(state, grant, task_id).ok().flatten()?;
    match task.state {
        State::Done | State::Cancelled => Some(current(&task, "")),
        State::Running if task.runner.as_deref() == Some(RUNNER.as_str()) => {
            Some(current(&task, "Running."))
        }
        State::Running => {
            let text = "HQ restarted while this call was running. Check whether it happened \
                        before asking again.";
            end(state, &task, &logged(&task), failure(text), "error");
            find(state, grant, task_id)
                .ok()
                .flatten()
                .map(|t| current(&t, ""))
        }
        State::Waiting => {
            let started = decide(state, grant, actor, &task).await;
            drop(deciding);
            let message = match started {
                Decision::Waiting(message) => message,
                Decision::Ended => String::new(),
                Decision::Started(run) => {
                    // Past this wait the run goes on by itself and a later ask reads it.
                    let _ = tokio::time::timeout(FIRST_WAIT, run).await;
                    "Running.".into()
                }
            };
            find(state, grant, task_id)
                .ok()
                .flatten()
                .map(|t| current(&t, &message))
        }
    }
}

enum Decision {
    /// Still waiting, and why.
    Waiting(String),
    /// Over without running.
    Ended,
    Started(tokio::task::JoinHandle<()>),
}

/// Spends the owner's approval if it is there and starts the call; otherwise says where it stands.
async fn decide(state: &Arc<WsState>, grant: &GrantAccess, actor: &str, task: &Task) -> Decision {
    let params = task
        .call
        .as_deref()
        .and_then(|c| serde_json::from_str::<Value>(c).ok());
    let Some(params) = params else {
        let text = "HQ no longer has this call, so nothing ran. Send it again.";
        end(state, task, &logged(task), failure(text), "error");
        return Decision::Ended;
    };
    let body = json!({ "params": params });
    let call = Call::of(&body);
    let over = |stop: Stop| {
        end(state, task, &call, failure(&stop.text), stop.outcome);
        Decision::Ended
    };
    let declined = || declined(&state.db, &grant.grant_id, &task.approval_key);
    let waiting = || {
        let db = &state.db;
        Decision::Waiting(waiting_message(
            db,
            &grant.grant_id,
            &task.tool,
            &task.approval_key,
        ))
    };
    let spent = || Stop {
        outcome: "refused",
        is_error: true,
        text: "The approval for this call expired or was already used, so this task ran nothing. \
               Check whether the call already ran before asking again."
            .into(),
    };
    let allowed = grant_allowlist(grant.grant_scope);
    let reach = hq_mcp::reach::Reach::of(&state.db, actor, allowed);
    let marked = |tool: &str, args: &Value| reach.marked(allowed, actor, tool, args);
    // Looked at before the approval is spent: a computer that is off leaves the yes unused.
    if let Some(registry) = state.registry()
        && let Some(why) = why_not_now(&registry, &call, &marked).await
    {
        let Ok(latest) = value_items::latest_engagement_by_dedup(&state.db, &task.approval_key)
        else {
            return waiting();
        };
        return match value_items::RequestState::from_latest(latest, chrono::Utc::now()) {
            value_items::RequestState::Declined => over(declined()),
            value_items::RequestState::Ask => over(spent()),
            value_items::RequestState::Wait => {
                Decision::Waiting(format!("This call cannot run right now: {why}"))
            }
        };
    }
    match gate(&state.db, &task.approval_key) {
        None => Decision::Waiting("HQ could not check the owner's approvals just now.".into()),
        Some(Gate::Wait) => waiting(),
        Some(Gate::Declined) => over(declined()),
        Some(Gate::Ask) => over(spent()),
        Some(Gate::Run) => {
            if let Some(stop) = unchanged(state, &call, task.stored.as_deref()) {
                let db = &state.db;
                let _ =
                    requests::record_run(db, &task.approval_key, Run::Refused, Some(&stop.text));
                return over(stop);
            }
            let now = crate::oauth::now();
            let ours = state
                .db
                .with_conn(|c| rows::start(c, &task.id, &RUNNER, now))
                .unwrap_or(false);
            if !ours {
                return waiting();
            }
            let run = run(
                state.clone(),
                grant.clone(),
                actor.to_string(),
                task.clone(),
                body,
            );
            Decision::Started(tokio::spawn(run))
        }
    }
}

/// Runs an approved call and keeps what it answered.
async fn run(state: Arc<WsState>, grant: GrantAccess, actor: String, task: Task, body: Value) {
    let tool = {
        let (state, body, stored) = (state.clone(), body.clone(), task.stored.clone());
        tokio::spawn(async move {
            let call = Call::of(&body);
            if let Some(stored) = stored {
                let _ = call.approved.set(stored);
            }
            let allowed = grant_allowlist(grant.grant_scope);
            // As the owner's levels are now, not as they were when it was asked.
            let reach = hq_mcp::reach::Reach::of(&state.db, &actor, allowed);
            let caller = CallCaller {
                connector: Some(&grant.label),
                actor: Some(&actor),
                reach: Some(&reach),
                ..CallCaller::default()
            };
            let attested = attested_body(&state, &call, &body);
            call_tool(
                &state,
                Value::Null,
                attested.as_ref().unwrap_or(&body),
                allowed,
                caller,
            )
            .await
        })
    };
    let outcome = match tool.await {
        Ok(Json(mut reply)) if reply.get("error").is_some() => {
            json!({ "error": reply["error"].take() })
        }
        Ok(Json(mut reply)) => {
            let mut result = reply["result"].take();
            result["resultType"] = json!("complete");
            json!({ "result": result })
        }
        Err(_) => failure("HQ failed while running this call. Check whether it happened."),
    };
    let failed = outcome.get("error").is_some() || outcome["result"]["isError"] == true;
    record_run(&state.db, &task.approval_key, &outcome);
    let call = Call::of(&body);
    end(
        &state,
        &task,
        &call,
        outcome,
        if failed { "error" } else { "ok" },
    );
}

/// Ends a task with its outcome and logs it, once.
fn end(state: &WsState, task: &Task, call: &Call, outcome: Value, logged_as: &str) {
    let now = crate::oauth::now();
    let kept = state.db.with_conn(|c| {
        rows::finish(
            c,
            &task.id,
            &outcome.to_string(),
            now,
            now + RESULT_KEEP_SECS,
        )
    });
    match kept {
        Ok(true) => log(&state.db, &task.grant_id, call, logged_as),
        Ok(false) => {}
        Err(e) => tracing::warn!("mcp tasks: keeping a result failed: {e}"),
    }
}

/// A tool result that says why nothing, or not all, happened.
fn failure(text: &str) -> Value {
    json!({ "result": {
        "resultType": "complete",
        "content": [{ "type": "text", "text": text }],
        "isError": true,
    }})
}

/// What the call log needs of a task whose call may be gone.
fn logged(task: &Task) -> Call {
    Call {
        tool: task.tool.clone(),
        args: Value::Null,
        digest: task.args_sha256.clone(),
        via_hq_call: true,
        through_read: false,
        approved: Default::default(),
        why: None,
    }
}

fn waiting_message(db: &hq_db::Database, grant_id: &str, tool: &str, key: &str) -> String {
    let mut text = format!(
        "Waiting for the owner to approve this {tool} call in HQ (sent to their chat and the web \
         inbox). It has not run."
    );
    if let Ok(Some(request)) = requests::latest_by_key(db, grant_id, key) {
        text.push_str(&format!(" Request id {}.", request.id));
        if let Some(at) = request.lapses_at {
            text.push_str(&format!(" It lapses {} if nobody answers.", own::stamp(at)));
        }
    }
    if let Some(away) = own::away_line(db) {
        text.push(' ');
        text.push_str(&away);
    }
    text.push_str(batch::hint(tool));
    text
}

fn timestamp(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn view(task: &Task, status: &str, message: Option<&str>) -> Value {
    let mut view = json!({
        "taskId": task.id,
        "status": status,
        "createdAt": timestamp(task.created_at),
        "lastUpdatedAt": timestamp(task.updated_at),
        "ttlMs": (task.expires_at - task.created_at).max(0) * 1000,
    });
    if let Some(message) = message {
        view["statusMessage"] = json!(message);
    }
    view
}

/// The task as `tasks/get` answers it. `message` says why one that is not over is not.
fn current(task: &Task, message: &str) -> Value {
    let message = (!message.is_empty()).then_some(message);
    match task.state {
        State::Waiting | State::Running => {
            let mut view = view(task, "working", message);
            view["pollIntervalMs"] = json!(if task.state == State::Running {
                POLL_RUNNING_MS
            } else {
                POLL_WAITING_MS
            });
            view
        }
        State::Cancelled => view(task, "cancelled", None),
        State::Done => {
            let mut outcome: Value = task
                .outcome
                .as_deref()
                .and_then(|o| serde_json::from_str(o).ok())
                .unwrap_or_else(|| failure("HQ lost the result of this call."));
            if outcome.get("error").is_some() {
                let mut view = view(task, "failed", None);
                view["error"] = outcome["error"].take();
                view
            } else {
                let mut view = view(task, "completed", None);
                view["result"] = outcome["result"].take();
                view
            }
        }
    }
}
