//! One call that turns a request from outside HQ (an MCP client) into tracked
//! work: an HQ task, a coding-agent session linked to it, and the owner's one
//! main chat watching the session so its finished turns, blocks and Drive land in
//! the UI instead of the relay. Calling it again for the same work returns what
//! exists rather than starting a second session.

use anyhow::{Result, anyhow, bail};
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

use super::{GoalText, Liveness, NewWatch, SpawnRequest};
use crate::agent_host::{Host, HostBackend};
use crate::task_placement::{Placement, create_task_in};
use hq_tool_api::util::generate_id;

const CREATED_BY: &str = "mcp-handoff";
pub(super) const DEFAULT_SPACE: &str = "personal";
const DEFAULT_INITIATIVE: &str = "Inbox";
pub(super) const ACCEPTANCE_HEADING: &str = "Acceptance criteria:";

/// The acceptance criteria a task's description carries under `ACCEPTANCE_HEADING`, if any.
pub(super) fn acceptance_of(description: &str) -> Option<String> {
    let (_, after) = description.split_once(ACCEPTANCE_HEADING)?;
    non_blank(after).map(str::to_string)
}

/// Two handoffs for the same work must not both find "no session yet" and each
/// start one, so the check and the launch run under one lock per process.
static HANDOFF_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What the caller asked for. Blank strings count as absent. Owned, because the
/// handoff runs on its own task (see `handoff`).
#[derive(Debug, Clone, Default)]
pub struct HandoffRequest {
    pub title: String,
    pub description: String,
    /// Observable conditions that show the work is done.
    pub acceptance: String,
    pub harness: String,
    pub cwd: String,
    /// Idempotency key for the task, unique per space.
    pub external_id: String,
    /// An existing task to work on instead of filing one.
    pub task_id: String,
    pub prompt: String,
    pub space_id: String,
    pub initiative: String,
    /// Whether a session this handoff starts is driven by HQ. Always, except for a start over the
    /// handoff key or from a claude.ai connection (`handoff_drives_new`).
    pub drive_new: bool,
    /// What the session is for; `None` is the harness's default.
    pub purpose: Option<super::Purpose>,
    /// The model to start the harness on; blank is the harness's own default.
    pub model: String,
    /// Start in a worktree of its own (see `SpawnRequest::worktree`).
    pub worktree: Option<crate::agent_host::WorktreeBase>,
    /// Paths it writes to in a shared folder (see `SpawnRequest::owns`).
    pub owns: Vec<String>,
    /// The command policy to run under; blank is its purpose's.
    pub policy: String,
    /// The team root the new session joins, and its depth there, already checked
    /// (`team::join`).
    pub team: Option<(String, i64)>,
    /// Who started it (`registry::ORIGIN_*`); blank when nobody said.
    pub origin: String,
    /// The web chat the handoff was asked for in, if any.
    pub chat: Option<String>,
}

fn non_blank(s: &str) -> Option<&str> {
    Some(s.trim()).filter(|s| !s.is_empty())
}

fn task_description(description: &str, acceptance: &str) -> String {
    match (non_blank(description), non_blank(acceptance)) {
        (Some(d), Some(a)) => format!("{d}\n\n{ACCEPTANCE_HEADING}\n{a}"),
        (Some(d), None) => d.to_string(),
        (None, Some(a)) => format!("{ACCEPTANCE_HEADING}\n{a}"),
        (None, None) => String::new(),
    }
}

/// What the agent is told when the caller wrote no prompt of their own.
pub(super) fn default_prompt(task: &t::Task, acceptance: &str) -> String {
    let mut prompt = format!("Work on HQ task {}: {}", task.display_id, task.title);
    if let Some(d) = non_blank(&task.description) {
        prompt.push_str(&format!("\n\n{d}"));
    }
    if let Some(a) = non_blank(acceptance).filter(|a| !task.description.contains(a)) {
        prompt.push_str(&format!("\n\n{ACCEPTANCE_HEADING}\n{a}"));
    }
    prompt.push_str(
        "\n\nWhen you finish, stop and summarize what you changed and how you checked it.",
    );
    prompt
}

/// The prompt a `work_intake` call with `args` would type that its arguments do not
/// spell out: the stored task's text, when the call writes no `prompt` of its own and works on a
/// task already filed (`task_id`, or an `external_id` an earlier call used). `None` when the
/// arguments carry everything the agent will be told. An approval of the call is bound to this
/// text, so an edit to the task after the owner approved needs a new approval.
pub fn stored_prompt(conn: &rusqlite::Connection, args: &Value) -> Result<Option<String>> {
    let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
    if non_blank(arg("prompt")).is_some() {
        return Ok(None);
    }
    let acceptance = [arg("acceptance"), arg("done_criteria")]
        .into_iter()
        .find(|a| non_blank(a).is_some())
        .unwrap_or_default();
    let task = if let Some(id) = non_blank(arg("task_id")) {
        t::get_task(conn, id)?
    } else if let Some(external) = non_blank(arg("external_id")) {
        let space = non_blank(arg("space_id")).unwrap_or(DEFAULT_SPACE);
        t::find_by_external_id(conn, space, external)?
    } else {
        None
    };
    Ok(task.map(|task| default_prompt(&task, acceptance)))
}

fn links(thread: Option<&str>, task_id: &str) -> Value {
    json!({
        "chat": thread.map(|t| format!("/chat/{t}")),
        "task": format!("/tasks/{task_id}"),
    })
}

fn task_view(task: &t::Task, created: bool) -> Value {
    json!({
        "id": task.id,
        "display_id": task.display_id,
        "title": task.title,
        "status": task.status,
        "created": created,
        "deduplicated": !created,
    })
}

/// The task this handoff is about: the one named, the one an earlier call with
/// the same `external_id` filed, or a new one. The flag says it was just created.
fn resolve_or_file_task(db: &Arc<Database>, req: &HandoffRequest) -> Result<(t::Task, bool)> {
    let external = non_blank(&req.external_id);
    if let Some(existing) = non_blank(&req.task_id) {
        if external.is_some() {
            bail!(
                "pass task_id to work on an existing task or external_id to file one idempotently, not both"
            );
        }
        return db.with_conn(|c| {
            let id = super::mission::resolve_task(c, existing)?;
            let task = t::get_task(c, &id)?.ok_or_else(|| anyhow!("task {id} vanished"))?;
            Ok((task, false))
        });
    }
    let Some(title) = non_blank(&req.title) else {
        bail!("title is required (or pass task_id to work on an existing task)");
    };
    let description = task_description(&req.description, &req.acceptance);
    let (space, initiative) = (
        non_blank(&req.space_id).unwrap_or(DEFAULT_SPACE),
        non_blank(&req.initiative).unwrap_or(DEFAULT_INITIATIVE),
    );
    let narrowed = super::narrow::active();
    db.with_conn(|c| {
        let (task, created) = create_task_in(
            c,
            &generate_id("tk"),
            None,
            &Placement {
                space_id: space,
                folder_name: None,
                initiative_name: initiative,
            },
            &t::NewTask {
                title,
                description: &description,
                created_by: CREATED_BY,
                external_id: external,
                ..Default::default()
            },
        )?;
        if !created {
            super::mission::resolve_task(c, &task.id)?;
        } else if narrowed {
            t::mark_origin_tainted(c, &task.id)?;
        }
        Ok((task, created))
    })
}

/// A session already working on the task: alive, or on a host that cannot be
/// asked right now. A session marked running that its host no longer has is
/// stale and does not count.
fn live_session_for(
    db: &Arc<Database>,
    host: &Host,
    task_id: &str,
) -> Result<Option<(HarnessSessionRow, Liveness)>> {
    let rows: Vec<HarnessSessionRow> = db
        .with_conn(|c| registry::list_for_mission(c, task_id))?
        .into_iter()
        .filter(|r| r.status == registry::STATUS_RUNNING)
        .collect();
    let polled = super::poll_hosts_with(&rows, |name| {
        if name == host.name() {
            Ok(host.clone())
        } else {
            crate::agent_host::host(Some(name))
        }
    });
    Ok(rows
        .into_iter()
        .find_map(|row| match super::liveness(&polled, &row) {
            Liveness::Gone => None,
            live => Some((row, live)),
        }))
}

/// Ids of the sessions working on a task, so a failed call can tell "nothing was started" from
/// "a session exists but the call failed after creating it".
fn sessions_of_task(db: &Arc<Database>, task_id: &str) -> Vec<String> {
    db.with_conn(|c| registry::list_for_mission(c, task_id))
        .map(|rows| rows.into_iter().map(|r| r.id).collect())
        .unwrap_or_default()
}

fn existing_report(
    task: &t::Task,
    created: bool,
    (row, live): (HarnessSessionRow, Liveness),
) -> Value {
    let unreachable = matches!(live, Liveness::HostUnreachable(_));
    let mut report = json!({
        "handoff": "existing_session",
        "note": "A session is already working on this task, so no second one was started.",
        "task": task_view(task, created),
        "session_id": row.id,
        "thread_id": row.owner_thread,
        "host": row.host,
        "links": links(row.owner_thread.as_deref(), &task.id),
        "session": super::session_view(&row, &live, &super::spec::agent_host_config()),
    });
    if unreachable {
        report["note"] = json!(
            "A session is recorded as running on this task but its host cannot be reached right now, so no second one was started. Its state is unknown, not confirmed running. Try again in a minute, or ask the owner to check that computer."
        );
    }
    if row.owner_thread.is_none() {
        report["thread_note"] =
            json!("No web chat thread owns this session; it was started outside a handoff.");
    }
    report
}

/// The chat a handoff's session reports to: the calling chat when it is a topic's own, else main.
pub(super) fn report_thread(c: &rusqlite::Connection, chat: Option<&str>) -> Result<String> {
    if let Some(thread) = chat
        && hq_db::chat::is_topic_thread(c, thread)?
    {
        return Ok(thread.to_string());
    }
    Ok(hq_db::chat::main_thread(c)?.thread_id)
}

/// File (or find) the task, then start one session for it, watched by the chat that asked (a topic's)
/// or the main chat. Everything that can fail before a session exists is checked first.
/// The caller vets `req.cwd` against the config (`require_cwd_in`) before calling.
/// A failure after the task exists leaves it in place and says so, so a retry
/// with the same `external_id` picks it up.
///
/// The whole handoff runs on its own task: an MCP client that disconnects
/// mid-launch drops this future, and the thread, task and process-wide lock
/// must still be settled. The launch itself is bounded below the client's
/// transport limit (`ScriptedHost::launch_bound`), so a caller normally gets the
/// real error rather than a timeout.
pub async fn handoff(db: &Arc<Database>, host: Host, req: HandoffRequest) -> Result<Value> {
    let db = db.clone();
    tokio::spawn(super::narrow::carry(super::tainted_launch::carry(
        async move { run_handoff(&db, host, req).await },
    )))
    .await
    .map_err(|e| anyhow!("the handoff task did not finish: {e}"))?
}

async fn run_handoff(db: &Arc<Database>, host: Host, req: HandoffRequest) -> Result<Value> {
    super::require_cwd(Some(&req.cwd))?;
    // Checked before a task or thread is filed, so a model the harness cannot take leaves nothing behind.
    super::resolve(&req.harness)?.with_model(non_blank(&req.model))?;
    let _guard = HANDOFF_LOCK.lock().await;

    let (task, created) = resolve_or_file_task(db, &req)?;
    let task_ref = format!(
        "{} ({})",
        task.display_id,
        if created { "filed" } else { "reused" }
    );

    let tid = task.id.clone();
    let (db2, host2) = (db.clone(), host.clone());
    let found = crate::agent_host::blocking(move || live_session_for(&db2, &host2, &tid)).await??;
    if let Some(live) = found {
        return Ok(existing_report(&task, created, live));
    }

    // Asked for in a topic's own chat, the session reports there, so the work stays with its subject.
    // From anywhere else it reports to the one main chat: there is no chat list to find a new one
    // in, so its finished turns and questions would sit where the owner never looks.
    let thread = db.with_conn(|c| report_thread(c, req.chat.as_deref()))?;
    if created && req.chat.is_some() {
        // Filed in the topic in front of the owner, like a task made with the task tool.
        if let Err(e) = db.with_conn(|c| hq_db::topics::work::bind_task(c, &task.id, &thread)) {
            tracing::debug!("topic for a handed-off task was not noted: {e:#}");
        }
    }
    let sessions_before = sessions_of_task(db, &task.id);
    let prompt = super::brief::typed_by_handoff(&req.prompt, &req.description, &req.acceptance)
        .unwrap_or_else(|| default_prompt(&task, &req.acceptance));
    let spawned = super::spawn_on(
        db,
        host.clone(),
        SpawnRequest {
            origin: non_blank(&req.origin),
            host: Some(host.name()),
            harness: &req.harness,
            prompt: Some(&prompt),
            cwd: Path::new(req.cwd.trim()),
            label: &task.display_id,
            mission_id: Some(&task.id),
            watch: Some(NewWatch {
                thread: &thread,
                drive: req.drive_new,
            }),
            parent: req
                .team
                .as_ref()
                .map(|(root, depth)| (root.as_str(), *depth)),
            goal: GoalText {
                goal: None,
                done_criteria: non_blank(&req.acceptance),
            },
            purpose: req.purpose,
            observe: &[],
            model: non_blank(&req.model),
            worktree: req.worktree.clone(),
            owns: &req.owns,
            policy: non_blank(&req.policy),
        },
    )
    .await;
    let mut session = match spawned {
        Ok(session) => session,
        Err(e) => {
            return Err(launch_failure(
                db,
                &task.id,
                &sessions_before,
                &task_ref,
                &e,
            ));
        }
    };

    let blocked = session.get("blocked").is_some();
    let current = db.with_conn(|c| t::get_task(c, &task.id))?.unwrap_or(task);
    let mut report = json!({
        "handoff": if blocked { "blocked_at_dialog" } else { "started" },
        "task": task_view(&current, created),
        "session_id": session["session_id"],
        "thread_id": thread,
        "host": session["host"],
        "links": links(Some(&thread), &current.id),
    });
    if blocked {
        report["warning"] = json!(
            "The agent stopped at a dialog before it reached its prompt, so the prompt was NOT typed and no work is running. The task is marked blocked. Read it with harness_session_pending and answer with harness_session_answer."
        );
    }
    if let Some(obj) = session.as_object_mut() {
        obj.remove("task");
    }
    report["session"] = session;
    Ok(report)
}

/// Say what a failed launch left behind. Usually nothing was started: the task was never moved,
/// because only a recorded launch starts it. If a session row appeared anyway (the failure came
/// after it was recorded) it stays tracked and the error says so.
fn launch_failure(
    db: &Arc<Database>,
    task_id: &str,
    sessions_before: &[String],
    task_ref: &str,
    cause: &anyhow::Error,
) -> anyhow::Error {
    let started: Vec<String> = sessions_of_task(db, task_id)
        .into_iter()
        .filter(|id| !sessions_before.contains(id))
        .collect();
    if !started.is_empty() {
        return anyhow!(
            "session {} was started for task {task_ref} but the call failed afterwards: {cause:#}. The session is tracked; check it with harness_session_status before retrying.",
            started.join(", ")
        );
    }
    anyhow!(
        "no session was started for task {task_ref}: {cause:#}. Retry the same call to reuse the task; nothing has run."
    )
}
