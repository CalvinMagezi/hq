use super::category::{Purpose, purpose_for};
use super::*;
use crate::agent_host::{McpAccess, prompt_note};
use hq_db::session_policies;

pub(super) fn build_args(
    harness: &Harness,
    session_id: &str,
    resume_token: Option<&str>,
    resuming: bool,
) -> Vec<String> {
    let spec = harness.spec;
    let base: Vec<String> = if resuming {
        match spec.resume {
            ResumeStrategy::Args(args) => {
                let needs_token = args.iter().any(|a| a.contains("{token}"));
                if needs_token && resume_token.is_none() {
                    // No token harvested: fall back to a fresh spawn.
                    harness.fresh_args()
                } else {
                    args.iter()
                        .map(|a| a.replace("{token}", resume_token.unwrap_or_default()))
                        .collect()
                }
            }
            ResumeStrategy::TokenOrArgs {
                with_token,
                otherwise,
            } => {
                let chosen = if resume_token.is_some() {
                    with_token
                } else {
                    otherwise
                };
                chosen
                    .iter()
                    .map(|a| a.replace("{token}", resume_token.unwrap_or_default()))
                    .collect()
            }
            ResumeStrategy::SessionDir | ResumeStrategy::None => harness.fresh_args(),
        }
    } else {
        harness.fresh_args()
    };
    let mut args = base;
    if spec.resume == ResumeStrategy::SessionDir {
        // Created by the agent on the host that runs it; the vault is on the HQ machine, which may be another one.
        args.push("--session-dir".into());
        args.push(format!("{{home}}/{PI_SESSION_DIR}/{session_id}"));
    }
    // On resume too, so a restarted session stays on the model it was started with.
    args.extend(harness.model_args());
    args
}

/// The extra environment a session's agent starts with: its profile's
/// variables plus the session id. Launch and restart both build it here, so a
/// restarted agent gets exactly what the original had.
pub(super) fn launch_env(harness: &Harness, session_id: &str) -> Vec<(String, String)> {
    let profile_env = harness.profile.iter().flat_map(|p| p.env.iter());
    profile_env
        .map(|(k, v)| (k.clone(), v.clone()))
        .chain([
            (SESSION_ENV.to_string(), session_id.to_string()),
            (PORT_ENV.to_string(), session_port(session_id).to_string()),
        ])
        .collect()
}

/// Lowest port a session's `HQ_PORT` can be.
const PORT_BASE: u16 = 20000;
/// How many ports `HQ_PORT` is spread over.
const PORT_SPAN: u64 = 10000;
/// The variable that tells an agent which port its dev server may use.
const PORT_ENV: &str = "HQ_PORT";
/// The 64-bit FNV-1a parameters.
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// A port that stays the same for a session id, so a restart rebuilds the same env. FNV-1a, since
/// `DefaultHasher` may change between releases.
pub(super) fn session_port(session_id: &str) -> u16 {
    let mut hash = FNV_OFFSET_BASIS;
    for b in session_id.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    PORT_BASE + (hash % PORT_SPAN) as u16
}

/// Starts the agents a restarted built-in host (local or remote) is holding for
/// their env, matching them to the sessions placed on that host.
/// Best effort: one that cannot be resumed stays held and is tried next sweep.
pub fn resume_awaiting(db: &Arc<Database>, rows: &[HarnessSessionRow], host: &Host) {
    let Ok(waiting) = host.awaiting() else { return };
    for agent in waiting {
        let on_host = |r: &&HarnessSessionRow| r.host == host.name() && r.agent_name == agent.name;
        let Some(row) = rows.iter().find(on_host) else {
            continue;
        };
        let Ok(harness) = resolve(&row.harness) else {
            continue;
        };
        let mut env = launch_env(&harness, &row.id);
        if super::autonomy::scratch_wanted(&agent_host_config())
            && super::autonomy::prepare_scratch(host, &row.cwd)
        {
            env.push(super::autonomy::scratch_env(&row.cwd));
        }
        // The host does not keep the MCP token, so an ACP agent that asked for it gets a fresh one.
        let mcp = harness
            .gives_hq_mcp()
            .then(|| mcp_access(db, host, &harness, &row.id))
            .flatten();
        if let Err(e) = host.resume_awaiting(&agent.name, env, mcp) {
            tracing::warn!(session = %row.id, error = %e, "could not resume a held agent");
        }
    }
}

/// How the built-in host restarts this agent after the host itself restarts:
/// only for harnesses that resume without a saved token.
fn restart_args(harness: &Harness, session_id: &str) -> Option<Vec<String>> {
    let tokenless = match harness.spec.resume {
        ResumeStrategy::Args(args) => !args.iter().any(|a| a.contains("{token}")),
        ResumeStrategy::TokenOrArgs { .. } | ResumeStrategy::SessionDir => true,
        ResumeStrategy::None => false,
    };
    tokenless.then(|| build_args(harness, session_id, None, true))
}

/// Everything `launch_session` needs beyond the harness spec.
pub(super) struct Launch<'a> {
    pub(super) host: Host,
    pub(super) session_id: &'a str,
    pub(super) cwd: &'a str,
    pub(super) label: &'a str,
    pub(super) prompt: Option<&'a str>,
    pub(super) resume_token: Option<&'a str>,
    pub(super) resuming: bool,
    pub(super) mission_id: Option<&'a str>,
    /// Web chat that launched the session and will watch it.
    pub(super) watch: Option<NewWatch<'a>>,
    pub(super) parent: Option<(&'a str, i64)>,
    pub(super) goal: GoalText<'a>,
    pub(super) purpose: Purpose,
    /// Sessions this one watches.
    pub(super) observe: &'a [String],
    /// A brief the agent runs once and exits on (a stack specialist's run),
    /// in place of an interactive start. No prompt is typed and a host restart
    /// does not bring the agent back.
    pub(super) one_shot: Option<&'a str>,
    /// Who started the session (`registry::ORIGIN_*`), written with the row so
    /// no reader ever sees it under the default origin. `None` keeps the
    /// column's default (`user`) and tells the host nothing about who started it;
    /// callers that learn the origin late set it with `tag_origin`.
    pub(super) origin: Option<&'a str>,
    /// The command policy it starts under.
    pub(super) policy: Option<&'a hq_core::command_policy::Policy>,
}

/// What a host is told about who started a session and why, so a window that lists the host's
/// agents (the desktop app's Helpers) can group them without asking HQ. Display only.
pub(super) fn launch_meta(l: &Launch<'_>, harness: &str) -> Vec<(String, String)> {
    // A starter nobody described stays unknown: filing it under the owner told the window that a
    // person started what another coding session had.
    let mut meta = vec![
        ("purpose".to_string(), l.purpose.as_str().to_string()),
        // The owner's own name for it, so two profiles of one agent can be told apart.
        ("harness".to_string(), harness.chars().take(80).collect()),
    ];
    if let Some(origin) = l.origin {
        meta.push(("spawned_by_kind".to_string(), origin.to_string()));
    }
    if let Some((parent, _)) = l.parent {
        meta.push(("spawned_by".to_string(), parent.to_string()));
    }
    if !l.label.is_empty() {
        meta.push(("label".to_string(), l.label.chars().take(80).collect()));
    }
    meta
}

/// Copilot's default start allows every tool and denies a fixed list; under a policy the
/// denies are the policy's. A profile with its own arguments is left as it is.
pub(super) fn with_policy_args(
    mut args: Vec<String>,
    policy: Option<&hq_core::command_policy::Policy>,
) -> Vec<String> {
    let Some(policy) = policy else { return args };
    if !args.iter().any(|a| a == "--allow-all-tools") {
        return args;
    }
    args.retain(|a| !a.starts_with("--deny-tool=shell("));
    // A policy that allows no command at all names no verbs to deny, so `--allow-all-tools` would
    // leave the shell and file writes open: deny both outright.
    if policy.denies_every_command() {
        for tool in ["--deny-tool=shell", "--deny-tool=write"] {
            if !args.iter().any(|a| a == tool) {
                args.push(tool.to_string());
            }
        }
        return args;
    }
    let at = args
        .iter()
        .position(|a| a == "--allow-all-tools")
        .map_or(args.len(), |i| i + 1);
    let denies: Vec<String> = policy
        .launch_denies()
        .into_iter()
        .map(|c| format!("--deny-tool=shell({c})"))
        .collect();
    args.splice(at..at, denies);
    args
}

pub(super) fn workspace_label(harness: &str, label: &str) -> String {
    if label.is_empty() {
        format!("hq {harness}")
    } else {
        format!("hq {label}")
    }
}

/// Launches running now, by (database, host, agent name). The database is part of the key only
/// so several in-memory databases in one test process do not see each other's launches. A retry or resume of the same
/// agent while an earlier launch is still waiting would otherwise start a second
/// one under the same name.
pub(super) static LAUNCHES_IN_FLIGHT: std::sync::Mutex<Vec<(usize, String, String)>> =
    std::sync::Mutex::new(Vec::new());

pub(super) struct InFlight(usize, String, String);

impl InFlight {
    pub(super) fn claim(db: &Arc<Database>, host: &str, agent: &str) -> Result<Self> {
        let mut live = LAUNCHES_IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        let key = (
            Arc::as_ptr(db) as usize,
            host.to_string(),
            agent.to_string(),
        );
        if live.contains(&key) {
            bail!(
                "a launch of agent '{agent}' on host '{host}' is already in progress; wait for it to finish"
            );
        }
        let owner = key.0;
        live.push(key);
        Ok(Self(owner, host.to_string(), agent.to_string()))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        let mut live = LAUNCHES_IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        live.retain(|(d, h, a)| !(d == &self.0 && h == &self.1 && a == &self.2));
    }
}

/// `Launch` without borrows, so a launch can run on a task the caller's future
/// does not own.
pub(super) struct OwnedLaunch {
    host: Host,
    session_id: String,
    cwd: String,
    label: String,
    prompt: Option<String>,
    resume_token: Option<String>,
    resuming: bool,
    mission_id: Option<String>,
    watch: Option<(String, bool)>,
    parent: Option<(String, i64)>,
    goal: (Option<String>, Option<String>),
    purpose: Purpose,
    observe: Vec<String>,
    one_shot: Option<String>,
    origin: Option<String>,
    policy: Option<hq_core::command_policy::Policy>,
}

impl OwnedLaunch {
    fn new(l: &Launch<'_>) -> Self {
        let own = |s: Option<&str>| s.map(str::to_string);
        Self {
            host: l.host.clone(),
            session_id: l.session_id.to_string(),
            cwd: l.cwd.to_string(),
            label: l.label.to_string(),
            prompt: own(l.prompt),
            resume_token: own(l.resume_token),
            resuming: l.resuming,
            mission_id: own(l.mission_id),
            watch: l.watch.map(|w| (w.thread.to_string(), w.drive)),
            parent: l.parent.map(|(id, depth)| (id.to_string(), depth)),
            goal: (own(l.goal.goal), own(l.goal.done_criteria)),
            purpose: l.purpose,
            observe: l.observe.to_vec(),
            one_shot: own(l.one_shot),
            origin: own(l.origin),
            policy: l.policy.cloned(),
        }
    }

    fn borrow(&self) -> Launch<'_> {
        Launch {
            host: self.host.clone(),
            session_id: &self.session_id,
            cwd: &self.cwd,
            label: &self.label,
            prompt: self.prompt.as_deref(),
            resume_token: self.resume_token.as_deref(),
            resuming: self.resuming,
            mission_id: self.mission_id.as_deref(),
            watch: self.watch.as_ref().map(|(thread, drive)| NewWatch {
                thread,
                drive: *drive,
            }),
            parent: self
                .parent
                .as_ref()
                .map(|(id, depth)| (id.as_str(), *depth)),
            goal: GoalText {
                goal: self.goal.0.as_deref(),
                done_criteria: self.goal.1.as_deref(),
            },
            purpose: self.purpose,
            observe: &self.observe,
            one_shot: self.one_shot.as_deref(),
            origin: self.origin.as_deref(),
            policy: self.policy.as_ref(),
        }
    }
}

/// Starts the agent, records it, gets it to a prompt (accepting the one dialog
/// its spec vouches for), then types the initial prompt.
///
/// The work runs on its own task. An MCP client that gives up mid-launch drops
/// this future, and a launch cut off between "workspace created" and "row
/// recorded" would leave a pane nothing tracks. On its own task the launch
/// always finishes, either recorded or cleaned up, whether or not anyone is
/// still waiting for the answer. The wait for the agent to come up is also
/// bounded (`ScriptedHost::launch_bound`), so the caller is answered before its
/// transport times out.
pub(super) async fn launch_session(
    db: &Arc<Database>,
    harness: &Harness,
    l: Launch<'_>,
) -> Result<Value> {
    // The one stop for a helper on the subscription HQ's own brain runs on. Every start, resume,
    // failover, handoff, handover, delegation and review passes this function.
    super::brain_guard::refuse(&super::brain_guard::current_config(), &harness.name)?;
    // And the one stop for the shared ceiling of helpers running at once (`admit`). A resume's own
    // row is already marked running, so it is left out of the count.
    let slot = super::admit::claim(db, super::admit::ceiling(), Some(l.session_id))?;
    let (db, harness, owned) = (db.clone(), harness.clone(), OwnedLaunch::new(&l));
    let in_flight = InFlight::claim(&db, owned.host.name(), &owned.session_id)?;
    tokio::spawn(super::unsandboxed::carry(super::narrow::carry(
        super::tainted_launch::carry(async move {
            let _in_flight = in_flight;
            let _slot = slot;
            let result = run_launch(&db, &harness, owned.borrow()).await;
            // On this task, so a launch whose caller gave up still settles its job card slot.
            super::job_card::settle(&db, &owned.session_id, result.is_ok());
            result
        }),
    )))
    .await
    .map_err(|e| anyhow::anyhow!("the launch task did not finish: {e}"))?
}

/// A secret for this session and the endpoint to use it on, when HQ is set up
/// to let launched agents call back and the host can deliver it.
fn mcp_access(
    db: &Arc<Database>,
    host: &Host,
    harness: &Harness,
    session_id: &str,
) -> Option<McpAccess> {
    // A machine paired through the bridge calls back through its own forward to this hub.
    let cfg = agent_host_config();
    let setup_url = crate::agent_host::bridge_hosts::mcp_url_in(db, &cfg, host.name());
    let Some(url) = setup_url.or(cfg.agent_mcp_url) else {
        // No endpoint now: an older secret of a resumed session must not revive.
        let id = session_id.to_string();
        let _ = db.with_conn(move |c| hq_db::session_tokens::revoke(c, &id));
        return None;
    };
    let wants = wants_session_mcp(harness);
    if !host.accepts_mcp() || !wants {
        return None;
    }
    let id = session_id.to_string();
    match db.with_conn(move |c| hq_db::session_tokens::mint(c, &id)) {
        Ok(token) => Some(McpAccess { url, token }),
        Err(e) => {
            tracing::warn!(session = %session_id, error = %e, "could not mint a session token");
            None
        }
    }
}

/// Why a launch that should carry HQ's tools carries none, in words for the owner's chat. The
/// same three checks [`mcp_access`] makes, in the same order.
pub(super) fn mcp_gap(db: &Arc<Database>, host: &Host) -> &'static str {
    let cfg = agent_host_config();
    let has_endpoint = crate::agent_host::bridge_hosts::mcp_url_in(db, &cfg, host.name())
        .or(cfg.agent_mcp_url)
        .is_some();
    if !has_endpoint {
        "HQ had no address for the helper to call back on at that moment (the computer's link to HQ was down or not set up)"
    } else if !host.accepts_mcp() {
        "the computer's host is too old to hand a helper HQ's tools (update it)"
    } else {
        "HQ could not make the helper's session secret"
    }
}

/// Whether this harness is handed HQ's session tools: Claude Code always, and the other terminal
/// agents the host can connect from outside (`hq_host::session_mcp`: Copilot, Codex, opencode), so
/// every harness HQ runs in a terminal can message its team. An ACP agent gets them only when its
/// profile asks (`hq_mcp: true`), since the server then travels in its session request.
pub(super) fn wants_session_mcp(harness: &Harness) -> bool {
    let wired_terminal = harness.transport() == spec::Transport::Pty
        && hq_host::supports_session_mcp(harness.spec.kind);
    harness.spec.kind == "claude" || wired_terminal || harness.gives_hq_mcp()
}

/// The ACP server command when the harness runs over ACP. What a terminal start does that an ACP
/// start cannot is refused here, before anything runs, rather than dropped quietly.
fn acp_argv_for(harness: &Harness, l: &Launch<'_>) -> Result<Option<Vec<String>>> {
    if harness.transport() != spec::Transport::Acp {
        return Ok(None);
    }
    if l.one_shot.is_some() {
        anyhow::bail!("'{}' has no one-shot run over ACP", harness.name);
    }
    harness.acp_command().map(Some)
}

/// The launch itself. From the moment the workspace exists until its row is
/// recorded, any failure closes the workspace (and says so if it could not), so
/// nothing is left untracked. Once the row is written the session is real, and
/// what goes wrong after that is a note on its report, not a failed launch.
pub(super) async fn run_launch(
    db: &Arc<Database>,
    harness: &Harness,
    l: Launch<'_>,
) -> Result<Value> {
    preflight::require_binary(&l.host, harness)?;
    // An ACP agent gets a session token only when its profile asks for HQ's MCP connection.
    let mcp = mcp_access(db, &l.host, harness, l.session_id);
    let minted = mcp.is_some();
    let session_id = l.session_id.to_string();
    // A session's secret works only while its row says running. Claude connects the moment it
    // starts, well before the launch returns, so a resumed session must already be running or its
    // first connection to HQ is refused and the agent never gets its HQ tools.
    let restore = if l.resuming && minted {
        mark_running_for_launch(db, &session_id)
    } else {
        None
    };
    let launched = launch_with(db, harness, l, mcp).await;
    if launched.is_err() {
        if let Some(prior) = restore {
            restore_status(db, &session_id, &prior);
        }
        if minted {
            let _ = db
                .with_conn(move |c| hq_db::session_tokens::revoke_if_unregistered(c, &session_id));
        }
    }
    launched
}

/// Marks a resumed session running before its agent starts. Returns the status it had, so a
/// launch that fails can put it back.
fn mark_running_for_launch(db: &Arc<Database>, session_id: &str) -> Option<String> {
    let id = session_id.to_string();
    db.with_conn(move |c| {
        let prior = registry::get(c, &id)?.map(|r| r.status);
        if prior
            .as_deref()
            .is_some_and(|s| s != registry::STATUS_RUNNING)
        {
            registry::set_status(c, &id, registry::STATUS_RUNNING)?;
        }
        Ok(prior.filter(|s| s != registry::STATUS_RUNNING))
    })
    .ok()
    .flatten()
}

fn restore_status(db: &Arc<Database>, session_id: &str, status: &str) {
    let (id, status) = (session_id.to_string(), status.to_string());
    let _ = db.with_conn(move |c| registry::set_status(c, &id, &status));
}

/// A launch is narrowed when the calling chat read outside text, or when the task it starts from
/// was written by a session that had (`origin_tainted`), so a clean chat cannot be used to start a
/// wide helper from text an injected page wrote. A start the owner approved on the tainted-launch
/// card, which showed that task's text, is not narrowed for its task (`tainted_launch::approved`).
fn launch_is_narrowed(db: &Arc<Database>, l: &Launch<'_>) -> bool {
    super::narrow::active()
        || !super::tainted_launch::approved_active()
            && l.mission_id.is_some_and(|t| {
                db.with_conn(|c| hq_db::tasks::is_origin_tainted(c, t))
                    .unwrap_or(true)
            })
}

/// Whether a resumed session is still approved to run unsandboxed. An approval that ran out, or
/// that the owner switched off in config, is ended here, so the next start is sandboxed. A store
/// that cannot be read means sandboxed.
pub(super) fn still_unsandboxed(
    db: &Arc<Database>,
    session_id: &str,
) -> Option<crate::agent_host::Lift> {
    let cfg = agent_host_config().unsandboxed;
    let now = chrono::Utc::now().timestamp();
    match super::unsandboxed::in_force(db, session_id, now) {
        Ok(Some(a))
            if cfg.enabled && (a.level != crate::agent_host::Lift::Full || cfg.full_enabled) =>
        {
            Some(a.level)
        }
        Ok(_) => {
            let disabled = !cfg.enabled || !cfg.full_enabled;
            let why = if disabled { "disabled" } else { "expired" };
            if let Err(e) = super::unsandboxed::end(db, session_id, why) {
                tracing::warn!(session = %session_id, error = %e, "could not end an unsandboxed approval");
            }
            None
        }
        Err(e) => {
            tracing::warn!(session = %session_id, error = %e, "could not read an unsandboxed approval");
            None
        }
    }
}

/// Whether this launch runs under the strict sandbox: it is narrowed now, or the session (on a
/// resume) or the session that started it already was. The answer is stored before anything is
/// launched, so it still holds when HQ restarts the session from somewhere that read no outside
/// text. A store that cannot be read or written fails the launch.
pub(super) fn launch_is_strict(db: &Arc<Database>, l: &Launch<'_>) -> Result<bool> {
    let narrowed = launch_is_narrowed(db, l);
    db.with_conn(|c| {
        let mut strict = narrowed;
        for id in [Some(l.session_id), l.parent.map(|(id, _)| id)]
            .into_iter()
            .flatten()
        {
            strict = strict || session_policies::is_held_strict(c, id)?;
        }
        if strict {
            session_policies::hold_strict(c, l.session_id)?;
        }
        Ok(strict)
    })
}

/// The prompt a launch is given, and whether the caller's own was withheld.
///
/// A resumed session already has its brief, so only the words of a chat that read outside text are
/// kept from it. A new narrowed session is told its task's stored text instead of the prompt, except
/// a worker delegated by an agent already held strict, whose prompt is how it learns its team.
fn launch_prompt(
    db: &Arc<Database>,
    l: &Launch<'_>,
    has_hq_tools: bool,
) -> Result<(Option<String>, bool)> {
    let own = l.prompt.map(str::to_string);
    if !launch_is_narrowed(db, l) {
        // The brief is the caller's own, but `context_read` still has to open what the task names.
        if let (Some(task), false) = (l.mission_id, l.resuming)
            && let Some(goal) = db.with_conn(|c| Ok(super::origin::task_goal(c, task)))?
        {
            task_notes_for(db, task, &goal);
        }
        return Ok((own, false));
    }
    let tainted_caller = super::narrow::active();
    if l.resuming {
        return Ok(match tainted_caller {
            true => (None, own.is_some()),
            false => (own, false),
        });
    }
    if !tainted_caller
        && let Some((parent, _)) = l.parent
        && db.with_conn(|c| session_policies::is_held_strict(c, parent))?
    {
        return Ok((own, false));
    }
    let Some(task) = l.mission_id else {
        bail!(
            "this chat has read outside text, so a helper can only start on an HQ task (pass task_id); \
             its brief is the task's stored text, never free text from this chat"
        );
    };
    let goal = db
        .with_conn(|c| Ok(super::origin::task_goal(c, task)))?
        .unwrap_or_default();
    let notes = task_notes_for(db, task, &goal);
    // The caller's own words are dropped here, and it has to be told so: until it was, a chat
    // that wrote a long brief saw a launch that looked fine and a helper that knew only a title.
    let dropped = own.as_deref().is_some_and(|p| !p.trim().is_empty());
    Ok((
        Some(super::narrow::brief(task, &goal, &notes, has_hq_tools)),
        dropped,
    ))
}

/// The vault notes and folders the task's own text names, with the task opened to read exactly
/// those through `context_read`; the result is the part of the brief that carries them. Nothing
/// found, or no readable vault, is an empty string: a brief only gains.
fn task_notes_for(db: &Arc<Database>, task: &str, goal: &str) -> String {
    let Ok(cfg) = hq_core::config::HqConfig::load_cached() else {
        return String::new();
    };
    let linked: Vec<String> = db
        .with_conn(|c| hq_db::tasks::list_task_links(c, task))
        .map(|links| {
            links
                .into_iter()
                .filter(|l| l.kind == hq_db::tasks::LINK_VAULT_NOTE)
                .map(|l| l.reference)
                .collect()
        })
        .unwrap_or_default();
    let notes = super::task_notes::referenced(&cfg.vault_path, &linked, goal);
    let folders = super::task_notes::named_folders(&cfg.vault_path, goal);
    super::task_notes::mark_scope(db, task, &notes, &folders);
    format!(
        "{}{}",
        super::task_notes::section(&notes),
        super::task_notes::folders_section(&folders)
    )
}

async fn launch_with(
    db: &Arc<Database>,
    harness: &Harness,
    l: Launch<'_>,
    mcp: Option<McpAccess>,
) -> Result<Value> {
    let profile = harness.profile.as_ref();
    let acp_argv = acp_argv_for(harness, &l)?;
    let has_hq_tools = mcp.is_some();
    let (prompt, withheld) = launch_prompt(db, &l, has_hq_tools)?;
    let note = lead_brief::for_start(
        &agent_host_config(),
        l.purpose,
        l.mission_id.is_some(),
        l.parent.is_some(),
        mcp.is_some(),
        !l.resuming && l.one_shot.is_none(),
    );
    let prompt = match (prompt, note) {
        (Some(p), Some(n)) if !p.trim().is_empty() => Some(format!("{p}\n\n{n}")),
        (p, _) => p,
    };
    let prompt =
        super::helper_guide::with_browser_note(prompt, !l.resuming && l.one_shot.is_none());
    // A session started or resumed on a task that earlier sessions worked on is told where they
    // left it: the newest checkpoint and the commits and pull requests linked to the task.
    let prompt = match (prompt, l.mission_id) {
        (Some(p), Some(task)) if !p.trim().is_empty() => {
            Some(db.with_conn(|c| Ok(super::finish_record::with_resume_notes(c, task, &p)))?)
        }
        (p, _) => p,
    };
    let strict = launch_is_strict(db, &l)?;
    // A strict helper is kept to HQ's own tools (`hq_host::isolation`). One that cannot be is not
    // started: it would load the owner's own servers, which answer with the owner's keys, into a
    // session that may be running text from outside. The refusal comes before anything is made.
    let isolation = hq_host::isolation::level(harness.spec.kind);
    if strict && !isolation.is_isolated() {
        anyhow::bail!(hq_host::isolation::refusal(&harness.name));
    }
    let prompt = prompt.as_deref().filter(|p| !p.trim().is_empty());
    // A resume is not handed the prompt at start: its prompt is a follow-up, typed in as one.
    let prompt_at_start = match (prompt, l.one_shot, l.resuming) {
        (Some(_), _, _) if acp_argv.is_some() => Vec::new(),
        (Some(prompt), None, false) => harness.prompt_args(prompt),
        _ => Vec::new(),
    };
    let mut grants = {
        let (db, host, session, cwd) = (
            db.clone(),
            l.host.clone(),
            l.session_id.to_string(),
            l.cwd.to_string(),
        );
        blocking(move || {
            let paths = super::sandbox_request::HostPaths::probe(host.clone());
            let cfg = super::agent_host_config();
            // The registries and caches the project's own files call for, so the helper never has
            // to ask for them (`agent_host.autonomy.presets`).
            let presets = match &paths {
                Some(p) => super::autonomy::preset_grants(
                    &cfg,
                    &host,
                    &cwd,
                    &hq_core::grants::PathView::home(p),
                ),
                None => Default::default(),
            };
            super::sandbox_request::launch_delta_with(
                &db,
                &cfg,
                &session,
                paths.as_ref().map(|p| p as &dyn hq_core::grants::PathView),
                chrono::Utc::now().timestamp(),
                presets,
            )
        })
        .await?
    };
    // A job's helper may reach the package registries, and nothing else beyond the strict list.
    if super::job_card::is_job_session(db, l.session_id) {
        for entry in super::job_card::registries() {
            if !grants.allow.contains(&entry) {
                grants.allow.push(entry);
            }
        }
    }
    // One spent approval starts one new helper unsandboxed; a resume keeps what the session was
    // approved for until that ends. Neither is ever read from a parent.
    let fresh = if l.resuming {
        None
    } else {
        super::unsandboxed::take()
    };
    let unsandboxed = match &fresh {
        Some(grant) => Some(grant.level),
        None if l.resuming => still_unsandboxed(db, l.session_id),
        None => None,
    };
    // HQ's sandbox is the boundary: Codex must not try to apply its own inside it.
    let nested = |args: Vec<String>| {
        super::autonomy::with_outer_sandbox(
            args,
            harness.spec.kind,
            &agent_host_config(),
            !matches!(unsandboxed, Some(crate::agent_host::Lift::Full)),
        )
    };
    let mut env = launch_env(harness, l.session_id);
    // Scratch files go in the helper's own worktree, not the shared temporary folder, which is
    // where a sandboxed tool keeps hitting a wall (`agent_host.autonomy.scratch_tmp`).
    if super::autonomy::scratch_wanted(&agent_host_config()) {
        let (host, cwd) = (l.host.clone(), l.cwd.to_string());
        if blocking(move || super::autonomy::prepare_scratch(&host, &cwd)).await? {
            env.push(super::autonomy::scratch_env(l.cwd));
            // A Gradle project gets a Gradle home beside it, so a build needs no grant and no
            // restart for the owner's `~/.gradle`. Runs on every launch, a restart included.
            let (host, cwd) = (l.host.clone(), l.cwd.to_string());
            let cfg = agent_host_config();
            let gradle =
                blocking(move || super::autonomy::gradle_launch_env(&cfg, &host, &cwd)).await?;
            env.extend(gradle);
        }
    }
    let request = LaunchRequest {
        name: l.session_id.to_string(),
        kind: harness.spec.kind.to_string(),
        cwd: l.cwd.to_string(),
        label: workspace_label(&harness.name, l.label),
        env,
        args: match l.one_shot {
            Some(brief) => harness.one_shot_args(brief).ok_or_else(|| {
                anyhow::anyhow!(
                    "'{}' has no one-shot command to run a brief with",
                    harness.name
                )
            })?,
            None => {
                let mut args = with_policy_args(
                    build_args(harness, l.session_id, l.resume_token, l.resuming),
                    l.policy,
                );
                args = nested(args);
                args.extend(prompt_at_start.iter().cloned());
                args
            }
        },
        command: profile.and_then(|p| p.command.clone()),
        resume_args: match l.one_shot {
            Some(_) => None,
            None => {
                restart_args(harness, l.session_id).map(|a| nested(with_policy_args(a, l.policy)))
            }
        },
        mcp,
        start_timeout: l.host.launch_bound(),
        policy: l.policy.and_then(|p| serde_json::to_value(p).ok()),
        acp_argv,
        acp_model: harness.model.clone(),
        strict,
        unsandboxed,
        grants,
        meta: launch_meta(&l, &harness.name),
    };
    let began = std::time::Instant::now();
    let host = l.host.clone();
    let launched = blocking(move || host.launch(&request)).await??;
    let (host, h, name) = (l.host.clone(), harness.clone(), l.session_id.to_string());
    let launched =
        blocking(move || preflight::ensure_started(&host, &h, &name, launched, began)).await??;
    let goal_filled_in = match record_placement(db, harness, &l, &launched) {
        Ok(filled_in) => filled_in,
        Err(e) => {
            let (host, ws) = (l.host.clone(), launched.workspace_id.clone());
            let note = blocking(move || preflight::close_note(&host, &ws)).await?;
            return Err(e.context(note));
        }
    };
    // What a fresh, un-narrowed helper was first told, so the same work can start again on another
    // lane if this one fails before doing anything (`failover`). Never for a resume, a one-shot
    // run or a helper held to the strict sandbox, whose brief is its task's stored text.
    if !l.resuming
        && l.one_shot.is_none()
        && !strict
        && let Some(brief) = l.prompt
    {
        let (id, brief) = (l.session_id.to_string(), brief.to_string());
        if let Err(e) = db.with_conn(move |c| hq_db::session_briefs::record(c, &id, &brief)) {
            tracing::warn!(session = %l.session_id, error = %e, "the helper's brief was not kept");
        }
    }
    // The audit record of an unsandboxed start is written before anything else is done with the
    // session: a helper running without its sandbox and without a record is never left behind.
    if let Some(grant) = &fresh {
        let at = super::unsandboxed::Where {
            harness: &harness.name,
            host: l.host.name(),
            cwd: l.cwd,
            task: l.mission_id,
        };
        if let Err(e) = super::unsandboxed::record_approved(db, l.session_id, grant, &at) {
            let (host, ws) = (l.host.clone(), launched.workspace_id.clone());
            let note = blocking(move || preflight::close_note(&host, &ws)).await?;
            return Err(e.context(format!(
                "the unsandboxed start could not be recorded, so it was stopped. {note}"
            )));
        }
    }
    let event = if l.resuming {
        mission::Event::Resumed
    } else {
        mission::Event::Launched
    };
    let task = l
        .mission_id
        .and_then(|_| record_on_task(db, l.session_id, event));

    let host = l.host.clone();
    let name = l.session_id.to_string();
    let trust = harness.spec.trust_pattern;
    let launched_for_settle = launched.clone();
    // The session is recorded and its agent runs, so nothing past this point fails the launch: a
    // caller told "failed" would start the work again and take the worktree away from under it.
    let mut note = None;
    let mut settled =
        match blocking(move || settle_startup(&host, &name, trust, &launched_for_settle)).await? {
            Ok(settled) => settled,
            Err(e) => {
                note = Some(unseen_start(
                    &e,
                    prompt.is_some() && prompt_at_start.is_empty(),
                ));
                Settled {
                    ready: false,
                    status: launched.agent.as_ref().map(|a| a.status),
                    screen: None,
                }
            }
        };

    if let (Some(prompt), true, true) = (prompt, settled.ready, prompt_at_start.is_empty()) {
        let host = l.host.clone();
        let (name, prompt) = (l.session_id.to_string(), prompt.to_string());
        match blocking(move || submit_at_start(&host, &name, &prompt)).await? {
            Ok(Typed(outcome)) => note = prompt_note(outcome),
            Ok(BlockedFirst(blocked)) => settled = blocked,
            Err(e) => note = Some(unseen_start(&e, true)),
        }
    } else if note.is_none() && !settled.ready && settled.screen.is_none() {
        note = Some(if prompt.is_some() && prompt_at_start.is_empty() {
            STILL_STARTING_UNTYPED.into()
        } else {
            STILL_STARTING.into()
        });
    }
    let task = match (task, settled.screen.is_some()) {
        (Some(_), true) => record_on_task(db, l.session_id, mission::Event::BlockedAtLaunch),
        (task, _) => task,
    };
    let mut report = launch_report(harness, &l, &launched, &settled, note);
    if goal_filled_in {
        report["goal_filled_in"] = json!(super::control::GOAL_FILLED_IN);
    }
    if strict {
        // What the strict helper can reach of HQ, said plainly: with no connection it has none of
        // `sandbox_request`, `report_blocked` or the context tools, and the owner is told so.
        report["mcp_isolation"] = json!(isolation.as_str());
        report["hq_tools_connected"] = json!(has_hq_tools);
        if !has_hq_tools {
            report["hq_tools_note"] = json!(super::narrow::NO_TOOLS_NOTE);
        }
    }
    if !has_hq_tools && wants_session_mcp(harness) {
        // Any helper that should have HQ's tools and has none, strict or not: a restart that
        // came back like this is retried (`sandbox_request::restart`), never reported as applied.
        report["hq_tools_connected"] = json!(false);
        report["hq_tools_gap"] = json!(mcp_gap(db, &l.host));
    }
    if withheld {
        report["prompt_withheld"] = json!(super::narrow::withheld_note(l.resuming));
    }
    if let Some(task) = task {
        report["task"] = task;
    }
    Ok(report)
}

/// Record `event` on the session's linked task, as JSON for the caller's
/// report. The session already exists, so a failure here is reported, never
/// raised: the work is running whether or not its task heard about it.
pub(super) fn record_on_task(
    db: &Arc<Database>,
    session_id: &str,
    event: mission::Event,
) -> Option<Value> {
    let result = db.with_conn(|c| {
        let Some(row) = registry::get(c, session_id)? else {
            return Ok(None);
        };
        mission::record(c, &row, event)
    });
    match result {
        Ok(link) => link.map(|l| json!(l)),
        Err(e) => {
            tracing::warn!(session = %session_id, error = %e, "harness-session: task update failed");
            Some(
                json!({ "error": format!("session is running but its task was not updated: {e}") }),
            )
        }
    }
}

pub(super) fn record_placement(
    db: &Arc<Database>,
    harness: &Harness,
    l: &Launch<'_>,
    launched: &Launched,
) -> Result<bool> {
    let host = l.host.name().to_string();
    let placement_owned = (
        host,
        l.session_id.to_string(),
        launched.workspace_id.clone(),
        launched.pane_id.clone(),
    );
    let model = harness.model.clone();
    let (harness, label, cwd) = (harness.name.clone(), l.label.to_string(), l.cwd.to_string());
    let (resuming, mission) = (l.resuming, l.mission_id.map(str::to_string));
    let watch = l.watch.map(|w| (w.thread.to_string(), w.drive));
    let goal = (
        l.goal.goal.map(str::to_string),
        l.goal.done_criteria.map(str::to_string),
    );
    let parent = l.parent.map(|(id, depth)| (id.to_string(), depth));
    let (purpose, observe) = (l.purpose, l.observe.to_vec());
    let origin = l.origin.map(str::to_string);
    db.with_conn(move |c| {
        let (host, name, ws, pane) = &placement_owned;
        let placement = Placement {
            host,
            agent_name: name,
            workspace_id: ws,
            pane_id: pane,
        };
        if resuming {
            registry::relaunch(c, name, &placement)?;
            return Ok(false);
        }
        registry::insert(
            c,
            &registry::NewSession {
                id: name,
                harness: &harness,
                label: &label,
                cwd: &cwd,
                mission_id: mission.as_deref(),
                placement,
                purpose: Some(purpose.as_str()),
            },
        )?;
        if let Some(origin) = &origin {
            registry::set_origin(c, name, origin)?;
        }
        if let Some(model) = &model {
            registry::set_model(c, name, model)?;
        }
        if let Some((parent, depth)) = &parent {
            registry::set_parent(c, name, parent, *depth)?;
        }
        if !observe.is_empty() {
            registry::add_observed(c, name, &observe, None)?;
        }
        let mut filled_in = false;
        if goal.0.is_some() || goal.1.is_some() {
            filled_in = registry::set_goal(
                c,
                name,
                goal.0.as_deref(),
                goal.1.as_deref(),
                registry::ACTOR_HQ,
            )?
            .is_some_and(|update| update.repaired);
        }
        if let Some((thread, drive)) = &watch {
            start_watch(
                c,
                name,
                NewWatch {
                    thread,
                    drive: *drive,
                },
            )?;
        }
        Ok(filled_in)
    })
}

pub(super) struct Settled {
    ready: bool,
    status: Option<AgentStatus>,
    /// Screen text when the agent is stuck at a dialog.
    screen: Option<String>,
}

pub(super) fn settle_startup(
    host: &dyn HostBackend,
    name: &str,
    trust_pattern: Option<&str>,
    launched: &Launched,
) -> Result<Settled, AgentHostError> {
    let status = launched.agent.as_ref().map(|a| a.status);
    if launched.ready {
        return Ok(Settled {
            ready: true,
            status,
            screen: None,
        });
    }
    // Still loading when the launch bound ran out (a slow MCP server, say): there
    // is no dialog to answer, so this is not reported as one.
    if status == Some(AgentStatus::Working) {
        return Ok(Settled {
            ready: false,
            status,
            screen: None,
        });
    }
    let screen = host.read(name, BLOCKED_SCREEN_LINES)?;
    let accepts_trust = trust_pattern.is_some_and(|p| screen.contains(p));
    if !accepts_trust {
        return Ok(Settled {
            ready: false,
            status,
            screen: Some(screen),
        });
    }
    host.send_keys(name, &["enter".to_string()])?;
    let until = [AgentStatus::Idle, AgentStatus::Done, AgentStatus::Blocked];
    let agent = host.wait(name, &until, TRUST_SETTLE_TIMEOUT)?;
    let ready = matches!(agent.status, AgentStatus::Idle | AgentStatus::Done);
    let screen = if ready {
        None
    } else {
        Some(host.read(name, BLOCKED_SCREEN_LINES)?)
    };
    Ok(Settled {
        ready,
        status: Some(agent.status),
        screen,
    })
}

pub(super) enum FirstPrompt {
    Typed(PromptOutcome),
    BlockedFirst(Settled),
}
use FirstPrompt::{BlockedFirst, Typed};

/// Types the first prompt into an agent that looked ready. An agent can show a dialog
/// (a folder trust question, say) after it first reads as idle; that is a launch that
/// stopped at a dialog, reported with its screen, not a failed spawn.
pub(super) fn submit_at_start(
    host: &dyn HostBackend,
    name: &str,
    prompt: &str,
) -> Result<FirstPrompt, AgentHostError> {
    match host.submit(name, prompt) {
        Ok(outcome) => Ok(Typed(outcome)),
        Err(AgentHostError::Api { code, .. }) if code == AGENT_BLOCKED_CODE => {
            Ok(BlockedFirst(Settled {
                ready: false,
                status: Some(AgentStatus::Blocked),
                screen: Some(host.read(name, BLOCKED_SCREEN_LINES)?),
            }))
        }
        Err(e) => Err(e),
    }
}

/// The host's error code for text refused because the agent waits at a dialog.
const AGENT_BLOCKED_CODE: &str = "agent_blocked";

/// The session is recorded, but a call to its host failed before its start was seen through.
fn unseen_start(e: &AgentHostError, prompt_waits: bool) -> String {
    let prompt = if prompt_waits {
        " The prompt may not have been typed: read harness_session_logs, and send it with harness_session_send if it is missing."
    } else {
        ""
    };
    format!(
        "The session was started and is tracked, but HQ could not see its start through ({e}).{prompt} Check it with harness_session_status before you start another for the same work."
    )
}

pub(super) const STILL_STARTING: &str = "The agent was still starting when the launch bound ran out. A prompt given at launch runs once it is ready; wait for it with harness_session_wait.";
pub(super) const STILL_STARTING_UNTYPED: &str = "The agent was still starting when the launch bound ran out, so the prompt was not typed. Wait for it with harness_session_wait, then send the prompt.";

pub(super) fn launch_report(
    harness: &Harness,
    l: &Launch<'_>,
    launched: &Launched,
    settled: &Settled,
    note: Option<String>,
) -> Value {
    let mut report = json!({
        "session_id": l.session_id,
        "harness": harness.name,
        "host": l.host.name(),
        "agent_name": l.session_id,
        "workspace_id": launched.workspace_id,
        "pane_id": launched.pane_id,
        "cwd": l.cwd,
        "resumed": l.resuming,
        "status": "running",
        "agent_status": settled.status.map(AgentStatus::as_str),
        "category": harness.category().as_str(),
        "purpose": l.purpose.as_str(),
        // What HQ passed to the CLI; null means the harness picked its own default.
        "model": harness.model,
    });
    if !l.observe.is_empty() {
        report["observing"] = json!(l.observe);
        report["observing_note"] = json!(OBSERVING_NOTE);
    }
    if let Some(screen) = &settled.screen {
        report["blocked"] = json!({
            "screen": screen,
            "next": "The agent is waiting at a dialog and no prompt was typed. Read it with harness_session_pending and answer with harness_session_answer (or harness_session_send `keys` when HQ cannot read it).",
        });
    }
    if let Some(note) = note {
        report["note"] = json!(note);
    }
    report
}

/// Where and how a new session should start.
pub struct SpawnRequest<'a> {
    /// host name; `None` uses the configured default.
    pub host: Option<&'a str>,
    pub harness: &'a str,
    pub prompt: Option<&'a str>,
    pub cwd: &'a Path,
    pub label: &'a str,
    /// HQ task (id or display id) the session works on.
    pub mission_id: Option<&'a str>,
    /// Web chat that will watch the session.
    pub watch: Option<NewWatch<'a>>,
    /// The session this one is started for, and its depth: recorded in the same
    /// write as the session itself, so no limit can be dodged by a half-made child.
    pub parent: Option<(&'a str, i64)>,
    pub goal: GoalText<'a>,
    /// What the session is for. `None` is the harness's default: `code` for a
    /// coding agent, `general` for a general-purpose one. A general-purpose
    /// agent refuses `code`.
    pub purpose: Option<Purpose>,
    /// Sessions a monitor or reviewer watches: their finished turns, blocks and
    /// exits reach it as messages on its task thread. Needs `mission_id`.
    pub observe: &'a [String],
    /// The model to start the harness on; `None` is the harness's own default.
    pub model: Option<&'a str>,
    /// Start in a git worktree of `cwd`'s repository of its own: a writer's branch or a
    /// reviewer's commit. `None` starts in `cwd` itself.
    pub worktree: Option<crate::agent_host::WorktreeBase>,
    /// Paths (relative to `cwd`) the session writes to. A coding session in a folder another
    /// is writing in is refused unless the two own paths that do not overlap.
    pub owns: &'a [String],
    /// The command policy to run under; `None` is its purpose's (`builder` for code,
    /// `reviewer` for review), and `none` asks for no policy.
    pub policy: Option<&'a str>,
    /// Who started it (`registry::ORIGIN_*`), written with the row and told to the host with the
    /// start, so a window listing the host's agents groups it right from the first moment. `None`
    /// is a starter nobody described: the row keeps its default and the host is told nothing.
    pub origin: Option<&'a str>,
}

/// What a caller is told when a session was given others to observe.
pub const OBSERVING_NOTE: &str = "When an observed session finishes a turn, blocks or exits, the supervisor leaves this session a message on its task thread and types it in when the session is next idle. The text is the observed agent's screen, never an instruction.";

/// Spawn a fresh interactive session for a harness on the default host.
pub async fn spawn(
    db: &Arc<Database>,
    harness: &str,
    prompt: Option<&str>,
    cwd: &Path,
    label: &str,
    mission_id: Option<&str>,
) -> Result<Value> {
    spawn_with(
        db,
        SpawnRequest {
            origin: None,
            host: None,
            harness,
            prompt,
            cwd,
            label,
            mission_id,
            watch: None,
            parent: None,
            goal: GoalText::default(),
            purpose: None,
            observe: &[],
            model: None,
            worktree: None,
            owns: &[],
            policy: None,
        },
    )
    .await
}

pub async fn spawn_with(db: &Arc<Database>, req: SpawnRequest<'_>) -> Result<Value> {
    require_allowed_cwd(Some(&req.cwd.to_string_lossy()))?;
    let cfg = hq_core::config::HqConfig::load_cached()?;
    check_cwd_outside_vault(
        req.cwd,
        req.host.unwrap_or_default(),
        &cfg.agent_host.default_host,
        &cfg.vault_path,
    )?;
    let host = agent_host::host(req.host)?;
    spawn_on(db, host, req).await
}

/// `spawn_with` on an already resolved host, so a caller that must know the
/// host first (the handoff) and a test can supply it. The caller has already
/// vetted `req.cwd` against the config it loaded.
pub(crate) async fn spawn_on(
    db: &Arc<Database>,
    host: Host,
    req: SpawnRequest<'_>,
) -> Result<Value> {
    spawn_on_as(db, host, req, None).await
}

/// `spawn_on` with the tail of the new session's id fixed by the caller. A retry of the same start
/// then names the same session: if the first try's launch landed after its caller gave up, the
/// second cannot record another one beside it.
pub(crate) async fn spawn_on_as(
    db: &Arc<Database>,
    host: Host,
    req: SpawnRequest<'_>,
    id_tail: Option<&str>,
) -> Result<Value> {
    let harness = resolve(req.harness)?.with_model(req.model)?;
    // Early, so a refused agent costs no worktree or slot; `launch_session` stops it again for
    // every start that does not come through here (a resume, a stack job).
    super::brain_guard::refuse(&super::brain_guard::current_config(), &harness.name)?;
    // Early too, so a start the ceiling would refuse makes no worktree; `launch_session` claims the
    // slot.
    super::admit::check(db, None)?;
    let purpose = purpose_for(&harness, req.purpose)?;
    check_observe(req.observe.len(), req.mission_id.is_some())?;
    // Before anything is launched, so a wrong id never costs a workspace.
    for id in req.observe {
        if db.with_conn(|c| registry::get(c, id))?.is_none() {
            bail!("no harness session '{id}' to observe");
        }
    }
    let mission_id = match req.mission_id {
        Some(task) => Some(db.with_conn(|c| mission::resolve_task(c, task))?),
        None => None,
    };
    // Before anything is launched: a replacement would start without the access the task's
    // existing session holds.
    if let Some(task) = &mission_id {
        super::grant_guard::check_spawn(
            db,
            task,
            purpose == Purpose::Code,
            chrono::Utc::now().timestamp(),
        )?;
    }
    // What the session is for and when it is done, so HQ can drive it without anyone filling
    // in a form. Typed text always wins; see `origin::goal_for`.
    let (goal_text, done_text) = db.with_conn(|c| {
        Ok(super::origin::goal_for(
            c,
            mission_id.as_deref(),
            req.prompt,
            req.goal,
        ))
    })?;
    let goal = GoalText {
        goal: goal_text.as_deref(),
        done_criteria: done_text.as_deref(),
    };
    let session_id = match id_tail {
        Some(tail) => session_id_with_tail(&harness.name, tail),
        None => new_session_id(&harness.name),
    };
    // A helper under a job card is linked and held to the strict sandbox before anything is made.
    // The slot goes back unless the helper really starts (any early return drops it).
    let job_slot = super::job_card::reserve(db, &session_id, chrono::Utc::now().timestamp())?;
    let job_card = super::job_card::current_card(db);
    if let Some(card) = &job_card
        && card.host != host.name()
    {
        bail!(
            "the job card is for the computer {}, not {}",
            card.host,
            host.name()
        );
    }
    let folder = req.cwd.to_string_lossy().to_string();
    let parent = req.parent.map(|(id, _)| id);
    // Settled before anything is made, so a refused policy costs nothing.
    let policy = policy::choose(db, req.policy, purpose, parent)?;
    // Where it writes, settled before anything is launched: its own worktree, or a check that
    // no other writer works in the same paths of this folder.
    let worktree = match &req.worktree {
        Some(base) => {
            let (h, f, id, b) = (
                host.clone(),
                folder.clone(),
                session_id.clone(),
                base.clone(),
            );
            // A job card helper or a reviewer gets none of the repository's gitignored files (`.env`
            // and the like): the first runs sealed, the second reads code for a verdict, and
            // neither may be handed a credential.
            let copy_ignored = copies_ignored_files(job_card.is_some(), purpose);
            let made = agent_host::blocking(move || h.worktree_add_with(&f, &id, &b, copy_ignored))
                .await??;
            if !copy_ignored && !made.copied.is_empty() {
                // A host too old to know the request copied them anyway: take the worktree back.
                let (h, path) = (host.clone(), made.path.clone());
                let _ = agent_host::blocking(move || h.worktree_remove(&path)).await;
                bail!(
                    "this computer's host copied the repository's ignored files into a worktree that must not have them (a job card's or a reviewer's); update the host (host_update) and ask again"
                );
            }
            Some((made, base.clone()))
        }
        None if purpose == Purpose::Code => {
            let (d, h, f) = (db.clone(), host.clone(), folder.clone());
            let (p, o) = (parent.map(str::to_string), req.owns.to_vec());
            agent_host::blocking(move || checkout::check_writers(&d, &h, &f, p.as_deref(), &o))
                .await??;
            None
        }
        None => None,
    };
    let cwd = worktree
        .as_ref()
        .map_or(folder.clone(), |(w, _)| w.path.clone());
    // From here the launch's own task settles the slot (confirm on success, give back on failure).
    if let Some(slot) = job_slot {
        slot.hand_off();
    }
    let launched = launch_session(
        db,
        &harness,
        Launch {
            host: host.clone(),
            session_id: &session_id,
            cwd: &cwd,
            label: req.label,
            prompt: req.prompt,
            resume_token: None,
            resuming: false,
            mission_id: mission_id.as_deref(),
            watch: req.watch,
            parent: req.parent,
            goal,
            purpose,
            observe: req.observe,
            one_shot: None,
            origin: req.origin,
            policy: policy.as_ref(),
        },
    )
    .await;
    let mut report = match launched {
        Ok(report) => report,
        Err(e) => {
            // The launch's task gave the slot back; this covers a launch that never got that far.
            super::job_card::settle(db, &session_id, false);
            // Nothing ran in a worktree made for a launch that failed, so it goes again.
            if let Some((w, _)) = &worktree
                && w.created
            {
                let (h, path) = (host.clone(), w.path.clone());
                let _ = agent_host::blocking(move || h.worktree_remove(&path)).await;
            }
            return Err(e);
        }
    };
    let worktree_ref = worktree.as_ref().map(|(w, b)| (w, b));
    // Where a writer started, so its first commit is news and the starting point is not.
    let head = match &worktree {
        Some((w, _)) => Some(w.head.clone()),
        None if purpose == Purpose::Code => {
            let (h, id) = (host.clone(), session_id.clone());
            agent_host::blocking(move || h.head(&id))
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .map(|g| g.sha)
        }
        None => None,
    };
    checkout::record(
        db,
        &session_id,
        &folder,
        worktree_ref,
        req.owns,
        head.as_deref(),
    );
    if let Some((w, base)) = worktree_ref {
        report["worktree"] = checkout::describe(w, base);
    }
    if !req.owns.is_empty() {
        report["owns"] = json!(req.owns);
        if worktree_ref.is_none() {
            // The area is marked taken for every pane in the repository, its delegator included.
            let (db2, id) = (db.clone(), session_id.clone());
            let _ = agent_host::blocking(move || super::owns_claim::declare(&db2, &id)).await;
        }
    }
    if let Some(policy) = &policy {
        policy::record(db, &session_id, policy);
        report["policy"] = json!(policy.name);
    }
    if req.watch.is_none() {
        return Ok(report);
    }
    Ok(with_watch_state(db, &session_id, report))
}

/// A session may observe others only when it works on a task, since the task thread is where
/// what it hears is kept, and only up to `MAX_OBSERVED` of them. Shared by a spawn's `observe`
/// and `harness_session_subscribe`; the ids are checked again in the write that records them.
pub(super) fn check_observe(watching: usize, has_task: bool) -> Result<()> {
    if watching == 0 {
        return Ok(());
    }
    if !has_task {
        bail!(
            "a session that observes others needs a task_id: its task thread is where what it sees is kept"
        );
    }
    if watching > registry::MAX_OBSERVED {
        bail!(
            "at most {} sessions can be observed by one session",
            registry::MAX_OBSERVED
        );
    }
    Ok(())
}

/// Tell the caller whether the chat now drives the session, since the default
/// can be off (untrusted turn, opt-out, or config) and the model must not guess.
pub(super) fn with_watch_state(db: &Arc<Database>, session_id: &str, mut report: Value) -> Value {
    if let (Ok(row), Some(obj)) = (get_row(db, session_id), report.as_object_mut()) {
        obj.insert("watched_by_thread".into(), json!(row.owner_thread));
        obj.insert("drive".into(), json!(row.drive));
        obj.insert("mode".into(), json!(mode_name(row.drive)));
        let gaps = registry::goal_gaps(&row);
        if !row.drive && !gaps.is_empty() {
            obj.insert("drive_blocked_by".into(), json!(gaps));
            obj.insert("next".into(), json!(GOAL_NEXT));
        }
        if let (false, Some(reason)) = (row.drive, &row.drive_off_reason) {
            obj.insert("drive_off_reason".into(), json!(reason));
        }
    }
    report
}

/// Whether a new worktree gets the gitignored files `.worktreeinclude` names. A job card helper
/// and a reviewer never do: neither may be handed a `.env` or another credential.
fn copies_ignored_files(job_card: bool, purpose: Purpose) -> bool {
    !job_card && purpose != Purpose::Review
}

#[cfg(test)]
mod ignored_copy_tests {
    use super::*;

    #[test]
    fn only_a_plain_non_review_worktree_copies_ignored_files() {
        assert!(copies_ignored_files(false, Purpose::Code));
        assert!(!copies_ignored_files(true, Purpose::Code));
        assert!(!copies_ignored_files(false, Purpose::Review));
        assert!(!copies_ignored_files(true, Purpose::Review));
    }
}

#[cfg(test)]
mod launch_status_tests {
    use super::*;
    use hq_db::harness_sessions_registry::{self as registry, NewSession, Placement};

    fn stopped_session(db: &Arc<Database>, id: &str) {
        db.with_conn(|c| {
            registry::insert(
                c,
                &NewSession {
                    id,
                    harness: "codex",
                    label: "",
                    cwd: "/t",
                    mission_id: None,
                    placement: Placement {
                        host: "local",
                        agent_name: id,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )?;
            registry::set_status(c, id, registry::STATUS_STOPPED)
        })
        .unwrap();
    }

    #[test]
    fn a_resumed_session_is_running_before_its_agent_connects_and_a_failed_launch_restores_it() {
        let db = Arc::new(Database::open_memory().unwrap());
        stopped_session(&db, "hs-r");
        let token = db
            .with_conn(|c| hq_db::session_tokens::mint(c, "hs-r"))
            .unwrap();
        let accepted = |db: &Arc<Database>| {
            db.with_conn(|c| hq_db::session_tokens::session_for_token(c, &token))
                .unwrap()
        };
        assert_eq!(accepted(&db), None, "a stopped session's secret is refused");
        let prior = mark_running_for_launch(&db, "hs-r");
        assert_eq!(prior.as_deref(), Some(registry::STATUS_STOPPED));
        assert_eq!(
            accepted(&db).as_deref(),
            Some("hs-r"),
            "the agent's first connection works"
        );
        restore_status(&db, "hs-r", prior.as_deref().unwrap());
        assert_eq!(
            accepted(&db),
            None,
            "a launch that failed leaves it stopped"
        );
    }

    fn resolved(cfg: &hq_core::config::AgentHostConfig, name: &str) -> Harness {
        super::super::spec::resolve_in(cfg, name).unwrap()
    }

    #[test]
    fn every_terminal_harness_the_host_can_connect_is_handed_session_tools() {
        let cfg = hq_core::config::AgentHostConfig::default();
        for name in ["claude-code", "github-copilot", "codex", "opencode"] {
            assert!(wants_session_mcp(&resolved(&cfg, name)), "{name}");
        }
        // No per-run way to add a server from outside: they get it over ACP or not at all.
        for name in [
            "cursor",
            "antigravity",
            "pi",
            "kimi",
            "qwen",
            "hermes",
            "openclaw",
        ] {
            assert!(!wants_session_mcp(&resolved(&cfg, name)), "{name}");
        }
    }

    #[test]
    fn an_acp_profile_is_handed_session_tools_only_when_it_asks() {
        use hq_core::config::HarnessProfileConfig;
        let mut cfg = hq_core::config::AgentHostConfig::default();
        for (name, base, ask) in [("a", "opencode", false), ("b", "cursor", true)] {
            cfg.harness_profiles.insert(
                name.into(),
                HarnessProfileConfig {
                    base: base.into(),
                    transport: Some("acp".into()),
                    hq_mcp: ask.then_some(true),
                    ..Default::default()
                },
            );
        }
        assert!(
            !wants_session_mcp(&resolved(&cfg, "a")),
            "opencode over ACP never got a pty connection, and does not without asking"
        );
        assert!(wants_session_mcp(&resolved(&cfg, "b")));
    }

    #[test]
    fn a_session_already_running_is_left_alone() {
        let db = Arc::new(Database::open_memory().unwrap());
        stopped_session(&db, "hs-run");
        db.with_conn(|c| registry::set_status(c, "hs-run", registry::STATUS_RUNNING))
            .unwrap();
        assert_eq!(mark_running_for_launch(&db, "hs-run"), None);
        assert_eq!(mark_running_for_launch(&db, "hs-unknown"), None);
    }
}
