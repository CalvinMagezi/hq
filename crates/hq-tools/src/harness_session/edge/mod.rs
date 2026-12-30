//! `hq-edge`: a native coding harness that runs inside HQ instead of in a host pane.
//!
//! It sits behind the ordinary `harness_session_*` tools: `harness_session_spawn` with
//! `harness: "hq-edge"` writes a real `harness_sessions` row (host `local`) plus an
//! `edge_sessions` row, and a Rust state machine ([`machine`]) walks the phases
//! `cloning -> editing -> publishing -> waiting_ci -> diagnosing_ci -> fixing_ci ->
//! ready_for_review | blocked`. Only `editing` and `fixing_ci` spend tokens. Status, events, send,
//! watch and stop reach the session through the same tools as any other; the hooks live in
//! `control.rs` (`stop`, `send`, `status`, `liveness`) and `tools/spawn.rs`.
//!
//! Plan: the edge harness slices of `docs/plans/edge-coding-worker.md`.

pub mod cache;
#[cfg(test)]
mod cache_tests;
pub mod drift;
pub mod escalate;
pub mod fmt_fix;
pub mod live;
pub mod logs;
pub mod machine;
#[cfg(feature = "edge-cache")]
mod mirror;
#[cfg(all(test, feature = "edge-cache"))]
mod mirror_tests;
pub mod phase;
pub mod progress;
mod report;
#[cfg(test)]
mod resume_tests;
pub mod scope;
#[cfg(test)]
mod scope_tests;
pub mod snapshot;
#[cfg(test)]
mod tests;

use crate::agent_host::{AgentInfo, AgentStatus};
use anyhow::{Result, bail};
use hq_core::text::counted;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, HarnessSessionRow};
use machine::{Limits, Machine, Steps};
use phase::Phase;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// The harness name callers pass to `harness_session_spawn`.
pub const HARNESS: &str = "hq-edge";
/// Where a request saved while offline keeps the chat that asked for it. Always written by HQ.
const QUEUED_WATCH: &str = "_queued_watch";
/// The host an edge session reports: it runs in HQ's own process.
pub const HOST: &str = "local";
/// Fix attempts after a failed CI run, before the session blocks.
pub const MAX_FIXES: u32 = 3;

struct Running {
    machine: Arc<Machine>,
    abort: tokio::task::AbortHandle,
}

static RUNNING: LazyLock<Mutex<HashMap<String, Running>>> = LazyLock::new(Default::default);

fn running() -> std::sync::MutexGuard<'static, HashMap<String, Running>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn is_edge(row: &HarnessSessionRow) -> bool {
    row.harness == HARNESS
}

/// Whether this process is driving `session_id` right now.
pub fn is_driving(session_id: &str) -> bool {
    running().contains_key(session_id)
}

/// What the supervisor sees for an edge session: alive while this process drives it. It has no
/// pane, so every pane field is empty; `Working` keeps the pane-driven loops (Drive, dialog
/// dismissal) from treating it as idle.
pub fn agent_info(row: &HarnessSessionRow) -> Option<AgentInfo> {
    is_driving(&row.id).then(|| AgentInfo {
        name: Some(row.agent_name.clone()),
        kind: HARNESS.into(),
        status: AgentStatus::Working,
        pane_id: String::new(),
        workspace_id: String::new(),
        cwd: row.cwd.clone(),
        title: Some("hq-edge".into()),
        state_change_seq: 0,
        launch_pending: false,
        agent_session_id: None,
        exited: false,
        exit_code: None,
        rule: Some("edge".into()),
        pending: None,
        pending_seq: None,
        acp: None,
    })
}

/// Everything a spawn needs from outside: the steps, the repositories the owner allows and the
/// limits. [`spawn`] builds the real one; the tests build their own.
pub struct Env {
    pub steps: Arc<dyn Steps>,
    pub allowed_repos: Vec<String>,
    pub limits: Limits,
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// `owner/name` as GitHub spells it.
fn valid_repo(repo: &str) -> bool {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9-]{0,38}/[A-Za-z0-9._-]{1,100}$").unwrap()
    });
    RE.is_match(repo) && !repo.contains("..") && repo.split('/').all(|p| !p.starts_with('.'))
}

/// A GitHub `owner/name` in free text: a URL or a bare pair after the word "repository".
fn repo_in(text: &str) -> Option<String> {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(?:github\.com[/:]|repository:?\s+|repo:?\s+)([A-Za-z0-9][A-Za-z0-9-]{0,38}/[A-Za-z0-9._-]{1,100})",
        )
        .unwrap()
    });
    let found = RE.captures(text)?.get(1)?.as_str();
    let found = found.trim_end_matches(".git").trim_end_matches(['.', ',']);
    valid_repo(found).then(|| found.to_string())
}

/// A branch named in free text: after the word "branch" or "origin/", with a usual prefix or one
/// of the usual long-lived names. `hq/` branches are what a session writes to, never its start.
fn branch_in(text: &str) -> Option<String> {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r#"(?i)(?:\bbranch:?\s+|\borigin/)[`'"]?((?:feat|feature|fix|chore|release|hotfix|refactor|docs|claude|codex)/[A-Za-z0-9._/-]+|staging\b|develop\b)"#,
        )
        .unwrap()
    });
    let found = RE.captures(text)?.get(1)?.as_str();
    Some(found.trim_end_matches(['.', '/']).to_string())
}

/// Where the checkout starts: the `base` argument, `None` for the default branch. Work that names
/// another branch and passes no `base` is refused, so it is never quietly done on the wrong code.
fn base_for(args: &Value, texts: &[&str]) -> Result<Option<String>> {
    let base = arg(args, "base");
    if base.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    if !base.is_empty() {
        static REF: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9._/-]{0,200}$").unwrap());
        if !REF.is_match(base) || base.contains("..") || base.ends_with('/') {
            bail!("`base` must be a plain branch name, tag or commit id");
        }
        return Ok(Some(base.to_string()));
    }
    if let Some(named) = texts.iter().find_map(|t| branch_in(t)) {
        bail!(
            "the work names the branch `{named}`, and hq-edge starts from the default branch unless told: call again with base: \"{named}\", or base: \"default\" if the default branch is meant"
        );
    }
    Ok(None)
}

/// The repository: the `repo` argument, else the task's text, else the prompt.
pub(crate) fn repo_for(args: &Value, task_text: &str) -> Result<String> {
    let explicit = arg(args, "repo");
    if !explicit.is_empty() {
        if !valid_repo(explicit) {
            bail!("`repo` must be owner/name");
        }
        return Ok(explicit.to_string());
    }
    repo_in(task_text)
        .or_else(|| repo_in(arg(args, "prompt")))
        .or_else(|| repo_in(arg(args, "goal")))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "hq-edge works on a GitHub repository: pass `repo` (owner/name), or name it in the task or the prompt"
            )
        })
}

/// What `harness: "auto"` needs to know to fall back to `hq-edge` for this start: whether it is
/// installed, the repository the start targets (the `repo` argument, the task, the prompt) and the
/// repositories HQ may publish to. A malformed or unreadable target is just `None`: the router
/// then refuses the fallback with what to pass.
pub fn target_for(db: &Arc<Database>, args: &Value) -> super::choose_edge::EdgeTarget {
    let task_text = match arg(args, "task_id") {
        "" => String::new(),
        r => {
            let r = r.to_string();
            db.with_conn(move |c| {
                let id = crate::harness_session::mission::resolve_task(c, &r)?;
                Ok(hq_db::tasks::get_task(c, &id)?
                    .map(|t| format!("{}\n{}", t.title, t.description))
                    .unwrap_or_default())
            })
            .unwrap_or_default()
        }
    };
    let env = live::backend().and_then(|b| b.env().ok());
    super::choose_edge::EdgeTarget {
        available: env.is_some() && live::installed().is_some(),
        repo: repo_for(args, &task_text).ok(),
        allowed: env.map(|e| e.allowed_repos).unwrap_or_default(),
    }
}

fn branch_slug(task_display: Option<&str>, session_id: &str) -> String {
    let base = match task_display {
        Some(d) => d.to_ascii_lowercase(),
        None => session_id.trim_start_matches("hs-").to_string(),
    };
    let slug: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("hq/{slug}")
}

/// The branch, commit and pull request another helper left, when this session continues its work
/// (`helper_handover`). All three are optional; each is checked as untrusted input.
#[derive(Debug, Clone, Default)]
pub struct Takeover {
    pub branch: Option<String>,
    pub sha: Option<String>,
    pub pr_url: Option<String>,
}

impl Takeover {
    fn is_some(&self) -> bool {
        self.branch.is_some() || self.sha.is_some() || self.pr_url.is_some()
    }

    fn parse(args: &Value, repo: &str) -> Result<Takeover> {
        static BRANCH: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"^hq/[a-z0-9][a-z0-9._-]{0,80}$").unwrap());
        static SHA: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"^[0-9a-f]{7,40}$").unwrap());
        let some = |k: &str| {
            Some(arg(args, k))
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        let branch = some("branch");
        if let Some(b) = &branch
            && (!BRANCH.is_match(b) || b.contains(".."))
        {
            bail!("`branch` must look like hq/<slug>");
        }
        let sha = some("start_sha");
        if let Some(s) = &sha
            && !SHA.is_match(s)
        {
            bail!("`start_sha` must be a commit id in lowercase hex");
        }
        if sha.is_some() && branch.is_none() {
            bail!("`start_sha` needs the `branch` it belongs to");
        }
        let pr_url = some("pr_url");
        if let Some(u) = &pr_url {
            let prefix = format!("https://github.com/{repo}/pull/");
            let number = u.strip_prefix(&prefix).unwrap_or("");
            if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
                bail!("`pr_url` must be a pull request of {repo}");
            }
        }
        Ok(Takeover {
            branch,
            sha,
            pr_url,
        })
    }
}

/// Runs `machine` to the end on its own task and keeps it in the table of live sessions meanwhile.
fn drive_in_background(machine: Arc<Machine>, goal: String) {
    let id = machine.session_id.clone();
    let mut table = running();
    let (m, key) = (machine.clone(), id.clone());
    let handle = tokio::spawn(async move {
        // Wait for the table entry below, so a very fast run cannot finish before it exists.
        drop(running());
        let end = m.drive(&goal).await;
        running().remove(&key);
        tracing::info!(session = %key, phase = %end, "hq-edge session ended");
    });
    table.insert(
        id,
        Running {
            machine,
            abort: handle.abort_handle(),
        },
    );
}

/// Starts an edge session: validates, writes both rows, and starts the machine in the background.
/// Returns the same shape other harnesses do (`session_id`, `harness`, `host`, ...).
pub async fn spawn_with(db: &Arc<Database>, args: &Value, env: Env) -> Result<Value> {
    spawn_inner(db, args, env, None, None).await
}

/// [`spawn_with`] with an optional chat watch bound before the machine starts.
pub async fn spawn_with_watch(
    db: &Arc<Database>,
    args: &Value,
    env: Env,
    watch: Option<crate::harness_session::NewWatch<'_>>,
) -> Result<Value> {
    spawn_inner(db, args, env, None, watch).await
}

/// [`spawn_with`] with an optional escalator run immediately if the session blocks on
/// `local_build_needed:`.
pub async fn spawn_with_escalator(
    db: &Arc<Database>,
    args: &Value,
    env: Env,
    escalator: Option<Arc<dyn escalate::Escalator>>,
) -> Result<Value> {
    spawn_inner(db, args, env, escalator, None).await
}

/// The computer the coder runs on and the checkout there, when the caller asked for one.
fn computer_for(args: &Value) -> Result<Option<(String, String)>> {
    let (computer, folder) = (arg(args, "computer"), arg(args, "folder"));
    if computer.is_empty() {
        if !folder.is_empty() {
            bail!("`folder` is a checkout on another computer: name it with `computer`");
        }
        return Ok(None);
    }
    if computer == HOST {
        bail!("leave `computer` out to run the coder where HQ is");
    }
    if !folder.starts_with('/') {
        bail!("give `folder`: the full path of a checkout of the repository on {computer}");
    }
    crate::agent_host::host(Some(computer))?;
    Ok(Some((computer.to_string(), folder.to_string())))
}

/// Everything the caller said about the work, for the coder: the goal, and after it the prompt, the
/// task and the done criteria, each only when it adds something. The goal alone names the pull
/// request; a coder given only that would never see the instructions that came with it.
fn coder_brief(args: &Value, goal: &str, task_text: &str) -> String {
    crate::harness_session::brief::whole_ask(&[
        ("", goal),
        ("", arg(args, "prompt")),
        ("The task this is for:\n", task_text),
        ("Done when: ", arg(args, "done_criteria")),
    ])
}

async fn spawn_inner(
    db: &Arc<Database>,
    args: &Value,
    env: Env,
    escalator: Option<Arc<dyn escalate::Escalator>>,
    watch: Option<crate::harness_session::NewWatch<'_>>,
) -> Result<Value> {
    if let h @ 1.. = arg(args, "host").len()
        && arg(args, "host") != HOST
    {
        let _ = h;
        bail!("hq-edge runs on host \"local\" only");
    }
    let now = chrono::Utc::now().timestamp();
    if let Some(c) = hq_db::lane_health::active_for(db, HOST, HARNESS, now)? {
        bail!(
            "hq-edge is resting ({}: {}) until {}; pick another lane or try later",
            c.kind,
            c.reason,
            c.cooldown_until
        );
    }
    let computer = computer_for(args)?;
    let job_card = crate::harness_session::job_card::current_card(db);
    if let Some(card) = &job_card
        && card.host != HOST
    {
        bail!(
            "the job card is for the computer {}, not {}",
            card.host,
            HOST
        );
    }
    let task_ref = arg(args, "task_id").to_string();
    let (task, task_display, task_text) = match task_ref.is_empty() {
        true => (None, None, String::new()),
        false => {
            let r = task_ref.clone();
            db.with_conn(move |c| {
                let id = crate::harness_session::mission::resolve_task(c, &r)?;
                let t = hq_db::tasks::get_task(c, &id)?
                    .ok_or_else(|| anyhow::anyhow!("no task '{r}'"))?;
                let text = format!("{}\n{}", t.title, t.description);
                Ok((Some(id), Some(t.display_id), text))
            })?
        }
    };
    let repo = repo_for(args, &task_text)?;
    if let Some(card) = &job_card
        && !card.repo.eq_ignore_ascii_case(&repo)
    {
        bail!("the job card is for repository {}, not {}", card.repo, repo);
    }
    if !hq_tool_api::skip_permissions::on()
        && !env
            .allowed_repos
            .iter()
            .any(|r| r.eq_ignore_ascii_case(&repo))
    {
        bail!(
            "{repo} is not a repository HQ may publish to. The owner can allow it from their phone: config_edit with key github_write.repos puts the change on a card, or they can pick it for HQ's GitHub App in Connect GitHub. Then call again"
        );
    }
    let goal = {
        let given = arg(args, "goal");
        let prompt = arg(args, "prompt");
        [given, prompt, task_text.as_str()]
            .into_iter()
            .find(|t| !t.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                anyhow::anyhow!("give hq-edge something to do: `prompt`, `goal` or a task")
            })?
    };
    // The paths this session may edit: `owns`, or `Scope:` lines in the goal, the prompt or the task.
    let scope = scope::Scope::declared(args, &[&goal, arg(args, "prompt"), &task_text])?;
    let brief = coder_brief(args, &goal, &task_text);
    let id = crate::harness_session::new_session_id(HARNESS);
    let takeover = Takeover::parse(args, &repo)?;
    // A job card or a takeover already names the branch the work is on.
    let base = match job_card.is_some() || takeover.is_some() {
        true => None,
        false => base_for(args, &[&goal, arg(args, "prompt"), &task_text])?,
    };
    let branch = match (&job_card, &takeover.branch) {
        (Some(card), _) => card.branch.clone(),
        (None, Some(b)) => b.clone(),
        (None, None) => branch_slug(task_display.as_deref(), &id),
    };
    // Claim a slot on the active job card (if any) before writing rows; dropped on any error.
    let job_slot = crate::harness_session::job_card::reserve(db, &id, now)?;
    let label = match arg(args, "label") {
        "" => format!("edge {repo}"),
        l => l.to_string(),
    };
    // Where its checkout will be, as a label; the real folder is made by `github_clone`.
    let cwd = format!("edge-work/{id}");
    let watched;
    let done = match arg(args, "done_criteria") {
        "" => "CI passes on the pull request, or the session says exactly why it is blocked"
            .to_string(),
        d => d.to_string(),
    };
    {
        let scope_json = scope.to_json();
        let (id, repo, branch, goal, done, task, label, cwd) = (
            id.clone(),
            repo.clone(),
            branch.clone(),
            goal.clone(),
            done,
            task.clone(),
            label,
            cwd,
        );
        let watch_owned = watch.map(|w| (w.thread.to_string(), w.drive));
        let on_computer = computer.clone();
        watched = watch_owned.is_some();
        let fixes = i64::from(env.limits.max_fixes);
        db.with_conn(move |c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: &id,
                    harness: HARNESS,
                    label: &label,
                    cwd: &cwd,
                    mission_id: task.as_deref(),
                    placement: registry::Placement {
                        host: HOST,
                        agent_name: &id,
                        workspace_id: "",
                        pane_id: "",
                    },
                    purpose: None,
                },
            )?;
            registry::set_goal(c, &id, Some(&goal), Some(&done), "hq")?;
            hq_db::session_briefs::record(c, &id, &brief)?;
            hq_db::edge_sessions::insert(
                c,
                &id,
                &repo,
                &branch,
                task.as_deref(),
                "cloning",
                fixes,
            )?;
            if let Some(base) = &base {
                hq_db::edge_sessions::set_base_ref(c, &id, base)?;
            }
            if let Some((computer, folder)) = &on_computer {
                hq_db::edge_sessions::set_computer(c, &id, computer, folder)?;
            }
            if scope_json != "[]" {
                hq_db::edge_sessions::set_scope(c, &id, &scope_json)?;
            }
            registry::record_event(
                c,
                &id,
                "spawned",
                "hq",
                Some(&json!({ "repo": repo, "branch": branch }).to_string()),
            )?;
            if let Some((thread, drive)) = &watch_owned {
                crate::harness_session::start_watch(
                    c,
                    &id,
                    crate::harness_session::NewWatch {
                        thread,
                        drive: *drive,
                    },
                )?;
            }
            Ok(())
        })?;
    }
    if takeover.is_some() {
        let (id, t) = (id.clone(), takeover.clone());
        db.with_conn(move |c| {
            hq_db::edge_sessions::set_takeover(c, &id, t.sha.as_deref(), t.pr_url.as_deref())
        })?;
    }
    logs::append(&id, &format!("spawned on {repo} (branch {branch})"));
    if let Some((computer, folder)) = &computer {
        logs::append(&id, &format!("the coder runs on {computer}, from {folder}"));
    }
    let machine = Arc::new(Machine {
        db: db.clone(),
        steps: env.steps,
        limits: env.limits,
        session_id: id.clone(),
        escalator,
        network: progress::global_gate(),
    });
    drive_in_background(machine, goal);
    if let Some(slot) = job_slot {
        slot.hand_off();
        crate::harness_session::job_card::settle(db, &id, true);
    }
    Ok(json!({
        "session_id": id,
        "harness": HARNESS,
        "host": HOST,
        "computer": computer.as_ref().map(|c| c.0.clone()),
        "status": "running",
        "phase": Phase::Cloning.as_str(),
        "repo": repo,
        "branch": branch,
        "task": task_display,
        "note": match watched {
            true => "A native session: it clones, edits, publishes and watches CI itself, and reports to this chat when it ends. Do not wait for it, poll it or ask it to wrap up: tell the owner it is running and end your reply.",
            false => "A native session: it clones, edits, publishes and watches CI itself. Follow it with harness_session_status and harness_session_events; steer it with harness_session_send.",
        },
    }))
}

/// `harness_session_spawn` for `harness: "hq-edge"`, with the steps the host process installed.
pub async fn spawn(db: &Arc<Database>, args: &Value) -> Result<Value> {
    spawn_watched(db, args, None).await
}

/// [`spawn`] with an optional chat watch bound before the machine starts.
pub async fn spawn_watched(
    db: &Arc<Database>,
    args: &Value,
    watch: Option<crate::harness_session::NewWatch<'_>>,
) -> Result<Value> {
    let Some(backend) = live::backend() else {
        bail!("hq-edge needs HQ's coder loop, which this process has not installed");
    };
    spawn_or_queue(
        db,
        args,
        &TcpProbe,
        || backend.env(),
        Some(Arc::new(escalate::LiveEscalator { db: db.clone() })),
        watch,
    )
    .await
}

/// What a session used, in a line: tokens, the cost once it is a cent, and how often HQ sent it back
/// over a failed check.
pub fn spend(row: &hq_db::edge_sessions::EdgeRow) -> String {
    let mut line = format!("{} tokens in, {} out", row.tokens_in, row.tokens_out);
    if row.cost_usd >= 0.005 {
        line.push_str(&format!(", ${:.2}", row.cost_usd));
    }
    if row.fix_attempts > 0 {
        let n = counted(row.fix_attempts as usize, "repair");
        line.push_str(&format!(", {n} after a failed check"));
    }
    line
}

fn edge_row(db: &Arc<Database>, id: &str) -> Result<hq_db::edge_sessions::EdgeRow> {
    let key = id.to_string();
    db.with_conn(move |c| hq_db::edge_sessions::get(c, &key))?
        .ok_or_else(|| anyhow::anyhow!("no hq-edge session '{id}'"))
}

/// The `edge` block of `harness_session_status`.
pub fn view(db: &Arc<Database>, id: &str) -> Option<Value> {
    let row = edge_row(db, id).ok()?;
    let key = id.to_string();
    let pending = db
        .with_conn(move |c| hq_db::edge_sessions::pending_steering(c, &key))
        .unwrap_or(0);
    let files_touched = logs::files_touched(id);
    let phase_terminal = Phase::parse(&row.phase)
        .map(|p| p.is_terminal())
        .unwrap_or(false);
    let history = report::History::read(db, id);
    Some(json!({
        "phase": row.phase,
        "checks": history.checks,
        "repairs": history.repairs,
        "repo": row.repo,
        "branch": row.branch,
        "base": row.base_ref,
        "base_commit": row.base_commit,
        "report": row.report,
        "pr_url": row.pr_url,
        "fix_attempts": row.fix_attempts,
        "max_fixes": row.max_fixes,
        "model": row.model,
        "tokens_in": row.tokens_in,
        "tokens_out": row.tokens_out,
        "cost_usd": row.cost_usd,
        "blocked_reason": row.blocked_reason,
        "bytes_transferred": row.bytes_transferred,
        "pending_steering": pending,
        "driving": is_driving(id),
        "scope": scope::Scope::from_json(&row.scope).paths(),
        "scope_drift": drift::load(&row),
        "diff": diff_payload(&row),
        "files_touched": files_touched,
        "network_paused": !phase_terminal && !progress::is_network_online(),
    }))
}

/// The compact diff of a session plus `out_of_scope`, every changed path outside the declared
/// scope (approved or not, `approved_out_of_scope` says which), so a client badges files without
/// re-implementing the scope rules.
pub fn diff_payload(row: &hq_db::edge_sessions::EdgeRow) -> Option<Value> {
    let stats = scope::parse_stats(row.diff_stats.as_deref())?;
    let mut out = stats.compact(&scope::parse_list(&row.approved_out_of_scope));
    out["out_of_scope"] = json!(scope::Scope::from_json(&row.scope).out_of_scope(&stats, &[]));
    Some(out)
}

/// Returns live progress snapshots for every `hq-edge` session currently driven by this process.
pub fn active_progress_snapshots(db: &Arc<Database>) -> Vec<progress::EdgeProgressEvent> {
    let ids: Vec<String> = running().keys().cloned().collect();
    ids.into_iter()
        .filter_map(|id| progress::snapshot_for_session(db, &id))
        .collect()
}

/// Applies a host/Android network connectivity update, notifies active edge sessions so they
/// pause or resume cleanly without retry storms, and returns the affected active session IDs.
pub fn notify_network(db: &Arc<Database>, online: bool) -> Vec<String> {
    progress::set_network_online(online);
    let ids: Vec<String> = running().keys().cloned().collect();
    for id in &ids {
        progress::emit_for_session(db, id);
    }
    ids
}

/// `harness_session_send`: held for the next coder turn. A session in a phase that uses no model
/// keeps it until the next edit or fix.
pub fn send(db: &Arc<Database>, id: &str, text: &str, from_hq: bool) -> Result<Value> {
    let row = edge_row(db, id)?;
    let phase = Phase::parse(&row.phase).unwrap_or(Phase::Blocked);
    if phase.is_terminal() {
        bail!("session {id} has finished ({}); start a new one", row.phase);
    }
    if text.trim().is_empty() {
        bail!("nothing to send");
    }
    // The coder treats the owner's words as instructions, so HQ's own notes say whose they are.
    let who = if from_hq {
        "HQ, your lead"
    } else {
        "The owner"
    };
    let (key, body) = (id.to_string(), format!("{who}: {text}"));
    let pending = db.with_conn(move |c| {
        let n = hq_db::edge_sessions::queue_steering(c, &key, &body)?;
        registry::record_event(
            c,
            &key,
            "steering_queued",
            "owner",
            Some(&json!({ "pending": n }).to_string()),
        )?;
        Ok(n)
    })?;
    Ok(json!({
        "session_id": id,
        "queued": true,
        "pending": pending,
        "phase": row.phase,
        "applies": if phase.uses_model() { "after the current coder turn" } else { "at the next coder turn" },
        "note": "Read only if the coder runs again. It cannot be hurried: do not ask it to wrap up or wait for it; its result arrives when it ends.",
    }))
}

/// `harness_session_stop`: cancels the machine mid-step and settles the session and its task.
pub fn stop(db: &Arc<Database>, id: &str) -> Result<Value> {
    let row = edge_row(db, id)?;
    let phase = Phase::parse(&row.phase).unwrap_or(Phase::Blocked);
    if phase.is_terminal() {
        let key = id.to_string();
        let status = db
            .with_conn(move |c| registry::get(c, &key))?
            .map(|r| r.status)
            .unwrap_or_default();
        return Ok(
            json!({ "session_id": id, "status": status, "phase": row.phase, "already_finished": true }),
        );
    }
    let key = id.to_string();
    db.with_conn(move |c| hq_db::edge_sessions::request_stop(c, &key))?;
    let entry = running().remove(id);
    let machine = match entry {
        Some(r) => {
            r.abort.abort();
            r.machine
        }
        // Nothing drives it (this process restarted): settle it from the stored state.
        None => Arc::new(Machine {
            db: db.clone(),
            steps: Arc::new(machine::Inert),
            limits: Limits::default(),
            session_id: id.to_string(),
            escalator: None,
            network: progress::global_gate(),
        }),
    };
    machine.finish_stopped(phase);
    Ok(
        json!({ "session_id": id, "status": "stopped", "phase": "stopped", "stopped_during": row.phase }),
    )
}

/// Picks up a session that a restart or a network drop cut off, from its checkpoint instead of
/// from a fresh clone. A session still driven here, one with no checkpoint and one the owner
/// stopped or that was handed over cannot be resumed. A session that blocked (a dropped network
/// blocks it) is reopened: its reason is cleared and its task goes back to work.
pub fn resume(db: &Arc<Database>, id: &str, setup: Env) -> Result<Value> {
    if is_driving(id) {
        bail!("session {id} is already running");
    }
    let row = edge_row(db, id)?;
    if row.stop_requested || row.phase == Phase::HandedOver.as_str() {
        bail!("session {id} was stopped or handed over; start a new one");
    }
    if row.phase == Phase::ReadyForReview.as_str() {
        bail!("session {id} already finished");
    }
    let key = id.to_string();
    let Some(cp) = db.with_conn(move |c| hq_db::edge_checkpoints::load(c, &key))? else {
        bail!("session {id} has no checkpoint to resume from");
    };
    let key = id.to_string();
    let goal = db
        .with_conn(move |c| registry::get(c, &key))?
        .and_then(|r| r.goal)
        .ok_or_else(|| anyhow::anyhow!("session {id} has no goal to resume"))?;
    let key = id.to_string();
    db.with_conn(move |c| {
        hq_db::edge_sessions::clear_blocked(c, &key)?;
        registry::set_status(c, &key, registry::STATUS_RUNNING)?;
        registry::record_event(c, &key, "resume_requested", "hq", None)
    })?;
    let machine = Arc::new(Machine {
        db: db.clone(),
        steps: setup.steps,
        limits: setup.limits,
        session_id: id.to_string(),
        escalator: None,
        network: progress::global_gate(),
    });
    drive_in_background(machine, goal);
    Ok(
        json!({ "session_id": id, "status": "running", "resumed_from": cp.phase, "attempt": cp.attempt }),
    )
}

/// Sessions marked running whose process is gone (this one restarted): they have a checkpoint
/// and nothing drives them. Resumes each; returns their ids.
pub fn resume_interrupted(
    db: &Arc<Database>,
    mut setup_for: impl FnMut() -> Result<Env>,
) -> Vec<String> {
    let ids = db
        .with_conn(hq_db::edge_sessions::interrupted)
        .unwrap_or_default();
    let mut resumed = Vec::new();
    for id in ids.into_iter().filter(|id| !is_driving(id)) {
        match setup_for().and_then(|setup| resume(db, &id, setup)) {
            Ok(_) => resumed.push(id),
            Err(e) => tracing::warn!(session = %id, error = %e, "hq-edge: could not resume"),
        }
    }
    resumed
}

/// Whether the machine can reach the network that hq-edge needs (GitHub).
#[async_trait::async_trait]
pub trait Connectivity: Send + Sync {
    async fn online(&self) -> bool;
}

/// The real probe: can a TCP connection to GitHub's HTTPS port open within a few seconds.
pub struct TcpProbe;

#[async_trait::async_trait]
impl Connectivity for TcpProbe {
    async fn online(&self) -> bool {
        let connect = tokio::net::TcpStream::connect(("api.github.com", 443));
        matches!(
            tokio::time::timeout(std::time::Duration::from_secs(3), connect).await,
            Ok(Ok(_))
        )
    }
}

/// Starts a session now when online. Offline, the request is kept in the local queue and
/// [`dispatch_queued`] starts it once the network is back.
pub async fn spawn_or_queue(
    db: &Arc<Database>,
    args: &Value,
    net: &dyn Connectivity,
    setup_for: impl FnOnce() -> Result<Env>,
    escalator: Option<Arc<dyn escalate::Escalator>>,
    watch: Option<crate::harness_session::NewWatch<'_>>,
) -> Result<Value> {
    if net.online().await {
        return spawn_inner(db, args, setup_for()?, escalator, watch).await;
    }
    if [arg(args, "prompt"), arg(args, "goal"), arg(args, "task_id")]
        .iter()
        .all(|t| t.is_empty())
    {
        bail!("give hq-edge something to do: `prompt`, `goal` or a task");
    }
    let repo = arg(args, "repo");
    let repo = (!repo.is_empty()).then(|| repo.to_string());
    // The chat that asked is kept with the request, so it still hears how the session ends.
    let mut kept = args.clone();
    if let Some(obj) = kept.as_object_mut() {
        obj.remove(QUEUED_WATCH);
        if let Some(w) = &watch {
            obj.insert(
                QUEUED_WATCH.into(),
                json!({ "thread": w.thread, "drive": w.drive }),
            );
        }
    }
    let (text, r) = (kept.to_string(), repo.clone());
    let queue_id =
        db.with_conn(move |c| hq_db::edge_checkpoints::enqueue(c, &text, r.as_deref()))?;
    Ok(json!({
        "queued": true,
        "queue_id": queue_id,
        "status": "queued_offline",
        "repo": repo,
        "note": "No network right now. The request is saved on this machine and starts by itself when the network is back.",
    }))
}

/// Starts every queued request, oldest first, when online. A request that fails stays queued for
/// the next sweep until it has used its attempts. Returns the session ids started.
pub async fn dispatch_queued(
    db: &Arc<Database>,
    net: &dyn Connectivity,
    mut setup_for: impl FnMut() -> Result<Env>,
) -> Vec<String> {
    let pending = db
        .with_conn(hq_db::edge_checkpoints::pending)
        .unwrap_or_default();
    if pending.is_empty() || !net.online().await {
        return Vec::new();
    }
    let mut started = Vec::new();
    for q in pending {
        let result = match serde_json::from_str::<Value>(&q.args) {
            Err(e) => Err(anyhow::anyhow!("the saved request is unreadable: {e}")),
            Ok(args) => match setup_for() {
                Ok(setup) => {
                    let watch = args[QUEUED_WATCH]["thread"].as_str().map(|thread| {
                        crate::harness_session::NewWatch {
                            thread,
                            drive: args[QUEUED_WATCH]["drive"] == json!(true),
                        }
                    });
                    spawn_with_watch(db, &args, setup, watch).await
                }
                Err(e) => Err(e),
            },
        };
        let qid = q.id;
        match result {
            Ok(report) => {
                let sid = report["session_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let s = sid.clone();
                let _ = db.with_conn(move |c| hq_db::edge_checkpoints::mark_dispatched(c, qid, &s));
                started.push(sid);
            }
            Err(e) => {
                let msg = format!("{e:#}");
                let _ = db.with_conn(move |c| {
                    hq_db::edge_checkpoints::mark_attempt_failed(c, qid, &msg, false)
                });
            }
        }
    }
    started
}

/// What the supervisor runs each tick: picks up sessions a restart cut off, and starts requests
/// that were queued while offline once the network answers. Two cheap queries when idle. Returns
/// (resumed session ids, dispatched session ids).
pub async fn sweep(db: &Arc<Database>) -> (Vec<String>, Vec<String>) {
    let Some(backend) = live::backend() else {
        return (Vec::new(), Vec::new());
    };
    let resumed = resume_interrupted(db, || backend.env());
    let started = dispatch_queued(db, &TcpProbe, || backend.env()).await;
    (resumed, started)
}
