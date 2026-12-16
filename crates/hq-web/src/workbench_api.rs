//! REST behind the Workbench page: which computers can run agents and where, folder
//! browsing inside each computer's HQ folder, and starting, stopping, resuming,
//! renaming and archiving agents, and the emergency stop. Folder paths are resolved on the computer that runs
//! the agent, so this server never judges a path by its own operating system.

use axum::{
    Json,
    extract::{Path as AxumPath, Query, State},
    response::{IntoResponse, Response},
};
use hq_db::harness_sessions_registry as registry;
use hq_tools::agent_host::{self, AgentHostError, Host};
use hq_tools::harness_session::{self as harness, GoalText, NewWatch, SpawnRequest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

use crate::WsState;
use crate::error::ApiError;
use crate::host_state;

const MAX_LABEL_CHARS: usize = 80;
const MAX_PROMPT_CHARS: usize = 20_000;
const MAX_NOTE_CHARS: usize = 8_000;
const UNKNOWN_HOST: &str = "no such computer";
/// Longest lockdown reason the page may send; the host keeps the same bound.
const MAX_LOCKDOWN_REASON_CHARS: usize = 300;
const DEFAULT_LOCKDOWN_REASON: &str = "stopped from the web app";

fn host_by_name(name: &str) -> Result<Host, ApiError> {
    let known = agent_host::all_hosts().map_err(ApiError::internal)?;
    known
        .into_iter()
        .find(|h| h.name() == name)
        .ok_or_else(|| ApiError::NotFound(UNKNOWN_HOST.into()))
}

/// Host calls that can fail on the caller's input (`invalid`) or on the machine.
fn host_error(e: AgentHostError) -> ApiError {
    match &e {
        AgentHostError::Api { code, message } if code == "invalid" => {
            ApiError::BadRequest(message.clone())
        }
        AgentHostError::Api { code, .. } if code == "unsupported" => ApiError::Conflict(
            "that computer cannot start agents from the web yet; update HQ on it".into(),
        ),
        // The host's own words (it names the folder and the system's reason), safe to show: no ssh text.
        AgentHostError::Api { code, message } if code == "workspace_unavailable" => {
            ApiError::Conflict(message.clone())
        }
        err if err.is_unreachable() => {
            ApiError::Unavailable("that computer is unreachable right now".into())
        }
        _ => {
            tracing::warn!(error = %e, "workbench api: host call failed");
            ApiError::Internal(
                "the computer could not do that; the server log has the details".into(),
            )
        }
    }
}

fn join_error(e: tokio::task::JoinError) -> ApiError {
    ApiError::internal(e)
}

/// The agents this computer can really start; `None` when it cannot say. A profile whose command
/// is left to a shell, or names a full path, cannot be looked for, so it stays listed.
fn installed_agents(h: &Host) -> Option<Vec<String>> {
    let wanted: Vec<(String, Option<String>)> = harness::known_harnesses()
        .into_iter()
        .map(|name| {
            let program = harness::spec::resolve(&name)
                .ok()
                .and_then(|resolved| harness::plain_binary(&resolved))
                .filter(|program| !program.starts_with('/'));
            (name, program)
        })
        .collect();
    let mut programs: Vec<String> = wanted.iter().filter_map(|(_, p)| p.clone()).collect();
    programs.sort();
    programs.dedup();
    let found = h.installed_programs(&programs)?;
    Some(
        wanted
            .into_iter()
            .filter(|(_, program)| program.as_ref().is_none_or(|p| found.contains(p)))
            .map(|(name, _)| name)
            .collect(),
    )
}

fn host_row(h: &Host) -> Value {
    let workspace = h.workspace();
    match (h.version(), workspace) {
        (Ok(version), Ok(workspace)) => {
            let lockdown = h.lockdown_status().unwrap_or(Value::Null);
            let mut row = json!({ "host": h.name(), "reachable": true, "host_version": version, "workspace": workspace, "lockdown": lockdown, "agents": installed_agents(h) });
            hq_tools::agent_host::tools::add_stale(&mut row, h.binary_stale());
            row
        }
        (Ok(version), Err(e)) => {
            let lockdown = h.lockdown_status().unwrap_or(Value::Null);
            json!({ "host": h.name(), "reachable": true, "host_version": version, "workspace": null, "workspace_error": host_error(e).to_string(), "lockdown": lockdown })
        }
        (Err(e), _) => {
            json!({ "host": h.name(), "reachable": false, "error": host_error(e).to_string() })
        }
    }
}

/// Each known harness and profile with its category (`coding` or `general_purpose`).
fn harness_categories() -> serde_json::Map<String, Value> {
    let cfg = harness::agent_host_config();
    harness::known_in(&cfg)
        .into_iter()
        .filter_map(|name| harness::category_in(&cfg, &name).map(|c| (name, json!(c.as_str()))))
        .collect()
}

/// The computers HQ can start agents on, each with its HQ folder when it has one, and whether it
/// is here, awake, asleep or offline (`host_state`).
pub(crate) async fn hosts_handler(State(state): State<Arc<WsState>>) -> Response {
    let db = state.db.clone();
    let result = tokio::task::spawn_blocking(move || {
        let paired = host_state::paired_last_seen(&db);
        let now = chrono::Utc::now().timestamp();
        agent_host::all_hosts().map(|hosts| {
            // One thread per computer, so offline ones do not add up their timeouts.
            std::thread::scope(|scope| {
                let rows: Vec<_> = hosts.iter().map(|h| scope.spawn(|| host_row(h))).collect();
                rows.into_iter()
                    .map(|r| r.join().unwrap_or_else(|_| json!({ "reachable": false })))
                    .map(|mut row| {
                        let seen = row["host"].as_str().and_then(|n| paired.get(n)).copied();
                        host_state::annotate(&mut row, seen, now);
                        row
                    })
                    .collect::<Vec<_>>()
            })
        })
    })
    .await;
    match result {
        Ok(Ok(rows)) => Json(json!({
            "hosts": rows,
            "harnesses": harness::known_harnesses(),
            // Which kind each agent is, so the page can group them and offer a purpose.
            "categories": harness_categories(),
        }))
        .into_response(),
        Ok(Err(e)) => ApiError::internal(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct DirsQuery {
    path: Option<String>,
}

pub(crate) async fn list_dirs_handler(
    AxumPath(name): AxumPath<String>,
    Query(q): Query<DirsQuery>,
) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let host = host_by_name(&name)?;
        host.list_dirs(q.path.as_deref()).map_err(host_error)
    })
    .await;
    match result {
        Ok(Ok(listing)) => Json(listing).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => join_error(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct MakeDirBody {
    parent: Option<String>,
    name: String,
}

pub(crate) async fn make_dir_handler(
    AxumPath(name): AxumPath<String>,
    Json(body): Json<MakeDirBody>,
) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let host = host_by_name(&name)?;
        host.make_dir(body.parent.as_deref(), &body.name)
            .map_err(host_error)
    })
    .await;
    match result {
        Ok(Ok(made)) => Json(made).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => join_error(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct SpawnBody {
    harness: String,
    host: Option<String>,
    /// A folder inside the computer's HQ folder; the HQ folder itself when blank.
    folder: Option<String>,
    /// A new sub-folder to create inside `folder` and run in.
    new_folder: Option<String>,
    prompt: Option<String>,
    label: Option<String>,
    /// `code`, `monitor`, `research`, `review` or `general`; blank is the agent's default.
    purpose: Option<String>,
    /// A branch to work on in a git worktree of its own, so it never shares a working tree
    /// with another agent in the folder. Blank works in the folder itself.
    branch: Option<String>,
    /// The HQ task (id or display id) it works on (WR17); the task then records its work.
    task_id: Option<String>,
    /// A vault note to give it, added to its first message.
    note: Option<String>,
    /// A GitHub repository (`owner/name`) to work in, named in its first message.
    repo: Option<String>,
    /// `false` starts it without HQ driving it. Left out, it follows `agent_host.drive_new_watches`.
    drive: Option<bool>,
}

/// Reads a note to hand to a helper, refusing anything but an ordinary path in the vault.
fn note_for_helper(state: &WsState, path: &str) -> Result<String, ApiError> {
    let refused = || ApiError::bad_request("that is not a note in the vault");
    if !state.path_allowed(path) {
        return Err(refused());
    }
    let file = hq_tools::github::vault_note::resolve_note(&state.vault_path, path)
        .ok()
        .filter(|f| state.resolved_allowed(f))
        .ok_or_else(refused)?;
    let text = std::fs::read_to_string(file).map_err(|_| refused())?;
    Ok(text.chars().take(MAX_NOTE_CHARS).collect())
}

/// The first message with what the helper was connected to.
fn first_message(
    prompt: Option<String>,
    note: Option<(String, String)>,
    repo: Option<String>,
) -> Option<String> {
    let mut parts: Vec<String> = prompt.into_iter().collect();
    if let Some(repo) = repo {
        parts.push(format!(
            "Repository: {repo}. Clone it here if it is not already present."
        ));
    }
    if let Some((path, text)) = note {
        parts.push(format!("Note {path}, for reference:\n\n{text}"));
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

#[derive(Deserialize)]
pub(crate) struct LockdownBody {
    reason: Option<String>,
    /// One computer; blank stops every computer.
    host: Option<String>,
}

/// The emergency stop: every agent on one computer, or on all of them, is
/// killed and nothing starts until someone at that computer runs
/// `hq host unlock`. Reports each computer, since an unreachable one is not locked.
pub(crate) async fn lockdown_handler(Json(body): Json<LockdownBody>) -> Response {
    match lockdown(body).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn lockdown(body: LockdownBody) -> Result<Value, ApiError> {
    let given = trimmed(body.reason);
    if let Some(reason) = &given {
        plain_text(reason, "a reason")?;
        if reason.chars().count() > MAX_LOCKDOWN_REASON_CHARS {
            return Err(ApiError::bad_request(format!(
                "a reason is at most {MAX_LOCKDOWN_REASON_CHARS} characters"
            )));
        }
    }
    let host = trimmed(body.host);
    let reason = given.map_or_else(
        || DEFAULT_LOCKDOWN_REASON.to_string(),
        |r| format!("{r} (from the web app)"),
    );
    tokio::task::spawn_blocking(move || {
        if let Some(name) = &host {
            host_by_name(name)?;
        }
        agent_host::tools::lock_down(host.as_deref(), &reason).map_err(ApiError::internal)
    })
    .await
    .map_err(join_error)?
}

/// Free text that lands in lists and relays: no control characters, so no escape sequences or line breaks.
fn plain_text(value: &str, what: &str) -> Result<(), ApiError> {
    if value.chars().any(char::is_control) {
        return Err(ApiError::bad_request(format!(
            "{what} cannot contain line breaks or control characters"
        )));
    }
    Ok(())
}

fn trimmed(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// A folder name for an agent started in the HQ folder itself, so projects stay apart and two agents
/// never share one write scope: the name it was given, else the agent and the time.
fn own_folder_name(label: &str, harness: &str) -> String {
    let base = if label.is_empty() { harness } else { label };
    let safe: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!(
        "{} {}",
        safe.trim(),
        chrono::Local::now().format("%Y-%m-%d %H%M")
    )
}

fn path_of(value: &Value) -> Result<PathBuf, ApiError> {
    value["path"]
        .as_str()
        .map(PathBuf::from)
        .ok_or_else(|| ApiError::Internal("the computer did not say which folder it used".into()))
}

/// Where the agent will run, resolved and confined to the computer's HQ folder by the computer.
/// With no folder chosen, or the HQ folder itself, the agent gets a new folder of its own inside it.
fn resolve_folder(
    host: &Host,
    folder: Option<&str>,
    new_folder: Option<&str>,
    own: &str,
) -> Result<PathBuf, ApiError> {
    if let Some(name) = new_folder {
        return path_of(&host.make_dir(folder, name).map_err(host_error)?);
    }
    let listing = host.list_dirs(folder).map_err(host_error)?;
    let at_root = listing["parent"].is_null();
    if at_root {
        return path_of(
            &host
                .make_dir(Some(listing["path"].as_str().unwrap_or_default()), own)
                .map_err(host_error)?,
        );
    }
    path_of(&listing)
}

/// Start an agent in a folder on a computer, with the harness's default flags.
pub(crate) async fn spawn_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<SpawnBody>,
) -> Response {
    match spawn(&state, body).await {
        Ok(report) => Json(report).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn spawn(state: &Arc<WsState>, body: SpawnBody) -> Result<Value, ApiError> {
    let harness_name = trimmed(Some(body.harness))
        .ok_or_else(|| ApiError::bad_request("choose which agent to start"))?;
    let note = match trimmed(body.note) {
        Some(path) => {
            let text = note_for_helper(state, &path)?;
            Some((path, text))
        }
        None => None,
    };
    let repo = trimmed(body.repo);
    if repo
        .as_deref()
        .is_some_and(|r| !hq_tools::github::is_valid_repo(r))
    {
        return Err(ApiError::bad_request(
            "the repository must look like owner/name",
        ));
    }
    // Only what the owner typed is held to the limit; an attached note is capped on its own.
    let typed = trimmed(body.prompt);
    if typed
        .as_deref()
        .is_some_and(|p| p.chars().count() > MAX_PROMPT_CHARS)
    {
        return Err(ApiError::bad_request(format!(
            "the first message is longer than {MAX_PROMPT_CHARS} characters"
        )));
    }
    let prompt = first_message(typed, note, repo);
    let label = trimmed(body.label).unwrap_or_default();
    if label.chars().count() > MAX_LABEL_CHARS {
        return Err(ApiError::bad_request(format!(
            "the name is longer than {MAX_LABEL_CHARS} characters"
        )));
    }
    plain_text(&label, "a name")?;
    let purpose = harness::Purpose::parse_opt(body.purpose.as_deref())
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let host_name = trimmed(body.host);
    let worktree =
        trimmed(body.branch).map(|name| agent_host::WorktreeBase::Branch { name, from: None });
    let (folder, new_folder) = (trimmed(body.folder), trimmed(body.new_folder));
    // Before a folder is chosen or made, so a missing or finished task leaves nothing behind.
    let task = match trimmed(body.task_id) {
        Some(asked) => Some(
            state
                .db
                .with_conn(|c| harness::mission::resolve_task(c, &asked))
                .map_err(|e| ApiError::bad_request(e.to_string()))?,
        ),
        None => None,
    };

    let own = own_folder_name(&label, &harness_name);
    let lookup = host_name.clone();
    let cwd = tokio::task::spawn_blocking(move || {
        let host = match lookup.as_deref() {
            Some(name) => host_by_name(name)?,
            None => agent_host::host(None).map_err(ApiError::internal)?,
        };
        let cwd = resolve_folder(&host, folder.as_deref(), new_folder.as_deref(), &own)?;
        Ok::<_, ApiError>(cwd)
    })
    .await
    .map_err(join_error)??;

    // A helper the owner starts here is watched by the main chat, so HQ drives it and tells the
    // owner what it did or what it needs, the same as a helper the chat started itself.
    let main_chat = state
        .db
        .with_conn(|c| Ok(hq_db::chat::main_thread(c)?.thread_id))
        .map_err(ApiError::internal)?;
    let opted_out = body.drive == Some(false);
    let drive_new = hq_core::config::HqConfig::load()
        .map(|c| c.agent_host.drive_new_watches)
        .unwrap_or(true);
    let db = Arc::new(state.db.clone());
    let report = harness::spawn_with(
        &db,
        SpawnRequest {
            origin: None,
            host: host_name.as_deref(),
            harness: &harness_name,
            prompt: prompt.as_deref(),
            cwd: &cwd,
            label: &label,
            mission_id: task.as_deref(),
            watch: Some(NewWatch {
                thread: &main_chat,
                drive: drive_new && !opted_out,
                opted_out,
            }),
            parent: None,
            goal: GoalText {
                goal: None,
                done_criteria: None,
            },
            purpose,
            observe: &[],
            model: None,
            worktree,
            owns: &[],
            policy: None,
        },
    )
    .await
    .map_err(crate::sessions_api::session_error)?;
    harness::tag_origin(&db, &report, registry::ORIGIN_USER);
    Ok(report)
}

pub(crate) async fn stop_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let db = Arc::new(state.db.clone());
    match tokio::task::spawn_blocking(move || harness::stop(&db, &id)).await {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(e)) => crate::sessions_api::session_error(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// `POST /api/harness-sessions/{id}/revoke-unsandboxed`: takes back the approval for a start with
/// the sandbox off. A sandbox cannot be applied to a running process, so the session is stopped; it
/// stays resumable and resumes sandboxed.
pub(crate) async fn revoke_unsandboxed_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let db = Arc::new(state.db.clone());
    let result = tokio::task::spawn_blocking(move || {
        harness::unsandboxed::revoke(&db, &id, "revoked").map(|ended| (id, ended))
    })
    .await;
    match result {
        Ok(Ok((_, Some(ended)))) => Json(serde_json::json!({
            "session_id": ended.session,
            "revoked": true,
            "stopped": ended.stopped,
        }))
        .into_response(),
        Ok(Ok((id, None))) => {
            ApiError::NotFound(format!("session '{id}' has no approval to take back"))
                .into_response()
        }
        Ok(Err(e)) => crate::sessions_api::session_error(e).into_response(),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

/// A session that ran inside a computer's HQ folder is only resumed while that folder, resolved again
/// on the computer, is still inside it. An agent that swapped the folder for a link elsewhere cannot
/// widen what the next run may write. Sessions started outside the HQ folder (from chat or an MCP
/// client) resume as before.
async fn confine_resume(state: &Arc<WsState>, id: &str) -> Result<(), ApiError> {
    let row = state
        .db
        .with_conn(|c| registry::get(c, id))
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::NotFound(format!("no harness session '{id}'")))?;
    tokio::task::spawn_blocking(move || {
        let host = host_by_name(&row.host)?;
        let Ok(workspace) = host.workspace() else { return Ok(()) };
        let root = workspace["root"].as_str().unwrap_or_default();
        if root.is_empty() || !std::path::Path::new(&row.cwd).starts_with(root) {
            return Ok(());
        }
        match host.list_dirs(Some(&row.cwd)) {
            Ok(_) => Ok(()),
            Err(AgentHostError::Api { code, .. }) if code == "invalid" => Err(ApiError::Conflict(
                "that agent's folder is gone or no longer inside the HQ folder, so it cannot be resumed here".into(),
            )),
            Err(e) => Err(host_error(e)),
        }
    })
    .await
    .map_err(join_error)?
}

#[derive(Deserialize, Default)]
pub(crate) struct ResumeBody {
    prompt: Option<String>,
}

pub(crate) async fn resume_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<ResumeBody>>,
) -> Response {
    let prompt = trimmed(body.and_then(|Json(b)| b.prompt));
    let db = Arc::new(state.db.clone());
    // The owner's own Resume lifts a pause (and brings its team back) before anything else.
    match crate::envelope_api::resume_if_paused(&state, &id).await {
        Ok(Some(report)) => return Json(report).into_response(),
        Ok(None) => {}
        Err(e) => return e.into_response(),
    }
    if let Err(e) = confine_resume(&state, &id).await {
        return e.into_response();
    }
    if let Err(e) = state
        .db
        .with_conn(|c| registry::set_archived(c, &id, false))
    {
        tracing::warn!(session = %id, error = %e, "workbench api: could not clear the archive mark on resume");
    }
    match harness::resume(&db, &id, prompt.as_deref()).await {
        Ok(report) => Json(report).into_response(),
        Err(e) => crate::sessions_api::session_error(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct RenameBody {
    label: String,
}

pub(crate) async fn rename_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<RenameBody>,
) -> Response {
    let label = body.label.trim().to_string();
    if label.is_empty() || label.chars().count() > MAX_LABEL_CHARS {
        return ApiError::bad_request(format!("a name is 1 to {MAX_LABEL_CHARS} characters"))
            .into_response();
    }
    if let Err(e) = plain_text(&label, "a name") {
        return e.into_response();
    }
    let (target, new_label) = (id.clone(), label.clone());
    match state
        .db_blocking(move |c| registry::set_label(c, &target, &new_label))
        .await
    {
        Ok(true) => Json(json!({ "ok": true, "label": label })).into_response(),
        Ok(false) => ApiError::NotFound(format!("no harness session '{id}'")).into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct ArchiveBody {
    archived: bool,
}

pub(crate) async fn archive_handler(
    State(state): State<Arc<WsState>>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ArchiveBody>,
) -> Response {
    match state
        .db
        .with_conn(|c| registry::set_archived(c, &id, body.archived))
    {
        Ok(true) => Json(json!({ "ok": true, "archived": body.archived })).into_response(),
        Ok(false)
            if state
                .db
                .with_conn(|c| registry::get(c, &id))
                .ok()
                .flatten()
                .is_none() =>
        {
            ApiError::NotFound(format!("no harness session '{id}'")).into_response()
        }
        Ok(false) => {
            ApiError::Conflict("only a session that is not running can be archived".into())
                .into_response()
        }
        Err(e) => ApiError::from(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use hq_db::harness_sessions_registry::{NewSession, Placement};

    fn test_state() -> Arc<WsState> {
        Arc::new(WsState::new(
            std::env::temp_dir().join(format!("hq-workbench-api-test-{}", uuid::Uuid::new_v4())),
            None,
        ))
    }

    fn seed(state: &WsState, id: &str) {
        state
            .db
            .with_conn(|c| {
                registry::insert(
                    c,
                    &NewSession {
                        id,
                        harness: "claude-code",
                        label: "",
                        cwd: "/repo",
                        mission_id: None,
                        placement: Placement {
                            host: "laptop",
                            agent_name: id,
                            workspace_id: "w1",
                            pane_id: "w1:p1",
                        },
                        purpose: None,
                    },
                )
            })
            .unwrap();
    }

    #[tokio::test]
    async fn renaming_validates_the_name_and_404s_an_unknown_session() {
        let state = test_state();
        seed(&state, "hs-a");
        let rename = |id: &str, label: &str| {
            rename_handler(
                State(state.clone()),
                AxumPath(id.into()),
                Json(RenameBody {
                    label: label.into(),
                }),
            )
        };
        assert_eq!(rename("hs-a", "  ").await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            rename("hs-a", &"x".repeat(MAX_LABEL_CHARS + 1))
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            rename("hs-none", "Budget").await.status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(rename("hs-a", " Budget ").await.status(), StatusCode::OK);
        let label = state
            .db
            .with_conn(|c| Ok(registry::get(c, "hs-a")?.unwrap().label))
            .unwrap();
        assert_eq!(label, "Budget");
    }

    #[tokio::test]
    async fn archiving_refuses_a_running_session_and_an_unknown_one() {
        let state = test_state();
        seed(&state, "hs-a");
        let archive = |id: &str, archived: bool| {
            archive_handler(
                State(state.clone()),
                AxumPath(id.into()),
                Json(ArchiveBody { archived }),
            )
        };
        assert_eq!(archive("hs-a", true).await.status(), StatusCode::CONFLICT);
        assert_eq!(
            archive("hs-none", true).await.status(),
            StatusCode::NOT_FOUND
        );
        state
            .db
            .with_conn(|c| registry::set_status(c, "hs-a", registry::STATUS_STOPPED))
            .unwrap();
        assert_eq!(archive("hs-a", true).await.status(), StatusCode::OK);
        assert_eq!(archive("hs-a", false).await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_helper_started_for_a_missing_task_is_refused_before_anything_is_made() {
        let state = test_state();
        let res = spawn_handler(
            State(state),
            Json(SpawnBody {
                harness: "claude-code".into(),
                host: None,
                folder: None,
                new_folder: Some("made-for-it".into()),
                prompt: None,
                label: None,
                purpose: None,
                branch: None,
                task_id: Some("NOPE-999".into()),
                note: None,
                repo: None,
                drive: None,
            }),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("NOPE-999"));
    }

    #[test]
    fn the_first_message_says_what_the_helper_is_connected_to() {
        assert_eq!(first_message(None, None, None), None);
        let text = first_message(
            Some("Fix it".into()),
            Some(("Notebooks/plan.md".into(), "the plan".into())),
            Some("owner/name".into()),
        )
        .unwrap();
        assert!(
            text.starts_with("Fix it\n\nRepository: owner/name."),
            "{text}"
        );
        assert!(text.contains("Notebooks/plan.md"), "{text}");
        assert!(text.ends_with("the plan"), "{text}");
    }

    #[tokio::test]
    async fn only_a_note_in_the_vault_reaches_a_helper() {
        let state = test_state();
        for bad in [
            "../outside.md",
            "_data/vault.db",
            "/etc/passwd",
            ".git/config",
        ] {
            assert!(note_for_helper(&state, bad).is_err(), "{bad}");
        }
        let private = state.vault_path.join("_data");
        std::fs::create_dir_all(&private).unwrap();
        std::fs::write(private.join("secret.md"), "private").unwrap();
        std::fs::create_dir_all(state.vault_path.join("Notebooks")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            private.join("secret.md"),
            state.vault_path.join("Notebooks/link.md"),
        )
        .unwrap();
        #[cfg(unix)]
        assert!(note_for_helper(&state, "Notebooks/link.md").is_err());
        let long = "x".repeat(MAX_NOTE_CHARS + 10);
        std::fs::write(state.vault_path.join("Notebooks/plan.md"), &long).unwrap();
        let text = note_for_helper(&state, "Notebooks/plan.md").unwrap();
        assert_eq!(text.chars().count(), MAX_NOTE_CHARS);
    }

    #[tokio::test]
    async fn spawn_asks_which_agent_and_bounds_the_free_text() {
        let state = test_state();
        let body = |harness: &str, prompt: Option<String>, label: Option<String>| SpawnBody {
            harness: harness.into(),
            host: None,
            folder: None,
            new_folder: None,
            prompt,
            label,
            purpose: None,
            branch: None,
            task_id: None,
            note: None,
            repo: None,
            drive: None,
        };
        for bad in [
            body("  ", None, None),
            body("claude-code", Some("x".repeat(MAX_PROMPT_CHARS + 1)), None),
            body("claude-code", None, Some("x".repeat(MAX_LABEL_CHARS + 1))),
            SpawnBody {
                purpose: Some("coding".into()),
                ..body("hermes", None, None)
            },
        ] {
            assert_eq!(
                spawn_handler(State(state.clone()), Json(bad))
                    .await
                    .status(),
                StatusCode::BAD_REQUEST
            );
        }
    }

    #[test]
    fn an_agent_started_in_the_hq_folder_gets_a_folder_named_for_it() {
        let named = own_folder_name("Budget: Q3/2026", "claude-code");
        assert!(named.starts_with("Budget- Q3-2026 "), "{named}");
        assert!(own_folder_name("", "claude-code").starts_with("claude-code "));
        assert!(!named.contains('/'));
    }

    #[test]
    fn free_text_with_control_characters_is_refused() {
        assert!(plain_text("fine name", "a name").is_ok());
        assert!(plain_text("two\nlines", "a name").is_err());
        assert!(plain_text("esc\u{1b}[31m", "a name").is_err());
    }

    #[tokio::test]
    async fn a_lockdown_refuses_a_bad_reason_and_an_unknown_computer() {
        let status = |reason: &str, host: Option<&str>| {
            let body = LockdownBody {
                reason: Some(reason.into()),
                host: host.map(str::to_string),
            };
            async move { lockdown_handler(Json(body)).await.status() }
        };
        assert_eq!(status("two\nlines", None).await, StatusCode::BAD_REQUEST);
        assert_eq!(
            status(&"x".repeat(MAX_LOCKDOWN_REASON_CHARS + 1), None).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status("fine", Some("no-such-box")).await,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn an_unknown_computer_is_a_404_not_a_server_error() {
        let response = list_dirs_handler(
            AxumPath("no-such-box".into()),
            Query(DirsQuery { path: None }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
